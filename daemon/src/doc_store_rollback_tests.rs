//! `DocStore::history_rollback` is ONE write (ADR-116 Amendment 2, the
//! review of P4): the base check, the restore and the rollback version
//! commit together or not at all. Two restores from one base land once; a
//! failed cut takes the restore back; a refused restore writes nothing.

use super::*;

use mae_sync::kb::history::{HistoryEntry, RestoreRequest, VersionKind};
use mae_sync::kb::{AttachmentRef, KbNodeDoc, MaterializedNode};
use mae_sync::rollback_op::RollbackOp;

use crate::storage::SqliteBackend;

const KB: &str = "kbr";
const NODE: &str = "n";

fn doc() -> String {
    mae_sync::kb_node_doc_name(KB, NODE)
}

/// A node with versions A (1), B (2) and C (3), written by alternating
/// editors, and D as the current, uncovered state.
async fn page() -> (Arc<DocStore>, Arc<SqliteBackend>) {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    for (who, title) in [("alice", "A"), ("bob", "B"), ("carol", "C"), ("alice", "D")] {
        let by = crate::doc_editors::Attribution::Principal(who);
        let update = match store.encode_state(&doc()).await {
            Ok(state) if store.has_durable_doc(&doc()).await => {
                let mut n = KbNodeDoc::from_bytes_with_client_id(&state, 7).unwrap();
                n.set_title(title)
            }
            _ => KbNodeDoc::new_created_at(NODE, title, "", &[], 1).encode_state(),
        };
        store.apply_update(&doc(), &update, None, by).await.unwrap();
    }
    assert_eq!(versions(&store).await.len(), 3);
    (store, backend)
}

async fn versions(store: &DocStore) -> Vec<HistoryEntry> {
    store.history_list(KB, NODE).await.unwrap()
}

async fn title(store: &DocStore) -> String {
    KbNodeDoc::from_bytes(&store.encode_state(&doc()).await.unwrap())
        .unwrap()
        .title()
}

async fn target(store: &DocStore, seq: u64) -> MaterializedNode {
    versions(store).await[seq as usize - 1]
        .node()
        .expect("content")
        .expect("decodes")
}

/// A signed request to restore `seq` seen with `base_seq` the latest.
fn request(seq: u64, base_seq: u64) -> RestoreRequest {
    let id = mae_mcp::identity::Identity::from_seed(&[0x33; 32], "rex");
    let op = RollbackOp {
        kb_id: KB.into(),
        node_id: NODE.into(),
        seq,
        base_seq,
        author: id.fingerprint(),
        epoch: 0,
        issued_at: 1_800_000_000,
    };
    RestoreRequest {
        sig: op.sign(&id.secret_bytes()),
        author_pubkey: id.public().to_bytes(),
        op,
    }
}

/// Two restores signed from the same base, racing: exactly one lands, the
/// other is refused as `HistoryMoved` in its own transaction, and the page
/// reads as the one that landed. Kills a base check made outside the write.
#[tokio::test]
async fn two_restores_from_one_base_land_once() {
    let (store, _) = page().await;
    let (t1, t2) = (target(&store, 1).await, target(&store, 2).await);
    let (a, b) = tokio::join!(
        store.history_rollback(KB, NODE, &t1, request(1, 3)),
        store.history_rollback(KB, NODE, &t2, request(2, 3)),
    );
    let (won, lost) = match (a, b) {
        (Ok(w), Err(l)) => (w.0.expect("its version").entry, l),
        (Err(l), Ok(w)) => (w.0.expect("its version").entry, l),
        other => panic!("exactly one must land: {other:?}"),
    };
    assert!(
        matches!(
            lost,
            StorageError::HistoryMoved {
                base_seq: 3,
                latest: 5
            }
        ),
        "{lost:?}"
    );
    let h = versions(&store).await;
    let kinds: Vec<_> = h.iter().map(|e| e.kind).collect();
    use VersionKind::*;
    assert_eq!(
        kinds,
        [Edit, Edit, Edit, Edit, Rollback],
        "D kept, one rollback"
    );
    assert_eq!(
        h[3].node().unwrap().unwrap().title,
        "D",
        "the state before is kept"
    );
    let want = if won.restored_from == Some(1) {
        "A"
    } else {
        "B"
    };
    assert_eq!(title(&store).await, want);
    assert_eq!(
        h[4].node().unwrap().unwrap().title,
        want,
        "the version is what landed"
    );
}

/// A restore whose rollback version cannot be cut (the KB's history key
/// released) is taken back whole: no content change, no WAL row, no
/// version, in storage or in memory. Kills a cut made after the commit.
#[tokio::test]
async fn a_failed_cut_takes_the_restore_back() {
    let (store, backend) = page().await;
    let t1 = target(&store, 1).await;
    let wal = store.wal_high_water(&doc()).await.unwrap();
    backend.execute_for_test(&format!(
        "UPDATE kb_history_keys SET key = NULL WHERE kb_id = '{KB}'"
    ));
    let r = store.history_rollback(KB, NODE, &t1, request(1, 3)).await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(title(&store).await, "D");
    assert_eq!(store.wal_high_water(&doc()).await.unwrap(), wal);
    assert_eq!(versions(&store).await.len(), 3);
}

/// A target whose attachments cannot be written onto the node (two names
/// that fold to one) is refused before anything is written: not even the
/// version of the state before. Kills a write ahead of the refusal.
#[tokio::test]
async fn a_refused_restore_writes_nothing() {
    let (store, _) = page().await;
    let mut t1 = target(&store, 1).await;
    let png = AttachmentRef::new(hex::encode([9u8; 32]), 1, "image/png").unwrap();
    t1.attachments.insert("photo.png".into(), png.clone());
    t1.attachments.insert("PHOTO.png".into(), png);
    let wal = store.wal_high_water(&doc()).await.unwrap();
    let r = store.history_rollback(KB, NODE, &t1, request(1, 3)).await;
    assert!(r.is_err(), "{r:?}");
    assert_eq!(title(&store).await, "D");
    assert_eq!(store.wal_high_water(&doc()).await.unwrap(), wal);
    assert_eq!(
        versions(&store).await.len(),
        3,
        "no version of the state before"
    );
}
