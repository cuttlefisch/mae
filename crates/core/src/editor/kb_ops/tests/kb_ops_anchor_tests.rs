//! An id that names a place inside a node (an anchor, ADR-121 D10) reads as
//! that node through `kb_get_in` and `kb_anchor_anywhere`; every conflict is
//! an error that names it, and nothing is picked.

use super::*;
use std::sync::Arc;

/// A node whose body holds headlines with these ids, as a seed stores it.
fn holding(id: &str, anchors: &[&str]) -> mae_kb::Node {
    let mut body = String::from("Intro.\n");
    for a in anchors {
        body.push_str(&format!("* Part\n:PROPERTIES:\n:ID: {a}\n:END:\nText.\n"));
    }
    mae_kb::Node::new(id, id, mae_kb::NodeKind::Note, body)
}

fn store_with(nodes: &[mae_kb::Node]) -> Arc<mae_kb::CozoKbStore> {
    let store = mae_kb::CozoKbStore::open_mem().unwrap();
    for n in nodes {
        store.insert_node(n).unwrap();
    }
    Arc::new(store)
}

/// The primary (`local`) store and one registered instance, Alpha, each with
/// its own anchors and conflicts.
fn editor() -> (Editor, Vec<TempDir>) {
    let (e, _ua, d) = editor_with_alpha();
    (e, d)
}

fn editor_with_alpha() -> (Editor, String, Vec<TempDir>) {
    let mut editor = Editor::new();
    let dirs = with_test_dirs(&mut editor);
    let local = store_with(&[
        holding("p", &["part:p", "part:shared"]),
        holding("c1", &["both:local"]),
        holding("c2", &["both:local"]),
    ]);
    editor.kb.primary_cozo = Some(local.clone());
    editor.kb.store = Some(local);
    editor.kb.rebuild_query_layer();
    let a = create_test_org_dir();
    let ua = editor.kb_register("Alpha", a.path()).unwrap().uuid;
    let alpha = store_with(&[holding("a1", &["part:a"]), holding("a2", &["part:shared"])]);
    editor.kb.instance_stores.insert(ua.clone(), alpha);
    (editor, ua, vec![dirs, a])
}

#[test]
fn an_anchor_reads_as_the_node_that_holds_it_and_says_so() {
    let (editor, _d) = editor();
    let got = editor.kb_get_in("local", "part:p").unwrap().unwrap();
    assert_eq!(
        (got.node.id.as_str(), got.anchor.as_deref()),
        ("p", Some("part:p"))
    );
    let got = editor.kb_get_in("Alpha", "part:a").unwrap().unwrap();
    assert_eq!(
        (got.node.id.as_str(), got.anchor.as_deref()),
        ("a1", Some("part:a"))
    );
    let got = editor.kb_get_in("local", "p").unwrap().unwrap();
    assert_eq!(got.anchor, None, "a node is itself, not an anchor");
    assert!(editor.kb_get_in("local", "part:a").unwrap().is_none());
    assert_eq!(editor.kb_anchor_anywhere("nowhere").unwrap(), None);
}

#[test]
fn an_anchor_found_anywhere_names_its_kb_by_uuid_and_says_whether_it_is_one() {
    let (editor, ua, _d) = editor_with_alpha();
    let hit = editor.kb_anchor_anywhere("part:a").unwrap().unwrap();
    assert_eq!(
        (hit.kb.as_str(), hit.name.as_str(), hit.node.as_str()),
        (ua.as_str(), "Alpha", "a1")
    );
    assert_eq!(hit.anchor.as_deref(), Some("part:a"));
    // A node only a store holds is found as itself, not as an anchor of itself.
    let hit = editor.kb_anchor_anywhere("a1").unwrap().unwrap();
    assert_eq!((hit.node.as_str(), hit.anchor), ("a1", None));
}

/// An instance may be registered under the name `local`; `kb_get_in` reads
/// that name as the primary, so an answer keyed by name would read the
/// wrong KB.
#[test]
fn an_instance_named_local_is_not_mistaken_for_the_primary() {
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let primary = store_with(&[holding("x", &[])]);
    editor.kb.primary_cozo = Some(primary.clone());
    editor.kb.store = Some(primary);
    editor.kb.rebuild_query_layer();
    let dir = create_test_org_dir();
    let uuid = editor.kb_register("local", dir.path()).unwrap().uuid;
    editor
        .kb
        .instance_stores
        .insert(uuid.clone(), store_with(&[holding("x", &["part:x"])]));
    let hit = editor.kb_anchor_anywhere("part:x").unwrap().unwrap();
    assert_eq!((hit.kb.as_str(), hit.node.as_str()), (uuid.as_str(), "x"));
    let got = editor.kb_get_in(&hit.kb, &hit.node).unwrap().unwrap();
    assert!(
        got.node.body.contains("part:x"),
        "read the primary's x instead"
    );
}

/// Decision (a): each kind of conflict resolves to nothing and names itself.
#[test]
fn every_anchor_conflict_is_an_error_that_names_it() {
    let (editor, _d) = editor();
    // Two nodes of one KB claim it: named, in the KB asked and anywhere.
    let err = editor.kb_get_in("local", "both:local").unwrap_err();
    assert!(err.contains("c1") && err.contains("c2"), "{err}");
    let err = editor.kb_anchor_anywhere("both:local").unwrap_err();
    assert!(
        err.contains("c1") && err.contains("c2") && err.contains("local"),
        "{err}"
    );
    // One node in each of two KBs: both KBs named, neither picked.
    let err = editor.kb_anchor_anywhere("part:shared").unwrap_err();
    assert!(err.contains("local") && err.contains("Alpha"), "{err}");
    // Asked in one KB, the other's claim does not count.
    let got = editor.kb_get_in("Alpha", "part:shared").unwrap().unwrap();
    assert_eq!(got.node.id, "a2");
}
