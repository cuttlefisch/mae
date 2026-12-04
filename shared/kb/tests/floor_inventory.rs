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
