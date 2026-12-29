//! ADR-127 M1 read tools: `kb_impact`, `kb_claim_hash`, `kb_suggestions`.
//!
//! Each reads ONE store, the KB `kb` names or the primary
//! (`Editor::kb_store_named_or_primary`), and returns the payload
//! `mae_kb::propagation` builds, which the Scheme primitives return too. All
//! three are ReadOnly reads; none writes a node, a stamp or a suggestion.
//!
//! Residency (ADR-048): `kb_claim_hash` is SingleTarget (the gate checks `id`
//! and `kb`). `kb_impact` and `kb_suggestions` are SingleTargetFilterable:
//! the gate checks the anchor, and these functions also withhold every node
//! of a `LocalModelsOnly` KB that is not seed content, from the walk or the
//! queue, counting what they withheld.

use mae_core::Editor;
use mae_kb::propagation::{claim_json, retain_nodes, suggestions_json, ImpactQuery};

fn kb_arg(args: &serde_json::Value) -> Option<&str> {
    args.get("kb").and_then(|v| v.as_str())
}

fn required<'a>(args: &'a serde_json::Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| format!("Missing required argument: {key}"))
}

/// The residency label of the KB `kb` names: `None` for the primary.
fn instance_label(kb: Option<&str>) -> Option<&str> {
    kb.filter(|n| !n.eq_ignore_ascii_case("local"))
}

/// Whether node `id` of `store` may be shown to `requester_provider`: a
/// non-local requester sees nothing of a `LocalModelsOnly` KB but its seed
/// content (`mae_core::ai_residency`, the one filter).
fn shown<'a>(
    editor: &'a Editor,
    store: &'a dyn mae_kb::KbStore,
    kb: Option<&'a str>,
    requester_provider: Option<&'a str>,
) -> impl Fn(&str) -> bool + 'a {
    move |id: &str| {
        // (the KB's label, the node id): the label rides in the item, as the
        // filter's other callers carry theirs.
        let one = vec![(instance_label(kb).map(str::to_string), id.to_string())];
        !mae_core::ai_residency::filter_residency_exempt_by(
            editor,
            requester_provider,
            one,
            |(label, _)| label.as_deref(),
            |(_, id)| {
                store
                    .get_node_light(id)
                    .ok()
                    .flatten()
                    .is_some_and(|n| mae_core::ai_residency::is_residency_exempt(&n))
            },
        )
        .is_empty()
    }
}

/// `kb_impact {id, spec, kb?, max_nodes?}`: what rests on `id` over the
/// relations `spec` names, within its depth.
pub fn execute_kb_impact(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = required(args, "id")?;
    let spec = required(args, "spec")?;
    let max_nodes = args
        .get("max_nodes")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let kb = kb_arg(args);
    let store = editor.kb_store_named_or_primary(kb)?;
    let q = ImpactQuery::new(id, spec, max_nodes)?;
    let mut walk = q.run(store)?;
    let withheld = retain_nodes(&mut walk, shown(editor, store, kb, requester_provider));
    let mut out = q.to_json(store, &walk)?;
    out["withheld"] = serde_json::json!(withheld);
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// `kb_claim_hash {id, kb?}`: the hash a dependent compares against
/// (ADR-127 D1), with the kind and claim-bearing keys it was computed over.
pub fn execute_kb_claim_hash(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = required(args, "id")?;
    let store = editor.kb_store_named_or_primary(kb_arg(args))?;
    let claim = mae_kb::claim::claim_hash_in(store, id).map_err(|e| e.to_string())?;
    serde_json::to_string_pretty(&claim_json(&claim)).map_err(|e| e.to_string())
}

/// `kb_suggestions {category?, status?, limit?, kb?}`: the suggestion queue.
pub fn execute_kb_suggestions(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let s = |k: &str| args.get(k).and_then(|v| v.as_str());
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let kb = kb_arg(args);
    let store = editor.kb_store_named_or_primary(kb)?;
    let out = suggestions_json(
        store,
        s("category"),
        s("status"),
        limit,
        shown(editor, store, kb, requester_provider),
    )?;
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "kb_propagation_tests.rs"]
mod tests;
