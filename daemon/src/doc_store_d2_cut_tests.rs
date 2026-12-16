//! The D2 fix (ADR-116 D2.2): before a KB node is replaced wholesale, its
//! current content is kept as a version. These try to break it: a refused
//! replace, a repeat, a node that is new, a document the daemon cannot read as
//! its node, and the rebirth kind. The import and share cases themselves are in
//! `doc_store_d2_writers_tests.rs`.

use std::sync::Arc;

use mae_sync::kb::history::{HistoryEntry, VersionKind};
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

fn store() -> Arc<DocStore> {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    Arc::new(DocStore::new(backend, 500))
}

/// A store holding one node written by Alice, then edited by Bob (which cuts
/// Alice's state as a handoff version), so Bob's body is in no version yet.
async fn edited_by_bob() -> (Arc<DocStore>, KbNodeDoc) {
    let store = store();
    let alice = KbNodeDoc::new_with_client_id(NODE, "Title", "alice's text", &[], 1);
    store
        .apply_update(&doc(), &alice.encode_state(), None, ALICE)
        .await
        .unwrap();
    let (state, _) = store.state_with_high_water(&doc()).await.unwrap();
    let mut bob = KbNodeDoc::from_bytes_with_client_id(&state, 2).unwrap();
    let edit = bob.set_body("bob's text, in no version yet");
    store.apply_update(&doc(), &edit, None, BOB).await.unwrap();
    (store, alice)
}

async fn history(store: &DocStore) -> Vec<HistoryEntry> {
    store.history_list(KB, NODE).await.unwrap()
}

fn bodies(h: &[HistoryEntry]) -> Vec<String> {
    h.iter()
        .filter_map(|e| e.node().map(|n| n.unwrap().body))
        .collect()
}

/// The precondition every test below relies on: Bob's body is in no version
/// before the replace, so a version holding it was cut by the replace.
#[tokio::test]
async fn bobs_edit_is_in_no_version_before_any_replace() {
    let (store, _) = edited_by_bob().await;
    let h = history(&store).await;
    assert!(!bodies(&h).contains(&"bob's text, in no version yet".to_string()));
    // The control: an ordinary edit by the same writer cuts nothing new.
    let n = h.len();
    let (state, _) = store.state_with_high_water(&doc()).await.unwrap();
    let mut bob = KbNodeDoc::from_bytes_with_client_id(&state, 2).unwrap();
    let more = bob.set_body("bob's text, in no version yet");
    store.apply_update(&doc(), &more, None, BOB).await.unwrap();
    assert_eq!(history(&store).await.len(), n);
}

/// A replace the daemon refuses (a read-only KB) keeps no version and changes
/// nothing: the cut comes after every refusal.
#[tokio::test]
async fn a_refused_replace_keeps_no_version() {
    let (store, alice) = edited_by_bob().await;
    let before = history(&store).await.len();
    store.set_kb_read_only(KB, true, "operator").await.unwrap();
    let refused = store.share_doc(&doc(), &alice.encode_state(), ALICE).await;
    assert!(
        matches!(refused, Err(StorageError::KbReadOnly { .. })),
        "{refused:?}"
    );
    assert_eq!(history(&store).await.len(), before, "no version kept");
    // The control: the same share, once allowed, keeps one.
    store.set_kb_read_only(KB, false, "operator").await.unwrap();
    store
        .share_doc(&doc(), &alice.encode_state(), ALICE)
        .await
        .unwrap();
    assert_eq!(history(&store).await.len(), before + 1);
}

/// The same replace twice keeps one version, not two: the second finds the
/// node equal to the version the first kept.
#[tokio::test]
async fn the_same_replace_twice_keeps_one_version() {
    let (store, alice) = edited_by_bob().await;
    let before = history(&store).await.len();
    for _ in 0..2 {
        store
            .share_doc(&doc(), &alice.encode_state(), ALICE)
            .await
            .unwrap();
    }
    let h = history(&store).await;
    // One for Bob's body; Alice's text is the content both replaces leave, and
    // the second keeps it only if no version holds it already.
    let bob = h
        .iter()
        .filter(|e| {
            e.node()
                .is_some_and(|n| n.unwrap().body == "bob's text, in no version yet")
        })
        .count();
    assert_eq!(bob, 1, "{:?}", bodies(&h));
    assert!(h.len() <= before + 2, "{:?}", bodies(&h));
}

/// A node shared for the first time has nothing to keep, and the share
/// succeeds.
#[tokio::test]
async fn a_first_share_keeps_nothing() {
    let store = store();
    let node = KbNodeDoc::new_with_client_id(NODE, "Title", "first", &[], 1);
    store
        .share_doc(&doc(), &node.encode_state(), ALICE)
        .await
        .unwrap();
    assert!(history(&store).await.is_empty());
}

/// A document the daemon cannot read as its node (E2E ciphertext reads so;
/// here, a node document of another id) is replaced, and nothing is kept: the
/// daemon has no content of the node to keep (ADR-116 A5).
#[tokio::test]
async fn a_document_that_does_not_read_as_its_node_is_replaced_keeping_nothing() {
    let store = store();
    let foreign = KbNodeDoc::new_with_client_id("someone-else", "T", "unreadable", &[], 1);
    store
        .apply_update(&doc(), &foreign.encode_state(), None, ALICE)
        .await
        .unwrap();
    let node = KbNodeDoc::new_with_client_id(NODE, "Title", "replacement", &[], 3);
    store
        .share_doc(&doc(), &node.encode_state(), BOB)
        .await
        .unwrap();
    assert!(bodies(&history(&store).await).is_empty());
}

/// A rebirth keeps the node as a `rebirth` version, credited to the writer
/// whose edit it holds.
#[tokio::test]
async fn a_rebirth_keeps_a_rebirth_version() {
    let (store, _) = edited_by_bob().await;
    let reborn = KbNodeDoc::new_with_client_id(NODE, "Title", "reborn", &[], 9);
    store
        .rebirth_doc(&doc(), &reborn.encode_state(), ALICE)
        .await
        .unwrap();
    let h = history(&store).await;
    let kept = h
        .iter()
        .find(|e| {
            e.node()
                .is_some_and(|n| n.unwrap().body == "bob's text, in no version yet")
        })
        .unwrap_or_else(|| panic!("{:?}", bodies(&h)));
    assert_eq!(kept.kind, VersionKind::Rebirth);
    assert!(kept.editors.iter().any(|e| e.principal == "SHA256:bob"));
}

/// A collection document is not versioned (ADR-116 versions nodes): replacing
/// one keeps nothing for any node.
#[tokio::test]
async fn replacing_a_collection_keeps_nothing() {
    let (store, _) = edited_by_bob().await;
    let before = history(&store).await.len();
    let mut coll = KbCollectionDoc::new(KB, "owner");
    coll.add_node(NODE, "Title");
    for _ in 0..2 {
        store
            .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), ALICE)
            .await
            .unwrap();
    }
    assert_eq!(history(&store).await.len(), before);
}

/// An E2E node (ADR-037): the daemon holds an op-set of ciphertext, which
/// does not read as the node, and a KB born E2E can still be given a history
/// key by the cut path. A reseal over it keeps no version, so nothing the
/// daemon cannot read is stored as history (ADR-116 A5). The control: the
/// same reseal over the plaintext node keeps one.
#[tokio::test]
async fn a_reseal_of_an_e2e_node_keeps_no_version() {
    use mae_sync::content_crypto::ContentKey;
    use mae_sync::op_set::seal_op;
    let plain = KbNodeDoc::new_with_client_id(NODE, "Title", "sealed body", &[], 1);

    let store = store();
    let (_, sealed) = seal_op(&[], &ContentKey::generate(), &plain.encode_state(), 7).unwrap();
    store
        .apply_update(&doc(), &sealed, None, ALICE)
        .await
        .unwrap();
    let (_, resealed) = seal_op(&[], &ContentKey::generate(), &plain.encode_state(), 8).unwrap();
    store.rebirth_doc(&doc(), &resealed, ALICE).await.unwrap();
    assert!(history(&store).await.is_empty());

    let store = self::store();
    store
        .apply_update(&doc(), &plain.encode_state(), None, ALICE)
        .await
        .unwrap();
    let reborn = KbNodeDoc::new_with_client_id(NODE, "Title", "reborn", &[], 9);
    store
        .rebirth_doc(&doc(), &reborn.encode_state(), ALICE)
        .await
        .unwrap();
    assert_eq!(
        bodies(&history(&store).await),
        ["sealed body".to_string()],
        "the control"
    );
}
