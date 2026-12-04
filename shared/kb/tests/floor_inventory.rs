//! The inventory estate (ADR-121 Amendment 1, ADR-122 Amendment 2):
//! `floor_model/1` for a map that holds a whole invented inventory, with
//! containment as placement at every depth. The oracle below is written by
//! hand from `tests/fixtures/floor-inventory`, never from `floor_model`'s
//! output.

use std::path::{Path, PathBuf};

use mae_kb::resolve::{declaration_in, Resolver, ResolverKb};
use mae_kb::types::{floor_model, Audience, FloorModel, KbNodes};
use mae_kb::{KnowledgeBase, Node};

const MAP: &str = "1a7e0000-0000-4000-8000-000000000001";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/floor-inventory")
}

struct Kb {
    id: String,
    ty: mae_kbtypes::KbType,
    nodes: Vec<Node>,
}

fn load() -> Kb {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("map"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "org"))
        .collect();
    files.sort();
    let mut ty = None;
    let mut nodes = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        if text.contains(":KIND: kb-type") {
            let r = mae_kbtypes::read(&text);
            assert!(r.errors.is_empty(), "{}: {:?}", f.display(), r.errors);
            ty = Some(r.ty);
        } else {
            nodes.extend(mae_kb::org_ingest::parse_file(&text).nodes);
        }
    }
    let id = declaration_in(&nodes)
        .unwrap()
        .expect("the KB declares itself")
        .kb_id;
    assert_eq!(id, MAP);
    Kb {
        id,
        ty: ty.expect("the map type"),
        nodes,
    }
}

fn model(audience: Audience) -> FloorModel {
    let k = load();
    let mut mem = KnowledgeBase::new();
    for n in &k.nodes {
        mem.insert(n.clone());
    }
    let readable = |_: &str| true;
    let r = Resolver::new(
        vec![ResolverKb {
            name: k.id.clone(),
            kb_id: Some(k.id.clone()),
            nodes: &mem,
        }],
        &readable,
    )
    .unwrap();
    let map = KbNodes {
        kb: &k.id,
        ty: &k.ty,
        nodes: &k.nodes,
    };
    let (m, notes) = floor_model(&map, &[], &r, audience).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    m
}

fn validate(v: &serde_json::Value) -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/verification/fixtures/floor-model/floor_model.schema.json");
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let url = "https://mae.invalid/schema/floor_model/1";
    let mut c = boon::Compiler::new();
    c.add_resource(url, schema).unwrap();
    let mut schemas = boon::Schemas::new();
    let ix = c.compile(url, &mut schemas).unwrap();
    schemas.validate(v, ix).map_err(|e| format!("{e:#}"))
}

const GOLDEN: &str = "expected/floor_model.json";

#[test]
fn the_inventory_model_is_its_golden_and_valid() {
    let got = serde_json::to_value(model(Audience::Editor)).unwrap();
    let want: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root().join(GOLDEN)).unwrap()).unwrap();
    assert!(
        got == want,
        "regenerate with `cargo test -p mae-kb --test floor_inventory write_inventory_golden -- --ignored` and read the diff"
    );
    validate(&want).unwrap();
}

/// Writes the golden. Run by hand; a reviewer reads the JSON diff.
#[test]
#[ignore]
fn write_inventory_golden() {
    let mut s = serde_json::to_string_pretty(&model(Audience::Editor)).unwrap();
    s.push('\n');
    std::fs::create_dir_all(root().join("expected")).unwrap();
    std::fs::write(root().join(GOLDEN), s).unwrap();
}

fn anchors(m: &FloorModel, id: &str) -> Vec<String> {
    m.anchors.get(id).cloned().unwrap_or_default()
}

/// Containment is placement at every depth, on one floor and across floors
/// (ADR-121 Amendment 1, E4). The near misses: feeding and stacking are not
/// placement, and the logical service is a region, never placed.
#[test]
fn containment_is_placement_at_every_depth() {
    let m = model(Audience::Editor);
    let one = |id: &str, parent: &str| assert_eq!(anchors(&m, id), [parent], "{id}");
    one("building:one", "site:north");
    one("area:office", "building:one");
    one("room:orion", "area:office");
    one("desk:3", "room:open-plan");
    one("rack:l4", "room:lab");
    one("ups:l1", "rack:l1");
    one("dev:s1-1", "rack:s1");
    one("dev:nas-1", "room:lab");
    one("sw:s1", "rack:s1");
    one("ap:orion", "room:orion");
    one("fw:edge", "rack:s1");
    one("hv:s1-1", "dev:s1-1");
    one("vm:db-1", "hv:s1-1");
    one("inst:web-b", "vm:web-2");
    one("app:build-agent", "os:l2-1");
    let mut bench = anchors(&m, "dev:bench-1");
    bench.sort();
    assert_eq!(
        bench,
        ["rack:l3", "room:lab"],
        "two targets are both listed"
    );
    assert!(anchors(&m, "site:north").is_empty());
    assert!(anchors(&m, "dev:laptop-1").is_empty());
    assert!(!m.anchors.contains_key("svc:web"));
    let web = m
        .regions
        .iter()
        .find(|r| r.id == "svc:web")
        .expect("a region");
    assert_eq!(web.members, ["inst:web-a", "inst:web-b"]);
}

// ---- port tables (ADR-121 Amendment 1, E1–E3): every seeded case in the
// README, each with its near miss, written from the org files ----

use mae_kb::types::{PortAttr, PortConflict, PortEnd, PortLink, PortRow};

fn end(node: &str, port: Option<&str>) -> PortEnd {
    PortEnd {
        node: node.into(),
        port: port.map(str::to_string),
    }
}

fn link(a: (&str, &str), b: (&str, &str), by: &[&str]) -> PortLink {
    PortLink {
        a: end(a.0, Some(a.1)),
        b: end(b.0, Some(b.1)),
        stated_by: by.iter().map(|s| s.to_string()).collect(),
    }
}

/// The links with an end at `node`'s `port`.
fn links_at<'a>(m: &'a FloorModel, node: &str, port: &str) -> Vec<&'a PortLink> {
    let at = end(node, Some(port));
    m.port_links
        .iter()
        .filter(|l| l.a == at || l.b == at)
        .collect()
}

fn row<'a>(m: &'a FloorModel, node: &str, port: &str) -> &'a PortRow {
    m.ports[node]
        .iter()
        .find(|r| r.port == port)
        .unwrap_or_else(|| panic!("{node} {port}"))
}

fn text(r: &PortRow, col: &str) -> Option<String> {
    match r.attrs.get(col) {
        Some(PortAttr::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

/// `sw:s2` `ge-4` names `dev:l2-1` `eno1`, whose row names `sw:l1` `ge-1`:
/// the two tables disagree about `dev:l2-1` `eno1`, so every claim touching
/// it is listed and none is drawn. The near miss, `sw:l1` `ge-1` and
/// `dev:l2-1` `eno1` naming each other, raises no conflict of its own (and,
/// touching the contested port, is one of its claims, not a picked winner);
/// `fw:edge` `port3` and `sw:l1` `ge-24`, the same shape elsewhere, is drawn.
#[test]
fn a_port_conflict_is_listed_and_never_drawn() {
    let m = model(Audience::Editor);
    assert_eq!(
        m.port_conflicts,
        [PortConflict {
            node: "dev:l2-1".into(),
            port: "eno1".into(),
            claims: vec![
                link(
                    ("dev:l2-1", "eno1"),
                    ("sw:l1", "ge-1"),
                    &["dev:l2-1", "sw:l1"]
                ),
                link(("dev:l2-1", "eno1"), ("sw:s2", "ge-4"), &["sw:s2"]),
            ],
        }],
        "the only conflict in the estate"
    );
    assert!(links_at(&m, "dev:l2-1", "eno1").is_empty());
    assert!(links_at(&m, "sw:s2", "ge-4").is_empty());
    assert!(links_at(&m, "sw:l1", "ge-1").is_empty());
    assert_eq!(
        links_at(&m, "fw:edge", "port3"),
        [&link(
            ("fw:edge", "port3"),
            ("sw:l1", "ge-24"),
            &["fw:edge", "sw:l1"]
        )]
    );
}

/// `sw:s2` `ge-3` names `dev:s2-1` `eno2`, whose row has no peer: one side
/// states it, and an empty peer is no conflict. Near miss: `sw:s2` `ge-1`
/// and `dev:s2-1` `eno1`, stated by both.
#[test]
fn a_one_sided_connection_is_drawn_with_its_one_side() {
    let m = model(Audience::Editor);
    assert_eq!(
        links_at(&m, "dev:s2-1", "eno2"),
        [&link(("dev:s2-1", "eno2"), ("sw:s2", "ge-3"), &["sw:s2"])]
    );
    assert!(row(&m, "dev:s2-1", "eno2").peer.is_empty());
    assert_eq!(
        links_at(&m, "dev:s2-1", "eno1"),
        [&link(
            ("dev:s2-1", "eno1"),
            ("sw:s2", "ge-1"),
            &["dev:s2-1", "sw:s2"]
        )]
    );
    // A one-sided row whose far table lists nothing: `dev:nas-1` `eth0`.
    assert_eq!(
        links_at(&m, "dev:nas-1", "eth0"),
        [&link(
            ("dev:nas-1", "eth0"),
            ("sw:l1", "ge-2"),
            &["dev:nas-1"]
        )]
    );
}

/// `dev:s1-1` `vmbr0` lists two VMs and no `peer_port`; each VM's `net0`
/// names it back: two links, each confirmed. Near miss: `ap:orion` `wlan0`
/// and the laptop's `wifi` name each other with no port: one link, both
/// ports completed from the one row naming the other back.
#[test]
fn a_shared_port_is_a_link_per_peer() {
    let m = model(Audience::Editor);
    let vmbr0 = row(&m, "dev:s1-1", "vmbr0");
    assert_eq!(vmbr0.peer, ["vm:web-1", "vm:db-1"], "as written");
    assert_eq!(vmbr0.peer_port, None);
    assert_eq!(
        links_at(&m, "dev:s1-1", "vmbr0"),
        [
            &link(
                ("dev:s1-1", "vmbr0"),
                ("vm:db-1", "net0"),
                &["dev:s1-1", "vm:db-1"]
            ),
            &link(
                ("dev:s1-1", "vmbr0"),
                ("vm:web-1", "net0"),
                &["dev:s1-1", "vm:web-1"]
            ),
        ]
    );
    assert_eq!(
        links_at(&m, "ap:orion", "wlan0"),
        [&link(
            ("ap:orion", "wlan0"),
            ("dev:laptop-1", "wifi"),
            &["ap:orion", "dev:laptop-1"]
        )]
    );
}

/// `dev:s1-2` `eno1` and `eno2` are in `bond0`, which has no peer and is in
/// no link. Near miss: `sw:s1`/`sw:s2` `ge-7`/`ge-8` in `ae1`, each member a
/// confirmed link, and `ae1` itself in none.
#[test]
fn a_bond_is_its_members_lag_and_carries_no_link_itself() {
    let m = model(Audience::Editor);
    for p in ["eno1", "eno2"] {
        assert_eq!(
            text(row(&m, "dev:s1-2", p), "lag").as_deref(),
            Some("bond0")
        );
    }
    let bond = row(&m, "dev:s1-2", "bond0");
    assert!(bond.peer.is_empty() && !bond.attrs.contains_key("lag"));
    assert_eq!(text(bond, "ip").as_deref(), Some("192.0.2.12"));
    assert!(links_at(&m, "dev:s1-2", "bond0").is_empty());
    for p in ["ge-7", "ge-8"] {
        assert_eq!(text(row(&m, "sw:s1", p), "lag").as_deref(), Some("ae1"));
        assert_eq!(
            links_at(&m, "sw:s1", p),
            [&link(("sw:s1", p), ("sw:s2", p), &["sw:s1", "sw:s2"])]
        );
    }
    assert!(links_at(&m, "sw:s1", "ae1").is_empty() && links_at(&m, "sw:s2", "ae1").is_empty());
}

/// `fw:edge` `port1.10` sits on `port1`; `port2`, `port3` and `internal.30`
/// on `internal`. Near miss: `wan1`, a physical port with no parent, and
/// `internal` itself. Every row comes out, in table order.
#[test]
fn logical_interfaces_name_their_parent_row() {
    let m = model(Audience::Editor);
    let ports: Vec<&str> = m.ports["fw:edge"].iter().map(|r| r.port.as_str()).collect();
    assert_eq!(
        ports,
        [
            "wan1",
            "port1",
            "port1.10",
            "port1.20",
            "internal",
            "port2",
            "port3",
            "internal.30"
        ]
    );
    let parent = |p: &str| text(row(&m, "fw:edge", p), "parent");
    assert_eq!(parent("port1.10").as_deref(), Some("port1"));
    for p in ["port2", "port3", "internal.30"] {
        assert_eq!(parent(p).as_deref(), Some("internal"), "{p}");
    }
    assert_eq!(parent("wan1"), None);
    assert_eq!(parent("internal"), None);
    let sub = row(&m, "fw:edge", "internal.30");
    assert_eq!(sub.attrs["vlan"], PortAttr::Ids(vec!["vlan:30".into()]));
    assert_eq!(sub.attrs["subnet"], PortAttr::Ids(vec!["net:lab".into()]));
}

/// Link-typed cells are node ids, so a VLAN or a subnet lights the ports
/// naming it; a text column stays text.
#[test]
fn link_typed_cells_are_node_ids() {
    let m = model(Audience::Editor);
    let ge1 = row(&m, "sw:s1", "ge-1");
    assert_eq!(
        ge1.attrs["vlans"],
        PortAttr::Ids(vec!["vlan:10".into(), "vlan:20".into()])
    );
    assert_eq!(ge1.attrs["native"], PortAttr::Ids(vec!["vlan:10".into()]));
    assert_eq!(text(ge1, "mode").as_deref(), Some("trunk"));
    let ge5 = row(&m, "sw:s1", "ge-5");
    assert_eq!(text(ge5, "patch").as_deref(), Some("PP-1:12"));
    assert_eq!(text(ge5, "jack").as_deref(), Some("OR-01"));
    let wifi = row(&m, "dev:laptop-1", "wifi");
    assert_eq!(
        wifi.attrs["subnet"],
        PortAttr::Ids(vec!["net:office".into()])
    );
    assert_eq!(text(wifi, "ssid").as_deref(), Some("north-staff"));
}

/// Every id the port fields name is a model node (the view refuses a
/// dangling id), and the devices without a table are absent.
#[test]
fn every_port_id_is_a_model_node() {
    let m = model(Audience::Editor);
    let nodes: std::collections::BTreeSet<&str> = m.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut named: Vec<&str> = Vec::new();
    for (node, rows) in &m.ports {
        named.push(node);
        for r in rows {
            named.extend(r.peer.iter().map(String::as_str));
            for a in r.attrs.values() {
                if let PortAttr::Ids(ids) = a {
                    named.extend(ids.iter().map(String::as_str));
                }
            }
        }
    }
    let claims = m.port_conflicts.iter().flat_map(|c| &c.claims);
    for l in m.port_links.iter().chain(claims) {
        named.extend([l.a.node.as_str(), l.b.node.as_str()]);
        named.extend(l.stated_by.iter().map(String::as_str));
    }
    for id in named {
        assert!(nodes.contains(id), "{id} is not a model node");
    }
    assert!(!m.ports.contains_key("dev:screen-orion"), "no table");
    assert_eq!(
        m.ports["rt:lab"].len(),
        2,
        "a table with no peers still lists its rows"
    );
    assert!(!m.some_hidden);
}

/// Rack elevations (ADR-121 Amendment 2, E6), read by hand from the
/// fixture: each rack's height, every stated position, the one overlap and
/// the one item on two parents. The near misses: an unstated item, an item
/// in a room, and Us that touch without overlapping (U41 under U42).
#[test]
fn racks_are_elevations_with_their_positions_and_their_one_conflict() {
    use mae_kb::types::floor_model::{Position, PositionErrorReason};
    let m = model(Audience::Editor);
    let node = |id: &str| m.nodes.iter().find(|n| n.id == id).unwrap();
    let heights: Vec<(&str, u32)> = m
        .nodes
        .iter()
        .filter_map(|n| n.elevation.map(|e| (n.id.as_str(), e.units)))
        .collect();
    assert_eq!(
        heights,
        [
            ("rack:l1", 24),
            ("rack:l2", 24),
            ("rack:l3", 42),
            ("rack:l4", 42),
            ("rack:s1", 42),
            ("rack:s2", 42),
        ]
    );
    let u = |spans: &[[u32; 2]]| Some(Position::U { u: spans.to_vec() });
    for (id, want) in [
        ("sw:s1", u(&[[42, 42]])),
        ("fw:edge", u(&[[41, 41]])),
        ("dev:s1-1", u(&[[19, 20]])),
        ("dev:s1-2", u(&[[17, 18]])),
        ("ups:s1", u(&[[1, 2]])),
        ("sw:s2", u(&[[42, 42]])),
        ("dev:s2-1", u(&[[19, 20]])),
        ("dev:modem-s2", Some(Position::Shelf { u: vec![] })),
        ("dev:media-1", Some(Position::Shelf { u: vec![[9, 10]] })),
        ("dev:media-2", Some(Position::Shelf { u: vec![[9, 10]] })),
        ("sw:l1", u(&[[24, 24]])),
        ("ups:l1", u(&[[1, 2]])),
        ("rt:lab", u(&[[24, 24]])),
        ("dev:l2-1", u(&[[11, 12]])),
        ("dev:array-l4", u(&[[4, 5]])),
        ("ups:l4", u(&[[4, 5]])),
        (
            "dev:panels-l4",
            u(&[[14, 14], [22, 22], [25, 25], [28, 28]]),
        ),
        ("dev:tower-l4", Some(Position::FreeStanding)),
        ("dev:kvm-l4", None),
        ("dev:bench-1", None),
        ("dev:nas-1", None),
    ] {
        assert_eq!(node(id).position, want, "{id}");
    }
    let conflicts: Vec<(&str, [u32; 2], Vec<&str>)> = m
        .position_conflicts
        .iter()
        .map(|c| {
            (
                c.rack.as_str(),
                c.u,
                c.claims.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        conflicts,
        [("rack:l4", [4, 5], vec!["dev:array-l4", "ups:l4"])]
    );
    let errors: Vec<(&str, PositionErrorReason)> = m
        .position_errors
        .iter()
        .map(|e| (e.node.as_str(), e.reason))
        .collect();
    assert_eq!(
        errors,
        [("dev:bench-1", PositionErrorReason::NotInElevation)]
    );
}
