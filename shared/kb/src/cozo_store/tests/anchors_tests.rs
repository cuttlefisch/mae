//! The anchor index: an id inside a stored node's text (a seeded file's
//! headline `:ID:`, an id in a region Org does not render) resolves to the
//! node that holds it; a conflict resolves to nothing and is reported; a row
//! an older binary's rewrite left is never read; and the v7 pass backfills a
//! store made before it.

use super::anchors::ANCHOR_INDEX_VERSION_KEY;
use super::*;
use crate::AnchorLookup;

const N: &str = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";

/// A node as a seed stores it: one node, its headlines' ids in its body.
fn seeded(id: &str, body: &str) -> Node {
    Node::new(id, "Seeded", NodeKind::Note, body)
}

const BODY: &str = "Intro.\n\
    * Step one\n:PROPERTIES:\n:ID: step:one\n:END:\nDo it.\n\
    * COMMENT Hidden\n:PROPERTIES:\n:ID: hidden:one\n:END:\nNot rendered.\n";

#[test]
fn a_headline_id_inside_a_stored_node_resolves_to_that_node() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
    assert_eq!(
        store.node_of_anchor("hidden:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
    assert_eq!(
        store.node_of_anchor(N).unwrap(),
        AnchorLookup::NotAnchor,
        "a node is itself"
    );
    assert_eq!(
        store.node_of_anchor("step:none").unwrap(),
        AnchorLookup::None
    );
    let r = store.anchor_report().unwrap();
    assert_eq!((r.claims, r.resolvable), (2, 2));
}

#[test]
fn rewriting_or_removing_the_node_drops_its_claims() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    store.insert_node(&seeded(N, "Intro only.\n")).unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::None
    );
    store.insert_node(&seeded(N, BODY)).unwrap();
    store.delete_node(N).unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::None
    );
    assert_eq!(store.anchor_report().unwrap().claims, 0);
    // The rows themselves go, not just their answers (a lookup joins the node).
    let raw = store
        .run_immut("?[n, a] := *anchors{node_id: n, anchor_id: a}")
        .unwrap();
    assert!(raw.rows.is_empty(), "{:?}", raw.rows);
}

#[test]
fn an_anchor_two_nodes_claim_resolves_to_nothing_and_is_reported() {
    let (_t, store) = make_store();
    let held = "* Shared\n:PROPERTIES:\n:ID: shared:x\n:END:\n";
    store.insert_node(&seeded("node:a", held)).unwrap();
    store.insert_node(&seeded("node:b", held)).unwrap();
    assert_eq!(
        store.node_of_anchor("shared:x").unwrap(),
        AnchorLookup::Ambiguous(vec!["node:a".into(), "node:b".into()])
    );
    assert_eq!(store.anchor_report().unwrap().ambiguous, ["shared:x"]);
}

#[test]
fn an_anchor_that_is_a_nodes_id_is_that_node_and_is_reported_shadowed() {
    let (_t, store) = make_store();
    store
        .insert_node(&seeded("node:a", "* B\n:PROPERTIES:\n:ID: node:b\n:END:\n"))
        .unwrap();
    store.insert_node(&seeded("node:b", "B itself.\n")).unwrap();
    assert_eq!(
        store.node_of_anchor("node:b").unwrap(),
        AnchorLookup::NotAnchor
    );
    assert_eq!(store.anchor_report().unwrap().shadowed, ["node:b"]);
}

#[test]
fn a_claim_an_older_binarys_rewrite_left_is_never_read() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    // An older binary rewrites the body and knows nothing of `anchors`.
    store
        .run_mut(&format!(
            "?[id, body] <- [['{N}', 'Rewritten, no headings.\n']] :update nodes {{id => body}}"
        ))
        .unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::None
    );
    let r = store.anchor_report().unwrap();
    assert_eq!((r.claims, r.stale), (0, 2));
}

#[test]
fn a_node_never_anchors_its_own_id() {
    // A body that still holds its own drawer (#1075) as a headline.
    let body = format!("* Me\n:PROPERTIES:\n:ID: {N}\n:END:\nText.\n");
    assert!(CozoKbStore::anchors_of(&seeded(N, &body)).is_empty());
}

#[test]
fn bulk_import_writes_the_claims_too() {
    let (_t, store) = make_store();
    store.bulk_import(&[seeded(N, BODY)], &[]).unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
}

#[test]
fn an_editor_ingested_nested_node_is_a_node_not_an_anchor() {
    let (_t, store) = make_store();
    let file = format!(
        ":PROPERTIES:\n:ID: {N}\n:END:\n#+title: Parent\n\nIntro.\n\
         * Child\n:PROPERTIES:\n:ID: child:one\n:END:\nChild text.\n"
    );
    for n in crate::org_ingest::parse_file(&file).nodes {
        store.insert_node(&n).unwrap();
    }
    assert_eq!(
        store.node_of_anchor("child:one").unwrap(),
        AnchorLookup::NotAnchor
    );
    let r = store.anchor_report().unwrap();
    assert!(r.shadowed.is_empty() && r.ambiguous.is_empty(), "{r:?}");
}

#[test]
fn the_open_time_pass_backfills_a_store_made_before_it_and_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        store.insert_node(&seeded(N, BODY)).unwrap();
        // As a store made before the index: no rows, no stamp.
        store
            .run_mut("?[node_id, anchor_id] := *anchors{node_id, anchor_id} :rm anchors {node_id, anchor_id}")
            .unwrap();
        store.set_meta(ANCHOR_INDEX_VERSION_KEY, "").unwrap();
        assert_eq!(
            store.node_of_anchor("step:one").unwrap(),
            AnchorLookup::None
        );
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
    assert_eq!(
        store.get_meta(ANCHOR_INDEX_VERSION_KEY).unwrap().as_deref(),
        Some("1")
    );
    let before = store.anchor_report().unwrap();
    drop(store);
    let again = CozoKbStore::open(&path).unwrap();
    assert_eq!(again.anchor_report().unwrap(), before);
    // A claim of a node that no longer exists is dropped by the pass.
    again
        .run_mut("?[node_id, anchor_id, body_sha] <- [['gone', 'gone:x', '']] :put anchors {node_id, anchor_id => body_sha}")
        .unwrap();
    assert_eq!(again.rederive_anchors().unwrap(), 2);
    let rows = again
        .run_immut("?[a] := *anchors{node_id: 'gone', anchor_id: a}")
        .unwrap();
    assert!(rows.rows.is_empty());
}
