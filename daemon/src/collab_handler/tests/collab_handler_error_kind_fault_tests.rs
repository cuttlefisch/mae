//! Refusal kinds that need something other than a plain KB to reach: a
//! storage backend that fails, a tenant quota that refuses, a small update
//! cap, and a request on the P2P transport. Each is driven through the real
//! dispatch with that one condition real, not stubbed out of the call chain.

use super::collab_handler_error_kind_tests::{expect_kind, rpc, update_as, KB, NODE};
use super::*;
use crate::storage::{DocumentState, StorageBackend, StorageError};
use std::sync::atomic::{AtomicBool, Ordering};

/// The two meeting points of a held lookup: after it has its answer, and
/// after the write the test makes there.
pub(super) type NodeRendezvous = (Arc<tokio::sync::Barrier>, Arc<tokio::sync::Barrier>);

/// A real in-memory backend whose reads and writes can each be made to fail.
pub(super) struct ArmedBackend {
    pub(super) inner: SqliteBackend,
    fail_reads: AtomicBool,
    fail_writes: AtomicBool,
    /// Fail every compaction, and no other write.
    pub(super) fail_compactions: AtomicBool,
    /// Fail every history cut (the D2 fix's version before a replace).
    fail_cuts: AtomicBool,
    /// Fail the existence lookup of collection documents.
    fail_kbc_exists: AtomicBool,
    /// How many of the next node-document existence lookups fail, after
    /// `kbn_exists_passes` of them have been let through.
    pub(super) kbn_exists_passes: std::sync::atomic::AtomicUsize,
    pub(super) kbn_exists_failures: std::sync::atomic::AtomicUsize,
    /// When set, the next node-document existence lookup reads its answer,
    /// then waits (bounded) at both barriers, so a write can land in between.
    pub(super) kbn_rendezvous: std::sync::Mutex<Option<NodeRendezvous>>,
    /// When set, each collection existence lookup reads its answer, then waits
    /// here (bounded) for a second one, so two concurrent shares both read
    /// before either writes.
    pub(super) kbc_rendezvous: std::sync::Mutex<Option<Arc<tokio::sync::Barrier>>>,
    /// Fail every existence check of a document.
    fail_exists: AtomicBool,
}

fn armed(flag: &AtomicBool) -> Result<(), StorageError> {
    if flag.load(Ordering::SeqCst) {
        return Err(StorageError::Io("simulated disk failure".to_string()));
    }
    Ok(())
}

#[async_trait::async_trait]
impl StorageBackend for ArmedBackend {
    async fn wal_append(
        &self,
        doc: &str,
        u: &[u8],
        c: Option<u64>,
        by: &crate::doc_editors::EditStamp,
    ) -> Result<u64, StorageError> {
        armed(&self.fail_writes)?;
        self.inner.wal_append(doc, u, c, by).await
    }
    async fn editors_since_wal(
        &self,
        doc: &str,
        after: u64,
    ) -> Result<crate::doc_editors::EditorsSince, StorageError> {
        self.inner.editors_since_wal(doc, after).await
    }
    async fn wal_high_water(&self, doc: &str) -> Result<u64, StorageError> {
        self.inner.wal_high_water(doc).await
    }
    async fn history_session(
        &self,
        kb: &str,
        node: &str,
    ) -> Result<Vec<(crate::doc_editors::EditorKind, String)>, StorageError> {
        self.inner.history_session(kb, node).await
    }
    async fn history_cut(
        &self,
        cp: crate::storage::Checkpoint,
        now: i64,
    ) -> Result<Option<mae_sync::kb::history::HistoryEntry>, StorageError> {
        armed(&self.fail_cuts)?;
        self.inner.history_cut(cp, now).await
    }
    async fn history_list(
        &self,
        kb: &str,
        node: &str,
    ) -> Result<Vec<mae_sync::kb::history::HistoryEntry>, StorageError> {
        self.inner.history_list(kb, node).await
    }
    async fn history_page(
        &self,
        kb: &str,
        node: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<crate::storage::Listed>, StorageError> {
        self.inner.history_page(kb, node, before, limit).await
    }
    async fn history_holds_content(&self, kb: &str) -> Result<bool, StorageError> {
        self.inner.history_holds_content(kb).await
    }
    async fn bin_plaintext(
        &self,
        kb: &str,
    ) -> Result<Option<crate::storage::PlaintextHeld>, StorageError> {
        self.inner.bin_plaintext(kb).await
    }
    async fn history_nodes(&self, kb: &str) -> Result<Vec<String>, StorageError> {
        self.inner.history_nodes(kb).await
    }
    async fn history_kbs(&self) -> Result<Vec<String>, StorageError> {
        self.inner.history_kbs().await
    }
    async fn history_tips(
        &self,
        kb: &str,
    ) -> Result<Vec<mae_sync::kb::history::Tip>, StorageError> {
        self.inner.history_tips(kb).await
    }
    async fn history_append_head(
        &self,
        head: &mae_sync::kb::history::SignedHead,
    ) -> Result<(), StorageError> {
        self.inner.history_append_head(head).await
    }
    async fn history_latest_head(
        &self,
        kb: &str,
    ) -> Result<Option<mae_sync::kb::history::SignedHead>, StorageError> {
        self.inner.history_latest_head(kb).await
    }

    async fn history_key(
        &self,
        kb: &str,
    ) -> Result<Option<mae_sync::kb::history::HistoryKey>, StorageError> {
        self.inner.history_key(kb).await
    }
    async fn forget_editors(&self, doc: &str) -> Result<(), StorageError> {
        self.inner.forget_editors(doc).await
    }
    async fn load_document(&self, doc: &str) -> Result<Option<DocumentState>, StorageError> {
        armed(&self.fail_reads)?;
        self.inner.load_document(doc).await
    }
    async fn compact(&self, doc: &str, state: &[u8], upto: u64) -> Result<(), StorageError> {
        armed(&self.fail_writes)?;
        armed(&self.fail_compactions)?;
        self.inner.compact(doc, state, upto).await
    }
    async fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        self.inner.list_documents().await
    }
    async fn doc_exists(&self, doc: &str) -> Result<bool, StorageError> {
        armed(&self.fail_exists)?;
        if doc.starts_with("kbc:") {
            armed(&self.fail_kbc_exists)?;
            let barrier = self.kbc_rendezvous.lock().unwrap().clone();
            if let Some(b) = barrier {
                let answer = self.inner.doc_exists(doc).await;
                // Bounded: a caller held back elsewhere never arrives.
                let wait = std::time::Duration::from_millis(300);
                let _ = tokio::time::timeout(wait, b.wait()).await;
                return answer;
            }
        }
        if doc.starts_with("kbn:") {
            // Take one if any remain. An explicit compare-and-swap loop:
            // `fetch_update` is deprecated on current Rust and its replacement
            // is newer than the MSRV (as in conn_limit.rs).
            let take = |n: &std::sync::atomic::AtomicUsize| {
                let mut cur = n.load(Ordering::SeqCst);
                loop {
                    let Some(next) = cur.checked_sub(1) else {
                        return false;
                    };
                    match n.compare_exchange_weak(cur, next, Ordering::SeqCst, Ordering::SeqCst) {
                        Ok(_) => return true,
                        Err(seen) => cur = seen,
                    }
                }
            };
            if !take(&self.kbn_exists_passes) && take(&self.kbn_exists_failures) {
                return Err(StorageError::Io("simulated lookup failure".to_string()));
            }
            let held = self.kbn_rendezvous.lock().unwrap().take();
            if let Some((looked_up, write_done)) = held {
                let answer = self.inner.doc_exists(doc).await;
                // Bounded: a test whose write never comes fails, never hangs.
                let wait = std::time::Duration::from_secs(10);
                let _ = tokio::time::timeout(wait, looked_up.wait()).await;
                let _ = tokio::time::timeout(wait, write_done.wait()).await;
                return answer;
            }
        }
        self.inner.doc_exists(doc).await
    }
    async fn bin_rows(
        &self,
        kb: &str,
        nodes: &[String],
    ) -> Result<Vec<crate::node_bin::BinRow>, StorageError> {
        self.inner.bin_rows(kb, nodes).await
    }
    async fn review_txn(
        &self,
        write: bool,
        op: crate::storage::ReviewOp,
    ) -> Result<crate::storage::ReviewOut, StorageError> {
        self.inner.review_txn(write, op).await
    }
    async fn bin_purge(
        &self,
        row: &crate::node_bin::BinRow,
        doc: &str,
        record: &crate::node_bin::PurgeRecord,
    ) -> Result<crate::node_bin::PurgeOutcome, StorageError> {
        self.inner.bin_purge(row, doc, record).await
    }
    async fn load_kb_incarnations(&self) -> Result<Vec<(String, u64)>, StorageError> {
        self.inner.load_kb_incarnations().await
    }
    async fn set_kb_incarnation(
        &self,
        kb: &str,
        value: u64,
        by: &str,
        reason: &str,
    ) -> Result<(), StorageError> {
        self.inner.set_kb_incarnation(kb, value, by, reason).await
    }
    async fn kb_incarnation_log(
        &self,
        kb: &str,
    ) -> Result<Vec<crate::storage::IncarnationChange>, StorageError> {
        self.inner.kb_incarnation_log(kb).await
    }
    async fn delete_document(&self, doc: &str) -> Result<(), StorageError> {
        self.inner.delete_document(doc).await
    }
}

pub(super) fn armed_backend() -> Arc<ArmedBackend> {
    Arc::new(ArmedBackend {
        inner: SqliteBackend::open_memory().unwrap(),
        fail_reads: AtomicBool::new(false),
        fail_writes: AtomicBool::new(false),
        fail_compactions: AtomicBool::new(false),
        fail_cuts: AtomicBool::new(false),
        fail_kbc_exists: AtomicBool::new(false),
        kbn_exists_passes: std::sync::atomic::AtomicUsize::new(0),
        kbn_exists_failures: std::sync::atomic::AtomicUsize::new(0),
        kbn_rendezvous: std::sync::Mutex::new(None),
        kbc_rendezvous: std::sync::Mutex::new(None),
        fail_exists: AtomicBool::new(false),
    })
}

async fn share(store: &Arc<DocStore>, bc: &SharedBroadcaster, docs: &mut HashSet<String>) {
    let r = kb_share_as(
        store,
        bc,
        Some("owner"),
        Some(&fp("owner")),
        KB,
        "owner",
        docs,
    )
    .await;
    assert!(r.error.is_none(), "share: {:?}", r.error);
}

/// A collection that is durably there but cannot be read is not "no such KB".
#[tokio::test]
async fn an_unreadable_collection_is_collection_unavailable_not_kb_not_found() {
    let backend = armed_backend();
    let (bc, mut docs) = (test_broadcaster(), HashSet::new());
    share(
        &Arc::new(DocStore::new(backend.clone(), 500)),
        &bc,
        &mut docs,
    )
    .await;
    // A fresh store over the same backend has nothing in memory, so it must read.
    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    backend.fail_reads.store(true, Ordering::SeqCst);
    let fetch = rpc(
        "kb/node_fetch",
        serde_json::json!({"kb_id": KB, "node_id": NODE}),
    );
    let owner = fp("owner");
    let resp = dispatch_as(
        &cold,
        &bc,
        Some("owner"),
        Some(&owner),
        fetch.clone(),
        &mut docs,
    )
    .await;
    expect_kind(&resp, "collection_unavailable", "collection read fails");
    // Control: the same request for an id with no collection at all.
    let missing = rpc(
        "kb/node_fetch",
        serde_json::json!({"kb_id": "other", "node_id": NODE}),
    );
    let resp = dispatch_as(&cold, &bc, Some("owner"), Some(&owner), missing, &mut docs).await;
    expect_kind(&resp, "kb_not_found", "no collection");
}

/// `kb/share` over a KB this store has not loaded, with one existence lookup
/// failing: refused as the daemon's fault, the stored owner unchanged.
async fn share_with_failing_lookup(flag: fn(&ArmedBackend) -> &AtomicBool) {
    let backend = armed_backend();
    let (bc, mut docs) = (test_broadcaster(), HashSet::new());
    let warm = Arc::new(DocStore::new(backend.clone(), 500));
    let node = make_test_node(NODE, "n", "stored", &[]);
    let r = share_kb_with_one_node(&warm, &bc, &node, &mut docs).await;
    assert!(r.error.is_none(), "share: {:?}", r.error);

    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    flag(&backend).store(true, Ordering::SeqCst);
    let resp = share_kb_with_one_node(&cold, &bc, &node, &mut docs).await;
    expect_kind(&resp, "internal", "existence lookup fails");

    flag(&backend).store(false, Ordering::SeqCst);
    assert_eq!(load_coll(&cold, KB).await.owner(), fp("owner"));
}

async fn share_kb_with_one_node(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    node: &[u8],
    docs: &mut HashSet<String>,
) -> JsonRpcResponse {
    let mut coll = mae_sync::kb::KbCollectionDoc::new_owned(KB, "owner", "owner");
    coll.add_node(NODE, NODE);
    let msg = rpc(
        "kb/share",
        serde_json::json!({
            "kb_id": KB, "name": "owner", "creator": "owner",
            "collection_state": update_to_base64(&coll.encode_state()),
            "nodes": [{"id": NODE, "state": update_to_base64(node)}],
        }),
    );
    let owner = fp("owner");
    dispatch_as(store, bc, Some("owner"), Some(&owner), msg, docs).await
}

#[tokio::test]
async fn kb_share_refuses_when_the_collection_lookup_fails() {
    share_with_failing_lookup(|b| &b.fail_kbc_exists).await;
}

/// `kb/share` of `KB` with two nodes, asking for mesh exposure.
async fn share_two_nodes(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    docs: &mut HashSet<String>,
) -> JsonRpcResponse {
    let mut coll = mae_sync::kb::KbCollectionDoc::new_owned(KB, "owner", "owner");
    let nodes: Vec<_> = [NODE, "concept:other"]
        .into_iter()
        .map(|id| {
            coll.add_node(id, id);
            let state = make_test_node(id, "n", "sent", &[]);
            serde_json::json!({"id": id, "state": update_to_base64(&state)})
        })
        .collect();
    let msg = rpc(
        "kb/share",
        serde_json::json!({
            "kb_id": KB, "name": "owner", "creator": "owner", "transport": "p2p",
            "collection_state": update_to_base64(&coll.encode_state()),
            "nodes": nodes,
        }),
    );
    let owner = fp("owner");
    dispatch_as(store, bc, Some("owner"), Some(&owner), msg, docs).await
}

/// The SECOND node's lookup fails.
fn fail_second_node_lookup(backend: &ArmedBackend) {
    backend.kbn_exists_passes.store(1, Ordering::SeqCst);
    backend.kbn_exists_failures.store(1, Ordering::SeqCst);
}

/// Every node is looked up before anything is written: a failed lookup, even
/// of a later node, leaves no collection, no node, no subscription and no
/// transport change.
#[tokio::test]
async fn kb_share_refuses_when_a_node_lookup_fails() {
    let backend = armed_backend();
    let (bc, mut docs) = (test_broadcaster(), HashSet::new());
    let store = Arc::new(DocStore::new(backend.clone(), 500));

    // A first share.
    fail_second_node_lookup(&backend);
    let resp = share_two_nodes(&store, &bc, &mut docs).await;
    expect_kind(&resp, "internal", "node lookup fails");
    let stored = backend.inner.list_documents().await.unwrap();
    assert!(stored.is_empty(), "written despite the failure: {stored:?}");
    assert!(docs.is_empty(), "subscribed: {docs:?}");

    // A re-share of a stored hub-only KB.
    share(&store, &bc, &mut docs).await;
    let before = load_coll(&store, KB).await.transport_policy_raw();
    let stored_before = backend.inner.list_documents().await.unwrap();
    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    let mut docs = HashSet::new();
    fail_second_node_lookup(&backend);
    let resp = share_two_nodes(&cold, &bc, &mut docs).await;
    expect_kind(&resp, "internal", "node lookup fails on a re-share");
    assert_eq!(load_coll(&cold, KB).await.transport_policy_raw(), before);
    let stored = backend.inner.list_documents().await.unwrap();
    assert_eq!(stored, stored_before, "a node was written");
    assert!(docs.is_empty(), "subscribed: {docs:?}");
}

/// A persistence failure is the daemon's fault, reported as `internal`.
#[tokio::test]
async fn a_failed_write_is_internal() {
    let backend = armed_backend();
    let (store, bc, mut docs) = (
        Arc::new(DocStore::new(backend.clone(), 500)),
        test_broadcaster(),
        HashSet::new(),
    );
    share(&store, &bc, &mut docs).await; // default policy: invite → a stranger's join is pending
    backend.fail_writes.store(true, Ordering::SeqCst);
    let stranger = fp("stranger");
    let resp = dispatch_as(
        &store,
        &bc,
        Some("stranger"),
        Some(&stranger),
        kb_join_msg(KB),
        &mut docs,
    )
    .await;
    expect_kind(&resp, "internal", "pending join not persisted");
}

#[tokio::test]
async fn an_update_over_the_per_update_cap_is_update_too_large() {
    let store = Arc::new(
        DocStore::new(Arc::new(SqliteBackend::open_memory().unwrap()), 500)
            .with_max_update_size(16),
    );
    let (bc, mut docs) = (test_broadcaster(), HashSet::new());
    share(&store, &bc, &mut docs).await;
    let big = update_as(&fp("owner"), 0, &"x".repeat(64));
    let size = base64_to_update(&big).unwrap().len();
    let owner = fp("owner");
    let node = rpc(
        "kb/node_update",
        serde_json::json!({"kb_id": KB, "node_id": NODE, "update": big}),
    );
    let raw = rpc(
        "sync/update",
        serde_json::json!({"doc": "plain-doc", "update": big}),
    );
    for msg in [node, raw] {
        let resp = dispatch_as(&store, &bc, Some("owner"), Some(&owner), msg, &mut docs).await;
        let data = expect_kind(&resp, "update_too_large", "64-char insert, 16-byte cap");
        assert_eq!(
            (data["size"].as_u64(), data["limit"].as_u64()),
            (Some(size as u64), Some(16))
        );
    }
}

struct Refuses;

impl crate::quota::QuotaCharger for Refuses {
    fn charge(&self, _: Option<&str>, _: &str) -> Result<crate::quota::QuotaLease, String> {
        Err("tenant quota exceeded for 'owner'".to_string())
    }
}

/// Dispatch with an explicit quota and transport (`dispatch_as` fixes both).
async fn dispatch_with(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    principal: &str,
    msg: serde_json::Value,
    docs: &mut HashSet<String>,
    (quota, transport): (&dyn crate::quota::QuotaCharger, Transport),
) -> JsonRpcResponse {
    handle_doc_request_inner(
        &msg.to_string(),
        store,
        quota,
        bc,
        std::time::Instant::now(),
        0,
        Some(principal),
        Some(principal),
        &[],
        None,
        docs,
        transport,
        store.message_bound(),
        &crate::artifact_store::NoArtifactStore,
        crate::kb_query::KbQueryLimits::default(),
        None,
    )
    .await
}

#[tokio::test]
async fn quota_and_transport_refusals_carry_their_kinds() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    share(&store, &bc, &mut docs).await;
    let editor = fp("editor");
    let add = kb_member_msg("kb/add_member", KB, &editor, Some("editor"));
    assert!(dispatch_as(
        &store,
        &bc,
        Some("owner"),
        Some(&fp("owner")),
        add,
        &mut docs
    )
    .await
    .error
    .is_none());
    let fetch = || {
        rpc(
            "kb/node_fetch",
            serde_json::json!({"kb_id": KB, "node_id": NODE}),
        )
    };

    let throttled = dispatch_with(
        &store,
        &bc,
        &editor,
        fetch(),
        &mut docs,
        (&Refuses, Transport::Hub),
    )
    .await;
    expect_kind(&throttled, "tenant_quota_exceeded", "a refusing charger");

    // The KB is shared over the hub only (the default), and the editor is not
    // the owner, so the mesh does not reach it.
    let quota = &crate::quota::NoQuota;
    let mesh = dispatch_with(
        &store,
        &bc,
        &editor,
        fetch(),
        &mut docs,
        (quota, Transport::P2p),
    )
    .await;
    let data = expect_kind(&mesh, "transport_forbidden", "hub-only KB over P2P");
    assert_eq!(data["transport"], "p2p");
}

/// The mesh requires signed content ops (ADR-036): a member cleared to write
/// the KB over P2P still has an unsigned relay refused. (The caller's own gate
/// runs first, so the KB is shared over P2P here — on a hub-only KB the same
/// request is `transport_forbidden`, as above.)
#[tokio::test]
async fn an_unsigned_content_op_on_the_mesh_is_signature_required() {
    let (mut f, _owner, editor) = super::collab_handler_error_kind_write_tests::anchored().await;
    let widen = load_coll(&f.store, KB)
        .await
        .set_transport_policy(mae_sync::kb::TransportPolicy::Both);
    let coll_doc = format!("kbc:{KB}");
    f.store
        .apply_update(&coll_doc, &widen, None, TEST_BY)
        .await
        .unwrap();
    let me = editor.fingerprint();
    let doc = mae_sync::kb_node_doc_name(KB, NODE);
    let update = update_as(&me, 0, "unsigned");
    let msg = rpc(
        "sync/update",
        serde_json::json!({"doc": doc, "update": update, "kb_id": KB}),
    );
    let quota = &crate::quota::NoQuota;
    let resp = dispatch_with(
        &f.store,
        &f.bc,
        &me,
        msg,
        &mut f.docs,
        (quota, Transport::P2p),
    )
    .await;
    expect_kind(&resp, "signature_required", "unsigned op over P2P");
}

/// The D2 fix (ADR-116 D2.2): when the version kept before a wholesale replace
/// cannot be cut, the replace is refused and the node is left as it was, its
/// content still live. The control: with cuts working, the same replace lands.
#[tokio::test]
async fn a_replace_whose_version_cannot_be_cut_is_refused_and_changes_nothing() {
    use mae_sync::kb::KbNodeDoc;
    let backend = armed_backend();
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    let doc = mae_sync::kb_node_doc_name("kb-d2", "n1");
    let by = crate::doc_editors::Attribution::Principal("SHA256:alice");
    let node = KbNodeDoc::new_with_client_id("n1", "T", "kept text", &[], 1);
    store
        .apply_update(&doc, &node.encode_state(), None, by)
        .await
        .unwrap();
    let other = KbNodeDoc::new_with_client_id("n1", "T", "replacement", &[], 2);

    backend.fail_cuts.store(true, Ordering::SeqCst);
    let refused = store.share_doc(&doc, &other.encode_state(), by).await;
    assert!(matches!(refused, Err(StorageError::Io(_))), "{refused:?}");
    let (state, _) = store.state_with_high_water(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "kept text");

    backend.fail_cuts.store(false, Ordering::SeqCst);
    store
        .share_doc(&doc, &other.encode_state(), by)
        .await
        .unwrap();
    let (state, _) = store.state_with_high_water(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "replacement");
}

/// When the KB's collection cannot be read, whether the KB is E2E is unknown:
/// the replace is refused rather than keeping (or not keeping) a version on a
/// guess, and the node is left as it was. The control: with reads working the
/// same replace lands.
#[tokio::test]
async fn a_replace_over_an_unreadable_collection_is_refused_and_changes_nothing() {
    use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};
    let backend = armed_backend();
    let doc = mae_sync::kb_node_doc_name("kb-d2", "n1");
    let by = crate::doc_editors::Attribution::Principal("SHA256:alice");
    let coll = KbCollectionDoc::new_owned("kb-d2", "SHA256:alice", "alice");
    DocStore::new(backend.clone(), 500)
        .share_doc("kbc:kb-d2", &coll.encode_state(), by)
        .await
        .unwrap();
    // A second store: the collection is on disk only, the node in memory.
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    let node = KbNodeDoc::new_with_client_id("n1", "T", "kept text", &[], 1);
    store
        .apply_update(&doc, &node.encode_state(), None, by)
        .await
        .unwrap();
    let other = KbNodeDoc::new_with_client_id("n1", "T", "replacement", &[], 2);

    backend.fail_reads.store(true, Ordering::SeqCst);
    let refused = store.share_doc(&doc, &other.encode_state(), by).await;
    assert!(matches!(refused, Err(StorageError::Io(_))), "{refused:?}");
    backend.fail_reads.store(false, Ordering::SeqCst);
    let (state, _) = store.state_with_high_water(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "kept text");

    store
        .share_doc(&doc, &other.encode_state(), by)
        .await
        .unwrap();
    let (state, _) = store.state_with_high_water(&doc).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "replacement");
}

/// A checkpoint import that cannot tell whether the store holds the KB's
/// collection refuses, and changes nothing: the store's collection may be
/// the one that exposes the KB over the P2P mesh, and a restore of such a KB
/// is refused. Here it does: the artefact says hub, the store now says p2p.
#[tokio::test]
async fn a_checkpoint_import_that_cannot_read_the_stored_collection_refuses() {
    let backend = armed_backend();
    let (bc, mut docs) = (test_broadcaster(), HashSet::new());
    let warm = Arc::new(DocStore::new(backend.clone(), 500));
    share(&warm, &bc, &mut docs).await;
    let artifact = crate::checkpoint::export_kb(&warm, KB).await.unwrap();
    let name = format!("kbc:{KB}");
    let state = warm.encode_state(&name).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let update = coll.set_transport_policy(mae_sync::kb::TransportPolicy::P2p);
    warm.apply_update(&name, &update, None, TEST_BY)
        .await
        .unwrap();
    // A fresh store over the same backend holds nothing in memory, so it asks
    // the backend whether the collection exists.
    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    backend.fail_exists.store(true, Ordering::SeqCst);
    let e = crate::checkpoint::import_kb(&cold, &artifact)
        .await
        .unwrap_err();
    backend.fail_exists.store(false, Ordering::SeqCst);
    assert!(e.contains("collection") && e.contains(KB), "{e}");
    assert_eq!(cold.kb_incarnation(KB).await.unwrap(), 0);
    assert!(cold.kb_incarnation_log(KB).await.unwrap().is_empty());
    let after = KbCollectionDoc::from_bytes(&cold.encode_state(&name).await.unwrap()).unwrap();
    assert_eq!(
        after.transport_policy(),
        mae_sync::kb::TransportPolicy::P2p,
        "the stored collection is not replaced"
    );
}
