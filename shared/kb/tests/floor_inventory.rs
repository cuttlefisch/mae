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

/// Every `.org` file under `dir`, at any depth, in path order: the map is
/// one file per node, in a directory per floor (seed form, `org-literal-v1`).
fn org_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(org_files(&p));
        } else if p.extension().is_some_and(|x| x == "org") {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn load() -> Kb {
    let files = org_files(&root().join("map"));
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

use mae_kb::types::{LinkKind, PortAttr, PortConflict, PortEnd, PortLink, PortRow};

fn end(node: &str, port: Option<&str>) -> PortEnd {
    PortEnd {
        node: node.into(),
        port: port.map(str::to_string),
    }
}

/// A link between two plain ports: both inferred physical (E7).
fn link(a: (&str, &str), b: (&str, &str), by: &[&str]) -> PortLink {
    PortLink {
        a: end(a.0, Some(a.1)),
        b: end(b.0, Some(b.1)),
        stated_by: by.iter().map(|s| s.to_string()).collect(),
        kind: LinkKind::Physical,
        sources: Vec::new(),
    }
}

/// The same link with another kind: an end named as a parent, or having
/// one, is unspecified until typed; a VM's NIC is virtual, so logical.
fn kinded(mut l: PortLink, kind: LinkKind) -> PortLink {
    l.kind = kind;
    l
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
    let disagreements: Vec<PortConflict> = m
        .port_conflicts
        .iter()
        .filter(|c| c.reason.is_none())
        .cloned()
        .collect();
    assert_eq!(
        disagreements,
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
            reason: None,
        }],
        "the only disagreement in the estate (the combo pair is its own test)"
    );
    assert!(links_at(&m, "dev:l2-1", "eno1").is_empty());
    assert!(links_at(&m, "sw:s2", "ge-4").is_empty());
    assert!(links_at(&m, "sw:l1", "ge-1").is_empty());
    assert_eq!(
        links_at(&m, "fw:edge", "port3"),
        [&kinded(
            link(
                ("fw:edge", "port3"),
                ("sw:l1", "ge-24"),
                &["fw:edge", "sw:l1"]
            ),
            LinkKind::Unspecified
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
        [&kinded(
            link(
                ("dev:s2-1", "eno1"),
                ("sw:s2", "ge-1"),
                &["dev:s2-1", "sw:s2"]
            ),
            LinkKind::Unspecified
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
            &kinded(
                link(
                    ("dev:s1-1", "vmbr0"),
                    ("vm:db-1", "net0"),
                    &["dev:s1-1", "vm:db-1"]
                ),
                LinkKind::Logical
            ),
            &kinded(
                link(
                    ("dev:s1-1", "vmbr0"),
                    ("vm:web-1", "net0"),
                    &["dev:s1-1", "vm:web-1"]
                ),
                LinkKind::Logical
            ),
        ]
    );
    assert_eq!(
        links_at(&m, "ap:orion", "wlan0"),
        // `wlan0` sits on `eth0` (its `parent`), so it is unspecified until typed.
        [&kinded(
            link(
                ("ap:orion", "wlan0"),
                ("dev:laptop-1", "wifi"),
                &["ap:orion", "dev:laptop-1"]
            ),
            LinkKind::Unspecified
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
    for rows in m.ports.values() {
        named.extend(rows.iter().filter_map(|r| r.member.as_deref()));
        for s in rows.iter().filter_map(|r| r.source.as_ref()) {
            assert!(m.sources.contains_key(s), "{s}: a cited source is listed");
        }
    }
    for l in &m.port_links {
        assert!(l.sources.iter().all(|s| m.sources.contains_key(s)), "{l:?}");
    }
    for (stack, ms) in &m.members {
        named.push(stack);
        named.extend(ms.iter().map(String::as_str));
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

// ---- the inventory (ADR-121 Amendment 3, E7–E11): `map/inventory/`'s
// seeds, each beside its near miss, written from its org files ----

use mae_kb::types::{Evidence, IfType, ModuleState, NodeState, RowStatus, Use};

fn ports_of<'a>(m: &'a FloorModel, node: &str) -> Vec<&'a str> {
    m.ports[node].iter().map(|r| r.port.as_str()).collect()
}

fn typed(r: &PortRow) -> Option<&'static str> {
    r.ty.map(IfType::name)
}

/// Every error the seeds plant, and nothing else: each names its node, its
/// row where it has one, and the value at fault.
#[test]
fn every_planted_error_is_named_and_nothing_more() {
    let m = model(Audience::Editor);
    let got: Vec<(&str, Option<&str>, &str, Option<&str>)> = m
        .inventory_errors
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
            ("app:cl-app", None, "region-on-other-floor", Some("cl:prod")),
            (
                "dev:array-2",
                Some("a-fc2"),
                "combo-dangling",
                Some("a-fc9")
            ),
            ("dev:cab-2", Some("eth0"), "cable-shared", Some("K-9")),
            ("dev:cab-3", Some("eth0"), "cable-shared", Some("K-9")),
            ("dev:host-1", None, "unknown-module-state", Some("rumoured")),
            (
                "dev:host-1",
                Some("s1p2"),
                "unknown-row-status",
                Some("spare")
            ),
            (
                "dev:host-1",
                Some("s9p1"),
                "module-dangling",
                Some("slot-9")
            ),
            ("dev:mystery", None, "unknown-status", Some("on loan")),
            ("dev:odd-1", None, "two-models", None),
            ("dev:odd-1", None, "two-sources", None),
            ("src:hearsay", None, "unknown-evidence", Some("rumour")),
            ("stk:core", Some("1/ge-2"), "two-members", None),
            ("stk:core", Some("1/ge-3"), "unknown-type", Some("fibre")),
            ("stk:core", Some("2/ge-2"), "member-mismatch", Some("sw:c1")),
            ("stk:core", Some("2/ge-3"), "two-sources", None),
            (
                "stk:core",
                Some("9/ge-1"),
                "member-not-in-stack",
                Some("sw:s1")
            ),
            ("stk:core", Some("po2"), "peer-on-lag", None),
            ("stk:core", Some("po3"), "member-on-logical", None),
            ("stk:core", Some("vlan20"), "peer-on-svi", None),
            ("sw:c4", None, "no-stack-position", None),
            ("sw:c5", None, "stack-position-taken", Some("2")),
            ("sw:c6", None, "member-of-two-stacks", None),
            ("sw:c7", None, "model-names-no-member", Some("hw:desk8")),
            ("sw:solo-2", None, "model-needs-stack", Some("hw:sw24")),
            ("vm:c-3", None, "host-not-in-cluster", Some("hv:n3")),
        ]
    );
}

/// A stack's members, named from either end, and the stack anchored over
/// them. The near misses: a member two stacks claim is in neither, and the
/// existing `stacked-with` pair is no stack at all.
#[test]
fn a_stack_is_its_members_from_either_end() {
    let m = model(Audience::Editor);
    let members: Vec<(&str, Vec<&str>)> = m
        .members
        .iter()
        .map(|(s, ms)| (s.as_str(), ms.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(
        members,
        [
            (
                "stk:core",
                vec!["sw:c1", "sw:c2", "sw:c3", "sw:c4", "sw:c5"]
            ),
            ("stk:edge", vec!["sw:c7"]),
        ]
    );
    assert_eq!(
        anchors(&m, "stk:core"),
        ["sw:c1", "sw:c2", "sw:c3", "sw:c4", "sw:c5"]
    );
    assert_eq!(
        anchors(&m, "sw:c6"),
        ["room:server"],
        "only its own placement"
    );
    assert!(!m.members.contains_key("sw:s1"));
    for member in ["sw:c1", "sw:c2", "sw:c3", "sw:c6", "sw:c7"] {
        assert!(
            !m.ports.contains_key(member),
            "{member}: its model fills the stack, never itself"
        );
    }
    assert!(
        !m.ports.contains_key("stk:edge"),
        "c7's model names no member"
    );
}

/// The stack's one table: its stated rows in order, then each positioned
/// member's model rows it does not state. C4 (no position) and C5 (a taken
/// position) add nothing.
#[test]
fn a_stack_table_is_its_rows_then_its_members_models() {
    let m = model(Audience::Editor);
    assert_eq!(
        ports_of(&m, "stk:core"),
        [
            "1/ge-1", "2/ge-1", "po1", "1/sfp-1", "3/ge-4", "3/sfp-1", "2/ge-2", "9/ge-1",
            "1/ge-2", "1/ge-3", "2/ge-3", "2/ge-4", "vlan10", "vlan20", "po2",
            "po3", // stated
            "1/ge-4", "1/mgmt", "1/con", "1/nm-1", "1/nm-2", // c1's model
            "2/sfp-1", "2/mgmt", "2/con", "2/nm-1", "2/nm-2", // c2's
            "3/ge-1", "3/ge-2", "3/ge-3", "3/mgmt", "3/con", // c3's: its uplink slot is empty
        ]
    );
    let r = |p: &str| row(&m, "stk:core", p);
    // A stated row takes what it leaves blank from its model's row.
    let s = r("1/sfp-1");
    assert_eq!(
        (s.member.as_deref(), s.combo.as_deref(), s.from),
        (Some("sw:c1"), Some("1/ge-4"), None)
    );
    assert_eq!(
        (text(s, "speed").as_deref(), text(s, "media").as_deref()),
        (Some("10G"), Some("sfp"))
    );
    assert_eq!(
        s.source.as_deref(),
        Some("src:migration"),
        "its own source, not the model's"
    );
    // A model row: renamed, on its member, from the model, citing the datasheet.
    let g = r("3/ge-1");
    assert_eq!(
        (g.member.as_deref(), g.from, g.source.as_deref()),
        (Some("sw:c3"), Some("model"), Some("src:sw24-sheet"))
    );
    assert_eq!(r("2/sfp-1").combo.as_deref(), Some("2/ge-4"));
    assert_eq!(r("3/ge-4").combo.as_deref(), Some("3/sfp-1"));
    // The stated member wins over the position, and is named as a mismatch.
    assert_eq!(r("2/ge-2").member.as_deref(), Some("sw:c1"));
    assert_eq!(r("9/ge-1").member.as_deref(), Some("sw:s1"));
    assert_eq!(
        r("1/ge-2").member.as_deref(),
        Some("sw:c1"),
        "two members: neither, then its position's"
    );
    assert_eq!(r("po1").member, None, "a cross-member LAG is on no member");
    assert_eq!(
        r("2/ge-3").source.as_deref(),
        Some("src:scan"),
        "two sources: neither, then its node's"
    );
    for p in ["1/ge-1", "po1", "vlan10", "po2"] {
        assert_eq!(r(p).from, None, "{p}");
        assert_eq!(r(p).source.as_deref(), Some("src:scan"), "{p}");
    }
}

/// Types: stated, or the model's, or inferred; never guessed past E7's
/// rules. Each with its IANA name.
#[test]
fn every_row_has_its_type_and_its_iana_name() {
    let m = model(Audience::Editor);
    let ty = |n: &str, p: &str| typed(row(&m, n, p));
    for (n, p, want) in [
        ("stk:core", "1/ge-1", Some("physical")),
        ("stk:core", "po1", Some("lag")),
        ("stk:core", "1/ge-3", None),
        ("stk:core", "vlan10", Some("svi")),
        ("stk:core", "po3", Some("lag")),
        ("stk:core", "1/mgmt", Some("mgmt")),
        ("stk:core", "3/con", Some("console")),
        ("dev:host-1", "eth0", Some("physical")),
        ("dev:host-1", "bond0", Some("lag")),
        ("dev:host-1", "ipmi", Some("mgmt")),
        ("dev:array-2", "a-mgmt", Some("mgmt")),
        ("dev:array-2", "a-fc1", Some("physical")),
        ("rt:branch", "tun0", Some("tunnel")),
        ("sw:desk-1", "p5", Some("physical")),
        ("dev:odd-1", "eth0", Some("physical")),
    ] {
        assert_eq!(ty(n, p), want, "{n} {p}");
    }
    for (n, p, iana) in [
        ("stk:core", "po1", Some("ieee8023adLag")),
        ("stk:core", "vlan10", Some("l3ipvlan")),
        ("stk:core", "3/con", Some("rs232")),
        ("dev:host-1", "ipmi", Some("ethernetCsmacd")),
        ("rt:branch", "tun0", Some("tunnel")),
        ("stk:core", "1/ge-3", None),
    ] {
        assert_eq!(row(&m, n, p).iftype, iana, "{n} {p}");
    }
}

/// A host's modules: what it states, then the model's slots it does not.
/// The empty slot keeps its model row out; the dangling one is named.
#[test]
fn modules_are_stated_then_the_models_and_an_empty_slot_has_no_ports() {
    let m = model(Audience::Editor);
    let slots: Vec<(&str, Option<ModuleState>, Option<&str>)> = m.modules["dev:host-1"]
        .iter()
        .map(|s| (s.slot.as_str(), s.state, s.from))
        .collect();
    assert_eq!(
        slots,
        [
            ("slot-1", Some(ModuleState::Fitted), None),
            ("slot-2", Some(ModuleState::Empty), None),
            ("slot-3", None, None),
            ("onboard", Some(ModuleState::Fitted), Some("model")),
            ("bmc", Some(ModuleState::Fitted), Some("model")),
        ]
    );
    assert_eq!(m.modules["dev:host-1"][0].serial.as_deref(), Some("X-0001"));
    assert_eq!(
        ports_of(&m, "dev:host-1"),
        ["eth0", "eth1", "bond0", "ipmi", "s1p1", "s1p2", "s9p1"]
    );
    let r = |p: &str| row(&m, "dev:host-1", p);
    assert_eq!(r("eth0").module.as_deref(), Some("onboard"));
    assert_eq!(r("ipmi").module.as_deref(), Some("bmc"));
    assert_eq!(r("s1p1").module.as_deref(), Some("slot-1"));
    assert_eq!(r("s1p1").status, Some(RowStatus::Planned));
    assert_eq!(r("s1p2").status, None);
    assert_eq!(r("eth0").status, Some(RowStatus::Active));
    let ctrl: Vec<(&str, Option<&str>)> = m.modules["dev:array-2"]
        .iter()
        .map(|s| (s.slot.as_str(), s.parent.as_deref()))
        .collect();
    assert_eq!(
        ctrl,
        [
            ("chassis", None),
            ("ctrl-a", Some("chassis")),
            ("ctrl-b", Some("chassis"))
        ]
    );
    let a = |p: &str| row(&m, "dev:array-2", p);
    assert_eq!(
        (a("a-fc1").status, a("b-fc1").status),
        (Some(RowStatus::InUse), Some(RowStatus::Disabled))
    );
    assert_eq!(a("b-mgmt").module.as_deref(), Some("ctrl-b"));
    assert!(
        !m.modules.contains_key("sw:desk-1"),
        "a model without slots adds none"
    );
}

/// An unmanaged switch: no table of its own, so its datasheet's eight
/// rows; a two-model unit takes neither model.
#[test]
fn a_unit_with_no_table_is_its_models_rows() {
    let m = model(Audience::Editor);
    assert_eq!(
        ports_of(&m, "sw:desk-1"),
        ["p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8"]
    );
    for r in &m.ports["sw:desk-1"] {
        assert_eq!(
            (r.from, r.source.as_deref()),
            (Some("model"), Some("src:desk8-sheet")),
            "{}",
            r.port
        );
        assert!(r.peer.is_empty());
    }
    assert_eq!(ports_of(&m, "dev:odd-1"), ["eth0"]);
    assert_eq!(
        row(&m, "dev:odd-1", "eth0").source,
        None,
        "two sources: neither"
    );
}

/// A stack states its members' slots in its own modules table, as it states
/// their ports: C3's uplink slot is stated empty, so its model adds neither
/// the slot nor its ports; C1's and C2's come from the model.
#[test]
fn a_stack_states_its_members_slots() {
    let m = model(Audience::Editor);
    let slots: Vec<(&str, Option<ModuleState>, Option<&str>)> = m.modules["stk:core"]
        .iter()
        .map(|s| (s.slot.as_str(), s.state, s.from))
        .collect();
    assert_eq!(
        slots,
        [
            ("3/nm", Some(ModuleState::Empty), None),
            ("1/nm", Some(ModuleState::Unknown), Some("model")),
            ("2/nm", Some(ModuleState::Unknown), Some("model")),
        ]
    );
    let r = row(&m, "stk:core", "2/nm-1");
    assert_eq!(
        (r.module.as_deref(), r.member.as_deref(), r.from),
        (Some("2/nm"), Some("sw:c2"), Some("model"))
    );
    for p in ["3/nm-1", "3/nm-2"] {
        assert!(
            !m.ports["stk:core"].iter().any(|r| r.port == p),
            "{p}: its slot is stated empty"
        );
    }
    assert!(
        !m.modules.contains_key("sw:c6"),
        "a node two stacks claim gets no slots"
    );
}

/// A stackable model's unit outside a stack is filled at the position it
/// states, on no member; with none it is never given one (`model-needs-stack`).
#[test]
fn a_stackable_model_standing_alone_names_its_own_position() {
    let m = model(Audience::Editor);
    assert_eq!(
        ports_of(&m, "sw:solo-1"),
        [
            "1/ge-1", // stated
            "1/ge-2", "1/ge-3", "1/ge-4", "1/sfp-1", "1/mgmt", "1/con", "1/nm-1", "1/nm-2",
        ]
    );
    for r in &m.ports["sw:solo-1"] {
        assert_eq!(r.member, None, "{}: no stack, so no member", r.port);
    }
    let r = |p: &str| row(&m, "sw:solo-1", p);
    assert_eq!(r("1/ge-4").combo.as_deref(), Some("1/sfp-1"));
    assert_eq!(r("1/nm-2").module.as_deref(), Some("1/nm"));
    assert_eq!(
        (r("1/ge-2").from, r("1/ge-2").source.as_deref()),
        (Some("model"), Some("src:sw24-sheet"))
    );
    assert_eq!(r("1/ge-1").status, Some(RowStatus::Planned));
    let slots: Vec<(&str, Option<&str>)> = m.modules["sw:solo-1"]
        .iter()
        .map(|s| (s.slot.as_str(), s.from))
        .collect();
    assert_eq!(slots, [("1/nm", Some("model"))]);
    assert!(!m.ports.contains_key("sw:solo-2"), "no position: no rows");
    assert!(!m.modules.contains_key("sw:solo-2"));
    assert!(
        !m.ports.contains_key("sw:c6"),
        "two stacks claim it: its own position is not used either"
    );
}

/// A stated row names the columns it took from its model, and cites the
/// model's source beside its own; a row the model gives, or one the model
/// has no row for, names neither.
#[test]
fn a_stated_row_names_what_it_took_from_its_model() {
    let m = model(Audience::Editor);
    let took = |n: &str, p: &str| {
        let r = row(&m, n, p);
        (
            r.filled.iter().map(String::as_str).collect::<Vec<_>>(),
            r.model_source.as_deref(),
            r.source.as_deref(),
        )
    };
    let sw24 = Some("src:sw24-sheet");
    let srv1 = Some("src:srv1-sheet");
    for (n, p, want) in [
        (
            "stk:core",
            "1/sfp-1",
            (vec!["combo", "media", "speed"], sw24, Some("src:migration")),
        ),
        (
            "stk:core",
            "1/ge-1",
            (vec!["media", "speed"], sw24, Some("src:scan")),
        ),
        // Its own type, though unknown, is stated, so not taken.
        (
            "stk:core",
            "1/ge-3",
            (vec!["media", "speed"], sw24, Some("src:scan")),
        ),
        (
            "dev:host-1",
            "eth0",
            (vec!["module", "speed"], srv1, Some("src:cabling")),
        ),
        (
            "dev:host-1",
            "ipmi",
            (vec!["module", "speed", "type"], srv1, Some("src:scan")),
        ),
        ("sw:solo-1", "1/ge-1", (vec!["media", "speed"], sw24, None)),
        // No model row of that name.
        ("stk:core", "po1", (vec![], None, Some("src:scan"))),
        ("dev:host-1", "bond0", (vec![], None, Some("src:cabling"))),
        // Given by the model: its source is already the model's.
        ("stk:core", "3/ge-1", (vec![], None, sw24)),
        ("sw:desk-1", "p1", (vec![], None, Some("src:desk8-sheet"))),
    ] {
        assert_eq!(took(n, p), want, "{n} {p}");
    }
}

/// A node's own `:SOURCE:` is listed on the node, ported or not; two is
/// neither.
#[test]
fn a_node_cites_its_own_source_with_or_without_ports() {
    let m = model(Audience::Editor);
    let src = |id: &str| {
        m.nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("{id}"))
            .source
            .as_deref()
    };
    assert_eq!(src("ups:s9"), Some("src:ups-label"), "no ports");
    assert_eq!(src("dev:host-1"), Some("src:cabling"));
    assert_eq!(src("stk:core"), Some("src:scan"));
    assert_eq!(src("dev:odd-1"), None, "two sources: neither");
    assert_eq!(src("sw:c1"), None, "none stated");
    assert_eq!(m.sources["src:ups-label"].label, "UPS label");
}

/// Each new link's kind and the sources its stating rows cite.
#[test]
fn links_carry_their_kind_and_their_stating_sources() {
    let m = model(Audience::Editor);
    let one = |n: &str, p: &str| {
        let at = links_at(&m, n, p);
        assert_eq!(at.len(), 1, "{n} {p}: {at:?}");
        at[0].clone()
    };
    let src = |l: PortLink, s: &[&str]| PortLink {
        sources: s.iter().map(|x| x.to_string()).collect(),
        ..l
    };
    assert_eq!(
        one("dev:host-1", "eth0"),
        src(
            link(
                ("dev:host-1", "eth0"),
                ("stk:core", "1/ge-1"),
                &["dev:host-1", "stk:core"]
            ),
            &["src:cabling", "src:scan"]
        )
    );
    assert_eq!(
        one("dev:host-1", "ipmi"),
        src(
            link(("dev:host-1", "ipmi"), ("sw:desk-1", "p8"), &["dev:host-1"]),
            &["src:scan"]
        )
    );
    assert_eq!(
        one("dev:array-2", "a-mgmt"),
        link(
            ("dev:array-2", "a-mgmt"),
            ("sw:desk-1", "p2"),
            &["dev:array-2"]
        )
    );
    assert_eq!(
        one("rt:branch", "ge0"),
        src(
            link(
                ("rt:branch", "ge0"),
                ("stk:core", "1/sfp-1"),
                &["rt:branch", "stk:core"]
            ),
            &["src:migration"]
        )
    );
    assert_eq!(
        one("rt:branch", "tun0"),
        kinded(
            link(("rt:branch", "tun0"), ("rt:lab", "tun0"), &["rt:branch"]),
            LinkKind::Logical
        )
    );
    assert_eq!(
        one("stk:core", "vlan20"),
        src(
            kinded(
                link(("rt:branch", "ge3"), ("stk:core", "vlan20"), &["stk:core"]),
                LinkKind::Logical
            ),
            &["src:scan"]
        )
    );
    assert!(
        links_at(&m, "sw:s1", "ge-4").is_empty(),
        "the seeds draw nothing at the estate's older nodes"
    );
}

/// A combo pair both of whose rows carry a peer: both halves contested,
/// each listing both uses (so never fewer than the contract's two claims),
/// none drawn. Its near miss: `1/ge-4`/`1/sfp-1`, one in use.
#[test]
fn a_combo_pair_in_use_twice_is_contested() {
    let m = model(Audience::Editor);
    let src = |l: PortLink| PortLink {
        sources: vec!["src:scan".into()],
        ..l
    };
    let combo = Some("combo-both-used");
    // Both uses, in the model's link order, under each half of the pair.
    let both = vec![
        src(link(
            ("rt:branch", "ge1"),
            ("stk:core", "3/sfp-1"),
            &["rt:branch", "stk:core"],
        )),
        src(link(
            ("stk:core", "3/ge-4"),
            ("sw:desk-1", "p1"),
            &["stk:core"],
        )),
    ];
    let want = [
        PortConflict {
            node: "stk:core".into(),
            port: "3/ge-4".into(),
            claims: both.clone(),
            reason: combo,
        },
        PortConflict {
            node: "stk:core".into(),
            port: "3/sfp-1".into(),
            claims: both,
            reason: combo,
        },
    ];
    let got: Vec<&PortConflict> = m
        .port_conflicts
        .iter()
        .filter(|c| c.node == "stk:core")
        .collect();
    assert_eq!(got, want.iter().collect::<Vec<_>>());
    assert!(links_at(&m, "stk:core", "3/ge-4").is_empty());
    assert!(links_at(&m, "stk:core", "3/sfp-1").is_empty());
    assert!(
        links_at(&m, "stk:core", "1/ge-4").is_empty(),
        "no peer, no link"
    );
    assert_eq!(links_at(&m, "stk:core", "1/sfp-1").len(), 1);
}

/// `:STATUS:` split into the contract's fields, and only where the type
/// names the property; each source cited with its evidence.
#[test]
fn status_splits_into_its_fields_and_sources_carry_evidence() {
    let m = model(Audience::Editor);
    let node = |id: &str| {
        m.nodes
            .iter()
            .find(|n| n.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    let f = |id: &str| (node(id).status, node(id).use_, node(id).state);
    assert_eq!(f("stk:core"), (Some("active"), None, None));
    assert_eq!(f("sw:c3"), (Some("planned"), None, None));
    assert_eq!(f("dev:old-1"), (Some("retired"), None, None));
    assert_eq!(f("sw:spare-1"), (None, Some(Use::Spare), None));
    assert_eq!(
        f("dev:array-2"),
        (
            None,
            None,
            Some(NodeState {
                declared: true,
                observed: false
            })
        )
    );
    assert_eq!(f("dev:mystery"), (None, None, None));
    assert_eq!(f("sw:c1"), (None, None, None), "nothing stated");
    let ev: Vec<(&str, Option<Evidence>)> = m
        .sources
        .iter()
        .map(|(k, s)| (k.as_str(), s.evidence))
        .collect();
    assert_eq!(
        ev,
        [
            ("src:cabling", Some(Evidence::Record)),
            ("src:desk8-sheet", Some(Evidence::Datasheet)),
            ("src:hearsay", None),
            ("src:migration", Some(Evidence::Provisional)),
            ("src:scan", Some(Evidence::Live)),
            ("src:srv1-sheet", Some(Evidence::Datasheet)),
            ("src:sw24-sheet", Some(Evidence::Datasheet)),
            ("src:ups-label", Some(Evidence::Record)),
        ],
        "only cited sources, not src:uncited; srv1-sheet by the host's rows that \
         take cells from it, ups-label by a node with no ports"
    );
    assert_eq!(m.sources["src:migration"].label, "Migration plan");
}

// ---- cabling and clusters (ADR-121 Amendment 3, E10, E12): `map/cabling/` ----

fn errors_at<'a>(
    m: &'a FloorModel,
    nodes: &[&str],
) -> Vec<(&'a str, Option<&'a str>, &'a str, Option<&'a str>)> {
    m.inventory_errors
        .iter()
        .filter(|e| nodes.contains(&e.node.as_str()))
        .map(|e| {
            (
                e.node.as_str(),
                e.port.as_deref(),
                e.reason,
                e.value.as_deref(),
            )
        })
        .collect()
}

/// A panel's uses, in position order, and a position two connections pass
/// through: a conflict at the panel's position, neither drawn. The near
/// misses: both ends of one connection naming one position, a position
/// unknown, and a `patch` written as text.
#[test]
fn a_panel_lists_its_uses_and_a_shared_position_is_contested() {
    let m = model(Audience::Editor);
    let uses: Vec<(Option<&str>, &str, &str)> = m.panels["pp:a"]
        .iter()
        .map(|u| {
            (
                u.patch_port.as_deref(),
                u.a.node.as_str(),
                u.b.port.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        uses,
        [
            (None, "dev:cab-4", "c5"),
            (Some("1"), "dev:cab-1", "c1"),
            (Some("2"), "dev:cab-2", "c2"),
            (Some("2"), "dev:cab-3", "c3")
        ]
    );
    assert_eq!(m.panels.len(), 1, "a text patch names no panel");
    let both = |d: &str, p: &str| link((d, "eth0"), ("sw:cab", p), &[d, "sw:cab"]);
    let shared: Vec<&PortConflict> = m
        .port_conflicts
        .iter()
        .filter(|c| c.node == "pp:a")
        .collect();
    assert_eq!(
        shared,
        [&PortConflict {
            node: "pp:a".into(),
            port: "2".into(),
            claims: vec![both("dev:cab-2", "c2"), both("dev:cab-3", "c3")],
            reason: Some("patch-port-shared"),
        }]
    );
    assert!(links_at(&m, "sw:cab", "c2").is_empty() && links_at(&m, "sw:cab", "c3").is_empty());
    assert_eq!(links_at(&m, "sw:cab", "c1"), [&both("dev:cab-1", "c1")]);
    assert_eq!(links_at(&m, "sw:cab", "c5"), [&both("dev:cab-4", "c5")]);
    let c4 = row(&m, "sw:cab", "c4");
    assert_eq!(
        (c4.panel.as_deref(), text(c4, "patch").as_deref()),
        (None, Some("PP-9:4"))
    );
    assert_eq!(links_at(&m, "sw:cab", "c4").len(), 1);
    let c1 = row(&m, "sw:cab", "c1");
    assert_eq!(
        (
            c1.panel.as_deref(),
            c1.patch_port.as_deref(),
            c1.cable.as_deref()
        ),
        (Some("pp:a"), Some("1"), Some("K-1"))
    );
    assert_eq!(
        text(c1, "patch"),
        None,
        "a linked patch is the row's panel, not a text cell"
    );
    assert_eq!(
        errors_at(&m, &["dev:cab-1", "dev:cab-2", "dev:cab-3", "sw:cab"]),
        [
            ("dev:cab-2", Some("eth0"), "cable-shared", Some("K-9")),
            ("dev:cab-3", Some("eth0"), "cable-shared", Some("K-9")),
        ],
        "K-1 on both ends of one connection is fine"
    );
}

/// A cluster is a hull over its hosts; a VM placed in it joins the hull
/// with no anchor to it. The near misses: a host outside the cluster, a
/// cluster with no hosts, and a node on another floor.
#[test]
fn a_cluster_holds_its_vms_and_a_host_outside_it_is_named() {
    let m = model(Audience::Editor);
    let prod = m
        .regions
        .iter()
        .find(|r| r.id == "cl:prod")
        .expect("a region");
    assert_eq!(prod.floor, "layer:hosts");
    assert_eq!(
        prod.members,
        ["hv:n1", "hv:n2", "vm:c-1", "vm:c-2", "vm:c-3"]
    );
    assert!(
        !m.regions.iter().any(|r| r.id == "cl:empty"),
        "no hosts, no hull"
    );
    assert!(anchors(&m, "vm:c-1").is_empty());
    assert_eq!(anchors(&m, "vm:c-2"), ["hv:n1"]);
    assert_eq!(
        anchors(&m, "vm:c-3"),
        ["hv:n3"],
        "still anchored on the host it names"
    );
    assert!(anchors(&m, "vm:c-4").is_empty());
    let unanchored: Vec<&str> = m.unanchored.iter().map(|u| u.node.as_str()).collect();
    for id in ["vm:c-1", "vm:c-2", "vm:c-3", "vm:c-4", "app:cl-app"] {
        assert!(
            !unanchored.contains(&id),
            "{id}: a region is no host outside the map"
        );
    }
    assert_eq!(
        errors_at(&m, &["vm:c-1", "vm:c-2", "vm:c-3", "vm:c-4", "app:cl-app"]),
        [
            ("app:cl-app", None, "region-on-other-floor", Some("cl:prod")),
            ("vm:c-3", None, "host-not-in-cluster", Some("hv:n3")),
        ]
    );
}

/// One address on two interfaces in one subnet, every row listed. The near
/// misses: the same address in another subnet, and a bridge and its NIC.
#[test]
fn a_duplicate_address_lists_every_row_holding_it() {
    let m = model(Audience::Editor);
    let got: Vec<String> = m
        .address_conflicts
        .iter()
        .map(|c| {
            let rows: Vec<String> = c
                .rows
                .iter()
                .map(|e| format!("{} {}", e.node, e.port.as_deref().unwrap()))
                .collect();
            format!("{} {}: {}", c.subnet, c.ip, rows.join(", "))
        })
        .collect();
    assert_eq!(got, ["net:servers 198.51.100.50: vm:c-1 net0, vm:c-2 net0"]);
}
