//! E7's types and kinds: the vocabulary round-trips, a link's kind is a
//! symmetric function of its ends over every pair, and inference never
//! guesses where `parent` leaves a doubt.

use super::{link_kind, resolve_types, IfType, LinkKind, TypeInput};

fn row<'a>(
    port: &'a str,
    stated: Option<&'a str>,
    parent: Option<&'a str>,
    lag: Option<&'a str>,
) -> TypeInput<'a> {
    TypeInput {
        port,
        stated,
        parent,
        lag,
    }
}

#[test]
fn every_type_round_trips_through_its_name_in_any_case() {
    for t in IfType::ALL {
        assert_eq!(IfType::parse(t.name()), Some(t));
        assert_eq!(
            IfType::parse(&format!("  {}  ", t.name().to_uppercase())),
            Some(t)
        );
        assert_eq!(serde_json::to_value(t).unwrap(), t.name());
    }
    for near in ["phys", "ethernet", "", "lag2", "v1rtual"] {
        assert_eq!(IfType::parse(near), None, "{near:?}");
    }
}

#[test]
fn a_kind_is_symmetric_and_logical_wins_over_every_pair() {
    let mut ends: Vec<Option<IfType>> = IfType::ALL.into_iter().map(Some).collect();
    ends.push(None);
    for &a in &ends {
        for &b in &ends {
            let k = link_kind(a, b);
            assert_eq!(k, link_kind(b, a), "{a:?} {b:?}");
            let logical = [a, b].iter().any(|t| t.is_some_and(|t| !t.carries_cable()));
            let cabled = [a, b].iter().all(|t| t.is_some_and(IfType::carries_cable));
            let want = if logical {
                LinkKind::Logical
            } else if cabled {
                LinkKind::Physical
            } else {
                LinkKind::Unspecified
            };
            assert_eq!(k, want, "{a:?} {b:?}");
        }
    }
}

#[test]
fn a_parent_at_either_end_leaves_the_type_unspecified() {
    // The estate's shapes: a bridge over its NIC, a hardware switch group
    // with members, a port carrying a subinterface, a bond, a plain port.
    let rows = [
        row("eno1", None, None, None),
        row("vmbr0", None, Some("eno1"), None),
        row("internal", None, None, None),
        row("port2", None, Some("internal"), None),
        row("port1", None, None, None),
        row("port1.10", None, Some("port1"), None),
        row("bond0", None, None, None),
        row("eno2", None, None, Some("bond0")),
        row("wan1", None, None, None),
    ];
    let (t, unknown) = resolve_types(&rows, None);
    assert!(unknown.is_empty());
    let p = Some(IfType::Physical);
    assert_eq!(
        t,
        vec![None, None, None, None, None, None, Some(IfType::Lag), p, p],
        "eno1 is vmbr0's parent, internal is port2's, port1 is port1.10's"
    );
}

#[test]
fn a_stated_type_wins_and_an_unknown_one_is_named_and_unspecified() {
    let rows = [
        row("port1", Some("physical"), None, None),
        row("port1.10", Some("vlan"), Some("port1"), None),
        row("ap1", Some("virtual"), None, None),
        row("tun0", Some("tunnel-ish"), None, None),
        row("x", Some("  "), None, None),
    ];
    let (t, unknown) = resolve_types(&rows, None);
    assert_eq!(
        t,
        vec![
            Some(IfType::Physical),
            Some(IfType::Vlan),
            Some(IfType::Virtual),
            None,
            Some(IfType::Physical)
        ]
    );
    assert_eq!(
        unknown,
        vec![3],
        "only a non-empty unknown value is an error"
    );
}

#[test]
fn a_kinds_declared_default_stands_for_every_row_that_states_none() {
    let rows = [
        row("net0", None, None, None),
        row("net1", None, Some("net0"), None),
        row("mgmt", Some("mgmt"), None, None),
    ];
    let (t, _) = resolve_types(&rows, Some(IfType::Virtual));
    assert_eq!(
        t,
        vec![
            Some(IfType::Virtual),
            Some(IfType::Virtual),
            Some(IfType::Mgmt)
        ]
    );
}
