//! The port fields on small maps, one rule each, every one with the near
//! miss that must stay silent. The inventory estate's seeded cases are
//! `tests/floor_inventory.rs`.

use super::super::tests::{decl, n, valid};
use super::super::{floor_model, Audience, FloorModel, KbNodes, MapNote};
use super::{PortAttr, PortConflict, PortEnd, PortLink};
use crate::resolve::{NodeSet, Resolver, ResolverKb};
use crate::types::floor_model::LinkKind;
use crate::Node;
use mae_kbtypes::KbType;

const MAP: &str = "0a7e5a11-0000-4000-8000-000000000001";
const SECRET: &str = "0a7e5a11-0000-4000-8000-000000000002";

const SCHEMA: &str = "#+NAME: ports
| column    | required | value    |
|-----------+----------+----------|
| port      | yes      | string   |
| peer      | no       | ref(box) |
| peer_port | no       | string   |
| vlan      | no       | ref(net) |
| lag       | no       | string   |
";

fn ports_type() -> KbType {
    let text = [
        ":PROPERTIES:\n:ID: type:ports\n:KIND: kb-type\n:TYPE_VERSION: 1\n:MAP: in\n:MAP_FACET: layer\n:END:\n#+title: P\n".to_string(),
        "* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:FACET: ordered\n:END:\n\
         ** Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\n"
            .to_string(),
        decl("Kind", "box", ":FACET_LAYER: layer:physical\n:PORTS: ports\n") + SCHEMA,
        decl("Kind", "net", ":FACET_LAYER: layer:physical\n"),
        decl("Kind", "bare", ":FACET_LAYER: layer:physical\n:PORTS: nics\n"),
        decl("Kind", "memo", ""),
    ]
    .concat();
    let r = mae_kbtypes::read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    r.ty
}

/// A box whose `ports` table holds `rows` (`port | peer | peer_port | vlan |
/// lag`, the peer cell's ids written as links).
fn bx(id: &str, rows: &[(&str, &[&str], &str)]) -> Node {
    let mut body = String::from(
        "#+NAME: ports\n| port | peer | peer_port | vlan | lag |\n|---+---+---+---+---|\n",
    );
    for (port, peers, pp) in rows {
        let peers: Vec<String> = peers.iter().map(|p| format!("[[id:{p}][{p}]]")).collect();
        body += &format!("| {port} | {} | {pp} | | |\n", peers.join(" "));
    }
    n(id, "box", &[], &body)
}

/// The map's model, with the unreadable KB holding `secret`.
fn model_with(nodes: &[Node], secret: &[Node]) -> (FloorModel, Vec<MapNote>) {
    let ty = ports_type();
    let (m, s) = (NodeSet::from_nodes(nodes), NodeSet::from_nodes(secret));
    let readable = |kb: &str| kb != SECRET;
    let r = Resolver::new(
        vec![
            ResolverKb {
                name: MAP.into(),
                kb_id: Some(MAP.into()),
                nodes: &m,
            },
            ResolverKb {
                name: SECRET.into(),
                kb_id: Some(SECRET.into()),
                nodes: &s,
            },
        ],
        &readable,
    )
    .unwrap();
    let map = KbNodes {
        kb: MAP,
        ty: &ty,
        nodes,
    };
    let out = floor_model(&map, &[], &r, Audience::Editor).unwrap();
    valid(&serde_json::to_value(&out.0).unwrap()).unwrap();
    out
}

fn model(nodes: &[Node]) -> FloorModel {
    let (m, notes) = model_with(nodes, &[]);
    assert!(notes.is_empty(), "{notes:?}");
    m
}

fn e(node: &str, port: Option<&str>) -> PortEnd {
    PortEnd {
        node: node.into(),
        port: port.map(str::to_string),
    }
}

fn link(a: (&str, &str), b: (&str, Option<&str>), by: &[&str]) -> PortLink {
    PortLink {
        a: e(a.0, Some(a.1)),
        b: e(b.0, b.1),
        stated_by: by.iter().map(|s| s.to_string()).collect(),
        // Every row here is a plain port, so inferred physical: a link is
        // physical when both its ends name a row, else unspecified.
        kind: if b.1.is_some() {
            LinkKind::Physical
        } else {
            LinkKind::Unspecified
        },
        sources: Vec::new(),
    }
}

#[test]
fn an_empty_peer_port_is_completed_by_the_peers_one_row_naming_it_back() {
    let m = model(&[
        bx("a", &[("p", &["b"], ""), ("other", &[], "")]),
        // `y` names `a` at another port: no candidate for `a:p`.
        bx("b", &[("x", &["a"], ""), ("y", &["a"], "other")]),
    ]);
    assert_eq!(
        m.port_links,
        [
            link(("a", "other"), ("b", Some("y")), &["b"]),
            link(("a", "p"), ("b", Some("x")), &["a", "b"]),
        ]
    );
    assert!(m.port_conflicts.is_empty(), "an empty peer is no conflict");
    assert_eq!(m.port_rows(), 4);
}

#[test]
fn more_than_one_row_that_could_answer_is_never_guessed() {
    let m = model(&[
        bx("a", &[("p", &["b"], "")]),
        bx("b", &[("x", &["a"], ""), ("y", &["a"], "")]),
    ]);
    // `a:p` stays one-sided; each of `b`'s rows completes on `a`'s one row
    // naming `b`, and none of them is merged into `a`'s statement.
    assert_eq!(
        m.port_links,
        [
            link(("a", "p"), ("b", None), &["a"]),
            link(("a", "p"), ("b", Some("x")), &["b"]),
            link(("a", "p"), ("b", Some("y")), &["b"]),
        ]
    );
    assert!(m.port_conflicts.is_empty());
}

#[test]
fn a_conflict_is_two_ends_that_disagree_and_neither_claim_is_drawn() {
    let m = model(&[
        bx(
            "a",
            &[
                ("p1", &["b"], "q1"),
                ("p2", &["b"], "q2"),
                ("p3", &["d"], "s"),
                ("p4", &["b"], "q4"),
                ("p5", &["c"], "zz"),
                ("p9", &[], ""),
            ],
        ),
        bx(
            "b",
            &[
                // Names another node: a conflict.
                ("q1", &["c"], "r1"),
                // Names `a` alone, at another port: a conflict.
                ("q2", &["a"], "p9"),
                // Names nothing: unspecified.
                ("q4", &[], ""),
            ],
        ),
        // `c` has no row `zz`: a partial table, one-sided.
        bx("c", &[("r1", &[], "")]),
        // A shared port listing `a` among several: no conflict.
        bx("d", &[("s", &["a", "e"], "")]),
        bx("e", &[("t", &["d"], "s")]),
    ]);
    assert_eq!(
        m.port_conflicts,
        [
            PortConflict {
                node: "b".into(),
                port: "q1".into(),
                claims: vec![
                    link(("a", "p1"), ("b", Some("q1")), &["a"]),
                    link(("b", "q1"), ("c", Some("r1")), &["b"]),
                ],
                reason: None,
            },
            PortConflict {
                node: "b".into(),
                port: "q2".into(),
                claims: vec![
                    link(("a", "p2"), ("b", Some("q2")), &["a"]),
                    link(("a", "p9"), ("b", Some("q2")), &["b"]),
                ],
                reason: None,
            },
        ]
    );
    assert_eq!(
        m.port_links,
        [
            link(("a", "p3"), ("d", Some("s")), &["a", "d"]),
            link(("a", "p4"), ("b", Some("q4")), &["a"]),
            // `c` has no row `zz`, so that end's type is unknown.
            PortLink {
                kind: LinkKind::Unspecified,
                ..link(("a", "p5"), ("c", Some("zz")), &["a"])
            },
            link(("d", "s"), ("e", Some("t")), &["d", "e"]),
        ],
        "no claim of a conflict is drawn; every near miss is"
    );
}

#[test]
fn a_peer_the_reader_cannot_read_hides_and_is_never_named() {
    let hidden = |id: &str| format!("[[id:{id}?kb={SECRET}][s]]");
    let body = format!(
        "#+NAME: ports\n| port | peer | peer_port | vlan |\n|---+---+---+---|\n\
         | p | {} [[id:b][b]] | q | {} |\n",
        hidden("box:secret"),
        hidden("net:secret"),
    );
    let nodes = [n("a", "box", &[], &body), bx("b", &[("q", &["a"], "p")])];
    let secret = [
        n("box:secret", "box", &[], ""),
        n("net:secret", "net", &[], ""),
    ];
    let (with, _) = model_with(&nodes, &secret);
    let (without, _) = model_with(&nodes, &[]);
    assert!(with.some_hidden);
    let row = &with.ports["a"][0];
    assert_eq!(row.peer, ["b"], "the readable peer stays");
    assert!(row.attrs.is_empty(), "a hidden vlan is no attribute");
    assert!(!serde_json::to_string(&with).unwrap().contains("secret"));
    assert_eq!(
        serde_json::to_value(&with).unwrap(),
        serde_json::to_value(&without).unwrap(),
        "no existence oracle"
    );
    assert_eq!(
        with.port_links,
        [link(("a", "p"), ("b", Some("q")), &["a", "b"])]
    );
}

#[test]
fn a_dangling_or_off_map_peer_is_not_named_and_hides_nothing() {
    let m = model(&[
        bx("a", &[("p", &["gone", "memo:1"], "q")]),
        n("memo:1", "memo", &[], ""),
    ]);
    assert!(!m.some_hidden, "nothing unreadable");
    assert!(m.ports["a"][0].peer.is_empty());
    assert!(
        m.port_links.is_empty(),
        "a link to no model node is not drawn"
    );
}

#[test]
fn link_columns_are_ids_text_columns_are_text_and_empty_cells_are_absent() {
    let body = "#+NAME: ports\n| port | peer | vlan | lag | colour |\n|---+---+---+---+---|\n\
                | p | | [[id:net:1][1]] [[id:net:2][2]] | ae0 | [[id:net:1][1]] |\n| ae0 | | | | |\n";
    let m = model(&[
        n("a", "box", &[], body),
        n("net:1", "net", &[], ""),
        n("net:2", "net", &[], ""),
    ]);
    let rows = &m.ports["a"];
    assert_eq!(
        rows[0].attrs["vlan"],
        PortAttr::Ids(vec!["net:1".into(), "net:2".into()])
    );
    assert_eq!(rows[0].attrs["lag"], PortAttr::Text("ae0".into()));
    // A column the schema does not declare is free text, as written.
    assert_eq!(
        rows[0].attrs["colour"],
        PortAttr::Text("[[id:net:1][1]]".into())
    );
    assert_eq!(rows[1].port, "ae0");
    assert!(rows[1].attrs.is_empty() && rows[1].peer.is_empty() && rows[1].peer_port.is_none());
}

#[test]
fn the_port_fields_come_out_in_one_order_whatever_order_the_nodes_are_given() {
    let nodes = vec![
        bx("a", &[("p", &["b", "c"], ""), ("r", &["c"], "x")]),
        bx("b", &[("q", &["a"], "")]),
        bx("c", &[("x", &["a"], "r"), ("y", &["a"], "")]),
    ];
    let forward = serde_json::to_string(&model(&nodes)).unwrap();
    let mut rev = nodes.clone();
    rev.reverse();
    assert_eq!(forward, serde_json::to_string(&model(&rev)).unwrap());
    assert_eq!(forward, serde_json::to_string(&model(&nodes)).unwrap());
    let m = model(&nodes);
    assert!(
        m.port_links.windows(2).all(|w| w[0] < w[1]),
        "sorted, no duplicate"
    );
    assert!(m
        .port_links
        .iter()
        .all(|l| l.stated_by.windows(2).all(|w| w[0] < w[1])));
}

#[test]
fn a_ports_declaration_without_its_table_schema_or_two_tables_is_a_note() {
    let two = "#+NAME: ports\n| port |\n|---|\n| a |\n\n#+NAME: ports\n| port |\n|---|\n| b |\n";
    let (m, notes) = model_with(
        &[
            n(
                "x",
                "bare",
                &[],
                "#+NAME: nics\n| port |\n|---|\n| eth0 |\n",
            ),
            n("y", "box", &[], two),
            // A box with no table yet: normal, silent.
            n("z", "box", &[], "No table."),
        ],
        &[],
    );
    let subjects: Vec<&str> = notes.iter().map(|n| n.subject.as_str()).collect();
    assert_eq!(subjects, ["x", "y"], "{notes:?}");
    assert!(m.ports.is_empty());
    let json = serde_json::to_value(&m).unwrap();
    for k in ["ports", "port_links", "port_conflicts"] {
        assert!(json.get(k).is_none(), "{k} absent when empty");
    }
}
