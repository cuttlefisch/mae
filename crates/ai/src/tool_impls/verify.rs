//! `verify_run`: decide a catalogue of requirements against a snapshot of a
//! system model (ADR-123). Pure: JSON text in, the report out, no editor
//! state and no I/O.
//!
//! `kb_verify`: project a registered KB into a snapshot through a mapping
//! (ADR-123 D10), and optionally decide a catalogue against it. Reads the
//! KB's store, which is its truth (ADR-110), never the in-memory copy.

use std::collections::{BTreeMap, BTreeSet};

use mae_core::Editor;
use mae_kb::federation::AiResidency;
use mae_kb::{CozoKbStore, KbStore, Node};
use mae_verify::project::{KbLink, KbNode, KbNodes, NODES_FORMAT};

/// Run `mae_verify` on the call's `snapshot`, `catalogue` and optional
/// `level`.
pub fn execute_verify_run(args: &serde_json::Value) -> Result<String, String> {
    let snapshot = args
        .get("snapshot")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'snapshot' argument (JSON text)")?;
    let catalogue = args
        .get("catalogue")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'catalogue' argument (JSON text)")?;
    let level = args.get("level").and_then(|v| v.as_str());
    mae_verify::api::run_json(snapshot, catalogue, level)
}

/// Project the KB the call names through its mapping; decide its catalogue
/// when one is given.
pub fn execute_kb_verify(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let str_arg = |k: &str| args.get(k).and_then(|v| v.as_str());
    let kb = str_arg("kb").ok_or("Missing 'kb' argument (a KB name, or primary)")?;
    let mapping = str_arg("mapping").ok_or("Missing 'mapping' argument (JSON text)")?;
    let instant = args
        .get("instant")
        .and_then(|v| v.as_i64())
        .ok_or("Missing 'instant' argument (unix seconds; never read from the clock)")?;
    let catalogue = str_arg("catalogue");
    let level = str_arg("level");
    let include_snapshot = args
        .get("include_snapshot")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let (store, residency) = locate_store(editor, kb)?;
    // ADR-048: the whole KB's properties would leave the machine. Refused,
    // never partly projected: a KB with nodes withheld is an incomplete read.
    if residency == AiResidency::LocalModelsOnly
        && !requester_provider.is_some_and(mae_core::ai_residency::is_local_provider)
    {
        return Err(format!(
            "kb_verify: KB '{kb}' is local_models_only and this session's provider ({}) is \
             not local; it is not projected, in whole or in part.",
            requester_provider.unwrap_or("none/unauthenticated")
        ));
    }
    let (nodes, incomplete) = read_whole(store)?;
    let input = serde_json::to_string(&kb_nodes(&nodes, incomplete)).map_err(|e| e.to_string())?;
    let projection = mae_verify::api::project_json(&input, mapping, instant)?;
    let mut p: serde_json::Value = serde_json::from_str(&projection).map_err(|e| e.to_string())?;
    let snapshot = p["snapshot"].take();
    let mut out = serde_json::json!({
        "kb": kb,
        "instant": instant,
        "objects": objects_per_kind(&snapshot),
        "diagnostics": p["diagnostics"].take(),
        "closures_dropped": p["closures_dropped"].take(),
    });
    if let Some(cat) = catalogue {
        let report = mae_verify::api::run_json(&snapshot.to_string(), cat, level)?;
        out["report"] = serde_json::from_str(&report).map_err(|e| e.to_string())?;
    }
    if include_snapshot {
        out["snapshot"] = snapshot;
    }
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// The store of the KB `kb` names, and its residency. "primary" is the
/// editor's own store; anything else is a registered instance's name or
/// uuid (never the registry's `primary` flag, ADR-110 D7).
fn locate_store<'e>(
    editor: &'e Editor,
    kb: &str,
) -> Result<(&'e dyn KbStore, AiResidency), String> {
    if kb.eq_ignore_ascii_case("primary") {
        let store = editor
            .kb
            .store
            .as_deref()
            .ok_or("kb_verify: the primary KB has no store")?;
        return Ok((store, editor.kb.registry.primary_ai_residency));
    }
    let inst = editor.kb.registry.find(kb).ok_or_else(|| {
        let names: Vec<&str> = editor
            .kb
            .registry
            .instances
            .iter()
            .map(|i| i.name.as_str())
            .collect();
        format!(
            "kb_verify: no KB named '{kb}' (registered: {})",
            names.join(", ")
        )
    })?;
    let store = editor
        .kb
        .instance_stores
        .get(&inst.uuid)
        .ok_or_else(|| format!("kb_verify: KB '{kb}' has no open store"))?;
    Ok((store.as_ref() as &dyn KbStore, inst.ai_residency))
}

/// Every node of `store`, and why the read was not whole if it was not.
/// The bulk load skips rows it cannot read without saying so; every id it
/// missed is fetched alone, and one that does not read marks the input
/// incomplete, which drops every closure claim (ADR-123 D10).
pub fn read_whole(store: &dyn KbStore) -> Result<(Vec<Node>, Vec<String>), String> {
    let nodes = store.load_all().map_err(|e| format!("kb_verify: {e}"))?;
    let ids = store
        .list_ids(None)
        .map_err(|e| format!("kb_verify: {e}"))?;
    Ok(reconcile(nodes, &ids, |id| {
        store.get_node(id).map_err(|e| e.to_string())
    }))
}

/// `nodes` plus every id in `ids` they lack, fetched by `get`: one that is
/// gone was deleted meanwhile; one that fails makes the read incomplete.
fn reconcile(
    mut nodes: Vec<Node>,
    ids: &[String],
    get: impl Fn(&str) -> Result<Option<Node>, String>,
) -> (Vec<Node>, Vec<String>) {
    let loaded: BTreeSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut incomplete = Vec::new();
    for id in ids.iter().filter(|id| !loaded.contains(*id)) {
        match get(id) {
            Ok(Some(n)) => nodes.push(n),
            Ok(None) => {}
            Err(e) => incomplete.push(format!("node {id:?} could not be read: {e}")),
        }
    }
    (nodes, incomplete)
}

/// The projection's view of the nodes: ids, tags, properties, and every
/// edge derived from each node's own text, by the store's own derivation
/// rather than its cached link rows (which a stale or unparseable row can
/// silently shorten).
pub fn kb_nodes(nodes: &[Node], incomplete: Vec<String>) -> KbNodes {
    let nodes = nodes
        .iter()
        .map(|n| {
            let mut links: BTreeSet<(String, String)> = CozoKbStore::derived_links(n)
                .into_iter()
                .map(|(dst, rel, _, _)| (dst, rel))
                .collect();
            links.extend(
                CozoKbStore::derived_prop_links(n)
                    .edges
                    .into_iter()
                    .map(|e| (e.dst, e.rel_type)),
            );
            KbNode {
                id: n.id.clone(),
                tags: n.tags.clone(),
                properties: n.properties.clone().into_iter().collect::<BTreeMap<_, _>>(),
                links: links
                    .into_iter()
                    .map(|(dst, rel)| KbLink { dst, rel })
                    .collect(),
            }
        })
        .collect();
    KbNodes {
        format: NODES_FORMAT.into(),
        nodes,
        incomplete,
    }
}

fn objects_per_kind(snapshot: &serde_json::Value) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for o in snapshot["objects"].as_array().into_iter().flatten() {
        if let Some(k) = o["kind"].as_str() {
            *counts.entry(k.to_string()).or_insert(0) += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SNAP: &str = r#"{"format":"maeverify/1","instant":10,
      "schema":{"kinds":{"host":{"attrs":{"mfa":"bool"}}}},
      "objects":[{"id":"h1","kind":"host","attrs":{"mfa":true}}]}"#;

    #[test]
    fn an_open_kind_is_unknown_and_a_bad_input_is_an_error() {
        let cat = r#"{"format":"maeverify-catalogue/1","max_closure_age":5,
          "requirements":[{"id":"all","formula":"(forall (h host) (= (attr h mfa) #t))"}]}"#;
        let out = execute_verify_run(&json!({"snapshot": SNAP, "catalogue": cat})).unwrap();
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        // host is not closed: one host with mfa is not "every host".
        assert_eq!(report["results"][0]["verdict"], "unknown");
        assert!(execute_verify_run(&json!({"snapshot": SNAP})).is_err());
        assert!(execute_verify_run(&json!({"snapshot": SNAP, "catalogue": "{}"})).is_err());
    }

    fn node(id: &str, tags: &[&str], props: &[(&str, &str)], body: &str) -> Node {
        let mut n = Node::new(id, id, mae_kb::NodeKind::Note, body);
        n.tags = tags.iter().map(|t| t.to_string()).collect();
        n.properties = props
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        n
    }

    /// Two hosts, a document that covers one by a property link and the other
    /// by a body link, and a reconciliation that counted both hosts.
    fn store() -> std::sync::Arc<CozoKbStore> {
        let s = CozoKbStore::open_mem().unwrap();
        for n in [
            node("h1", &["host"], &[("MFA", "true")], ""),
            node("h2", &["host"], &[("MFA", "false")], ""),
            node("d", &["doc"], &[("COVERS", "[[id:h1]]")], "See [[id:h2]]."),
            node("r", &["recon"], &[("AS_OF", "90"), ("HOSTS", "2")], ""),
        ] {
            s.insert_node(&n).unwrap();
        }
        std::sync::Arc::new(s)
    }

    const MAP: &str = r#"{"format":"maeverify-map/1",
      "kinds":{"host":{"select":{"tag":"host"},"attrs":{"mfa":{"type":"bool","property":"MFA"}}},
               "doc":{"select":{"tag":"doc"}},"recon":{"select":{"tag":"recon"}}},
      "links":{"covers":{"rel":"covers","from":"doc","to":"host"}},
      "closed":[{"kind":"host","basis":["r"],"as_of_property":"AS_OF","count_property":"HOSTS"}]}"#;
    const CAT: &str = r#"{"format":"maeverify-catalogue/1","max_closure_age":100,
      "requirements":[{"id":"mfa","formula":"(forall (h host) (= (attr h mfa) #t))"}]}"#;

    #[test]
    fn a_store_is_read_whole_with_edges_from_properties_and_bodies() {
        let s = store();
        let (nodes, incomplete) = read_whole(s.as_ref()).unwrap();
        assert_eq!(incomplete, Vec::<String>::new());
        assert_eq!(nodes.len(), 4);
        let input = kb_nodes(&nodes, incomplete);
        let d = input.nodes.iter().find(|n| n.id == "d").unwrap();
        let to = |dst: &str| {
            d.links
                .iter()
                .filter(|l| l.dst == dst)
                .map(|l| l.rel.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(to("h1"), ["covers"], "{:?}", d.links);
        assert_eq!(to("h2").len(), 1, "{:?}", d.links);
        assert_eq!(
            d.properties.get("COVERS").map(String::as_str),
            Some("[[id:h1]]")
        );
    }

    /// The bulk load skipped b, c and d: b reads alone, c does not (the read
    /// is not whole), d was deleted meanwhile (it is).
    #[test]
    fn a_node_the_bulk_load_skipped_is_fetched_or_marks_the_read_incomplete() {
        let ids: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let (nodes, incomplete) = reconcile(vec![node("a", &[], &[], "")], &ids, |id| match id {
            "b" => Ok(Some(node("b", &[], &[], ""))),
            "c" => Err("short tuple".into()),
            _ => Ok(None),
        });
        let got: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(got, ["a", "b"]);
        assert_eq!(incomplete.len(), 1);
        assert!(incomplete[0].contains("\"c\""), "{incomplete:?}");
    }

    fn editor_with(residency: AiResidency) -> Editor {
        let mut e = Editor::new();
        e.kb.store = Some(store());
        e.kb.registry.primary_ai_residency = residency;
        e
    }

    fn verify(e: &Editor, requester: Option<&str>) -> Result<serde_json::Value, String> {
        let args = json!({"kb": "primary", "mapping": MAP, "instant": 100, "catalogue": CAT});
        execute_kb_verify(e, &args, requester).map(|t| serde_json::from_str(&t).unwrap())
    }

    #[test]
    fn a_kb_is_projected_and_decided() {
        let out = verify(&editor_with(AiResidency::Open), Some("claude")).unwrap();
        assert_eq!(
            out["objects"],
            json!({"covers": 1, "doc": 1, "host": 2, "recon": 1})
        );
        assert_eq!(out["closures_dropped"], json!([]));
        // h2's mfa is false and hosts are closed: a decided fail.
        assert_eq!(out["report"]["results"][0]["verdict"], "fail");
        assert!(out.get("snapshot").is_none());
    }

    #[test]
    fn a_restricted_kb_is_never_projected_for_a_remote_model() {
        let e = editor_with(AiResidency::LocalModelsOnly);
        for requester in [Some("claude"), None] {
            let err = verify(&e, requester).unwrap_err();
            assert!(err.contains("local_models_only"), "{err}");
        }
        assert!(verify(&e, Some("ollama")).is_ok());
    }

    #[test]
    fn a_missing_kb_or_argument_is_an_error() {
        let e = editor_with(AiResidency::Open);
        let args = json!({"kb": "nope", "mapping": MAP, "instant": 100});
        assert!(execute_kb_verify(&e, &args, None)
            .unwrap_err()
            .contains("no KB named"));
        for drop in ["kb", "mapping", "instant"] {
            let mut args = json!({"kb": "primary", "mapping": MAP, "instant": 100});
            args.as_object_mut().unwrap().remove(drop);
            assert!(execute_kb_verify(&e, &args, None).is_err(), "{drop}");
        }
    }
}
