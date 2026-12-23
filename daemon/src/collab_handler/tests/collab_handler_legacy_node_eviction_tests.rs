//! A legacy `kb:<node>` document is never deleted from storage by idle
//! eviction: a node the ADR-105 migration could not move keeps its only copy,
//! and a later migration run moves it. An ephemeral document is still deleted.
//! Each runs the daemon's own startup (`prepare_doc_store`: migration, then
//! recovery) over a real store whose lookups and writes fail on demand.

use super::collab_handler_error_kind_fault_tests::{armed_backend, ArmedBackend};
use super::*;
use crate::kb_doc_migration::{migrate_legacy_node_docs, prepare_doc_store, Migration};
use crate::storage::StorageBackend;
use mae_sync::kb::KbNodeDoc;
use std::sync::atomic::Ordering;

const KB: &str = "lg";
const NODE: &str = "concept:n";
const LEGACY: &str = "kb:concept:n";
const SCRATCH: &str = "shared:scratch";

/// Collection `KB` listing `NODE`, a legacy copy of `NODE` and an ephemeral
/// document on `backend`; `NODE` itself is not stored.
async fn legacy_store(backend: &Arc<ArmedBackend>) {
    let warm = DocStore::new(backend.clone(), 500);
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
}

fn stored(names: &[String], name: &str) -> bool {
    names.iter().any(|n| n == name)
}

/// Startup over `backend` with the migration leaving `NODE` (`skip` arms the
/// failure), then idle eviction of everything.
async fn start_skip_and_evict(backend: &Arc<ArmedBackend>, skip: impl FnOnce(&ArmedBackend)) {
    let cold = DocStore::new(backend.clone(), 500);
    skip(backend);
    assert!(prepare_doc_store(backend.as_ref(), &cold).await);
    backend.fail_writes.store(false, Ordering::SeqCst);
    let scoped = mae_sync::kb_node_doc_name(KB, NODE);
    assert!(
        !backend.inner.doc_exists(&scoped).await.unwrap(),
        "precondition: the migration moved the node"
    );
    assert!(cold.has_doc(LEGACY).await, "precondition: not recovered");
    cold.evict_idle(0).await;
    assert!(!cold.has_doc(LEGACY).await, "precondition: not evicted");
}

/// After eviction: the legacy copy is still stored, the ephemeral document is
/// not, and the next startup's migration moves the node with its content.
async fn assert_kept_then_moved(backend: &Arc<ArmedBackend>) {
    let names = backend.inner.list_documents().await.unwrap();
    assert!(stored(&names, LEGACY), "legacy copy deleted: {names:?}");
    assert!(!stored(&names, SCRATCH), "ephemeral kept: {names:?}");

    let restarted = DocStore::new(backend.clone(), 500);
    let out = migrate_legacy_node_docs(backend.as_ref(), &restarted).await;
    assert_eq!(
        out.unwrap(),
        Migration::Migrated {
            migrated: 1,
            orphaned: 0
        }
    );
    let scoped = mae_sync::kb_node_doc_name(KB, NODE);
    let state = restarted.encode_state(&scoped).await.unwrap();
    assert_eq!(KbNodeDoc::from_bytes(&state).unwrap().body(), "LEGACY-BODY");
}

#[tokio::test]
async fn a_legacy_node_left_by_a_failed_lookup_survives_idle_eviction() {
    let backend = armed_backend();
    legacy_store(&backend).await;
    start_skip_and_evict(&backend, |b| {
        b.kbn_exists_failures.store(1, Ordering::SeqCst)
    })
    .await;
    assert_kept_then_moved(&backend).await;
}

#[tokio::test]
async fn a_legacy_node_left_by_a_failed_write_survives_idle_eviction() {
    let backend = armed_backend();
    legacy_store(&backend).await;
    start_skip_and_evict(&backend, |b| b.fail_writes.store(true, Ordering::SeqCst)).await;
    assert_kept_then_moved(&backend).await;
}
