//! The control-socket mesh share treats a collection or node stored on disk as
//! existing, whether or not it is in memory, and refuses when the lookup fails.

use super::*;
use mae_daemon::doc_store::DocStore;
use mae_daemon::storage::SqliteBackend;
use mae_mcp::broadcast::{EventBroadcaster, SharedBroadcaster};
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};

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

#[tokio::test]
async fn a_mesh_share_refuses_when_a_node_lookup_fails() {
    let error =
        share_with_failing_lookup("EXISTS (SELECT 1 FROM wal WHERE doc_name GLOB 'kbc:*')").await;
    assert!(error.contains("look up node doc"), "{error}");
}
