//! ADR-127 M1: the read payloads over a small KB with a known chain,
//! a rests-on b rests-on c, and d that only mentions c.

use super::*;
use crate::{CozoKbStore, Node, NodeKind};

fn chain() -> CozoKbStore {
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
        s.insert_node(&Node::new(id, id.to_uppercase(), NodeKind::Note, body))
            .unwrap();
    }
    s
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

fn impact(s: &CozoKbStore, id: &str, spec: &str, max: Option<usize>) -> Value {
    let q = ImpactQuery::new(id, spec, max).unwrap();
    let w = q.run(s).unwrap();
    q.to_json(&w)
}

#[test]
fn impact_of_c_is_b_then_a_and_never_the_plain_mention() {
    let s = chain();
    let v = impact(&s, "c", "over rests-on depth 3", None);
    assert_eq!(reached(&v), [("b".into(), 1), ("a".into(), 2)]);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["depth"], 3);
    assert_eq!(v["relations"], json!(["rests-on"]));
    // Each path is a list of edges as stored (src -> dst).
    assert_eq!(
        v["paths"],
        json!([
            [{"src": "b", "dst": "c", "rel": "rests-on", "origin": "body"}],
            [{"src": "b", "dst": "c", "rel": "rests-on", "origin": "body"},
             {"src": "a", "dst": "b", "rel": "rests-on", "origin": "body"}]
        ])
    );
}

#[test]
fn impact_is_bounded_by_depth_and_by_the_node_budget() {
    let s = chain();
    let v = impact(&s, "c", "over rests-on", None);
    assert_eq!(reached(&v), [("b".into(), 1)], "depth 1 when absent");
    assert_eq!(v["truncated"], false);
    let v = impact(&s, "c", "over rests-on depth 3", Some(1));
    assert_eq!(reached(&v), [("b".into(), 1)]);
    assert_eq!(v["truncated"], true, "the budget ran out and says so");
    assert_eq!(v["max_nodes"], 1);
    // A budget is never raised above the default.
    let v = impact(&s, "c", "over rests-on", Some(usize::MAX));
    assert_eq!(v["max_nodes"], Limits::default().max_nodes);
    // `references` is the relation of the plain mention: d, and only d.
    let v = impact(&s, "c", "over references", None);
    assert_eq!(reached(&v), [("d".into(), 1)]);
}

#[test]
fn a_missing_node_or_a_bad_spec_is_an_error_not_an_empty_impact() {
    let s = chain();
    let q = ImpactQuery::new("nope", "over rests-on", None).unwrap();
    assert!(q.run(&s).unwrap_err().contains("No KB node"));
    assert!(ImpactQuery::new("c", "rests-on", None).is_err());
    assert!(ImpactQuery::new("c", "over rests-on depth 99", None).is_err());
}

#[test]
fn withholding_a_node_drops_every_path_that_names_it() {
    let s = chain();
    let q = ImpactQuery::new("c", "over rests-on depth 3", None).unwrap();
    let mut w = q.run(&s).unwrap();
    assert_eq!(retain_nodes(&mut w, |id| id != "b"), 1);
    let v = q.to_json(&w);
    assert_eq!(reached(&v), [("a".into(), 2)]);
    assert_eq!(v["paths"], json!([]), "both paths pass through b");
}

#[test]
fn suggestions_are_listed_bounded_and_counted() {
    let s = chain();
    for (n, cat) in [("a", "orphan"), ("b", "orphan"), ("c", "broken_link")] {
        s.insert_suggestion(n, cat, &format!("{n} {cat}"), "{}", 1.0)
            .unwrap();
    }
    let all = |v: &Value| -> Vec<String> {
        v["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["node_id"].as_str().unwrap().to_string())
            .collect()
    };
    let v = suggestions_json(&s, None, None, None, |_| true).unwrap();
    assert_eq!(all(&v), ["a", "b", "c"]);
    assert_eq!(
        (v["total"].as_u64(), v["truncated"].as_bool()),
        (Some(3), Some(false))
    );
    assert_eq!(v["suggestions"][0]["suggested_action"], "{}");
    let v = suggestions_json(&s, None, None, Some(2), |_| true).unwrap();
    assert_eq!(all(&v), ["a", "b"]);
    assert_eq!(v["truncated"], true);
    let v = suggestions_json(&s, Some("broken_link"), None, None, |_| true).unwrap();
    assert_eq!(all(&v), ["c"]);
    let v = suggestions_json(&s, None, None, None, |id| id != "b").unwrap();
    assert_eq!(all(&v), ["a", "c"]);
    assert_eq!(v["withheld"], 1, "a withheld row is counted, not hidden");
    let v = suggestions_json(&s, None, Some("dismissed"), None, |_| true).unwrap();
    assert_eq!(all(&v), Vec::<String>::new());
}
