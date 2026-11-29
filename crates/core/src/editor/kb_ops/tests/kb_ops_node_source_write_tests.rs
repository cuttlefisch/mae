//! `Editor::kb_write_node_source` (ADR-121 D2, Scheme's `define-kb-type`):
//! a node written from its org source text, created when absent, through the
//! sole mutator, with the kind as written kept.

use super::*;

fn source(id: &str, title: &str, body: &str) -> String {
    format!(
        ":PROPERTIES:\n:ID: {id}\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n#+title: {title}\n\n{body}"
    )
}

#[test]
fn a_new_node_is_created_with_its_kind_as_written() {
    let mut editor = Editor::new();
    let _d = with_test_dirs(&mut editor);
    let created = editor
        .kb_write_node_source(
            None,
            "type:service-map",
            &source("type:service-map", "Service map", "* Kinds\n"),
        )
        .unwrap();
    assert!(created);
    let n = editor.kb.primary.get("type:service-map").expect("created");
    assert_eq!(n.kind_str(), "kb-type");
    assert_eq!(n.title, "Service map");
    assert_eq!(
        n.properties.get("type_version").map(String::as_str),
        Some("1")
    );
}

#[test]
fn a_second_write_of_the_same_id_updates_it_and_does_not_duplicate() {
    let mut editor = Editor::new();
    let _d = with_test_dirs(&mut editor);
    let id = "type:service-map";
    editor
        .kb_write_node_source(None, id, &source(id, "First", "* A\n"))
        .unwrap();
    let before = editor.kb.primary.len();
    let created = editor
        .kb_write_node_source(None, id, &source(id, "Second", "* B\n"))
        .unwrap();
    assert!(!created, "an update");
    assert_eq!(editor.kb.primary.len(), before, "no second node");
    let n = editor.kb.primary.get(id).unwrap();
    assert_eq!(n.title, "Second");
    assert!(n.body.contains("* B"), "{}", n.body);
    assert_eq!(n.kind_str(), "kb-type");
}

#[test]
fn a_text_naming_another_node_or_no_node_is_refused_and_writes_nothing() {
    let mut editor = Editor::new();
    let _d = with_test_dirs(&mut editor);
    let other = editor.kb_write_node_source(None, "type:a", &source("type:b", "B", ""));
    assert!(other.unwrap_err().contains("reads 'type:b'"));
    let none = editor.kb_write_node_source(None, "type:a", "#+title: No drawer\n");
    assert!(none.unwrap_err().contains("no file-level :ID:"));
    assert!(editor.kb.primary.get("type:a").is_none());
    assert!(editor.kb.primary.get("type:b").is_none());
}
