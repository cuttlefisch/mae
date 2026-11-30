//! The traversal core's typed edges trust `link_meta` only when it was
//! derived from the node's current body, as every other reader does: an
//! older binary rewrites bodies and `links` without touching `link_meta` or
//! `prop_links`.

use super::*;
use crate::traverse::TypedEdge;

type Edge = (&'static str, &'static str, &'static str);

/// A node with a typed body link, the same fact as a property, a plain body
/// link and a property of its own.
fn cart() -> Node {
    let mut n = Node::new(
        "svc:cart",
        "Cart",
        NodeKind::Note,
        "Runs on [[id:host:a?rel=runs_on][a]], calls [[id:svc:pay][pay]].\n",
    );
    n.properties
        .insert("runs_on".into(), "[[id:host:a][A]]".into());
    n.properties
        .insert("owned_by".into(), "[[id:team:x][X]]".into());
    n
}

fn from(store: &CozoKbStore) -> Vec<(String, String, String)> {
    store
        .typed_edges_from("svc:cart")
        .unwrap()
        .into_iter()
        .map(|e: TypedEdge| (e.dst, e.rel, e.origin))
        .collect()
}

fn want(edges: &[Edge]) -> Vec<(String, String, String)> {
    let mut v: Vec<_> = edges
        .iter()
        .map(|(d, r, o)| (d.to_string(), r.to_string(), o.to_string()))
        .collect();
    v.sort();
    v
}

const FRESH: &[Edge] = &[
    ("host:a", "runs_on", "body"),
    ("host:a", "runs_on", "property"),
    ("svc:pay", "references", "body"),
    ("team:x", "owned_by", "property"),
];

#[test]
fn a_fresh_node_gives_each_fact_once_per_origin() {
    let (_t, store) = make_store();
    store.insert_node(&cart()).unwrap();
    assert_eq!(from(&store), want(FRESH));
    assert_eq!(
        store
            .typed_edges_all()
            .unwrap()
            .into_iter()
            .filter(|e| e.src == "svc:cart")
            .count(),
        FRESH.len()
    );
}

#[test]
fn an_older_binarys_rewrite_leaves_no_stale_property_edge() {
    let (_t, store) = make_store();
    store.insert_node(&cart()).unwrap();
    // An older binary rewrites the body and its `links`, and knows neither
    // `link_meta` nor `prop_links`.
    store
        .run_mut(
            "?[id, body] <- [['svc:cart', 'Now calls [[id:svc:pay][pay]] only.\n']] \
             :update nodes {id => body}",
        )
        .unwrap();
    store
        .run_mut(
            "?[src, dst, rel_type] <- [['svc:cart', 'host:a', 'runs_on']] \
             :rm links {src, dst, rel_type}",
        )
        .unwrap();
    assert_eq!(
        from(&store),
        want(&[("svc:pay", "references", "body")]),
        "the property rows and the body meta are stale; the surviving links row is a body edge"
    );
    let into: Vec<TypedEdge> = store.typed_edges_to("team:x").unwrap();
    assert!(into.is_empty(), "{into:?}");
}

#[test]
fn a_body_row_without_its_own_meta_stays_a_body_edge_beside_a_property_meta_row() {
    let (_t, store) = make_store();
    store.insert_node(&cart()).unwrap();
    // The body row's meta is gone (written before D5.4, or by a binary that
    // knew no meta); the property meta row for the same fact remains.
    store
        .run_mut(
            "?[src, dst, rel_type, origin] <- [['svc:cart', 'host:a', 'runs_on', 'body']] \
             :rm link_meta {src, dst, rel_type, origin}",
        )
        .unwrap();
    assert_eq!(from(&store), want(FRESH));
    let into: Vec<(String, String)> = store
        .typed_edges_to("host:a")
        .unwrap()
        .into_iter()
        .map(|e| (e.src, e.origin))
        .collect();
    assert_eq!(
        into,
        vec![
            ("svc:cart".to_string(), "body".to_string()),
            ("svc:cart".to_string(), "property".to_string())
        ]
    );
}
