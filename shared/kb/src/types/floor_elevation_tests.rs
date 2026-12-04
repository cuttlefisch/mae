//! The rack elevation fields: the written grammar, then a small map with
//! every rule, each beside the near miss that must stay silent.

use super::super::tests::{decl, n, valid};
use super::super::{floor_model, Audience, FloorModel, KbNodes};
use super::{
    parse_position, parse_units, Elevation, Position, PositionConflict, PositionError,
    PositionErrorReason as R, MAX_UNITS,
};
use crate::resolve::{NodeSet, Resolver, ResolverKb};
use crate::Node;
use mae_kbtypes::KbType;

const MAP: &str = "0a7e5a11-0000-4000-8000-0000000000e1";

fn u(spans: &[[u32; 2]]) -> Position {
    Position::U { u: spans.to_vec() }
}

fn shelf(spans: &[[u32; 2]]) -> Position {
    Position::Shelf { u: spans.to_vec() }
}

#[test]
fn the_written_forms_read_as_sorted_spans_or_a_mount() {
    let ok: &[(&str, Position)] = &[
        ("U16-15", u(&[[15, 16]])),
        ("U15-16", u(&[[15, 16]])),
        ("u16 \u{2013} u15", u(&[[15, 16]])),
        ("16-U15", u(&[[15, 16]])),
        (
            "U28, 25, 22, 14",
            u(&[[14, 14], [22, 22], [25, 25], [28, 28]]),
        ),
        (" U7 ", u(&[[7, 7]])),
        ("U1-2, U4", u(&[[1, 2], [4, 4]])),
        ("shelf", shelf(&[])),
        (" Shelf ", shelf(&[])),
        ("shelf U17-15", shelf(&[[15, 17]])),
        ("SHELF  u15\u{2013}17", shelf(&[[15, 17]])),
        ("shelf 4", shelf(&[[4, 4]])),
        ("FREE-STANDING", Position::FreeStanding),
    ];
    for (text, want) in ok {
        assert_eq!(parse_position(text).as_ref(), Ok(want), "{text:?}");
    }
    let bad: &[(&str, R)] = &[
        ("", R::Unreadable),
        ("top", R::Unreadable),
        ("U", R::Unreadable),
        ("U5-", R::Unreadable),
        ("-3", R::Unreadable),
        ("U4,,5", R::Unreadable),
        ("U4,", R::Unreadable),
        ("U1-2-3", R::Unreadable),
        ("U4.5", R::Unreadable),
        ("U+4", R::Unreadable),
        ("U\u{0664}", R::Unreadable), // a non-ASCII digit
        ("U99999999999", R::Unreadable),
        ("free standing", R::Unreadable),
        ("shelf, U4", R::Unreadable),
        ("shelves", R::Unreadable),
        ("shelfU4", R::Unreadable),
        ("shelf U4, U8", R::Unreadable), // a shelf is one span
        ("shelf U", R::Unreadable),
        ("shelf U0", R::OutOfRange),
        ("U4 shelf", R::Unreadable),
        ("U0", R::OutOfRange),
        ("U0-2", R::OutOfRange),
        ("U7, 7-8", R::RepeatsU),
        ("U3-5, U5", R::RepeatsU),
        ("U4, U4", R::RepeatsU),
    ];
    for (text, want) in bad {
        assert_eq!(parse_position(text), Err(*want), "{text:?}");
    }
}

/// Any set of disjoint spans, written in any of the accepted styles and
/// orders, reads back as itself. Seeded, so a failure names its seed.
#[test]
fn any_disjoint_spans_written_any_way_read_back_as_themselves() {
    for seed in 1..=200u64 {
        let mut s = seed;
        let mut next = move |n: u64| {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        let mut spans = Vec::new();
        let mut at = 1 + next(3) as u32;
        for _ in 0..(1 + next(6)) {
            let len = next(4) as u32;
            spans.push([at, at + len]);
            at += len + 1 + next(3) as u32;
        }
        let mut written: Vec<String> = Vec::new();
        for &[a, b] in &spans {
            let (pa, pb) = (next(2) == 0, next(2) == 0);
            let w = |x: u32, prefixed: bool| {
                if prefixed {
                    format!("U{x}")
                } else {
                    x.to_string()
                }
            };
            let dash = ["-", "\u{2013}", " - "][next(3) as usize];
            written.push(match (a == b, next(2)) {
                (true, _) => w(a, pa),
                (false, 0) => format!("{}{dash}{}", w(b, pb), w(a, pa)),
                _ => format!("{}{dash}{}", w(a, pa), w(b, pb)),
            });
        }
        // shuffle the items
        for i in (1..written.len()).rev() {
            written.swap(i, next(i as u64 + 1) as usize);
        }
        let text = written.join(", ");
        assert_eq!(
            parse_position(&text),
            Ok(u(&spans)),
            "seed {seed}: {text:?}"
        );
    }
}

#[test]
fn a_height_is_a_whole_number_of_units_up_to_the_cap() {
    assert_eq!(parse_units("42"), Some(42));
    assert_eq!(parse_units(" 1 "), Some(1));
    assert_eq!(parse_units(&MAX_UNITS.to_string()), Some(MAX_UNITS));
    for bad in ["0", "101", "-4", "42U", "forty", "", "4.2", "9999999999999"] {
        assert_eq!(parse_units(bad), None, "{bad:?}");
    }
    // every standard rack height fits under the cap
    for h in [
        4, 6, 9, 12, 15, 18, 22, 24, 27, 32, 36, 42, 45, 47, 48, 52, 58,
    ] {
        assert_eq!(parse_units(&h.to_string()), Some(h));
    }
}

fn rack_type(default_units: Option<&str>) -> KbType {
    let default = default_units
        .map(|d| format!(":ELEVATION_UNITS: {d}\n"))
        .unwrap_or_default();
    let text = [
        format!(":PROPERTIES:\n:ID: type:racks\n:KIND: kb-type\n:TYPE_VERSION: 1\n:MAP: in\n:MAP_FACET: layer\n{default}:END:\n#+title: R\n"),
        "* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:FACET: ordered\n:END:\n\
         ** Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\n\
         ** Data link\n:PROPERTIES:\n:ID: layer:datalink\n:ORDER: 2\n:END:\n"
            .to_string(),
        decl("Kind", "room", ":FACET_LAYER: layer:physical\n"),
        decl(
            "Kind",
            "rack",
            ":FACET_LAYER: layer:physical\n:ELEVATION: RACK_U\n:ELEVATION_HEIGHT: RACK_UNITS\n",
        ),
        decl("Kind", "device", ":FACET_LAYER: layer:physical\n"),
        decl("Kind", "switch", ":FACET_LAYER: layer:datalink\n"),
        decl(
            "Relation",
            "installed-in",
            ":DOMAIN: rack device switch\n:RANGE: rack room\n:PLACEMENT: true\n",
        ),
    ]
    .concat();
    let r = mae_kbtypes::read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    r.ty
}

/// An item installed in `parent`, with `RACK_U` when `at` is given.
fn item(id: &str, kind: &str, parent: &str, at: Option<&str>) -> Node {
    let link = format!("[[id:{parent}][{parent}]]");
    let mut props = vec![("installed_in", link.as_str())];
    if let Some(at) = at {
        props.push(("RACK_U", at));
    }
    n(id, kind, &props, "")
}

fn model_of(ty: &KbType, nodes: &[Node], audience: Audience) -> FloorModel {
    let set = NodeSet::from_nodes(nodes);
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![ResolverKb {
            name: MAP.into(),
            kb_id: Some(MAP.into()),
            nodes: &set,
        }],
        &readable,
    )
    .unwrap();
    let map = KbNodes { kb: MAP, ty, nodes };
    let (m, notes) = floor_model(&map, &[], &r, audience).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    valid(&serde_json::to_value(&m).unwrap()).unwrap();
    m
}

fn estate() -> Vec<Node> {
    vec![
        n("room:1", "room", &[], ""),
        n("rack:a", "rack", &[], ""), // the declared default
        n("rack:b", "rack", &[("RACK_UNITS", "12")], ""),
        n("rack:bad", "rack", &[("RACK_UNITS", "forty")], ""),
        // a two-U overlap, written in two styles
        item("dev:array", "device", "rack:a", Some("U04-05")),
        item("dev:battery", "device", "rack:a", Some("5\u{2013}4")),
        // across floors: a switch on Data link and a server on Physical
        item("sw:core", "switch", "rack:a", Some("U12")),
        item("dev:server", "device", "rack:a", Some("U13-12")),
        // a partial three-way overlap in the small rack
        item("dev:x", "device", "rack:b", Some("U1-3")),
        item("dev:y", "device", "rack:b", Some("U2-4")),
        item("dev:z", "device", "rack:b", Some("U3")),
        // near misses: touching, not overlapping
        item("dev:above", "device", "rack:b", Some("U5-6")),
        // two items on one shelf share it; another shelf overlapping it does not
        item("dev:on-shelf-1", "device", "rack:b", Some("shelf U10-9")),
        item(
            "dev:on-shelf-2",
            "device",
            "rack:b",
            Some("Shelf U9\u{2013}10"),
        ),
        item("dev:low-shelf", "device", "rack:b", Some("shelf U8-7")),
        item("dev:other-shelf", "device", "rack:b", Some("shelf U11-10")),
        // a set on separate Us, and the mounts with no U
        item("dev:set", "device", "rack:a", Some("U28, 25, 22, 14")),
        item("dev:shelf", "device", "rack:a", Some("shelf")),
        item("dev:loose", "device", "rack:a", Some("Free-Standing")),
        item("dev:unstated", "device", "rack:a", None),
        // errors
        item("dev:tall", "device", "rack:a", Some("U43")),
        item("dev:big", "device", "rack:b", Some("U13")),
        item("dev:twice", "device", "rack:a", Some("U7, 7-8")),
        item("dev:junk", "device", "rack:a", Some("top")),
        item("dev:roomed", "device", "room:1", Some("U3")),
        item("dev:inbad", "device", "rack:bad", Some("U3")),
        // with no position, nothing to report anywhere
        item("dev:roomed-quiet", "device", "room:1", None),
        n("dev:floating", "device", &[("RACK_U", "U9")], ""),
    ]
}

#[test]
fn positions_and_heights_on_a_small_estate() {
    let m = model_of(&rack_type(Some("42")), &estate(), Audience::Editor);
    let pos = |id: &str| {
        m.nodes
            .iter()
            .find(|x| x.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .position
            .clone()
    };
    let height = |id: &str| m.nodes.iter().find(|x| x.id == id).unwrap().elevation;
    assert_eq!(height("rack:a"), Some(Elevation { units: 42 }));
    assert_eq!(height("rack:b"), Some(Elevation { units: 12 }));
    assert_eq!(height("rack:bad"), None, "no height is guessed");
    assert_eq!(height("room:1"), None);
    assert_eq!(height("dev:array"), None);

    assert_eq!(pos("dev:array"), Some(u(&[[4, 5]])));
    assert_eq!(
        pos("dev:battery"),
        Some(u(&[[4, 5]])),
        "a conflict keeps what it states"
    );
    assert_eq!(pos("sw:core"), Some(u(&[[12, 12]])));
    assert_eq!(
        pos("dev:set"),
        Some(u(&[[14, 14], [22, 22], [25, 25], [28, 28]]))
    );
    assert_eq!(pos("dev:shelf"), Some(shelf(&[])));
    assert_eq!(pos("dev:loose"), Some(Position::FreeStanding));
    for none in [
        "dev:unstated",
        "dev:tall",
        "dev:big",
        "dev:twice",
        "dev:junk",
        "dev:roomed",
        "dev:inbad",
        "dev:floating",
        "rack:a",
    ] {
        assert_eq!(pos(none), None, "{none}");
    }
}

#[test]
fn conflicts_and_errors_on_a_small_estate() {
    let m = model_of(&rack_type(Some("42")), &estate(), Audience::Editor);
    let c = |rack: &str, a: u32, b: u32, who: &[&str]| PositionConflict {
        rack: rack.into(),
        u: [a, b],
        claims: who.iter().map(|s| s.to_string()).collect(),
    };
    assert_eq!(
        m.position_conflicts,
        [
            c("rack:a", 4, 5, &["dev:array", "dev:battery"]),
            c("rack:a", 12, 12, &["dev:server", "sw:core"]),
            c("rack:b", 2, 2, &["dev:x", "dev:y"]),
            c("rack:b", 3, 3, &["dev:x", "dev:y", "dev:z"]),
            c(
                "rack:b",
                10,
                10,
                &["dev:on-shelf-1", "dev:on-shelf-2", "dev:other-shelf"]
            ),
        ]
    );

    let e = |node: &str, reason| PositionError {
        node: node.into(),
        reason,
    };
    assert_eq!(
        m.position_errors,
        [
            e("dev:big", R::OutOfRange),
            e("dev:floating", R::NotInElevation),
            e("dev:inbad", R::NotInElevation),
            e("dev:junk", R::Unreadable),
            e("dev:roomed", R::NotInElevation),
            e("dev:tall", R::OutOfRange),
            e("dev:twice", R::RepeatsU),
            e("rack:bad", R::UnreadableHeight),
        ]
    );
}

#[test]
fn the_wire_form_is_the_one_the_view_reads() {
    let m = model_of(&rack_type(Some("42")), &estate(), Audience::Editor);
    let v = serde_json::to_value(&m).unwrap();
    let node = |id: &str| {
        v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        node("dev:array")["position"],
        serde_json::json!({"mount": "u", "u": [[4, 5]]})
    );
    assert_eq!(
        node("dev:shelf")["position"],
        serde_json::json!({"mount": "shelf"})
    );
    assert_eq!(
        node("dev:on-shelf-1")["position"],
        serde_json::json!({"mount": "shelf", "u": [[9, 10]]})
    );
    assert_eq!(
        node("dev:loose")["position"],
        serde_json::json!({"mount": "free-standing"})
    );
    assert_eq!(
        node("rack:b")["elevation"],
        serde_json::json!({"units": 12})
    );
    assert!(node("dev:unstated").get("position").is_none());
    assert!(node("dev:unstated").get("elevation").is_none());
    assert_eq!(
        v["position_conflicts"][0],
        serde_json::json!({"in": "rack:a", "u": [4, 5], "claims": ["dev:array", "dev:battery"]})
    );
    assert_eq!(
        v["position_errors"][0],
        serde_json::json!({"node": "dev:big", "reason": "out-of-range"})
    );
}

#[test]
fn a_rack_with_no_height_and_no_default_is_reported_and_draws_no_elevation() {
    let nodes = [
        n("rack:a", "rack", &[], ""),
        n("rack:b", "rack", &[("RACK_UNITS", "24")], ""),
        item("dev:1", "device", "rack:a", Some("U3")),
        item("dev:2", "device", "rack:b", Some("U3")),
    ];
    let m = model_of(&rack_type(None), &nodes, Audience::Editor);
    let get = |id: &str| m.nodes.iter().find(|x| x.id == id).unwrap();
    assert_eq!(get("rack:a").elevation, None);
    assert_eq!(get("rack:b").elevation, Some(Elevation { units: 24 }));
    assert_eq!(get("dev:2").position, Some(u(&[[3, 3]])));
    assert_eq!(
        m.position_errors,
        [
            PositionError {
                node: "dev:1".into(),
                reason: R::NotInElevation
            },
            PositionError {
                node: "rack:a".into(),
                reason: R::NoHeight
            },
        ]
    );
    // an unreadable declared default is no default either
    let m = model_of(&rack_type(Some("tall")), &nodes[..1], Audience::Editor);
    assert_eq!(
        m.position_errors,
        [PositionError {
            node: "rack:a".into(),
            reason: R::UnreadableHeight
        }]
    );
}

#[test]
fn an_item_the_reader_cannot_see_is_never_named_in_a_conflict() {
    let mut nodes = vec![
        n("rack:a", "rack", &[], ""),
        item("dev:seen", "device", "rack:a", Some("U4")),
    ];
    let mut hidden = item("dev:proposed", "device", "rack:a", Some("U4"));
    hidden
        .properties
        .insert("proposal".into(), "proposed".into());
    nodes.push(hidden);
    let published = model_of(&rack_type(Some("42")), &nodes, Audience::Published);
    assert!(published.position_conflicts.is_empty());
    assert!(published.nodes.iter().all(|x| x.id != "dev:proposed"));
    // the editor sees both, and the conflict
    let editor = model_of(&rack_type(Some("42")), &nodes, Audience::Editor);
    assert_eq!(editor.position_conflicts.len(), 1);
}

#[test]
fn a_map_without_elevations_has_none_of_the_fields() {
    let ty = rack_type(Some("42"));
    let nodes = [
        n("room:1", "room", &[], ""),
        item("dev:1", "device", "room:1", None),
    ];
    let v = serde_json::to_value(model_of(&ty, &nodes, Audience::Editor)).unwrap();
    for key in ["position_conflicts", "position_errors"] {
        assert!(v.get(key).is_none(), "{key}");
    }
    for node in v["nodes"].as_array().unwrap() {
        assert!(node.get("position").is_none() && node.get("elevation").is_none());
    }
}

#[test]
fn items_on_one_shelf_share_its_us_and_anything_else_there_conflicts() {
    let ty = rack_type(Some("42"));
    let base = [
        n("rack:a", "rack", &[], ""),
        item("dev:1", "device", "rack:a", Some("shelf U17-15")),
        item("dev:2", "device", "rack:a", Some("shelf U15-17")),
        item("dev:3", "device", "rack:a", Some("shelf u17\u{2013}u15")),
        // a bare shelf takes no U, whatever else is there
        item("dev:bare", "device", "rack:a", Some("shelf")),
        // just above and just below: no conflict
        item("dev:over", "device", "rack:a", Some("U18")),
        item("dev:under", "device", "rack:a", Some("shelf U14")),
    ];
    let m = model_of(&ty, &base, Audience::Editor);
    assert!(
        m.position_conflicts.is_empty(),
        "{:?}",
        m.position_conflicts
    );
    assert!(m.position_errors.is_empty(), "{:?}", m.position_errors);
    // an item on plain Us inside the shelf conflicts with every item on it
    let mut with = base.to_vec();
    with.push(item("dev:in", "device", "rack:a", Some("U16")));
    let m = model_of(&ty, &with, Audience::Editor);
    assert_eq!(
        m.position_conflicts,
        [PositionConflict {
            rack: "rack:a".into(),
            u: [16, 16],
            claims: ["dev:1", "dev:2", "dev:3", "dev:in"]
                .map(String::from)
                .to_vec(),
        }]
    );
    // a shelf out of the rack is out of range, as any position is
    let small = [
        n("rack:s", "rack", &[("RACK_UNITS", "12")], ""),
        item("dev:high", "device", "rack:s", Some("shelf U13-12")),
    ];
    let m = model_of(&ty, &small, Audience::Editor);
    assert_eq!(
        m.position_errors,
        [PositionError {
            node: "dev:high".into(),
            reason: R::OutOfRange
        }]
    );
}
