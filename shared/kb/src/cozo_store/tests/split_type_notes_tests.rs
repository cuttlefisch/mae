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
