//! Legacy `kb:<node>` documents. A startup migration that cannot move a node
//! refuses the start, so nothing is served (or evicted) while that node has
//! only its legacy copy, and the next start moves it. A legacy document the
//! migration deliberately leaves (an orphan) is deleted on idle eviction. A
//! suffix `sync/resync` never serves one. Each runs over a real store whose
//! lookups, reads, writes and listings fail on demand.

use super::collab_handler_error_kind_fault_tests::{armed_backend, ArmedBackend};
use super::collab_handler_error_kind_tests::{expect_kind, rpc};
use super::*;
use crate::kb_doc_migration::{prepare_doc_store, run_or_refuse};
use crate::storage::StorageBackend;
use mae_sync::kb::KbNodeDoc;
use std::sync::atomic::Ordering;

const KB: &str = "lg";
const NODE: &str = "concept:n";
const LEGACY: &str = "kb:concept:n";
const SCRATCH: &str = "shared:scratch";

/// Collection `KB` (owned by `owner`) listing `NODE`, a legacy copy of `NODE`
/// and an ephemeral document; `NODE` itself is not stored. Returns the store
/// that wrote them, which holds them all in memory.
async fn legacy_store(backend: &Arc<ArmedBackend>) -> Arc<DocStore> {
    let warm = Arc::new(DocStore::new(backend.clone(), 500));
    let mut coll = KbCollectionDoc::new_owned(KB, &fp("owner"), "owner");
    coll.add_node(NODE, NODE);
    warm.share_doc(&format!("kbc:{KB}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    let legacy = KbNodeDoc::new(NODE, NODE, "LEGACY-BODY", &[]).encode();
    warm.share_doc(LEGACY, &legacy, TEST_BY).await.unwrap();
    let mut text = TextSync::with_client_id("", 7);
    let scratch = text.insert(0, "scratch");
    warm.share_doc(SCRATCH, &scratch, TEST_BY).await.unwrap();
    warm
}

async fn stored(backend: &Arc<ArmedBackend>, name: &str) -> bool {
    backend.inner.doc_exists(name).await.unwrap()
}

/// With `fail` armed the start is refused and the legacy copy stays the node's
/// only one; with it cleared the next start moves the node with its content.
async fn assert_refused_then_moved(fail: impl Fn(&ArmedBackend, bool)) {
    let backend = armed_backend();
    legacy_store(&backend).await;
    let scoped = mae_sync::kb_node_doc_name(KB, NODE);

    fail(&backend, true);
    let cold = DocStore::new(backend.clone(), 500);
    let started = run_or_refuse(backend.as_ref(), &cold).await;
    assert!(
        started.is_err(),
        "started with a node the migration did not move"
    );
    fail(&backend, false);
    assert!(stored(&backend, LEGACY).await, "legacy copy gone");
    assert!(
        !stored(&backend, &scoped).await,
        "moved despite the failure"
    );

    let next = DocStore::new(backend.clone(), 500);
    prepare_doc_store(backend.as_ref(), &next).await.unwrap();
    assert!(!stored(&backend, LEGACY).await, "legacy copy left behind");
    let state = next.encode_state(&scoped).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "LEGACY-BODY");
}

#[tokio::test]
async fn a_failed_node_lookup_refuses_the_start() {
    assert_refused_then_moved(|b, on| {
        b.kbn_exists_failures
            .store(usize::from(on), Ordering::SeqCst)
    })
    .await;
}

#[tokio::test]
async fn a_failed_legacy_read_refuses_the_start() {
    assert_refused_then_moved(|b, on| b.fail_legacy_reads.store(on, Ordering::SeqCst)).await;
}

#[tokio::test]
async fn a_failed_node_write_refuses_the_start() {
    assert_refused_then_moved(|b, on| b.fail_writes.store(on, Ordering::SeqCst)).await;
}

/// An unread collection would make its nodes look unclaimed, and an unclaimed
/// legacy document is deleted when idle.
#[tokio::test]
async fn a_failed_collection_read_refuses_the_start() {
    assert_refused_then_moved(|b, on| b.fail_kbc_reads.store(on, Ordering::SeqCst)).await;
}

#[tokio::test]
async fn a_failed_document_listing_refuses_the_start() {
    assert_refused_then_moved(|b, on| b.fail_lists.store(on, Ordering::SeqCst)).await;
}

/// A first start refused by a transient lookup failure is retried: the second
/// moves the node, and the KB's owner is served it.
#[tokio::test]
async fn a_refused_start_is_retried_and_then_serves_the_node() {
    let backend = armed_backend();
    legacy_store(&backend).await;
    backend.kbn_exists_failures.store(1, Ordering::SeqCst);
    let first = DocStore::new(backend.clone(), 500);
    let started = prepare_doc_store(backend.as_ref(), &first).await;
    assert!(started.is_err(), "started despite the failed lookup");

    let second = Arc::new(DocStore::new(backend.clone(), 500));
    prepare_doc_store(backend.as_ref(), &second).await.unwrap();
    let r = dispatch_as(
        &second,
        &test_broadcaster(),
        Some("owner"),
        Some(&fp("owner")),
        rpc(
            "kb/node_fetch",
            serde_json::json!({"kb_id": KB, "node_id": NODE}),
        ),
        &mut HashSet::new(),
    )
    .await;
    let result = r.result.unwrap_or_else(|| panic!("{:?}", r.error));
    let state = base64_to_update(result["state"].as_str().unwrap()).unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "LEGACY-BODY");
}

#[tokio::test]
async fn an_orphan_legacy_document_is_deleted_on_idle_eviction() {
    let backend = armed_backend();
    legacy_store(&backend).await;
    let orphan = "kb:note:stranded";
    let node = KbNodeDoc::new("note:stranded", "s", "STRANDED", &[]).encode();
    DocStore::new(backend.clone(), 500)
        .share_doc(orphan, &node, TEST_BY)
        .await
        .unwrap();

    let cold = DocStore::new(backend.clone(), 500);
    prepare_doc_store(backend.as_ref(), &cold).await.unwrap();
    assert!(cold.has_doc(orphan).await, "precondition: not recovered");
    cold.evict_idle(0).await;
    assert!(!cold.has_doc(orphan).await, "precondition: not evicted");
    assert!(!stored(&backend, orphan).await, "orphan kept on disk");
}

/// A legacy document held in memory is not reachable by a bare suffix, by a
/// stranger or by the KB's owner; other suffixes still resolve.
#[tokio::test]
async fn a_suffix_resync_never_serves_a_legacy_node_document() {
    let store = legacy_store(&armed_backend()).await;
    let bc = test_broadcaster();
    for who in ["stranger", "owner"] {
        for suffix in [NODE, "n"] {
            let mut docs = HashSet::new();
            let r = dispatch_as(
                &store,
                &bc,
                Some(who),
                Some(&fp(who)),
                rpc("sync/resync", serde_json::json!({"doc": suffix})),
                &mut docs,
            )
            .await;
            let data = expect_kind(&r, "doc_unavailable", suffix);
            let said = format!("{} {data}", r.error.as_ref().unwrap().message);
            assert!(!said.contains(LEGACY), "the refusal names it: {said}");
            assert!(docs.is_empty(), "{who} subscribed: {docs:?}");
        }
    }
    for (suffix, full) in [(KB, "kbc:lg"), ("scratch", SCRATCH)] {
        let r = dispatch_as(
            &store,
            &bc,
            Some("owner"),
            Some(&fp("owner")),
            rpc("sync/resync", serde_json::json!({"doc": suffix})),
            &mut HashSet::new(),
        )
        .await;
        let result = r
            .result
            .unwrap_or_else(|| panic!("{suffix}: {:?}", r.error));
        assert_eq!(result["doc"], full);
    }
}
