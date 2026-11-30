//! A type note an earlier ingest split is reported and left exactly as it is
//! (ADR-121 D4, report only): reopening the store, which runs every open-time
//! pass, and reporting change no stored node and no byte on disk.

use super::*;

/// What an earlier ingest stored for a type note: the note's own text before
/// its first headline, and one node per ID'd headline.
fn split_nodes() -> Vec<Node> {
    let mut note =
        Node::new("type:t", "T", NodeKind::Note, "Intro.\n").with_kind_written("kb-type");
    note.properties.insert("type_version".into(), "1".into());
    let mut physical = Node::new(
        "layer:physical",
        "Physical",
        NodeKind::Note,
        "The bottom.\n",
    );
    physical.properties.insert("order".into(), "1".into());
    let mut platform = Node::new("layer:platform", "Platform", NodeKind::Note, "");
    platform.properties.insert("order".into(), "2".into());
    vec![note, physical, platform]
}

const FILE: &str = ":PROPERTIES:\n:ID: type:t\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n\
#+title: T\nIntro.\n* Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\nThe bottom.\n\
* Platform\n:PROPERTIES:\n:ID: layer:platform\n:ORDER: 2\n:END:\n";

fn snapshot(store: &CozoKbStore, ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| format!("{:?}", store.get_node(id).unwrap()))
        .collect()
}

#[test]
fn a_split_type_note_is_reported_and_left_byte_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("kb.sqlite");
    let file = tmp.path().join("type-t.org");
    std::fs::write(&file, FILE).unwrap();
    let path = file.to_string_lossy().into_owned();
    let ids: Vec<String> = split_nodes().iter().map(|n| n.id.clone()).collect();
    let before = {
        let store = CozoKbStore::open_with_engine(&db, "sqlite").unwrap();
        for n in split_nodes() {
            store.insert_node(&n).unwrap();
        }
        store.record_source_file(&path, "h", 1, &ids).unwrap();
        snapshot(&store, &ids)
    };
    let disk = std::fs::read(&file).unwrap();

    let store = CozoKbStore::open_with_engine(&db, "sqlite").unwrap();
    let report = store.split_type_notes().unwrap();
    assert_eq!(
        report,
        vec![crate::SplitTypeNote {
            file: path.clone(),
            type_note: "type:t".into(),
            parts: vec!["layer:physical".into(), "layer:platform".into()],
        }]
    );
    assert_eq!(snapshot(&store, &ids), before, "a stored node changed");
    assert_eq!(store.get_source_file_node_ids(&path).unwrap(), ids);
    assert_eq!(std::fs::read(&file).unwrap(), disk, "the file changed");
}

/// A type note stored whole, and any other file, report nothing.
#[test]
fn a_whole_type_note_and_other_files_report_nothing() {
    let (_t, store) = make_store();
    let whole = crate::org_ingest::parse_file(FILE).nodes;
    assert_eq!(whole.len(), 1);
    store.insert_node(&whole[0]).unwrap();
    store
        .record_source_file("type-t.org", "h", 1, &["type:t".to_string()])
        .unwrap();
    let a = Node::new("n:1", "A", NodeKind::Note, "");
    let b = Node::new("n:2", "B", NodeKind::Note, "");
    store.insert_node(&a).unwrap();
    store.insert_node(&b).unwrap();
    store
        .record_source_file("notes.org", "h", 1, &["n:1".to_string(), "n:2".to_string()])
        .unwrap();
    assert!(store.split_type_notes().unwrap().is_empty());
}

/// A headline written `:KIND: kb-type` in an ordinary notes file is split
/// like any other headline, and is no finding; a part that no longer exists
/// is not reported as one.
#[test]
fn only_a_file_type_note_with_parts_that_exist_is_reported() {
    let (_t, store) = make_store();
    let note = Node::new("n:file", "F", NodeKind::Note, "");
    let typed = Node::new("n:typed", "T", NodeKind::Note, "").with_kind_written("kb-type");
    store.insert_node(&note).unwrap();
    store.insert_node(&typed).unwrap();
    let ids = ["n:file".to_string(), "n:typed".to_string()];
    store.record_source_file("notes.org", "h", 1, &ids).unwrap();
    assert!(
        store.split_type_notes().unwrap().is_empty(),
        "a headline's kind"
    );
    // A type note whose recorded parts are all gone is no longer split.
    store.insert_node(&split_nodes()[0]).unwrap();
    let ids = ["type:t".to_string(), "gone:1".to_string()];
    store
        .record_source_file("type-t.org", "h", 1, &ids)
        .unwrap();
    assert!(
        store.split_type_notes().unwrap().is_empty(),
        "parts that do not exist"
    );
}

/// A reimport over a type note an earlier ingest split: the note is stored
/// whole and the parts' rows go, but each part's content stays restorable in
/// its history, and links into the parts resolve to the note.
#[test]
fn reimporting_a_split_type_note_keeps_each_part_restorable() {
    let (_t, store) = make_store();
    let ids: Vec<String> = split_nodes().iter().map(|n| n.id.clone()).collect();
    for n in split_nodes() {
        store.insert_node(&n).unwrap();
    }
    store
        .record_source_file("type-t.org", "h", 1, &ids)
        .unwrap();
    // A note elsewhere links into a part.
    let linker = crate::org_ingest::parse_file(
        ":PROPERTIES:\n:ID: n:linker\n:END:\n#+title: L\nSee [[id:layer:physical][p]].\n",
    )
    .nodes
    .remove(0);
    store.insert_node(&linker).unwrap();
    // What a reimport now does with the file.
    let whole = crate::org_ingest::parse_file(FILE).nodes.remove(0);
    store.insert_node_with_history(&whole, "reimport").unwrap();
    store
        .record_source_file("type-t.org", "h2", 2, &["type:t".to_string()])
        .unwrap();
    assert!(store.get_node("layer:physical").unwrap().is_none());
    let history = store.node_history("layer:physical", 10).unwrap();
    assert_eq!(history.len(), 1, "the part's content is restorable");
    assert_eq!(history[0].body, "The bottom.\n");
    assert_eq!(
        store.node_of_anchor("layer:physical").unwrap(),
        crate::AnchorLookup::Node("type:t".into())
    );
    let health = store.health_report().unwrap();
    assert!(
        health
            .broken_links
            .iter()
            .all(|b| b.target != "layer:physical"),
        "a link to the anchor is not broken: {:?}",
        health.broken_links
    );
    assert!(
        !health.orphan_ids.contains(&"type:t".to_string()),
        "linked through its anchor"
    );
    assert!(store.split_type_notes().unwrap().is_empty());
}
