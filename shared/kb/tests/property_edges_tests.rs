//! ADR-121 T1: the property edges a node derives (D5.1, D5.2), and which of
//! its body edges are the same written link as one (the count-once rule).

use mae_kb::org_ingest::{property_edges, property_rel, PropertyEdges, ORIGIN_PROPERTY};
use mae_kb::{Node, NodeKind};
use std::collections::HashMap;

fn derive(props: &[(&str, &str)], body: &str) -> PropertyEdges {
    let mut node = Node::new("n:self", "T", NodeKind::Note, body);
    node.properties = props
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect::<HashMap<_, _>>();
    property_edges(&node.id, &node.properties, &node.body, &node.edges())
}

fn facts(p: &PropertyEdges) -> Vec<(String, String)> {
    let mut v: Vec<_> = p
        .edges
        .iter()
        .map(|e| (e.dst.clone(), e.rel_type.clone()))
        .collect();
    v.sort();
    v
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut v: Vec<_> = v
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    v.sort();
    v
}

/// The node's own drawer: every KB link of a value whose key names a
/// relation; never `ROAM_REFS`, a node field, a web link or a bare word.
#[test]
fn own_drawer_links_are_edges_named_by_their_key() {
    let p = derive(
        &[
            ("depends_on", "[[id:svc:a][A]] [[id:svc:b][B]]"),
            ("roam_refs", "[[id:svc:r]]"),
            ("kind", "[[id:svc:k]]"),
            ("homepage", "https://example.org/x"),
            ("owner", "svc:plain-word"),
            ("n2", "[[id:svc:digit-key]]"),
        ],
        "",
    );
    assert_eq!(
        facts(&p),
        pairs(&[("svc:a", "depends_on"), ("svc:b", "depends_on")])
    );
    assert!(p
        .edges
        .iter()
        .all(|e| e.origin == ORIGIN_PROPERTY && e.span.is_none()));
    assert!(
        p.drawer_only.is_empty(),
        "own properties are not in the body"
    );
}

/// The key is the relation, whatever the link's `?rel=` says; its weight,
/// confidence and display are kept.
#[test]
fn the_key_names_the_relation_and_the_link_keeps_its_payload() {
    let p = derive(
        &[("owned_by", "[[id:team:x?rel=cites&w=0.5&c=0.25][Team X]]")],
        "",
    );
    assert_eq!(p.edges.len(), 1);
    let e = &p.edges[0];
    assert_eq!(
        (e.dst.as_str(), e.rel_type.as_str()),
        ("team:x", "owned_by")
    );
    assert_eq!((e.weight, e.confidence), (0.5, 0.25));
    assert_eq!(e.display, "Team X");
}

/// D5.2: a drawer of a headline without an `:ID:` is this node's. Its links
/// are property edges with their span in the body, and the body edge each
/// also makes is marked as the same written link.
#[test]
fn an_id_less_headline_drawer_in_the_body_is_this_nodes() {
    let body = "Intro.\n\n* Part\n:PROPERTIES:\n:USES: [[id:lib:z][z]]\n:END:\nText.\n";
    let p = derive(&[], body);
    assert_eq!(facts(&p), pairs(&[("lib:z", "uses")]));
    let (s, e) = p.edges[0].span.expect("a body drawer's link has a span");
    assert_eq!(&body[s..e], "[[id:lib:z][z]]");
    assert_eq!(p.drawer_only, pairs(&[("lib:z", "references")]));
}

/// A drawer with another node's `:ID:` belongs to that node (an old body that
/// still holds a nested node): neither its property edges nor duplicates.
#[test]
fn a_nested_nodes_drawer_is_not_this_nodes() {
    let body = "* Child\n:PROPERTIES:\n:ID: n:child\n:USES: [[id:lib:z][z]]\n:END:\n";
    let p = derive(&[], body);
    assert!(p.edges.is_empty(), "{:?}", p.edges);
    assert!(p.drawer_only.is_empty(), "{:?}", p.drawer_only);
}

/// #1075: a body that still holds the node's own drawer. The drawer and the
/// node's properties give the same fact once, with the body's span.
#[test]
fn a_body_holding_its_own_drawer_gives_each_fact_once_with_its_span() {
    let body = ":PROPERTIES:\n:ID: n:self\n:USES: [[lib:z|z]]\n:END:\nText.\n";
    let p = derive(&[("uses", "[[id:lib:z][z]]")], body);
    assert_eq!(facts(&p), pairs(&[("lib:z", "uses")]));
    assert!(p.edges[0].span.is_some(), "the spanned row wins");
    assert_eq!(p.drawer_only, pairs(&[("lib:z", "references")]));
}

/// A body edge also written in prose is a fact of its own: not a duplicate.
/// A drawer link under a key that names no relation stays a body edge too.
#[test]
fn a_body_edge_with_any_other_occurrence_is_not_a_duplicate() {
    let body = "See [[id:lib:z][z]].\n\n* Part\n:PROPERTIES:\n:USES: [[id:lib:z][z]]\n:REF2: [[id:lib:q][q]]\n:END:\n";
    let p = derive(&[], body);
    assert_eq!(facts(&p), pairs(&[("lib:z", "uses")]));
    assert!(p.drawer_only.is_empty(), "{:?}", p.drawer_only);
}

/// The match key of D5.1: ASCII lower case, an appending `+` dropped, and a
/// key that is no relation name, or a reserved one, gives none.
#[test]
fn property_rel_folds_and_refuses() {
    assert_eq!(property_rel("DEPENDS_ON").as_deref(), Some("depends_on"));
    assert_eq!(property_rel("Depends-On").as_deref(), Some("depends-on"));
    assert_eq!(property_rel("MULTI+").as_deref(), Some("multi"));
    for k in [
        "ID",
        "KIND",
        "ALIASES",
        "ROAM_REFS",
        "END",
        "PROPERTIES",
        "N2",
        "a.b",
        "",
    ] {
        assert_eq!(property_rel(k), None, "{k:?}");
    }
}

/// The derivation does not depend on the properties map's iteration order.
#[test]
fn the_derivation_is_deterministic() {
    let props: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("rel_{}", (b'a' + i) as char),
                format!("[[id:t:{i}][t]] [[id:t:x][x]]"),
            )
        })
        .collect();
    let first = {
        let p: Vec<(&str, &str)> = props
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        derive(&p, "")
    };
    for _ in 0..8 {
        let mut shuffled = props.clone();
        shuffled.reverse();
        let p: Vec<(&str, &str)> = shuffled
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(derive(&p, ""), first);
    }
}

/// Org reads a drawer opener as `^[ \t]*:PROPERTIES:[ \t]*$` in any case
/// (mae-org's `is_properties_open`): the derivation, and its fast path for
/// bodies with no drawer, read a lower-case and an indented one too.
#[test]
fn a_lower_case_or_indented_drawer_is_still_read() {
    for body in [
        "* Part\n:properties:\n:uses: [[id:lib:z][z]]\n:end:\n",
        "* Part\n  :Properties:  \n  :USES: [[id:lib:z][z]]\n  :END:\n",
        "* Part\n\t:PROPERTIES:\n\t:USES: [[id:lib:z][z]]\n\t:END:\n",
    ] {
        let p = derive(&[], body);
        assert_eq!(facts(&p), pairs(&[("lib:z", "uses")]), "{body:?}");
        assert_eq!(p.drawer_only, pairs(&[("lib:z", "references")]), "{body:?}");
    }
}

/// A key or value with a line break (or a CR) cannot forge a drawer line in
/// the node's own properties: it is no property at all.
#[test]
fn a_hostile_key_or_value_forges_nothing() {
    let p = derive(
        &[
            ("x\n:cites: [[id:evil:a][a]]\n:end", "[[id:evil:b][b]]"),
            ("uses\r", "[[id:evil:c][c]]"),
            ("uses", "[[id:lib:ok][ok]]\r:cites: [[id:evil:d][d]]"),
            ("owned_by", "[[id:team:x][X]]"),
        ],
        "",
    );
    assert_eq!(facts(&p), pairs(&[("team:x", "owned_by")]));
}
