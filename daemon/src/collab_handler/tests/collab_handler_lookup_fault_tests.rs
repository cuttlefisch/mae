//! Where an existence lookup decides a write, a failed lookup refuses rather
//! than counting the document as absent; two concurrent first shares of one
//! KB leave one owner; and a write that committed is never reported failed by
//! the compaction after it. Each runs over a real store whose lookups fail on
//! demand (`ArmedBackend`).

use super::collab_handler_error_kind_fault_tests::{armed_backend, ArmedBackend};
use super::*;
use mae_sync::kb::KbNodeDoc;
use std::sync::atomic::Ordering;

const KB: &str = "lk";
const NODE: &str = "concept:n";

fn node_doc() -> String {
    mae_sync::kb_node_doc_name(KB, NODE)
}

fn body(state: &[u8]) -> String {
    KbNodeDoc::from_bytes(state).unwrap().body()
}

/// Collection `KB` listing `NODE`, and `NODE` with `text`, on `backend`.
async fn stored_kb(backend: &Arc<ArmedBackend>, text: &str) -> Arc<DocStore> {
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    let mut coll = KbCollectionDoc::new_owned(KB, &fp("owner"), "owner");
    coll.add_node(NODE, NODE);
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    let node = KbNodeDoc::new(NODE, "N", text, &[]).encode_state();
    store.share_doc(&node_doc(), &node, TEST_BY).await.unwrap();
    store
}

/// The next node lookup fails, once.
fn fail_next_node_lookup(backend: &ArmedBackend) {
    backend.kbn_exists_failures.store(1, Ordering::SeqCst);
}

/// Two first shares of one KB at once, by two principals: exactly one owns
/// it, the other is refused as another owner's KB, and the stored owner is
/// the one whose share succeeded.
#[tokio::test]
async fn concurrent_first_kb_shares_leave_one_owner() {
    let backend = armed_backend();
    *backend.kbc_rendezvous.lock().unwrap() = Some(Arc::new(tokio::sync::Barrier::new(2)));
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    let bc = test_broadcaster();
    let (mut docs_a, mut docs_b) = (HashSet::new(), HashSet::new());
    let (fa, fb) = (fp("alice"), fp("bob"));
    let (ra, rb) = tokio::join!(
        kb_share_as(&store, &bc, Some("alice"), Some(&fa), KB, "a", &mut docs_a),
        kb_share_as(&store, &bc, Some("bob"), Some(&fb), KB, "b", &mut docs_b),
    );
    *backend.kbc_rendezvous.lock().unwrap() = None;
    let (winner, loser) = match (ra.error.is_none(), rb.error.is_none()) {
        (true, false) => (&fa, rb),
        (false, true) => (&fb, ra),
        both => panic!("expected one share to succeed, got {both:?}"),
    };
    let code = loser.error.as_ref().unwrap().code;
    assert_eq!(code, mae_mcp::protocol::KB_ID_OWNED_BY_ANOTHER, "{loser:?}");
    assert_eq!(load_coll(&store, KB).await.owner(), *winner);
}

/// A purge whose node lookup fails stops, and the node stays binned and
/// stored: it is never purged under a hash of empty content.
#[tokio::test]
async fn a_purge_stops_when_its_node_lookup_fails() {
    let backend = armed_backend();
    let warm = stored_kb(&backend, "Body.").await;
    let mut coll = load_coll(&warm, KB).await;
    let _ = coll.remove_node(NODE);
    warm.apply_update(&format!("kbc:{KB}"), &coll.encode_state(), None, TEST_BY)
        .await
        .unwrap();
    let row = warm
        .bin_rows(KB, &[NODE.to_string()])
        .await
        .unwrap()
        .remove(0);

    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    fail_next_node_lookup(&backend);
    let purged = cold
        .purge_binned(&row, false, &fp("owner"), row.deleted_at + 1)
        .await;
    let outcome = purged.as_ref().map(|(o, _)| *o);
    assert!(
        outcome.is_err(),
        "purged despite the failed lookup: {outcome:?}"
    );
    assert_eq!(
        cold.bin_rows(KB, &[NODE.to_string()]).await.unwrap().len(),
        1
    );
    assert_eq!(
        body(&cold.encode_state(&node_doc()).await.unwrap()),
        "Body."
    );
}

/// The ADR-105 migration never copies a legacy document over a node whose
/// lookup failed: the node keeps its own content.
#[tokio::test]
async fn the_migration_leaves_a_node_whose_lookup_failed() {
    let backend = armed_backend();
    let warm = stored_kb(&backend, "KB-OWN").await;
    let legacy = KbNodeDoc::new(NODE, NODE, "LEGACY", &[]);
    warm.share_doc(&format!("kb:{NODE}"), &legacy.encode(), TEST_BY)
        .await
        .unwrap();

    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    fail_next_node_lookup(&backend);
    let _ = crate::kb_doc_migration::migrate_legacy_node_docs(backend.as_ref(), &cold).await;
    assert_eq!(
        body(&cold.encode_state(&node_doc()).await.unwrap()),
        "KB-OWN"
    );
}

/// The type check refuses an update to a node it cannot look up, instead of
/// checking the update as though the node were new.
#[tokio::test]
async fn the_type_check_refuses_when_the_node_lookup_fails() {
    let backend = armed_backend();
    let warm = stored_kb(&backend, "Body.").await;
    let coll = load_coll(&warm, KB).await;
    let base = warm.encode_state(&node_doc()).await.unwrap();
    let update = KbNodeDoc::from_bytes(&base).unwrap().set_body("Edited.");

    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    fail_next_node_lookup(&backend);
    let checked =
        refuse_mistyped_node_update(&cold, (KB, &node_doc()), Some(&coll), &update, false).await;
    assert!(checked.is_err(), "checked as a new node");
}

/// A write that committed reports success even when the existence lookup in
/// the compaction after it fails; the compaction is skipped, not the write.
#[tokio::test]
async fn a_failed_lookup_in_compaction_does_not_fail_a_committed_write() {
    let backend = armed_backend();
    let warm = stored_kb(&backend, "Body.").await;
    let store = Arc::new(DocStore::new(backend.clone(), 1));
    let base = store.encode_state(&node_doc()).await.unwrap();
    drop(warm);
    let update = KbNodeDoc::from_bytes(&base).unwrap().set_body("Committed.");
    fail_next_node_lookup(&backend);
    let applied = store
        .apply_update(&node_doc(), &update, None, TEST_BY)
        .await;
    assert!(
        applied.is_ok(),
        "committed, reported failed: {:?}",
        applied.err()
    );
    assert_eq!(
        backend.kbn_exists_failures.load(Ordering::SeqCst),
        0,
        "no lookup failed"
    );
    let cold = Arc::new(DocStore::new(backend.clone(), 500));
    assert_eq!(
        body(&cold.encode_state(&node_doc()).await.unwrap()),
        "Committed."
    );
}
