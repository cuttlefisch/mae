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

/// A sealed node (ADR-037) in a KB this daemon does not know to be E2E (no
/// collection here): the document is an op-set of ciphertext, which does not
/// read as the node, so a replace of it keeps no version. The control: the
/// replace of the readable node keeps one.
#[tokio::test]
async fn a_replace_of_a_sealed_node_keeps_no_version() {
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
    store.share_doc(&doc(), &resealed, ALICE).await.unwrap();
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

/// Plaintext node `n1` in `store`, listed by a KB that then switches to E2E
/// as the editor does it: the collection flips first, while the node's
/// document is still readable (the switch is admitted: no history yet).
async fn switched_with_a_readable_node(store: &DocStore) {
    let mut coll = KbCollectionDoc::new_owned(KB, "SHA256:alice", "alice");
    let _ = coll.add_node(NODE, "Title");
    let kbc = format!("kbc:{KB}");
    store
        .share_doc(&kbc, &coll.encode_state(), ALICE)
        .await
        .unwrap();
    let plain = KbNodeDoc::new_with_client_id(NODE, "Title", "readable body", &[], 1);
    store
        .apply_update(&doc(), &plain.encode_state(), None, ALICE)
        .await
        .unwrap();
    let flip = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    store.apply_update(&kbc, &flip, None, ALICE).await.unwrap();
    assert!(history(store).await.is_empty(), "nothing kept yet");
}

/// `plain` sealed as a reseal sends it: a fresh op-set holding one op.
fn sealed(body: &str) -> Vec<u8> {
    let plain = KbNodeDoc::new_with_client_id(NODE, "Title", body, &[], 1);
    let key = mae_sync::content_crypto::ContentKey::generate();
    mae_sync::op_set::seal_op(&[], &key, &plain.encode_state(), 7)
        .unwrap()
        .1
}

/// #171, the case the collab e2e caught: the reseal that follows a switch to
/// E2E purges the node's readable document, so it must not keep it as a
/// version either (ADR-116 A5: a reseal is not versioned).
#[tokio::test]
async fn the_reseal_that_follows_a_switch_to_e2e_keeps_no_readable_version() {
    let store = store();
    switched_with_a_readable_node(&store).await;
    store
        .reseal_doc(&doc(), &sealed("readable body"), ALICE)
        .await
        .unwrap();
    assert!(history(&store).await.is_empty());
}

/// On a KB that reads as E2E no replace keeps a version, whatever it is and
/// however readable the document it replaces (ADR-116 A5). The control is
/// `a_rebirth_keeps_a_rebirth_version` and the import test: the same replaces
/// on a plaintext KB keep one.
#[tokio::test]
async fn no_replace_on_an_e2e_kb_keeps_a_version() {
    for replace in ["share", "restore", "rebirth"] {
        let store = store();
        switched_with_a_readable_node(&store).await;
        let new = sealed("other body");
        match replace {
            "share" => store.share_doc(&doc(), &new, ALICE).await,
            "restore" => store.restore_doc(&doc(), &new, ALICE).await,
            _ => store.rebirth_doc(&doc(), &new, ALICE).await,
        }
        .unwrap();
        assert!(history(&store).await.is_empty(), "{replace}");
    }
}

/// A reseal carries the node's own content, sealed, so it keeps no version
/// even where the KB does not read as E2E yet: the signed switch counts only
/// once the KB's anchor is known, and a version kept here would refuse that
/// anchor for holding plaintext. The control: a rebirth there keeps one.
#[tokio::test]
async fn a_reseal_keeps_no_version_before_the_kb_reads_as_e2e() {
    let (store, _) = edited_by_bob().await;
    let before = history(&store).await.len();
    store
        .reseal_doc(&doc(), &sealed("bob's text"), BOB)
        .await
        .unwrap();
    assert_eq!(history(&store).await.len(), before);

    let (store, alice) = edited_by_bob().await;
    store
        .rebirth_doc(&doc(), &alice.encode_state(), ALICE)
        .await
        .unwrap();
    assert_eq!(history(&store).await.len(), before + 1, "the control");
}

/// A switch to E2E cannot land between a replace's "is this KB E2E?" and the
/// version it keeps: the replace holds the KB's switch gate, so the switch
/// waits, then sees the version and is refused. Either order leaves no E2E KB
/// holding readable history.
#[tokio::test]
async fn a_switch_waits_for_a_replace_and_then_sees_what_it_kept() {
    let store = store();
    let mut coll = KbCollectionDoc::new_owned(KB, "SHA256:alice", "alice");
    let _ = coll.add_node(NODE, "Title");
    let kbc = format!("kbc:{KB}");
    store
        .share_doc(&kbc, &coll.encode_state(), ALICE)
        .await
        .unwrap();
    let node = |body: &str, c| KbNodeDoc::new_with_client_id(NODE, "Title", body, &[], c);
    store
        .apply_update(&doc(), &node("one", 1).encode_state(), None, ALICE)
        .await
        .unwrap();

    let pause = store.pause_next(|p| &p.replace);
    let replacing = {
        let (store, new) = (store.clone(), node("two", 2).encode_state());
        tokio::spawn(async move { store.share_doc(&doc(), &new, BOB).await })
    };
    pause.reached.notified().await;
    let flip = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    let mut switching = {
        let (store, kbc) = (store.clone(), kbc.clone());
        tokio::spawn(async move { store.apply_update(&kbc, &flip, None, ALICE).await })
    };
    // The window only lets a switch that does not wait land: a slow machine
    // can miss that bug, never fail a correct store.
    let window = std::time::Duration::from_millis(300);
    let landed = tokio::time::timeout(window, &mut switching).await;
    pause.proceed.notify_one();
    replacing.await.unwrap().unwrap();
    let refused = match landed {
        Ok(ran_through) => panic!("the switch did not wait: {ran_through:?}"),
        Err(_) => switching.await.unwrap(),
    };
    assert!(
        matches!(refused, Err(StorageError::E2eSwitchRefused { .. })),
        "{refused:?}"
    );
    assert_eq!(bodies(&history(&store).await), ["one".to_string()]);
}

/// Not this fix's path, pinned as it stands: an ordinary plaintext edit that
/// lands after the KB's switch to E2E and before the node's reseal, by a
/// writer who has not heard of the switch, cuts the node's readable state as
/// a handoff version. ADR-116 A1 says the handoff must skip a node of a KB
/// flagged E2E (H-E1, not built). Building it turns the last assertion.
#[tokio::test]
async fn an_edit_between_the_switch_and_the_reseal_still_cuts_a_readable_version() {
    let store = store();
    switched_with_a_readable_node(&store).await;
    let (state, _) = store.state_with_high_water(&doc()).await.unwrap();
    let mut bob = KbNodeDoc::from_bytes_with_client_id(&state, 2).unwrap();
    let edit = bob.set_body("bob did not hear of the switch");
    store.apply_update(&doc(), &edit, None, BOB).await.unwrap();
    store
        .reseal_doc(&doc(), &sealed("readable body"), ALICE)
        .await
        .unwrap();
    assert_eq!(
        bodies(&history(&store).await),
        ["readable body".to_string()]
    );
}

/// The `reseal` flag alone drops nothing: a "reseal" that carries a readable
/// document on a plaintext KB is a replace like any other, and keeps what it
/// replaces. The control is the test above it: a sealed one keeps nothing.
#[tokio::test]
async fn a_reseal_that_is_not_sealed_keeps_a_version() {
    let (store, alice) = edited_by_bob().await;
    let before = history(&store).await.len();
    store
        .reseal_doc(&doc(), &alice.encode_state(), ALICE)
        .await
        .unwrap();
    let h = history(&store).await;
    assert_eq!(h.len(), before + 1);
    assert!(bodies(&h).contains(&"bob's text, in no version yet".to_string()));
}

/// "Not E2E" is remembered between replaces, so a switch must be seen by the
/// very next one: on its answer, no readable version is kept.
#[tokio::test]
async fn a_switch_is_seen_by_the_next_replace_after_a_remembered_answer() {
    let store = store();
    let mut coll = KbCollectionDoc::new_owned(KB, "SHA256:alice", "alice");
    let kbc = format!("kbc:{KB}");
    store
        .share_doc(&kbc, &coll.encode_state(), ALICE)
        .await
        .unwrap();
    // Asked directly: a replace would keep a version, and the switch would
    // rightly be refused for it.
    assert!(!store.kb_reads_as_e2e(KB).await.unwrap());
    let plain = KbNodeDoc::new_with_client_id(NODE, "Title", "readable body", &[], 1);
    store
        .apply_update(&doc(), &plain.encode_state(), None, ALICE)
        .await
        .unwrap();
    assert!(!store.kb_reads_as_e2e(KB).await.unwrap());
    let flip = coll.set_encryption(mae_sync::kb::Encryption::E2e);
    store.apply_update(&kbc, &flip, None, ALICE).await.unwrap();
    assert!(store.kb_reads_as_e2e(KB).await.unwrap());
    store
        .share_doc(&doc(), &sealed("other body"), ALICE)
        .await
        .unwrap();
    assert!(history(&store).await.is_empty());
}

/// What keeping a version adds to a large import: the time to share N nodes
/// that are new (nothing to keep), then N over them (each kept first).
/// `cargo test -p mae-daemon --release --lib replacing_many -- --ignored --nocapture`
#[tokio::test]
#[ignore = "measurement: prints timings, asserts nothing about them"]
async fn replacing_many_nodes_cost() {
    for n in [1_000usize, 4_000] {
        let store = store();
        let mut coll = KbCollectionDoc::new_owned(KB, "SHA256:alice", "alice");
        for i in 0..n {
            let _ = coll.add_node(&format!("n{i}"), "Title");
        }
        store
            .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), ALICE)
            .await
            .unwrap();
        for round in ["new", "over them"] {
            let started = std::time::Instant::now();
            for i in 0..n {
                let id = format!("n{i}");
                let node = KbNodeDoc::new_with_client_id(&id, "Title", round, &[], 1);
                let name = mae_sync::kb_node_doc_name(KB, &id);
                store
                    .share_doc(&name, &node.encode_state(), ALICE)
                    .await
                    .unwrap();
            }
            let per = started.elapsed() / n as u32;
            println!("replacing_many n={n} {round}: {per:?} per node");
        }
    }
}
