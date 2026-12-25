//! Legacy `kb:<node>` documents. A legacy document the startup migration
//! leaves (an orphan) is deleted on idle eviction, and a suffix `sync/resync`
//! never serves one. Each runs over a real store.

use super::collab_handler_error_kind_fault_tests::{armed_backend, ArmedBackend};
use super::collab_handler_error_kind_tests::{expect_kind, rpc};
use super::*;
use crate::kb_doc_migration::prepare_doc_store;
use crate::storage::StorageBackend;
use mae_sync::kb::KbNodeDoc;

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
    assert!(
        prepare_doc_store(backend.as_ref(), &cold).await,
        "the start was refused"
    );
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
