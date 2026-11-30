//! `kb_get` on an id that names a place inside a node (an anchor, ADR-121
//! D10): the node that holds it, with `anchor` saying so; a conflict is an
//! error naming the claimants.

use super::*;
use mae_core::Editor;
use mae_kb::KbStore;

fn holding(id: &str, anchor: &str) -> mae_kb::Node {
    let body = format!("Intro.\n* Part\n:PROPERTIES:\n:ID: {anchor}\n:END:\nText.\n");
    mae_kb::Node::new(id, "T", mae_kb::NodeKind::Note, body)
}

fn editor() -> Editor {
    let store = mae_kb::CozoKbStore::open_mem().unwrap();
    for n in [
        holding("p", "part:p"),
        holding("c1", "both"),
        holding("c2", "both"),
    ] {
        store.insert_node(&n).unwrap();
    }
    let store = std::sync::Arc::new(store);
    let mut e = Editor::new();
    e.kb.primary_cozo = Some(store.clone());
    e.kb.store = Some(store);
    e.kb.rebuild_query_layer();
    e
}

fn get(e: &Editor, args: serde_json::Value) -> Result<serde_json::Value, String> {
    execute_kb_get(e, &args).map(|out| {
        let json = out.split("\n\n[Note:").next().unwrap();
        serde_json::from_str(json).unwrap()
    })
}

#[test]
fn kb_get_reads_an_anchor_as_its_node_with_or_without_a_kb() {
    let e = editor();
    for args in [
        serde_json::json!({"id": "part:p"}),
        serde_json::json!({"id": "part:p", "kb": "local"}),
    ] {
        let v = get(&e, args.clone()).unwrap();
        assert_eq!(
            (v["id"].as_str(), v["anchor"].as_str()),
            (Some("p"), Some("part:p")),
            "{args}"
        );
        assert_eq!(v["instance"], "local", "{args}");
    }
    let v = get(&e, serde_json::json!({"id": "p"})).unwrap();
    assert!(v.get("anchor").is_none(), "a node is not an anchor: {v}");
    let err = get(&e, serde_json::json!({"id": "part:none"})).unwrap_err();
    assert!(err.contains("No KB node"), "{err}");
}

#[test]
fn kb_get_on_an_anchor_two_nodes_claim_names_both_and_picks_neither() {
    let e = editor();
    for args in [
        serde_json::json!({"id": "both"}),
        serde_json::json!({"id": "both", "kb": "local"}),
    ] {
        let err = get(&e, args.clone()).unwrap_err();
        assert!(err.contains("c1") && err.contains("c2"), "{args}: {err}");
    }
}
