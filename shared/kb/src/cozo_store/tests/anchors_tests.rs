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

#[test]
fn an_anchor_in_the_continuation_resolves_to_its_node() {
    let (_t, store) = make_store();
    let mut n = seeded(N, "Intro.\n");
    n.continuation = Some("* After\n:PROPERTIES:\n:ID: cont:one\n:END:\nText.\n".into());
    store.insert_node(&n).unwrap();
    assert_eq!(
        store.node_of_anchor("cont:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
}

/// What an older binary leaves: rows it wrote or rewrote with no claims and
/// no marker kept current. The next open re-derives exactly those nodes.
#[test]
fn a_round_trip_through_an_older_binary_is_healed_at_the_next_open() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        store.insert_node(&seeded(N, BODY)).unwrap();
        store
            .insert_node(&seeded(
                "node:new",
                "* X\n:PROPERTIES:\n:ID: new:x\n:END:\n",
            ))
            .unwrap();
        // An older binary rewrites N (a later `updated_at`, no headings) ...
        store
            .run_mut(&format!(
                "?[id, body, updated_at] <- [['{N}', 'Rewritten.\n', 9999999999]] \
                 :update nodes {{id => body, updated_at}}"
            ))
            .unwrap();
        // ... and creates `node:new`: as if it never had claims or a marker.
        store
            .run_mut(
                "{ ?[node_id, anchor_id] := node_id = 'node:new', *anchors{node_id, anchor_id} \
                   :rm anchors {node_id, anchor_id} }\n\
                 { ?[node_id] <- [['node:new']] :rm anchors_derived {node_id} }",
            )
            .unwrap();
        assert_eq!(store.node_of_anchor("new:x").unwrap(), AnchorLookup::None);
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(
        store.node_of_anchor("new:x").unwrap(),
        AnchorLookup::Node("node:new".into())
    );
    assert_eq!(
        store.node_of_anchor("step:one").unwrap(),
        AnchorLookup::None
    );
    let r = store.anchor_report().unwrap();
    assert_eq!((r.claims, r.stale), (1, 0), "{r:?}");
}

#[test]
fn an_anchor_lookup_is_index_seeks_not_a_scan() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    let explained = store
        .run_immut_params(
            &format!("::explain {{ {} }}", CozoKbStore::ANCHOR_LOOKUP_SCRIPT),
            crate::cozo_store::util::btree_params([("id", DataValue::from("step:one"))]),
        )
        .unwrap();
    let ops: Vec<String> = explained
        .rows
        .iter()
        .filter_map(|r| r.get(4).and_then(|v| v.get_str()).map(str::to_string))
        .collect();
    // Each of the three atoms (the index, `anchors`, `nodes`) is joined by a
    // prefix seek; a non-prefix bind would show `stored_mat_join` (a full
    // read), as `query_plan_tests` pins.
    assert!(!ops.iter().any(|o| o == "stored_mat_join"), "{ops:?}");
    assert_eq!(
        ops.iter().filter(|o| *o == "stored_prefix_join").count(),
        3,
        "{ops:?}"
    );
}

#[test]
fn every_write_leaves_its_claims_current_so_an_open_re_derives_nothing() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    store
        .bulk_import(
            &[seeded("node:b", "* B1\n:PROPERTIES:\n:ID: b:one\n:END:\n")],
            &[],
        )
        .unwrap();
    assert!(store.nodes_without_current_anchors().unwrap().is_empty());
    assert_eq!(store.anchor_report().unwrap().claims, 3);
}

/// A writer that lands between a batch's read and its write keeps what it
/// wrote: the batch replaces only nodes whose row is still the one it read.
#[test]
fn a_write_landing_inside_a_re_derivation_batch_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let store = std::rc::Rc::new(CozoKbStore::open(tmp.path().join("kb")).unwrap());
    store.insert_node(&seeded(N, BODY)).unwrap();
    let writer = std::rc::Rc::clone(&store);
    super::test_hooks::set_after_anchor_read(move || {
        // Another writer, a second later: a new body, its claims and marker.
        writer
            .insert_node(&seeded(N, "* Y\n:PROPERTIES:\n:ID: y:one\n:END:\n"))
            .unwrap();
        writer
            .run_mut(&format!(
                "{{ ?[id, updated_at] <- [['{N}', 9999999999]] :update nodes {{id => updated_at}} }}\n\
                 {{ ?[node_id, updated_at] <- [['{N}', 9999999999]] :put anchors_derived {{node_id => updated_at}} }}"
            ))
            .unwrap();
    });
    store.rederive_anchor_batch(&[N.to_string()]).unwrap();
    assert_eq!(
        store.node_of_anchor("y:one").unwrap(),
        AnchorLookup::Node(N.into())
    );
    assert!(store.nodes_without_current_anchors().unwrap().is_empty());
}

#[test]
fn an_older_binarys_delete_leaves_no_claim_or_marker_after_the_next_open() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        store.insert_node(&seeded(N, BODY)).unwrap();
        // An older binary's delete: the node row only.
        store
            .run_mut(&format!("?[id] <- [['{N}']] :rm nodes {{id}}"))
            .unwrap();
    }
    let store = CozoKbStore::open(&path).unwrap();
    for rel in ["anchors{node_id: n}", "anchors_derived{node_id: n}"] {
        let rows = store.run_immut(&format!("?[n] := *{rel}")).unwrap();
        assert!(rows.rows.is_empty(), "{rel}: {:?}", rows.rows);
    }
}

#[test]
fn bulk_import_replaces_a_nodes_claims_and_takes_an_empty_batch() {
    let (_t, store) = make_store();
    store.insert_node(&seeded(N, BODY)).unwrap();
    store
        .bulk_import(&[seeded(N, "Plain now.\n")], &[])
        .unwrap();
    let raw = store.run_immut("?[a] := *anchors{anchor_id: a}").unwrap();
    assert!(raw.rows.is_empty(), "{:?}", raw.rows);
    store.bulk_import(&[], &[]).unwrap();
}
