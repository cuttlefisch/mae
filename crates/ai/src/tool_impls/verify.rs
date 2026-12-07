//! `verify_run`: decide a catalogue of requirements against a snapshot of a
//! system model (ADR-123). Pure: JSON text in, the report out, no editor
//! state and no I/O.
//!
//! `kb_verify`: project a registered KB into a snapshot through a mapping
//! (ADR-123 D10), and optionally decide a catalogue against it. Reads the
//! KB's store, which is its truth (ADR-110), never the in-memory copy, and
//! evaluates at the time of the read: the KB is read as it is now, so a
//! caller-chosen earlier instant would make stale evidence look fresh.

use std::collections::{BTreeMap, BTreeSet};

use mae_core::Editor;
use mae_kb::federation::{AiResidency, IngestPolicy};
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
    match args
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("report")
    {
        "report" => mae_verify::api::run_json(snapshot, catalogue, level),
        "oscal" => mae_verify::api::oscal_json(snapshot, catalogue, level),
        other => Err(format!("Unknown 'format' {other:?}: report or oscal")),
    }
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
    let catalogue = str_arg("catalogue");
    let level = str_arg("level");
    let include_snapshot = args
        .get("include_snapshot")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let (store, residency, policy) = locate_store(editor, kb)?;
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
    let instant = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs() as i64;
    let (nodes, mut incomplete) = read_whole(store)?;
    if policy == IngestPolicy::FromOrgDir {
        incomplete.push(format!(
            "KB '{kb}' is attached to its org files (ADR-110), which are its truth; the store \
             may lag them"
        ));
    }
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

/// The store of the KB `kb` names, its residency and its ingest policy.
/// "primary" is the editor's own store; anything else is a registered
/// instance's name or uuid (never the registry's `primary` flag, ADR-110 D7).
fn locate_store<'e>(
    editor: &'e Editor,
    kb: &str,
) -> Result<(&'e dyn KbStore, AiResidency, IngestPolicy), String> {
    let reg = &editor.kb.registry;
    if kb.eq_ignore_ascii_case("primary") {
        let store = editor
            .kb
            .store
            .as_deref()
            .ok_or("kb_verify: the primary KB has no store")?;
        return Ok((store, reg.primary_ai_residency, reg.primary_ingest_policy));
    }
    // No list of names in the error: it would name restricted KBs to a
    // remote model. kb_instances lists them under its own gate.
    let inst = reg
        .find(kb)
        .ok_or_else(|| format!("kb_verify: no KB named '{kb}' (see kb_instances)"))?;
    let store = editor
        .kb
        .instance_stores
        .get(&inst.uuid)
        .ok_or_else(|| format!("kb_verify: KB '{kb}' has no open store"))?;
    Ok((
        store.as_ref() as &dyn KbStore,
        inst.ai_residency,
        inst.ingest_policy,
    ))
}

/// Every node of `store`, and why the read was not whole if it was not.
/// The bulk load skips rows it cannot read without saying so; every id it
/// missed is fetched alone, and one that does not read marks the input
/// incomplete, which drops every closure claim (ADR-123 D10).
pub fn read_whole(store: &dyn KbStore) -> Result<(Vec<Node>, Vec<String>), String> {
    let nodes = store.load_all().map_err(|e| format!("kb_verify: {e}"))?;
    // Every row, not `list_ids`: both it and the bulk load skip a node whose
    // title is empty, which `get_node` still returns.
    let (ids, mut incomplete) = match store.raw_query("?[id] := *nodes{id}") {
        Ok((_, rows)) => (
            rows.into_iter()
                .filter_map(|r| r.into_iter().next())
                .map(|id| id.trim_matches('"').to_string())
                .collect(),
            Vec::new(),
        ),
        Err(e) => (
            store
                .list_ids(None)
                .map_err(|e| format!("kb_verify: {e}"))?,
            vec![format!("the store's rows could not be listed: {e}")],
        ),
    };
    let (nodes, missing) = reconcile(nodes, &ids, |id| {
        store.get_node(id).map_err(|e| e.to_string())
    });
    incomplete.extend(missing);
    Ok((nodes, incomplete))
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
                kind: written_kind(n),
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

/// The node's kind as written, only when it is known and still names the
/// stored kind (as [`Node::kind_str`] trusts it); never the enum's spelling,
/// which reads a domain kind back as `note` (ADR-114 D1, ADR-123 D10).
fn written_kind(n: &Node) -> Option<String> {
    n.kind_written
        .as_ref()
        .filter(|w| mae_kb::NodeKind::from_str_lossy(w) == n.kind)
        .cloned()
}

/// Objects per declared kind, a kind with none included: a mapping whose
/// selectors match nothing must not read like a KB that is merely small.
fn objects_per_kind(snapshot: &serde_json::Value) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = snapshot["schema"]["kinds"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| (k.clone(), 0))
        .collect();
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

    #[test]
    fn the_same_decision_exports_as_oscal_and_an_unknown_format_is_refused() {
        let cat = r#"{"format":"maeverify-catalogue/1","max_closure_age":5,
          "requirements":[{"id":"all","formula":"(forall (h host) (= (attr h mfa) #t))"}]}"#;
        let args = |f: &str| json!({"snapshot": SNAP, "catalogue": cat, "format": f});
        let out = execute_verify_run(&args("oscal")).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
        let f = &doc["assessment-results"]["results"][0]["findings"][0];
        // The unknown above is not satisfied in OSCAL either.
        assert_eq!(f["target"]["status"]["state"], "not-satisfied");
        assert_eq!(
            execute_verify_run(&args("report")).unwrap(),
            execute_verify_run(&json!({"snapshot": SNAP, "catalogue": cat})).unwrap()
        );
        assert!(execute_verify_run(&args("OSCAL")).is_err());
        assert!(execute_verify_run(&args("")).is_err());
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
    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    /// The reconciliation is a minute old: fresh under the catalogue's 100 s.
    fn store() -> std::sync::Arc<CozoKbStore> {
        let s = CozoKbStore::open_mem().unwrap();
        let as_of = (now() - 60).to_string();
        for n in [
            node("h1", &["host"], &[("MFA", "true")], ""),
            node("h2", &["host"], &[("MFA", "false")], ""),
            node("d", &["doc"], &[("COVERS", "[[id:h1]]")], "See [[id:h2]]."),
            node("r", &["recon"], &[("AS_OF", &as_of), ("HOSTS", "2")], ""),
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

    /// A file per entity, as a seeded KB is written: the file node's `:KIND:`
    /// is a field, not a property, so only the written kind can select it.
    /// It survives the store; a node whose written kind is unknown gets none,
    /// never the enum's `note`.
    #[test]
    fn a_seeded_nodes_kind_as_written_survives_the_store_and_selects_it() {
        let s = CozoKbStore::open_mem().unwrap();
        let text = ":PROPERTIES:\n:ID: vm:a\n:KIND: vm\n:STATUS: active\n:END:\n#+title: A\n";
        let parsed = mae_kb::org_ingest::parse_nodes(text);
        assert_eq!(parsed.len(), 1);
        s.insert_node(&parsed[0]).unwrap();
        s.insert_node(&node("old", &[], &[], "")).unwrap();
        let (nodes, _) = read_whole(&s).unwrap();
        let input = kb_nodes(&nodes, Vec::new());
        let by = |id: &str| input.nodes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(by("vm:a").kind.as_deref(), Some("vm"));
        assert!(!by("vm:a")
            .properties
            .keys()
            .any(|k| k.eq_ignore_ascii_case("kind")));
        assert_eq!(by("old").kind, None);

        let text = serde_json::to_string(&input).unwrap();
        let project = |select: &str| {
            let map =
                format!(r#"{{"format":"maeverify-map/1","kinds":{{"vm":{{"select":{select}}}}}}}"#);
            let p: serde_json::Value =
                serde_json::from_str(&mae_verify::api::project_json(&text, &map, 0).unwrap())
                    .unwrap();
            p
        };
        let by_kind = project(r#"{"kind":"vm"}"#);
        assert_eq!(by_kind["snapshot"]["objects"][0]["id"], "vm:a");
        let by_property = project(r#"{"property":{"key":"kind","equals":"vm"}}"#);
        assert_eq!(by_property["snapshot"]["objects"], serde_json::json!([]));
        let said = by_property["diagnostics"].to_string();
        assert!(said.contains("chose no node"), "{said}");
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

    /// A KB attached to its org files is read as incomplete: the store may
    /// lag the files that are its truth, so no closure claim stands.
    #[test]
    fn an_attached_kb_keeps_every_kind_open() {
        let mut e = editor_with(AiResidency::Open);
        e.kb.registry.primary_ingest_policy = IngestPolicy::FromOrgDir;
        let out = verify(&e, None).unwrap();
        let dropped = out["closures_dropped"].as_array().unwrap();
        assert_eq!(dropped.len(), 1, "{dropped:?}");
        assert!(dropped[0]["what"].as_str().unwrap().contains("attached"));
        // h2's known false is a counterexample, which needs no closure: the
        // fail stands. Only what closure gives is taken away.
        assert_eq!(out["report"]["results"][0]["verdict"], "fail");
        assert_eq!(out["report"]["results"][0]["closures"], json!([]));
    }

    /// The bulk load and `list_ids` skip a node with an empty title; the
    /// store still holds it, so the whole read must still find it.
    #[test]
    fn a_node_with_an_empty_title_is_still_read() {
        let s = store();
        let mut n = node("h3", &["host"], &[("MFA", "true")], "body");
        n.title = String::new();
        s.insert_node(&n).unwrap();
        let (nodes, incomplete) = read_whole(s.as_ref()).unwrap();
        let ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        assert!(ids.contains(&"h3"), "{ids:?} {incomplete:?}");
    }

    fn editor_with(residency: AiResidency) -> Editor {
        let mut e = Editor::new();
        e.kb.store = Some(store());
        e.kb.registry.primary_ai_residency = residency;
        e.kb.registry.primary_ingest_policy = IngestPolicy::StoreIsTruth;
        e
    }

    fn verify(e: &Editor, requester: Option<&str>) -> Result<serde_json::Value, String> {
        let args = json!({"kb": "primary", "mapping": MAP, "catalogue": CAT});
        execute_kb_verify(e, &args, requester).map(|t| serde_json::from_str(&t).unwrap())
    }

    #[test]
    fn a_kb_is_projected_and_decided_at_the_time_of_the_read() {
        let before = now();
        let out = verify(&editor_with(AiResidency::Open), Some("claude")).unwrap();
        let at = out["instant"].as_i64().unwrap();
        assert!((before..=now()).contains(&at), "{at}");
        // A caller cannot choose the time: an `instant` argument is ignored.
        let e = editor_with(AiResidency::Open);
        let args = json!({"kb": "primary", "mapping": MAP, "instant": 0});
        let again: serde_json::Value =
            serde_json::from_str(&execute_kb_verify(&e, &args, None).unwrap()).unwrap();
        assert!(again["instant"].as_i64().unwrap() >= before);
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
        let args = json!({"kb": "nope", "mapping": MAP});
        let err = execute_kb_verify(&e, &args, None).unwrap_err();
        assert!(
            err.contains("no KB named") && !err.contains("registered"),
            "{err}"
        );
        for drop in ["kb", "mapping"] {
            let mut args = json!({"kb": "primary", "mapping": MAP});
            args.as_object_mut().unwrap().remove(drop);
            assert!(execute_kb_verify(&e, &args, None).is_err(), "{drop}");
        }
    }
}
