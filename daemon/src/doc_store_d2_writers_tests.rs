//! What the daemon keeps of one writer's content when another writer's acts
//! overwrite it: before the browser editor (D2) lets several people write one
//! KB, these tests state today's behaviour, written before any fix.
//!
//! Each pins what happens now, including where content is lost, so a fix
//! changes an assertion on purpose rather than by accident. Where content is
//! looked for, it is looked for in all three places the daemon could keep it:
//! the live document, the node's history (ADR-116 versions) and the WAL.
//!
//! What they found, in short:
//! - a same-key map field converges, and the losing value survives in the WAL
//!   always, but in history only when it was applied first;
//! - a checkpoint import, a rebirth and any other wholesale share over an
//!   existing node replace the document, and the replace deletes the
//!   document's WAL rows. Until the D2 fix no version was cut first, so content
//!   written since the last handoff was in none of the three places
//!   afterwards; now the node is kept as an `import` (or `rebirth`) version
//!   before it is replaced (ADR-116 D2.2), and the two tests that pinned the
//!   loss assert the kept version instead.
//!
//! A `kb/share` re-share is NOT one of these: it merges each node onto the
//! daemon's copy (ADR-020 B-12), and keeps another writer's edit
//! (`a_reshare_of_a_stale_replica_keeps_another_writers_edit`).

use std::sync::Arc;

use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};

use super::*;
use crate::doc_editors::Attribution;
use crate::storage::SqliteBackend;

const ALICE: Attribution<'static> = Attribution::Principal("SHA256:alice");
const BOB: Attribution<'static> = Attribution::Principal("SHA256:bob");
const KB: &str = "kb1";
const NODE: &str = "n1";

fn doc() -> String {
    mae_sync::kb_node_doc_name(KB, NODE)
}

/// A store holding one node, written by Alice, and Alice's replica of it.
async fn seeded() -> (Arc<DocStore>, Arc<SqliteBackend>, KbNodeDoc) {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    let store = Arc::new(DocStore::new(backend.clone(), 500));
    let alice = KbNodeDoc::new_with_client_id(NODE, "Title", "base text", &[], 1);
    store
        .apply_update(&doc(), &alice.encode_state(), None, ALICE)
        .await
        .unwrap();
    (store, backend, alice)
}

/// A second replica of the node as the store holds it now.
async fn replica(store: &DocStore, client_id: u64) -> KbNodeDoc {
    let (state, _) = store.state_with_high_water(&doc()).await.unwrap();
    KbNodeDoc::from_bytes_with_client_id(&state, client_id).unwrap()
}

/// The node as the store holds it now.
async fn live(store: &DocStore) -> KbNodeDoc {
    let (state, _) = store.state_with_high_water(&doc()).await.unwrap();
    KbNodeDoc::from_bytes(&state).unwrap()
}

/// The version that keeps `body`, if any.
async fn kept(store: &DocStore, body: &str) -> Option<mae_sync::kb::history::HistoryEntry> {
    store
        .history_list(KB, NODE)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.node().is_some_and(|n| n.unwrap().body == body))
}

/// Every history version of the node, materialized.
async fn versions(store: &DocStore) -> Vec<mae_sync::kb::MaterializedNode> {
    store
        .history_list(KB, NODE)
        .await
        .unwrap()
        .iter()
        .filter_map(|e| e.node().map(|n| n.unwrap()))
        .collect()
}

/// Whether the WAL still holds `update` for the node.
fn wal_holds(backend: &SqliteBackend, update: &[u8]) -> bool {
    backend
        .wal_entries_since(&doc(), 0)
        .unwrap()
        .iter()
        .any(|(_, u)| u == update)
}

/// Two writers set the same map key from the same state. The document
/// converges to one value whatever the order the daemon applies them in, and
/// the losing update stays in the WAL. In history the losing value appears
/// only when it was applied first: a version is cut at a handoff, from the
/// state the previous writer left, so a value that was never the document's
/// state is never a version.
#[tokio::test]
async fn a_same_key_conflict_converges_and_its_loser_is_in_history_only_if_applied_first() {
    let mut winners = Vec::new();
    for alice_first in [true, false] {
        let (store, backend, mut alice) = seeded().await;
        let mut bob = replica(&store, 2).await;
        let a = alice.set_todo_state(Some("DONE"));
        let b = bob.set_todo_state(Some("WAITING"));
        let order = if alice_first {
            [(&a, ALICE), (&b, BOB)]
        } else {
            [(&b, BOB), (&a, ALICE)]
        };
        for (update, by) in order {
            store.apply_update(&doc(), update, None, by).await.unwrap();
        }
        let winner = live(&store).await.todo_state().unwrap();
        let (loser, loser_update) = if winner == "DONE" {
            ("WAITING", &b)
        } else {
            ("DONE", &a)
        };
        assert!(
            wal_holds(&backend, loser_update),
            "alice_first={alice_first}"
        );
        let in_history = versions(&store)
            .await
            .iter()
            .any(|v| v.todo_state.as_deref() == Some(loser));
        let loser_applied_first = (loser == "DONE") == alice_first;
        assert_eq!(
            in_history, loser_applied_first,
            "alice_first={alice_first}, winner={winner}"
        );
        winners.push(winner);
    }
    assert_eq!(winners[0], winners[1], "the conflict converges");
}

/// A checkpoint import replaces each node in the checkpoint wholesale. An edit
/// made after the export, in the same writer's session (so no handoff cut a
/// version of it), is not live and not in the WAL afterwards (the import
/// deleted the node's WAL rows); since the D2 fix it is in the `import`
/// version cut first (before, it was in none of the three places). A node created after the
/// export is not in the checkpoint, so the import leaves its document alone,
/// while the restored collection no longer lists it.
#[tokio::test]
async fn a_checkpoint_import_erases_later_edits_and_leaves_later_nodes_unlisted() {
    let (store, backend, _) = seeded().await;
    let mut coll = KbCollectionDoc::new(KB, "owner");
    coll.add_node(NODE, "Title");
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), ALICE)
        .await
        .unwrap();
    let artifact = crate::checkpoint::checkpoint_kb(&store, KB)
        .await
        .unwrap()
        .to_bytes();

    let mut bob = replica(&store, 2).await;
    let first = bob.set_body("bob's first edit");
    store.apply_update(&doc(), &first, None, BOB).await.unwrap();
    let second = bob.set_body("bob's second edit");
    store
        .apply_update(&doc(), &second, None, BOB)
        .await
        .unwrap();
    let later = KbNodeDoc::new("n2", "Later", "made after the export", &[]);
    let later_doc = mae_sync::kb_node_doc_name(KB, "n2");
    store
        .apply_update(&later_doc, &later.encode_state(), None, BOB)
        .await
        .unwrap();
    let mut listed = KbCollectionDoc::from_bytes(
        &store
            .state_with_high_water(&format!("kbc:{KB}"))
            .await
            .unwrap()
            .0,
    )
    .unwrap();
    let add = listed.add_node("n2", "Later");
    store
        .apply_update(&format!("kbc:{KB}"), &add, None, BOB)
        .await
        .unwrap();

    // What the import is about to replace, all of it really there.
    assert_eq!(live(&store).await.body(), "bob's second edit");
    assert!(wal_holds(&backend, &second));
    assert!(listed.list_nodes().iter().any(|(id, _)| id == "n2"));

    crate::checkpoint::import_kb(&store, &artifact)
        .await
        .unwrap();

    assert_eq!(live(&store).await.body(), "base text");
    // The D2 fix (ADR-116 D2.2): the node as the import found it is kept,
    // credited to the writer whose edits it holds. This asserted the loss.
    let kept = kept(&store, "bob's second edit").await.expect("kept");
    assert_eq!(kept.kind, mae_sync::kb::history::VersionKind::Import);
    assert!(
        kept.editors.iter().any(|e| e.principal == "SHA256:bob"),
        "{:?}",
        kept.editors
    );
    assert!(!wal_holds(&backend, &second));
    assert!(
        store.content(&later_doc).await.is_ok(),
        "the later node's document stays"
    );
    let restored = KbCollectionDoc::from_bytes(
        &store
            .state_with_high_water(&format!("kbc:{KB}"))
            .await
            .unwrap()
            .0,
    )
    .unwrap();
    assert!(!restored.list_nodes().iter().any(|(id, _)| id == "n2"));
}

/// A rebirth replaces the node with a fresh document holding the same content
/// (ADR-107). A writer still holding the old replica then sends an edit built
/// on the old document's items. The daemon accepts it, and its text does not
/// appear in the node: it depends on items the new document does not have.
#[tokio::test]
async fn an_edit_built_on_the_document_before_a_rebirth_is_accepted_but_not_applied() {
    // The control: with no rebirth, the same late edit is applied.
    let (store, _backend, _) = seeded().await;
    let mut bob = replica(&store, 2).await;
    let late = bob.set_body("bob wrote this on the old document");
    store.apply_update(&doc(), &late, None, BOB).await.unwrap();
    assert_eq!(
        live(&store).await.body(),
        "bob wrote this on the old document"
    );

    let (store, _backend, _) = seeded().await;
    let mut bob = replica(&store, 2).await;

    let reborn = KbNodeDoc::new_with_client_id(NODE, "Title", "base text", &[], 9);
    store
        .share_doc(&doc(), &reborn.encode_state(), ALICE)
        .await
        .unwrap();
    let late = bob.set_body("bob wrote this on the old document");
    let accepted = store.apply_update(&doc(), &late, None, BOB).await;

    assert!(accepted.is_ok(), "{accepted:?}");
    assert_eq!(live(&store).await.body(), "base text");
}

/// A wholesale share over an existing node (`share_doc`: what a rebirth, a
/// reseal and a node's first share use) replaces it with the sender's
/// replica. An edit another writer made since, which that replica never saw,
/// is then not live and not in the WAL (the replace deleted it); since the D2
/// fix it is in the version the share cuts first (before, it was in none: the
/// handoff to the other writer had cut the state before their edit).
/// `kb/share` itself merges instead.
#[tokio::test]
async fn a_wholesale_share_erases_another_writers_edit_from_the_node_its_history_and_the_wal() {
    let (store, backend, alice) = seeded().await;
    let mut bob = replica(&store, 2).await;
    let edit = bob.set_body("bob's edit, which alice never saw");
    store.apply_update(&doc(), &edit, None, BOB).await.unwrap();
    assert_eq!(
        live(&store).await.body(),
        "bob's edit, which alice never saw"
    );
    assert!(wal_holds(&backend, &edit));

    store
        .share_doc(&doc(), &alice.encode_state(), ALICE)
        .await
        .unwrap();

    assert_eq!(live(&store).await.body(), "base text");
    // The D2 fix (ADR-116 D2.2): the edit is kept as the version the share
    // cut before replacing the node. This asserted the loss.
    let kept = kept(&store, "bob's edit, which alice never saw").await;
    assert_eq!(
        kept.map(|k| k.kind),
        Some(mae_sync::kb::history::VersionKind::Import)
    );
    assert!(!wal_holds(&backend, &edit));
}
