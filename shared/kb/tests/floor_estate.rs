//! The floors view's test estate (ADR-122 F0): `floor_model/1` for the
//! estate under the test reader's access, against a hand-written oracle, and
//! validated against the FROZEN schema.
//!
//! The estate is `tests/fixtures/floor-estate`: the generator's output at
//! `Params::BASE` plus hand-written `seeds.org` files. The oracle below is
//! written by hand from those files, never from `floor_model`'s output.

#[path = "estate_gen/mod.rs"]
mod estate_gen;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use mae_kb::resolve::{declaration_in, Resolver, ResolverKb};
use mae_kb::traverse::{impact, EdgeIndex, Limits, PathSpec, TypedEdge};
use mae_kb::types::{floor_model, Audience, FloorModel, KbNodes};
use mae_kb::{KnowledgeBase, Node};

const MAP: &str = "e5a70000-0000-4000-8000-000000000001";
const RUNBOOKS: &str = "e5a70000-0000-4000-8000-000000000002";
const DESIGNS: &str = "e5a70000-0000-4000-8000-000000000003";
const RESTRICTED: &str = "e5a70000-0000-4000-8000-000000000004";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/floor-estate")
}

struct Kb {
    id: String,
    ty: Option<mae_kbtypes::KbType>,
    nodes: Vec<Node>,
}

/// One KB from org texts: the `kb-type` note read as a type, the rest
/// ingested as nodes.
fn kb_from<'a>(texts: impl IntoIterator<Item = &'a str>) -> Kb {
    let mut ty = None;
    let mut nodes = Vec::new();
    for text in texts {
        if text.contains(":KIND: kb-type") {
            let r = mae_kbtypes::read(text);
            assert!(r.errors.is_empty(), "{:?}", r.errors);
            ty = Some(r.ty);
        } else {
            nodes.extend(mae_kb::org_ingest::parse_file(text).nodes);
        }
    }
    let id = declaration_in(&nodes)
        .unwrap()
        .expect("each KB declares itself")
        .kb_id;
    Kb { id, ty, nodes }
}

fn load(dir: &str) -> Kb {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "org"))
        .collect();
    files.sort();
    let texts: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    kb_from(texts.iter().map(String::as_str))
}

fn in_memory(nodes: &[Node]) -> KnowledgeBase {
    let mut kb = KnowledgeBase::new();
    for n in nodes {
        kb.insert(n.clone());
    }
    kb
}

fn as_nodes(k: &Kb) -> KbNodes<'_> {
    KbNodes {
        kb: &k.id,
        ty: k.ty.as_ref().unwrap(),
        nodes: &k.nodes,
    }
}

/// The model of `kbs` (map, runbooks, designs, restricted) as the test
/// reader, who may not read the restricted KB, gets it.
fn model_of(kbs: &[Kb], audience: Audience) -> FloorModel {
    let mems: Vec<KnowledgeBase> = kbs.iter().map(|k| in_memory(&k.nodes)).collect();
    let readable = |kb: &str| kb != RESTRICTED;
    let entries = kbs
        .iter()
        .zip(&mems)
        .map(|(k, m)| ResolverKb {
            name: k.id.clone(),
            kb_id: Some(k.id.clone()),
            nodes: m,
        })
        .collect();
    let r = Resolver::new(entries, &readable).unwrap();
    let tied = [as_nodes(&kbs[1]), as_nodes(&kbs[2])];
    let (m, notes) = floor_model(&as_nodes(&kbs[0]), &tied, &r, audience).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    m
}

fn estate() -> Vec<Kb> {
    let kbs: Vec<Kb> = ["map", "runbooks", "designs", "restricted"]
        .iter()
        .map(|d| load(d))
        .collect();
    let ids: Vec<&str> = kbs.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(ids, [MAP, RUNBOOKS, DESIGNS, RESTRICTED]);
    kbs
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

const GOLDENS: [(&str, Audience); 2] = [
    ("expected/floor_model.json", Audience::Editor),
    ("expected/floor_model.published.json", Audience::Published),
];

#[test]
fn the_estate_models_are_their_goldens_and_valid() {
    let kbs = estate();
    for (file, audience) in GOLDENS {
        let got = serde_json::to_value(model_of(&kbs, audience)).unwrap();
        let want: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root().join(file)).unwrap()).unwrap();
        assert!(
            got == want,
            "{file}: regenerate with `cargo test -p mae-kb --test floor_estate write_estate_goldens -- --ignored` and read the diff"
        );
        validate(&want).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
}

/// Writes the goldens. Run by hand; a reviewer reads the JSON diff.
#[test]
#[ignore]
fn write_estate_goldens() {
    let kbs = estate();
    for (file, audience) in GOLDENS {
        let mut s = serde_json::to_string_pretty(&model_of(&kbs, audience)).unwrap();
        s.push('\n');
        std::fs::write(root().join(file), s).unwrap();
    }
}

/// Writes the generated part of the committed estate. Run by hand, only
/// when the generator's base shape is meant to change.
#[test]
#[ignore]
fn write_base_estate() {
    for (dir, files) in estate_gen::estate(estate_gen::Params::BASE) {
        for (name, text) in files {
            std::fs::write(root().join(dir).join(name), text).unwrap();
        }
    }
}

/// Writes an estate of about `ESTATE_NODES` map nodes to `ESTATE_OUT`, with
/// this estate's types and declarations, for the benchmark job. Never gates.
#[test]
#[ignore]
fn write_sized_estate() {
    let nodes: usize = std::env::var("ESTATE_NODES").unwrap().parse().unwrap();
    let out = PathBuf::from(std::env::var("ESTATE_OUT").unwrap());
    for (dir, files) in estate_gen::estate(estate_gen::Params::sized(nodes)) {
        std::fs::create_dir_all(out.join(dir)).unwrap();
        for f in ["kb.org", "type-estate-map.org", "type-runbooks.org"] {
            let src = root().join(dir).join(f);
            if src.exists() {
                std::fs::copy(src, out.join(dir).join(f)).unwrap();
            }
        }
        for (name, text) in files {
            std::fs::write(out.join(dir).join(name), text).unwrap();
        }
    }
}

#[test]
fn the_generator_is_deterministic_and_its_seed_matters() {
    use estate_gen::{estate, Params};
    assert_eq!(estate(Params::BASE), estate(Params::BASE));
    let other = Params {
        seed: 2,
        ..Params::BASE
    };
    assert_ne!(estate(Params::BASE)["runbooks"], estate(other)["runbooks"]);
    assert_eq!(
        estate(Params::BASE)["map"],
        estate(other)["map"],
        "the seed picks coverage only"
    );
}

#[test]
fn a_generated_estate_at_size_models_validly_and_stably() {
    use estate_gen::{estate, Params};
    let gen = estate(Params::sized(2_000));
    let fixed = |dir: &str| -> Vec<String> {
        ["kb.org", "type-estate-map.org", "type-runbooks.org"]
            .iter()
            .map(|f| root().join(dir).join(f))
            .filter(|p| p.exists())
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect()
    };
    let kb = |dir: &str| {
        let mut texts = fixed(dir);
        texts.extend(gen.get(dir).into_iter().flat_map(|f| f.values().cloned()));
        kb_from(texts.iter().map(String::as_str))
    };
    let kbs = vec![
        kb("map"),
        kb("runbooks"),
        load("designs"),
        load("restricted"),
    ];
    let a = serde_json::to_value(model_of(&kbs, Audience::Editor)).unwrap();
    validate(&a).unwrap();
    let n = a["nodes"].as_array().unwrap().len();
    assert!((1_500..=2_600).contains(&n), "about 2,000 nodes: {n}");
    let b = serde_json::to_value(model_of(&kbs, Audience::Editor)).unwrap();
    assert_eq!(a, b, "the same estate, the same model");
}

// ---- the hand-written oracle ----

fn floor<'a>(m: &'a FloorModel, id: &str) -> &'a str {
    &m.nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("{id} on no floor"))
        .floor
}

fn order(m: &FloorModel, floor_id: &str) -> i64 {
    m.floors.iter().find(|f| f.id == floor_id).unwrap().order
}

fn has_node(m: &FloorModel, id: &str) -> bool {
    m.nodes.iter().any(|n| n.id == id)
}

fn ties(m: &FloorModel, src: &str) -> Vec<(String, Vec<String>)> {
    m.tie_links
        .iter()
        .filter(|l| l.src == src)
        .map(|l| (l.dst.clone(), l.via.clone()))
        .collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn the_estate_has_its_floors_and_its_nodes() {
    let kbs = estate();
    let e = model_of(&kbs, Audience::Editor);
    let floors: Vec<&str> = e.floors.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(
        floors,
        [
            "layer:site",
            "layer:hardware",
            "layer:network",
            "layer:platform",
            "layer:service"
        ]
    );
    // By hand from the files: 16 hardware, 8 hypervisors, 32 addresses,
    // 7 services, 12 network, 10 site, 24 VMs and the container host, and
    // the seeds less the edge cluster and the rejected VM.
    assert_eq!(e.nodes.len(), 120);
    let p = model_of(&kbs, Audience::Published);
    assert_eq!(p.nodes.len(), 119, "the proposed VM is the editor's only");
    assert_eq!(
        e.nodes.iter().find(|n| n.id == "acc:a").unwrap().quantity,
        Some(20)
    );
}

#[test]
fn seeded_placement_up_and_its_near_miss() {
    let m = model_of(&estate(), Audience::Editor);
    assert_eq!(m.anchors["srv:upside-down"], s(&["vm:001"]));
    let up = |node: &str, target: &str| order(&m, floor(&m, target)) > order(&m, floor(&m, node));
    assert!(up("srv:upside-down", "vm:001"), "the seed points up");
    // Every other placement rests on its own floor or one below.
    for (node, targets) in &m.anchors {
        for t in targets {
            assert!(node == "srv:upside-down" || !up(node, t), "{node} -> {t}");
        }
    }
    assert_eq!(
        m.anchors["vm:001"],
        s(&["hv:a1-1"]),
        "near miss: a VM on a hypervisor"
    );
}

#[test]
fn seeded_service_spanning_layers_and_its_near_miss() {
    let m = model_of(&estate(), Audience::Editor);
    let crossing: Vec<(&str, &str)> = m
        .links
        .iter()
        .filter(|l| l.rel == "uses" && floor(&m, &l.from) != floor(&m, &l.to))
        .map(|l| (l.from.as_str(), l.to.as_str()))
        .collect();
    assert_eq!(crossing, [("svc:legacy", "srv:a1-1")]);
    assert!(m
        .links
        .iter()
        .any(|l| (l.from.as_str(), l.to.as_str(), l.rel.as_str())
            == ("svc:web", "svc:dns-1", "uses")));
}

#[test]
fn seeded_unanchored_and_hidden_hosts() {
    let m = model_of(&estate(), Audience::Editor);
    let un: Vec<(&str, &str)> = m
        .unanchored
        .iter()
        .map(|u| (u.node.as_str(), u.host.as_str()))
        .collect();
    assert_eq!(
        un,
        [("vm:offsite", "hv:offsite")],
        "only a host outside the map is named"
    );
    // Resting on nothing: a gap the view lists, not the model.
    assert!(has_node(&m, "vm:adrift") && !m.anchors.contains_key("vm:adrift"));
    // On a host in the restricted KB: anchored nowhere, listed nowhere,
    // named nowhere; only `some_hidden` says something is missing.
    assert!(has_node(&m, "vm:shadow") && !m.anchors.contains_key("vm:shadow"));
    assert!(m.some_hidden);
    let json = serde_json::to_string(&m).unwrap();
    assert!(
        !json.contains("oob:") && !json.contains(RESTRICTED),
        "nothing of the restricted KB"
    );
}

#[test]
fn seeded_address_conflict_and_its_near_miss() {
    let m = model_of(&estate(), Audience::Editor);
    let mut by_addr: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for l in m.links.iter().filter(|l| l.rel == "assigned-to") {
        by_addr.entry(&l.from).or_default().push(&l.to);
    }
    let twice: Vec<&str> = by_addr
        .iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(a, _)| *a)
        .collect();
    assert_eq!(twice, ["addr:conflict"], "task: is any address used twice");
    assert_eq!(by_addr["addr:conflict"], ["srv:b1-1", "srv:b1-2"]);
    let fw: Vec<&str> = by_addr
        .iter()
        .filter(|(_, v)| v.contains(&"fw:a"))
        .map(|(a, _)| *a)
        .collect();
    assert_eq!(
        fw,
        ["addr:fw-a-1", "addr:fw-a-2"],
        "near miss: two addresses, one host"
    );
}

#[test]
fn seeded_passing_mention_and_coverage_through_composition() {
    let m = model_of(&estate(), Audience::Editor);
    assert_eq!(
        ties(&m, "design:network"),
        [("vlan:1".to_string(), vec![])],
        "the mention of fw:a never ties"
    );
    let fw: Vec<&str> = m.covered_by["fw:a"]
        .iter()
        .map(|c| c.src.as_str())
        .collect();
    assert_eq!(
        fw,
        ["design:storage"],
        "near miss: covered by the declared relation"
    );
    assert_eq!(
        ties(&m, "proc:failover"),
        [
            ("srv:a1-1".to_string(), s(&["step:failover-3"])),
            ("svc:db".to_string(), s(&["step:failover-1"])),
            ("vm:005".to_string(), s(&["step:failover-2"])),
        ]
    );
    assert_eq!(
        ties(&m, "proc:restart-web"),
        [("svc:web".to_string(), vec![])],
        "near miss: direct, no steps"
    );
    let runbooks = m.tied.iter().find(|g| g.kb == RUNBOOKS).unwrap();
    let failover = runbooks
        .nodes
        .iter()
        .find(|n| n.id == "proc:failover")
        .unwrap();
    assert_eq!(
        failover.facets["layer"],
        s(&["layer:hardware", "layer:platform", "layer:service"])
    );
    // No procedure, step or design is ever on a floor.
    assert!(m
        .nodes
        .iter()
        .all(|n| !["procedure", "step", "design", "install-guide"].contains(&n.kind.as_str())));
}

#[test]
fn seeded_clusters_are_regions_never_nodes() {
    let m = model_of(&estate(), Audience::Editor);
    let r: Vec<(&str, &str, Vec<String>)> = m
        .regions
        .iter()
        .map(|r| (r.id.as_str(), r.floor.as_str(), r.members.clone()))
        .collect();
    assert_eq!(
        r,
        [
            ("cluster:edge", "layer:platform", s(&["hv:b1-1", "hv:b1-2"])),
            (
                "cluster:prod",
                "layer:platform",
                s(&["hv:a1-1", "hv:a1-2", "hv:a2-1", "hv:a2-2"])
            ),
        ]
    );
    assert!(
        !has_node(&m, "cluster:edge") && !has_node(&m, "cluster:prod"),
        "members never drawn twice"
    );
}

#[test]
fn seeded_proposals_by_audience() {
    let kbs = estate();
    let e = model_of(&kbs, Audience::Editor);
    let p = model_of(&kbs, Audience::Published);
    assert!(
        e.nodes
            .iter()
            .find(|n| n.id == "vm:planned")
            .unwrap()
            .proposed
    );
    assert!(
        !e.nodes
            .iter()
            .find(|n| n.id == "vm:accepted")
            .unwrap()
            .proposed,
        "near miss: accepted"
    );
    assert!(!has_node(&e, "vm:rejected"));
    let pj = serde_json::to_string(&p).unwrap();
    assert!(!pj.contains("vm:planned") && !pj.contains("vm:rejected"));
    assert!(has_node(&p, "vm:accepted"));
}

/// The estate's edges (every node a published reader sees), for the tasks
/// that walk them with the T4 core.
fn edges_of(kbs: &[Kb]) -> EdgeIndex {
    let mut out = Vec::new();
    for n in &kbs[0].nodes {
        let p = n.properties.get("proposal").map(String::as_str);
        if p == Some("rejected") {
            continue;
        }
        for l in mae_kb::node_edges(n, mae_kb::PropertyEdgeReading::All) {
            out.push(TypedEdge {
                src: l.src,
                dst: l.dst,
                rel: l.rel_type,
                origin: "body".into(),
            });
        }
    }
    EdgeIndex::new(out)
}

#[test]
fn task_which_vms_stop_if_a_rack_loses_power() {
    let kbs = estate();
    let ix = edges_of(&kbs);
    let spec = PathSpec::parse("over in-rack, hosted-on depth 3").unwrap();
    let w = impact(&ix, &spec, "rack:a1", Limits::default()).unwrap();
    let vms: BTreeSet<&str> = w
        .reached
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| n.starts_with("vm:"))
        .collect();
    let want: BTreeSet<&str> = [
        "vm:001",
        "vm:002",
        "vm:003",
        "vm:004",
        "vm:005",
        "vm:006",
        "vm:accepted",
        "vm:planned",
    ]
    .into();
    assert_eq!(vms, want);
}

#[test]
fn task_which_procedures_cover_the_database_and_what_on_the_network_has_none() {
    let m = model_of(&estate(), Audience::Editor);
    let db: Vec<&str> = m.covered_by["svc:db"]
        .iter()
        .filter(|c| c.src.starts_with("proc:"))
        .map(|c| c.src.as_str())
        .collect();
    assert_eq!(db, ["proc:failover"]);
    let by_procedure: BTreeSet<&str> = m
        .tie_links
        .iter()
        .filter(|l| l.src_kb == RUNBOOKS)
        .map(|l| l.dst.as_str())
        .collect();
    let uncovered: Vec<&str> = m
        .nodes
        .iter()
        .filter(|n| n.floor == "layer:network" && !by_procedure.contains(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    // 12 VLANs and subnets and 35 addresses on the network floor; only
    // VLAN 5 has a procedure (step 3-1). VLAN 1's cover is a design's.
    assert_eq!(uncovered.len(), 46);
    assert!(!uncovered.contains(&"vlan:5") && uncovered.contains(&"vlan:1"));
}
