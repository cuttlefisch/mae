//! E10 over hand-built tables: a shared panel position and a shared cable
//! label are named, each beside the near miss that is not.

use std::collections::BTreeMap;

use super::super::iface::LinkKind;
use super::super::ports::{PortEnd, PortLink, PortRow, Tables};
use super::cabling;

fn end(node: &str, port: &str) -> PortEnd {
    PortEnd {
        node: node.into(),
        port: Some(port.into()),
    }
}

fn link(a: (&str, &str), b: (&str, &str)) -> PortLink {
    PortLink {
        a: end(a.0, a.1),
        b: end(b.0, b.1),
        stated_by: vec![a.0.into()],
        kind: LinkKind::Physical,
        sources: Vec::new(),
    }
}

/// A row on `panel` at `pp` (no panel: `""`), with a cable label.
fn row(port: &str, panel: &str, pp: Option<&str>, cable: Option<&str>) -> PortRow {
    let mut r = PortRow::new(port);
    r.panel = (!panel.is_empty()).then(|| panel.to_string());
    r.patch_port = pp.map(str::to_string);
    r.cable = cable.map(str::to_string);
    r
}

fn tables(rows: &[(&str, PortRow)]) -> Tables {
    let mut t: Tables = BTreeMap::new();
    for (n, r) in rows {
        t.entry(n.to_string()).or_default().push(r.clone());
    }
    t
}

#[test]
fn two_connections_through_one_position_share_it_and_one_connection_does_not() {
    let t = tables(&[
        ("sw", row("p1", "pp", Some("12"), None)),
        ("sw", row("p2", "pp", Some("12"), None)),
        ("a", row("eth0", "pp", Some("12"), None)), // the far end of p1, same position
        ("b", row("eth0", "", None, None)),
        ("sw", row("p3", "pp", Some("13"), None)),
        ("c", row("eth0", "pp", None, None)),
    ]);
    let links = [
        link(("a", "eth0"), ("sw", "p1")),
        link(("b", "eth0"), ("sw", "p2")),
        link(("c", "eth0"), ("sw", "p3")),
    ];
    let mut errors = Vec::new();
    let c = cabling(&t, &links, &mut errors);
    assert!(errors.is_empty());
    assert_eq!(c.shared.len(), 1, "{:?}", c.shared);
    assert_eq!(
        c.shared[&end("pp", "12")]
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [0, 1]
    );
    let uses: Vec<(Option<&str>, &str)> = c.panels["pp"]
        .iter()
        .map(|u| (u.patch_port.as_deref(), u.a.node.as_str()))
        .collect();
    // ordered by position, a position unknown first; p1's two ends naming
    // one position are one use
    assert_eq!(
        uses,
        [
            (None, "c"),
            (Some("12"), "a"),
            (Some("12"), "b"),
            (Some("13"), "c")
        ]
    );
}

#[test]
fn a_cable_label_must_be_one_connections_ends() {
    let t = tables(&[
        ("a", row("eth0", "", None, Some("C-1"))),
        ("sw", row("p1", "", None, Some("C-1"))), // the other end: fine
        ("b", row("eth0", "", None, Some("C-2"))),
        ("sw", row("p2", "", None, Some("C-2"))),
        ("d", row("eth9", "", None, Some("C-2"))), // a third row on another link
        ("e", row("eth0", "", None, Some("C-3"))), // one row: nothing to compare
    ]);
    let links = [
        link(("a", "eth0"), ("sw", "p1")),
        link(("b", "eth0"), ("sw", "p2")),
    ];
    let mut errors = Vec::new();
    cabling(&t, &links, &mut errors);
    let got: Vec<(&str, Option<&str>, &str, Option<&str>)> = errors
        .iter()
        .map(|e| {
            (
                e.node.as_str(),
                e.port.as_deref(),
                e.reason,
                e.value.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("b", Some("eth0"), "cable-shared", Some("C-2")),
            ("d", Some("eth9"), "cable-shared", Some("C-2")),
            ("sw", Some("p2"), "cable-shared", Some("C-2")),
        ],
        "no one link has all three, and none is picked"
    );
}

#[test]
fn a_port_named_twice_in_its_table_is_no_one_row() {
    let t = tables(&[
        ("sw", row("p1", "pp", Some("1"), None)),
        ("sw", row("p1", "pp", Some("2"), None)),
    ]);
    let mut errors = Vec::new();
    let c = cabling(&t, &[link(("sw", "p1"), ("x", "y"))], &mut errors);
    assert!(c.panels.is_empty(), "neither row is the link's end");
}
