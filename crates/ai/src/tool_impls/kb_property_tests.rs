//! `kb_set_property` and the `properties` `kb_get` returns: the MCP surface
//! of the one property write path, at parity with `kb-set-node-property!`.

use super::*;
use mae_core::Editor;

fn editor() -> Editor {
    let mut e = Editor::new();
    e.kb_create_node("note:mcp-props", "P", "Body.", mae_kb::NodeKind::Note)
        .unwrap();
    e
}

fn get_props(e: &Editor) -> serde_json::Value {
    let out = execute_kb_get(e, &serde_json::json!({"id": "note:mcp-props"})).unwrap();
    serde_json::from_str::<serde_json::Value>(&out).unwrap()["properties"].clone()
}

fn set(e: &mut Editor, args: serde_json::Value) -> Result<String, String> {
    let mut a = serde_json::json!({"id": "note:mcp-props"});
    a.as_object_mut()
        .unwrap()
        .extend(args.as_object().unwrap().clone());
    execute_kb_set_property(e, &a)
}

/// Set (key stored lower-case), read back through kb_get in key order,
/// overwrite, remove.
#[test]
fn kb_set_property_sets_reads_back_and_removes() {
    let mut e = editor();
    set(&mut e, serde_json::json!({"key": "Zeta", "value": "last"})).unwrap();
    set(
        &mut e,
        serde_json::json!({"key": "valid-until", "value": "2026-12-01"}),
    )
    .unwrap();
    let props = get_props(&e);
    assert_eq!(props["zeta"], "last");
    assert_eq!(props["valid-until"], "2026-12-01");
    let keys: Vec<&String> = props.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["valid-until", "zeta"], "in key order");

    set(&mut e, serde_json::json!({"key": "zeta", "value": "again"})).unwrap();
    set(&mut e, serde_json::json!({"key": "valid-until"})).unwrap();
    let props = get_props(&e);
    assert_eq!(props["zeta"], "again");
    assert!(props.get("valid-until").is_none(), "omitting value removes");
}

/// Each refusal reaches the caller and writes nothing.
#[test]
fn kb_set_property_refuses_and_writes_nothing() {
    let mut e = editor();
    for args in [
        serde_json::json!({"key": "ID", "value": "x"}),
        serde_json::json!({"key": "a b", "value": "x"}),
        serde_json::json!({"key": "end", "value": "x"}),
        serde_json::json!({"key": "k", "value": ""}),
        serde_json::json!({"key": "k", "value": "two\nlines"}),
        serde_json::json!({"key": "k", "value": " padded"}),
        serde_json::json!({"key": "k", "value": 7}),
        serde_json::json!({"key": "role", "value": "boss"}),
        serde_json::json!({"value": "no key"}),
    ] {
        assert!(set(&mut e, args.clone()).is_err(), "{args} must be refused");
    }
    let err = execute_kb_set_property(
        &mut e,
        &serde_json::json!({"id": "note:absent", "key": "k", "value": "v"}),
    )
    .unwrap_err();
    assert!(err.contains("No KB node"), "{err}");
    assert_eq!(get_props(&e), serde_json::json!({}), "nothing written");
}

/// `role` through the generic tool is `kb_set_role`: one rule, one path.
#[test]
fn role_through_kb_set_property_is_kb_set_role() {
    let mut e = editor();
    set(&mut e, serde_json::json!({"key": "role", "value": "hub"})).unwrap();
    assert_eq!(get_props(&e)["role"], "hub");
    let err = execute_kb_set_role(
        &mut e,
        &serde_json::json!({"id": "note:mcp-props", "role": "boss"}),
    )
    .unwrap_err();
    assert!(err.contains("Invalid role"), "{err}");
    assert_eq!(get_props(&e)["role"], "hub", "the refusal changed nothing");
}

/// ADR-121 Amendment 4 E3: an agent's write returns, in its own result, the
/// broken link it introduced; a clean write's result has no `review`.
#[test]
fn a_write_names_the_broken_link_it_introduced() {
    let mut e = editor();
    let clean = execute_kb_update(
        &mut e,
        &serde_json::json!({"id": "note:mcp-props", "body": "fine"}),
    )
    .unwrap();
    assert!(!clean.contains("\"review\""), "{clean}");
    let out = execute_kb_update(
        &mut e,
        &serde_json::json!({"id": "note:mcp-props", "body": "see [[id:note:missing][m]]"}),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let items = v["review"]["broken_links_introduced"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{out}");
    assert_eq!(items[0]["target"], "note:missing");
    assert_eq!(items[0]["class"], "dangling");
    let q: serde_json::Value =
        serde_json::from_str(&execute_kb_review_queue(&e, &serde_json::json!({}), None).unwrap())
            .unwrap();
    assert_eq!(q["count"], 1);
}

/// A `local_models_only` KB's findings reach only a local model: the queue
/// spans every KB, so the tool filters it (ADR-048).
#[test]
fn the_review_queue_withholds_a_restricted_kb_from_a_hosted_model() {
    let mut e = Editor::new();
    e.kb_create_node(
        "note:private",
        "P",
        "see [[id:note:gone][g]]",
        mae_kb::NodeKind::Note,
    )
    .unwrap();
    e.kb_review_changed(None, &["note:private".to_string()]);
    e.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
    let count = |provider: Option<&str>| {
        let v: serde_json::Value = serde_json::from_str(
            &execute_kb_review_queue(&e, &serde_json::json!({}), provider).unwrap(),
        )
        .unwrap();
        v["count"].as_u64().unwrap()
    };
    assert_eq!(
        count(Some("claude")),
        0,
        "a hosted model saw a restricted KB"
    );
    assert_eq!(
        count(None),
        0,
        "an unauthenticated caller saw a restricted KB"
    );
    assert_eq!(count(Some("ollama")), 1);
}
