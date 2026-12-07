//! The whole-store read shared by `kb_verify` and the daemon's checks.

use super::*;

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
        node("r", &["recon"], &[("AS_OF", "100"), ("HOSTS", "2")], ""),
    ] {
        s.insert_node(&n).unwrap();
    }
    std::sync::Arc::new(s)
}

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
            serde_json::from_str(&crate::api::project_json(&text, &map, 0).unwrap()).unwrap();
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
