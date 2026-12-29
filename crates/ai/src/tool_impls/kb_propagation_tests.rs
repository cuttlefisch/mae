//! ADR-127 M1: `kb_impact`, `kb_claim_hash` and `kb_suggestions` over a small
//! KB with a known chain, a rests-on b rests-on c, and d that only mentions
//! c; through the real dispatcher, and with the residency filter.

use mae_core::Editor;
use mae_kb::{CozoKbStore, KbStore, Node, NodeKind, NodeSource};
use serde_json::{json, Value};
use std::sync::Arc;

use super::*;

fn chain_store() -> CozoKbStore {
    let s = CozoKbStore::open_mem().unwrap();
    for (id, body) in [
        ("c", "The loan period is 21 days."),
        (
            "b",
            "Stamp 21 days ahead, as [[id:c?rel=rests-on][the period]] says.",
        ),
        ("a", "Notices follow [[id:b?rel=rests-on][the desk]]."),
        ("d", "See [[id:c][the period]]."),
    ] {
        let mut n = Node::new(id, id.to_uppercase(), NodeKind::Note, body);
        if id == "b" {
            n = n.with_source(NodeSource::Seed, 1);
        }
        s.insert_node(&n).unwrap();
    }
    s
}

fn editor() -> Editor {
    let mut e = Editor::new();
    let s = Arc::new(chain_store());
    e.kb.store = Some(s.clone());
    e.kb.primary_cozo = Some(s);
    e
}

fn ok(r: Result<String, String>) -> Value {
    serde_json::from_str(&r.unwrap()).unwrap()
}

fn reached(v: &Value) -> Vec<(String, u64)> {
    v["reached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_string(),
                r["hops"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn kb_impact_returns_the_chain_bounded_and_says_when_truncated() {
    let e = editor();
    let v = ok(execute_kb_impact(
        &e,
        &json!({"id": "c", "spec": "over rests-on depth 3"}),
        Some("ollama"),
    ));
    assert_eq!(reached(&v), [("b".into(), 1), ("a".into(), 2)]);
    assert_eq!(
        (v["truncated"].as_bool(), v["withheld"].as_u64()),
        (Some(false), Some(0))
    );
    let v = ok(execute_kb_impact(
        &e,
        &json!({"id": "c", "spec": "over rests-on depth 1"}),
        Some("ollama"),
    ));
    assert_eq!(reached(&v), [("b".into(), 1)], "depth bounds it");
    let v = ok(execute_kb_impact(
        &e,
        &json!({"id": "c", "spec": "over rests-on depth 3", "max_nodes": 1}),
        Some("ollama"),
    ));
    assert_eq!(reached(&v), [("b".into(), 1)]);
    assert_eq!(v["truncated"], true);
    // Failures are errors, never an empty impact.
    assert!(execute_kb_impact(&e, &json!({"id": "zz", "spec": "over rests-on"}), None).is_err());
    assert!(execute_kb_impact(&e, &json!({"id": "c", "spec": "rests-on"}), None).is_err());
    assert!(execute_kb_impact(&e, &json!({"id": "c"}), None).is_err());
}

#[test]
fn kb_impact_withholds_restricted_non_seed_nodes_and_counts_them() {
    let mut e = editor();
    e.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
    let v = ok(execute_kb_impact(
        &e,
        &json!({"id": "c", "spec": "over rests-on depth 3"}),
        Some("claude"),
    ));
    assert_eq!(
        reached(&v),
        [("b".into(), 1)],
        "b is seed content, a is not"
    );
    assert_eq!(v["withheld"], 1);
    assert!(
        !v["paths"].to_string().contains("\"a\""),
        "no path names a withheld node: {}",
        v["paths"]
    );
    // A local model sees all of it.
    let v = ok(execute_kb_impact(
        &e,
        &json!({"id": "c", "spec": "over rests-on depth 3"}),
        Some("ollama"),
    ));
    assert_eq!(reached(&v).len(), 2);
}

#[test]
fn kb_claim_hash_is_the_shared_definition_and_ignores_a_stamp() {
    let e = editor();
    let v = ok(execute_kb_claim_hash(&e, &json!({"id": "c"})));
    let store = e.kb.store.as_deref().unwrap();
    let node = store.get_node("c").unwrap().unwrap();
    let expected = mae_kb::claim::claim_hash(&node, &Default::default()).unwrap();
    assert_eq!(v["claim_hash"], expected);
    assert_eq!(v["scheme"], "mae-claim/1");
    assert_eq!(v["claim_keys"], json!([]));
    // Stamping the review trace into c's drawer moves nothing.
    let mut stamped = node.clone();
    stamped
        .properties
        .insert("link-checked".into(), format!("b={expected}"));
    store.update_node(&stamped).unwrap();
    assert_eq!(
        ok(execute_kb_claim_hash(&e, &json!({"id": "c"})))["claim_hash"],
        expected
    );
    // The todo state moves the state hash, never the claim hash.
    let state_before = ok(execute_kb_claim_hash(&e, &json!({"id": "c"})))["state_hash"].clone();
    let mut todo = stamped.clone();
    todo.todo_state = Some("DONE".into());
    store.update_node(&todo).unwrap();
    let v = ok(execute_kb_claim_hash(&e, &json!({"id": "c"})));
    assert_eq!(v["claim_hash"], expected);
    assert_ne!(v["state_hash"], state_before);
    assert_eq!(v["state_scheme"], "mae-state/1");
    // An edit does.
    let mut edited = todo;
    edited.body = "The loan period is 14 days.".into();
    store.update_node(&edited).unwrap();
    assert_ne!(
        ok(execute_kb_claim_hash(&e, &json!({"id": "c"})))["claim_hash"],
        expected
    );
    assert!(execute_kb_claim_hash(&e, &json!({"id": "zz"})).is_err());
}

#[test]
fn kb_suggestions_lists_bounded_and_withholds_by_residency() {
    let mut e = editor();
    let cozo = e.kb.primary_cozo.clone().unwrap();
    for (n, cat) in [("a", "orphan"), ("b", "orphan"), ("c", "broken_link")] {
        cozo.insert_suggestion(n, cat, &format!("{n} {cat}"), "{}", 1.0)
            .unwrap();
    }
    let ids = |v: &Value| -> Vec<String> {
        v["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["node_id"].as_str().unwrap().to_string())
            .collect()
    };
    let v = ok(execute_kb_suggestions(&e, &json!({}), None));
    assert_eq!(ids(&v), ["a", "b", "c"]);
    assert_eq!(v["total"], 3);
    let v = ok(execute_kb_suggestions(&e, &json!({"limit": 1}), None));
    assert_eq!(
        (ids(&v), v["truncated"].clone()),
        (vec!["a".to_string()], json!(true))
    );
    let v = ok(execute_kb_suggestions(
        &e,
        &json!({"category": "broken_link"}),
        None,
    ));
    assert_eq!(ids(&v), ["c"]);
    e.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
    let v = ok(execute_kb_suggestions(&e, &json!({}), Some("claude")));
    assert_eq!(ids(&v), ["b"], "only the seed node's row");
    assert_eq!(v["withheld"], 2);
}

#[test]
fn the_three_tools_are_declared_read_only_knowledge_tools() {
    let defs = crate::tools::ai_specific_tools(&mae_core::OptionRegistry::new());
    for name in ["kb_impact", "kb_claim_hash", "kb_suggestions"] {
        let d = defs
            .iter()
            .find(|d| d.name == name)
            .unwrap_or_else(|| panic!("{name} is registered"));
        assert_eq!(
            d.permission,
            Some(crate::PermissionTier::ReadOnly),
            "{name}"
        );
        assert_eq!(
            crate::tools::classify_tool_category(name),
            Some(crate::tools::ToolCategory::Knowledge),
            "{name}"
        );
    }
}
