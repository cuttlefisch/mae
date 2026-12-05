//! E12's duplicate addresses over hand-built tables, with the near misses:
//! another subnet, one interface's own rows, no subnet at all.

use std::collections::BTreeMap;

use super::super::ports::{PortAttr, PortEnd, PortRow, Tables};
use super::duplicates;

fn row(port: &str, ip: Option<&str>, subnet: Option<&str>, chain: &[(&str, &str)]) -> PortRow {
    let mut r = PortRow::new(port);
    if let Some(ip) = ip {
        r.attrs.insert("ip".into(), PortAttr::Text(ip.into()));
    }
    if let Some(s) = subnet {
        r.attrs
            .insert("subnet".into(), PortAttr::Ids(vec![s.into()]));
    }
    for (k, v) in chain {
        r.attrs.insert(k.to_string(), PortAttr::Text(v.to_string()));
    }
    r
}

fn end(node: &str, port: &str) -> PortEnd {
    PortEnd {
        node: node.into(),
        port: Some(port.into()),
    }
}

fn estate() -> Vec<(&'static str, PortRow)> {
    vec![
        ("h1", row("eno1", Some("192.0.2.10/24"), Some("net"), &[])),
        ("h2", row("eno1", Some("192.0.2.10"), Some("net"), &[])), // duplicate of h1
        ("h3", row("eno1", Some("192.0.2.10"), Some("other"), &[])), // another subnet
        ("h4", row("eno1", Some("192.0.2.10"), None, &[])),        // no subnet: not compared
        // one interface: a bridge over its NIC, both carrying the address
        ("h5", row("eno1", Some("192.0.2.20"), Some("net"), &[])),
        (
            "h5",
            row(
                "vmbr0",
                Some("192.0.2.20"),
                Some("net"),
                &[("parent", "eno1")],
            ),
        ),
        // a bond's members and the bond
        (
            "h6",
            row("eno1", Some("192.0.2.30"), Some("net"), &[("lag", "bond0")]),
        ),
        ("h6", row("bond0", Some("192.0.2.30"), Some("net"), &[])),
        // two unrelated rows of one node
        (
            "h7",
            row("eno1", Some("192.0.2.40, 192.0.2.41"), Some("net"), &[]),
        ),
        ("h7", row("eno2", Some("192.0.2.41"), Some("net"), &[])),
    ]
}

fn tables(rows: &[(&str, PortRow)]) -> Tables {
    let mut t: Tables = BTreeMap::new();
    for (n, r) in rows {
        t.entry(n.to_string()).or_default().push(r.clone());
    }
    t
}

#[test]
fn an_address_on_two_interfaces_in_one_subnet_is_listed_with_every_row() {
    let got: Vec<(String, String, Vec<PortEnd>)> = duplicates(&tables(&estate()))
        .into_iter()
        .map(|c| (c.subnet, c.ip, c.rows))
        .collect();
    assert_eq!(
        got,
        [
            (
                "net".into(),
                "192.0.2.10".into(),
                vec![end("h1", "eno1"), end("h2", "eno1")]
            ),
            (
                "net".into(),
                "192.0.2.41".into(),
                vec![end("h7", "eno1"), end("h7", "eno2")]
            ),
        ]
    );
}

#[test]
fn the_answer_does_not_depend_on_row_order() {
    let rows = estate();
    let want = duplicates(&tables(&rows));
    for k in 1..rows.len() {
        let mut turned = rows.clone();
        turned.rotate_left(k);
        turned.reverse();
        assert_eq!(duplicates(&tables(&turned)), want, "rotation {k}");
    }
}
