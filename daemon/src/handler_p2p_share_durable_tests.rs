//! The control-socket mesh share treats a collection or node stored on disk as
//! existing, whether or not it is in memory, and refuses when the lookup fails.
//! A failed lookup writes nothing, a retry after a failed node write ends with
//! every node stored, and two concurrent first shares leave one owner.

use super::*;
use mae_daemon::doc_editors::{EditStamp, EditorKind, EditorsSince};
use mae_daemon::doc_store::DocStore;
use mae_daemon::storage::{
    Checkpoint, DocumentState, Listed, PlaintextHeld, SqliteBackend, StorageBackend, StorageError,
};
use mae_mcp::broadcast::{EventBroadcaster, SharedBroadcaster};
use mae_mcp::identity::Identity;
use mae_sync::kb::history;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use std::sync::atomic::{AtomicBool, Ordering};

const KB: &str = "p2p-durable";
const NODE: &str = "concept:n";

fn broadcaster() -> SharedBroadcaster {
    Arc::new(std::sync::Mutex::new(EventBroadcaster::new()))
}

fn node_state() -> Vec<u8> {
    KbNodeDoc::new(NODE, "N", "ORIGINAL", &[]).encode_state()
}

fn seed(owner: &Identity) -> SeededCollection {
    let mut coll = KbCollectionDoc::new(KB, &owner.fingerprint());
    coll.add_node(NODE, NODE);
    (coll, vec![(NODE.to_string(), node_state())])
}

async fn share(store: &Arc<DocStore>, owner: &Identity) -> Result<(bool, usize), DaemonError> {
    establish_p2p_share(
        store,
        &broadcaster(),
        owner,
        KB,
        TransportPolicy::P2p,
        None,
        Some(seed(owner)),
    )
    .await
}

/// Release `doc`, evict it, and confirm it is out of memory and still on disk.
async fn evict(store: &Arc<DocStore>, doc: &str) {
    for _ in 0..8 {
        store.track_client_disconnect(doc).await.unwrap();
    }
    store.evict_idle(0).await;
    assert!(!store.has_doc(doc).await, "precondition: {doc} in memory");
    assert!(
        store.has_durable_doc(doc).await,
        "precondition: {doc} not on disk"
    );
}

async fn collection(store: &Arc<DocStore>) -> KbCollectionDoc {
    let (state, _) = store
        .encode_state_and_sv(&format!("kbc:{KB}"))
        .await
        .unwrap();
    KbCollectionDoc::from_bytes(&state).unwrap()
}

#[tokio::test]
async fn a_mesh_reshare_of_an_evicted_collection_keeps_its_membership() {
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        0,
    ));
    let owner = Identity::generate("daemon");
    share(&store, &owner).await.unwrap();
    let doc = format!("kbc:{KB}");
    let add = collection(&store)
        .await
        .upsert_member("SHA256:bob", "bob", Role::Editor);
    store
        .apply_update(&doc, &add, None, CONTROL_SOCKET)
        .await
        .unwrap();
    evict(&store, &doc).await;

    let (created, _) = share(&store, &owner).await.unwrap();

    assert!(!created, "an evicted collection was shared as new");
    assert_eq!(
        collection(&store).await.role_of("SHA256:bob"),
        Some(Role::Editor),
        "member lost"
    );
}

#[tokio::test]
async fn a_mesh_share_merges_an_evicted_node() {
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        0,
    ));
    let doc = mae_sync::kb_node_doc_name(KB, NODE);
    let original = node_state();
    store
        .share_doc(&doc, &original, CONTROL_SOCKET)
        .await
        .unwrap();
    let edit = KbNodeDoc::from_bytes(&original)
        .unwrap()
        .set_body("STORED-EDIT");
    store
        .apply_update(&doc, &edit, None, CONTROL_SOCKET)
        .await
        .unwrap();
    evict(&store, &doc).await;

    // The seed's copy of the node does not carry the stored edit.
    let owner = Identity::generate("daemon");
    let mut coll = KbCollectionDoc::new(KB, &owner.fingerprint());
    coll.add_node(NODE, NODE);
    establish_p2p_share(
        &store,
        &broadcaster(),
        &owner,
        KB,
        TransportPolicy::P2p,
        None,
        Some((coll, vec![(NODE.to_string(), original)])),
    )
    .await
    .unwrap();

    let state = store.encode_state(&doc).await.unwrap();
    let body = KbNodeDoc::from_bytes(&state).unwrap().body();
    assert!(
        body.contains("STORED-EDIT"),
        "stored content lost: {body:?}"
    );
}

/// Share against a store whose existence lookup fails: `snapshots` becomes a
/// view that overflows while it is being read, once `fails_when` holds.
async fn share_with_failing_lookup(fails_when: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open(&path).unwrap()),
        0,
    ));
    let schema = sqlite::open(&path).unwrap();
    schema
        .execute(format!(
            "ALTER TABLE snapshots RENAME TO snapshots_real;
             CREATE VIEW snapshots AS SELECT CASE WHEN {fails_when}
                 THEN abs(-9223372036854775808) END AS doc_name,
                 NULL AS state, 0 AS wal_id, NULL AS hash, 0 AS updated_at;
             CREATE TRIGGER snapshots_delete INSTEAD OF DELETE ON snapshots
                 BEGIN SELECT 1; END;"
        ))
        .unwrap();
    let owner = Identity::generate("daemon");
    match share(&store, &owner).await {
        Err(e) => e.to_string(),
        Ok(done) => panic!("shared despite a failing lookup: {done:?}"),
    }
}

#[tokio::test]
async fn a_mesh_share_refuses_when_the_collection_lookup_fails() {
    let error = share_with_failing_lookup("1").await;
    assert!(error.contains("look up collection doc"), "{error}");
}

/// A node lookup that fails refuses the share before anything is stored.
#[tokio::test]
async fn a_mesh_share_writes_nothing_when_a_node_lookup_fails() {
    let backend = FaultBackend::new();
    let store = Arc::new(DocStore::new(backend.clone(), 0));
    backend.fail_node_lookups.store(true, Ordering::SeqCst);
    let owner = Identity::generate("daemon");
    let error = share(&store, &owner).await.unwrap_err().to_string();
    assert!(error.contains("look up node doc"), "{error}");
    backend.fail_node_lookups.store(false, Ordering::SeqCst);
    let stored = backend.inner.list_documents().await.unwrap();
    assert!(stored.is_empty(), "written despite the failure: {stored:?}");
}

/// A share whose node write failed, retried: every node ends up stored.
#[tokio::test]
async fn a_mesh_share_retried_after_a_failed_node_write_stores_every_node() {
    let backend = FaultBackend::new();
    let store = Arc::new(DocStore::new(backend.clone(), 0));
    let owner = Identity::generate("daemon");
    backend.fail_node_writes.store(true, Ordering::SeqCst);
    assert!(
        share(&store, &owner).await.is_err(),
        "the node write failed"
    );
    backend.fail_node_writes.store(false, Ordering::SeqCst);

    share(&store, &owner).await.unwrap();

    let doc = mae_sync::kb_node_doc_name(KB, NODE);
    let cold = Arc::new(DocStore::new(backend.clone(), 0));
    assert!(cold.has_durable_doc(&doc).await, "{doc} never stored");
    let body = KbNodeDoc::from_bytes(&cold.encode_state(&doc).await.unwrap())
        .unwrap()
        .body();
    assert_eq!(body, "ORIGINAL");
}

/// Two first shares of one KB at once, by two owners: one creates it, and the
/// stored owner is the one that did.
#[tokio::test]
async fn concurrent_first_mesh_shares_leave_one_owner() {
    let backend = FaultBackend::new();
    *backend.rendezvous.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let store = Arc::new(DocStore::new(backend.clone(), 0));
    let (a, b) = (Identity::generate("a"), Identity::generate("b"));
    let (ra, rb) = tokio::join!(share(&store, &a), share(&store, &b));
    let (created_a, _) = ra.unwrap();
    let (created_b, _) = rb.unwrap();
    assert!(
        created_a ^ created_b,
        "created: a {created_a}, b {created_b}"
    );
    let first = if created_a { &a } else { &b };
    assert_eq!(collection(&store).await.owner(), first.fingerprint());
}

/// A real SQLite store whose node lookups or node writes can be made to fail,
/// and whose collection lookups can be made to meet after reading.
struct FaultBackend {
    inner: SqliteBackend,
    fail_node_lookups: AtomicBool,
    fail_node_writes: AtomicBool,
    rendezvous: std::sync::Mutex<Option<Arc<tokio::sync::Barrier>>>,
}

impl FaultBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: SqliteBackend::open_memory().unwrap(),
            fail_node_lookups: AtomicBool::new(false),
            fail_node_writes: AtomicBool::new(false),
            rendezvous: std::sync::Mutex::new(None),
        })
    }
}

fn fault(flag: &AtomicBool, doc: &str) -> Result<(), StorageError> {
    if doc.starts_with("kbn:") && flag.load(Ordering::SeqCst) {
        return Err(StorageError::Io("simulated failure".to_string()));
    }
    Ok(())
}

#[async_trait::async_trait]
impl StorageBackend for FaultBackend {
    async fn wal_append(
        &self,
        doc: &str,
        u: &[u8],
        c: Option<u64>,
        by: &EditStamp,
    ) -> Result<u64, StorageError> {
        fault(&self.fail_node_writes, doc)?;
        self.inner.wal_append(doc, u, c, by).await
    }
    async fn doc_exists(&self, doc: &str) -> Result<bool, StorageError> {
        fault(&self.fail_node_lookups, doc)?;
        let answer = self.inner.doc_exists(doc).await;
        let barrier = self.rendezvous.lock().unwrap().clone();
        if let (Some(b), true) = (barrier, doc.starts_with("kbc:")) {
            // Read first, then meet: both callers have their answer before
            // either writes. Bounded: a caller held back elsewhere never arrives.
            let wait = std::time::Duration::from_millis(300);
            let _ = tokio::time::timeout(wait, b.wait()).await;
        }
        answer
    }
    async fn editors_since_wal(&self, doc: &str, after: u64) -> Result<EditorsSince, StorageError> {
        self.inner.editors_since_wal(doc, after).await
    }
    async fn wal_high_water(&self, doc: &str) -> Result<u64, StorageError> {
        self.inner.wal_high_water(doc).await
    }
    async fn history_session(
        &self,
        kb: &str,
        node: &str,
    ) -> Result<Vec<(EditorKind, String)>, StorageError> {
        self.inner.history_session(kb, node).await
    }
    async fn history_cut(
        &self,
        cp: Checkpoint,
        now: i64,
    ) -> Result<Option<history::HistoryEntry>, StorageError> {
        self.inner.history_cut(cp, now).await
    }
    async fn history_list(
        &self,
        kb: &str,
        node: &str,
    ) -> Result<Vec<history::HistoryEntry>, StorageError> {
        self.inner.history_list(kb, node).await
    }
    async fn history_page(
        &self,
        kb: &str,
        node: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<Listed>, StorageError> {
        self.inner.history_page(kb, node, before, limit).await
    }
    async fn history_holds_content(&self, kb: &str) -> Result<bool, StorageError> {
        self.inner.history_holds_content(kb).await
    }
    async fn bin_plaintext(&self, kb: &str) -> Result<Option<PlaintextHeld>, StorageError> {
        self.inner.bin_plaintext(kb).await
    }
    async fn history_nodes(&self, kb: &str) -> Result<Vec<String>, StorageError> {
        self.inner.history_nodes(kb).await
    }
    async fn history_kbs(&self) -> Result<Vec<String>, StorageError> {
        self.inner.history_kbs().await
    }
    async fn history_tips(&self, kb: &str) -> Result<Vec<history::Tip>, StorageError> {
        self.inner.history_tips(kb).await
    }
    async fn history_append_head(&self, head: &history::SignedHead) -> Result<(), StorageError> {
        self.inner.history_append_head(head).await
    }
    async fn history_latest_head(
        &self,
        kb: &str,
    ) -> Result<Option<history::SignedHead>, StorageError> {
        self.inner.history_latest_head(kb).await
    }
    async fn history_key(&self, kb: &str) -> Result<Option<history::HistoryKey>, StorageError> {
        self.inner.history_key(kb).await
    }
    async fn forget_editors(&self, doc: &str) -> Result<(), StorageError> {
        self.inner.forget_editors(doc).await
    }
    async fn load_document(&self, doc: &str) -> Result<Option<DocumentState>, StorageError> {
        self.inner.load_document(doc).await
    }
    async fn compact(&self, doc: &str, state: &[u8], upto: u64) -> Result<(), StorageError> {
        self.inner.compact(doc, state, upto).await
    }
    async fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        self.inner.list_documents().await
    }
    async fn delete_document(&self, doc: &str) -> Result<(), StorageError> {
        self.inner.delete_document(doc).await
    }
}
