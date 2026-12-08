//! `floor_model/1` against ADR-121's test KB (a golden, validated against
//! the FROZEN schema) and against small types built for one rule each, with
//! the near miss that must stay silent.

use super::*;
use crate::resolve::{declaration_in, NodeSet, ResolverKb};
use crate::KnowledgeBase;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/kb-types")
}

fn schema_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/verification/fixtures/floor-model/floor_model.schema.json")
}

/// One fixture KB: its declared identity, its type note (if any), its nodes.
struct Loaded {
    id: String,
    ty: Option<KbType>,
    nodes: Vec<Node>,
}

fn load(dir: &str) -> Loaded {
    let mut ty = None;
    let mut nodes = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "org"))
        .collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        if text.contains(":KIND: kb-type") {
            let r = mae_kbtypes::read(&text);
            assert!(r.errors.is_empty(), "{}: {:?}", f.display(), r.errors);
            ty = Some(r.ty);
        } else {
            nodes.extend(crate::org_ingest::parse_file(&text).nodes);
        }
    }
    let id = declaration_in(&nodes)
        .unwrap()
        .expect("every fixture KB declares itself")
        .kb_id;
    Loaded { id, ty, nodes }
}

fn in_memory(nodes: &[Node]) -> KnowledgeBase {
    let mut kb = KnowledgeBase::new();
    for n in nodes {
        kb.insert(n.clone());
    }
    kb
}

/// The test KB's model, as the test reader (who may not read `restricted`)
/// gets it.
fn test_kb_model(audience: Audience) -> (FloorModel, Vec<MapNote>) {
    let names = ["shop", "runbooks", "partner", "partner2", "restricted"];
    let kbs: Vec<Loaded> = names.iter().map(|n| load(n)).collect();
    let mems: Vec<KnowledgeBase> = kbs.iter().map(|k| in_memory(&k.nodes)).collect();
    let restricted = kbs[4].id.clone();
    let readable = move |kb: &str| kb != restricted;
    let entries = kbs
        .iter()
        .zip(&mems)
        .map(|(k, m)| ResolverKb {
            name: k.id.clone(),
            kb_id: Some(k.id.clone()),
            nodes: m,
        })
        .collect();
    let resolver = Resolver::new(entries, &readable).unwrap();
    let map = KbNodes {
        kb: &kbs[0].id,
        ty: kbs[0].ty.as_ref().unwrap(),
        nodes: &kbs[0].nodes,
    };
    let tied = [KbNodes {
        kb: &kbs[1].id,
        ty: kbs[1].ty.as_ref().unwrap(),
        nodes: &kbs[1].nodes,
    }];
    floor_model(&map, &tied, &resolver, audience).unwrap()
}

fn validator() -> (boon::Schemas, boon::SchemaIndex) {
    let schema: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(schema_path()).unwrap()).unwrap();
    let url = "https://mae.invalid/schema/floor_model/1";
    let mut c = boon::Compiler::new();
    c.add_resource(url, schema).unwrap();
    let mut schemas = boon::Schemas::new();
    let ix = c.compile(url, &mut schemas).unwrap();
    (schemas, ix)
}

pub(super) fn valid(v: &serde_json::Value) -> Result<(), String> {
    let (schemas, ix) = validator();
    schemas.validate(v, ix).map_err(|e| format!("{e:#}"))
}

const GOLDEN: &str = "expected/floor_model.json";

#[test]
fn the_test_kb_model_is_its_golden_and_the_golden_is_valid() {
    let (model, notes) = test_kb_model(Audience::Editor);
    assert!(notes.is_empty(), "{notes:?}");
    let got = serde_json::to_value(&model).unwrap();
    let want: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root().join(GOLDEN)).unwrap()).unwrap();
    assert_eq!(
        got,
        want,
        "regenerate with `cargo test -p mae-kb write_floor_model_golden -- --ignored`, then read the diff:\n{}",
        serde_json::to_string_pretty(&got).unwrap()
    );
    valid(&want).unwrap();
}

/// Writes the golden. Run by hand; a reviewer reads the JSON diff.
#[test]
#[ignore]
fn write_floor_model_golden() {
    let (model, _) = test_kb_model(Audience::Editor);
    let mut s = serde_json::to_string_pretty(&model).unwrap();
    s.push('\n');
    std::fs::write(root().join(GOLDEN), s).unwrap();
}

#[test]
fn the_frozen_example_is_valid_and_a_pre_freeze_model_is_not() {
    let example: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(schema_path().with_file_name("example.json")).unwrap(),
    )
    .unwrap();
    valid(&example).unwrap();
    // The validator is wired: the shape this golden had before the freeze
    // (`contract`, no `schema`, no labels) is refused.
    let (model, _) = test_kb_model(Audience::Editor);
    let mut old = serde_json::to_value(&model).unwrap();
    let o = old.as_object_mut().unwrap();
    o.remove("schema");
    o.insert("contract".into(), "floor_model/1".into());
    assert!(valid(&old).is_err());
    let mut unlabelled = serde_json::to_value(&model).unwrap();
    unlabelled["nodes"][0]
        .as_object_mut()
        .unwrap()
        .remove("label");
    assert!(valid(&unlabelled).is_err());
    let mut other = serde_json::to_value(&model).unwrap();
    other["schema"] = "floor_model/2".into();
    assert!(valid(&other).is_err());
}

#[test]
fn the_test_kb_model_holds_what_adr_121_says() {
    let (m, _) = test_kb_model(Audience::Editor);
    assert_eq!(m.facet, "layer");
    let floors: Vec<&str> = m.floors.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(
        floors,
        ["layer:physical", "layer:platform", "layer:service"]
    );
    // Procedures are never on a floor; they are tied, with derived layers.
    assert!(m.nodes.iter().all(|n| n.kind != "procedure"));
    let procs = &m.tied[0];
    assert_eq!(
        (procs.group.as_str(), procs.covers.as_str()),
        ("documents", "covers")
    );
    let backup = procs.nodes.iter().find(|n| n.id == "proc:backup").unwrap();
    assert_eq!(backup.facets["layer"], ["layer:physical", "layer:platform"]);
    // The proposed service is shown, marked (D15).
    let rec = m
        .nodes
        .iter()
        .find(|n| n.id == "svc:recommendations")
        .unwrap();
    assert!(rec.proposed);
    // `svc:orphan`'s readable link into the restricted KB hides something,
    // and nothing of that KB is in the model.
    assert!(m.some_hidden);
    let json = serde_json::to_string(&m).unwrap();
    assert!(
        !json.contains("sec:vault"),
        "nothing from the restricted KB"
    );
    // A drawer key names the declared relation (`:RUNS_ON:` is `runs-on`),
    // and links are named as declared; an edge to a node off the model
    // (a team) is no link.
    let has = |from: &str, to: &str, rel: &str| {
        m.links
            .iter()
            .any(|l| (l.from.as_str(), l.to.as_str(), l.rel.as_str()) == (from, to, rel))
    };
    assert!(
        has(
            "svc:checkout",
            "7a1e0000-0000-4000-8000-000000000001",
            "runs-on"
        ),
        "{:?}",
        m.links
    );
    assert!(has("svc:checkout", "svc:payments", "depends-on"));
    assert!(
        has("svc:catalog", "svc:search", "depends-on"),
        "a typed body link"
    );
    assert!(m
        .links
        .iter()
        .all(|l| ["runs-on", "depends-on", "hosted-on"].contains(&l.rel.as_str())));
    assert!(m.links.iter().any(|l| l.rel == "hosted-on"));
    // Every tie link reaches a node on a floor; covered_by is its reverse.
    for l in &m.tie_links {
        assert!(m.nodes.iter().any(|n| n.id == l.dst), "{l:?}");
        assert!(m.covered_by[&l.dst].iter().any(|c| c.src == l.src));
    }
}

#[test]
fn a_published_model_holds_no_proposed_node() {
    let (m, _) = test_kb_model(Audience::Published);
    assert!(m.nodes.iter().all(|n| !n.proposed));
    assert!(!m.nodes.iter().any(|n| n.id == "svc:recommendations"));
    valid(&serde_json::to_value(&m).unwrap()).unwrap();
}

#[test]
fn a_type_with_no_map_declaration_is_refused_never_inferred() {
    let bare = load("partner2");
    let ty = bare.ty.unwrap();
    let mem = in_memory(&bare.nodes);
    let all = |_: &str| true;
    let r = Resolver::new(
        vec![ResolverKb {
            name: bare.id.clone(),
            kb_id: None,
            nodes: &mem,
        }],
        &all,
    )
    .unwrap();
    let map = KbNodes {
        kb: &bare.id,
        ty: &ty,
        nodes: &bare.nodes,
    };
    let e = floor_model(&map, &[], &r, Audience::Editor).unwrap_err();
    assert!(matches!(e, MapRefusal::NotAMap { .. }), "{e}");
    assert!(e.to_string().contains("no :MAP: declaration"), "{e}");
}

// ---- one rule each, on a small type ----

const MINI: &str = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";
const DOCS: &str = "b7e0d3f2-9c4a-4e1b-8f6d-2a5c9e8b1d22";
const SECRET: &str = "c2d4e6f8-1a3b-4c5d-8e7f-9a0b1c2d3e33";

pub(super) fn decl(kind: &str, name: &str, extra: &str) -> String {
    format!(
        "* {kind} {name}\n:PROPERTIES:\n:DECL: {}\n:NAME: {name}\n{extra}:END:\n",
        kind.to_lowercase()
    )
}

fn mini_type() -> KbType {
    let text = [
        ":PROPERTIES:\n:ID: type:mini\n:KIND: kb-type\n:TYPE_VERSION: 1\n:MAP: in\n:MAP_FACET: layer\n:END:\n#+title: Mini\n".to_string(),
        "* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:FACET: ordered\n:END:\n\
         ** Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\n\
         ** Platform\n:PROPERTIES:\n:ID: layer:platform\n:ORDER: 2\n:END:\n"
            .to_string(),
        decl("Kind", "host", ":FACET_LAYER: layer:physical\n"),
        decl("Kind", "vm", ":FACET_LAYER: Platform\n"),
        decl("Kind", "switchbank", ":FACET_LAYER: layer:physical\n:GROUP_OF: switch\n")
            + "| property | required | value |\n|----------+----------+-------|\n| count    | yes      | int   |\n",
        decl("Kind", "cluster", ":REGION: has-member\n"),
        decl("Kind", "team", ""),
        decl("Kind", "offsite", ":FACET_LAYER: layer:physical\n:EXTERNAL: TRUE\n"),
        decl("Kind", "nearsite", ":FACET_LAYER: layer:physical\n:EXTERNAL: yes\n"),
        decl("Relation", "hosted-on", ":DOMAIN: vm\n:RANGE: host\n:PLACEMENT: true\n"),
        decl("Relation", "has-member", ":DOMAIN: cluster\n:RANGE: vm host\n"),
        decl("Relation", "owned-by", ":DOMAIN: vm\n:RANGE: team\n"),
    ]
    .concat();
    let r = mae_kbtypes::read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    r.ty
}

fn tied_type(extra: &str) -> KbType {
    let text = format!(
        ":PROPERTIES:\n:ID: type:docs\n:KIND: kb-type\n:TYPE_VERSION: 1\n:MAP: tied\n{extra}:END:\n#+title: Docs\n{}{}",
        decl("Kind", "procedure", ""),
        decl("Kind", "step", ""),
    );
    let r = mae_kbtypes::read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    r.ty
}

const TIED_OK: &str =
    ":TIES_TO: type:mini@1\n:COVERS: has-step, covers\n:COVERS_ORIGINS: property\n:MAP_GROUP: documents\n";

pub(super) fn n(id: &str, kind: &str, props: &[(&str, &str)], body: &str) -> Node {
    let mut node = Node::new(id, id, crate::NodeKind::Note, body).with_kind_written(kind);
    for (k, v) in props {
        node.properties.insert(k.to_string(), v.to_string());
    }
    node
}

fn mini_nodes() -> Vec<Node> {
    let secret = format!("[[id:host:secret?kb={SECRET}][s]]");
    vec![
        n("host:a", "host", &[], ""),
        n("host:b", "host", &[], ""),
        n(
            "vm:1",
            "vm",
            &[
                ("hosted_on", "[[id:host:a][a]]"),
                ("owned_by", "[[id:team:x][x]]"),
            ],
            "",
        ),
        n("vm:2", "vm", &[("hosted_on", "[[id:host:gone][g]]")], ""),
        n("vm:3", "vm", &[("hosted_on", &secret)], ""),
        n("vm:4", "vm", &[], ""),
        // A plain mention of a host is no placement.
        n("vm:5", "vm", &[], "Runs near [[id:host:b][b]]."),
        n(
            "vm:p",
            "vm",
            &[("proposal", "proposed"), ("hosted_on", "[[id:host:a][a]]")],
            "",
        ),
        n("vm:r", "vm", &[("proposal", "rejected")], ""),
        n("bank:20", "switchbank", &[("count", "20")], ""),
        n("bank:1", "switchbank", &[("count", "1")], ""),
        n(
            "cluster:c",
            "cluster",
            &[("has_member", "[[id:vm:1][1]] [[id:vm:2][2]]")],
            "",
        ),
        n(
            "cluster:x",
            "cluster",
            &[("has_member", "[[id:vm:1][1]] [[id:host:a][a]]")],
            "",
        ),
        n("team:x", "team", &[], ""),
        n(
            &format!("kb:{MINI}"),
            "kb-declaration",
            &[("kb_id", MINI)],
            "",
        ),
    ]
}

fn docs_nodes() -> Vec<Node> {
    vec![
        n(
            "proc:a",
            "procedure",
            &[("has_step", "[[id:step:1][1]]")],
            "",
        ),
        n("step:1", "step", &[("covers", "[[id:host:a][a]]")], ""),
        // A passing mention in the body never ties (D16) ...
        n(
            "proc:b",
            "procedure",
            &[("covers", "[[id:vm:1][1]]")],
            "See [[id:host:b][b]].",
        ),
        // ... nor does a covering link written in the body, an origin the
        // type does not count.
        n("proc:c", "procedure", &[], "[[id:vm:4?rel=covers][4]]"),
        n(
            "proc:h",
            "procedure",
            &[("covers", &format!("[[id:host:secret?kb={SECRET}][s]]"))],
            "",
        ),
    ]
}

fn mini_model(tied_ty: &KbType, audience: Audience) -> (FloorModel, Vec<MapNote>) {
    let secret = vec![n("host:secret", "host", &[], "")];
    let docs = docs_nodes();
    mini_model_with(mini_nodes(), &[(DOCS, tied_ty, &docs)], secret, audience)
}

/// The mini map with `extra` map nodes, the tied KBs given (in the order
/// given), and the unreadable KB holding `secret`.
fn mini_model_with(
    map_nodes: Vec<Node>,
    tied: &[(&str, &KbType, &[Node])],
    secret: Vec<Node>,
    audience: Audience,
) -> (FloorModel, Vec<MapNote>) {
    let ty = mini_type();
    // Each KB as the daemon holds it: its nodes and the anchors they claim.
    let m1 = NodeSet::from_nodes(&map_nodes);
    let m3 = NodeSet::from_nodes(&secret);
    let tied_mems: Vec<NodeSet> = tied
        .iter()
        .map(|(_, _, ns)| NodeSet::from_nodes(*ns))
        .collect();
    let readable = |kb: &str| kb != SECRET;
    let mut entries = vec![
        ResolverKb {
            name: MINI.into(),
            kb_id: Some(MINI.into()),
            nodes: &m1,
        },
        ResolverKb {
            name: SECRET.into(),
            kb_id: Some(SECRET.into()),
            nodes: &m3,
        },
    ];
    for ((id, _, _), mem) in tied.iter().zip(&tied_mems) {
        entries.push(ResolverKb {
            name: id.to_string(),
            kb_id: Some(id.to_string()),
            nodes: mem,
        });
    }
    let r = Resolver::new(entries, &readable).unwrap();
    let map = KbNodes {
        kb: MINI,
        ty: &ty,
        nodes: &map_nodes,
    };
    let tied: Vec<KbNodes> = tied
        .iter()
        .map(|(id, ty, ns)| KbNodes {
            kb: id,
            ty,
            nodes: ns,
        })
        .collect();
    let out = floor_model(&map, &tied, &r, audience).unwrap();
    valid(&serde_json::to_value(&out.0).unwrap()).unwrap();
    out
}

fn ids(m: &FloorModel) -> Vec<&str> {
    m.nodes.iter().map(|n| n.id.as_str()).collect()
}

#[test]
fn placement_anchors_lists_the_unanchored_and_never_names_a_hidden_host() {
    let (m, _) = mini_model(&tied_type(TIED_OK), Audience::Editor);
    assert_eq!(m.anchors.get("vm:1"), Some(&vec!["host:a".to_string()]));
    assert_eq!(
        m.unanchored,
        vec![Unanchored {
            node: "vm:2".into(),
            host: "host:gone".into()
        }],
        "vm:3 rests on an unreadable host: anchored nowhere, listed nowhere"
    );
    assert!(m.some_hidden);
    assert!(!serde_json::to_string(&m).unwrap().contains("host:secret"));
    // A mention is not a placement; resting on nothing is the view's gap.
    assert!(!m.anchors.contains_key("vm:5") && !m.anchors.contains_key("vm:4"));
    // A floor named by its label resolves (vm's `:FACET_LAYER: Platform`).
    assert!(m
        .nodes
        .iter()
        .filter(|n| n.kind == "vm")
        .all(|n| n.floor == "layer:platform"));
}

#[test]
fn regions_hold_members_on_one_floor_and_are_never_nodes() {
    let (m, _) = mini_model(&tied_type(TIED_OK), Audience::Editor);
    assert_eq!(
        m.regions.len(),
        1,
        "cluster:x spans two floors: a defect, left out"
    );
    let r = &m.regions[0];
    assert_eq!(
        (r.id.as_str(), r.floor.as_str()),
        ("cluster:c", "layer:platform")
    );
    assert_eq!(r.members, ["vm:1", "vm:2"]);
    assert!(
        !ids(&m).contains(&"cluster:c"),
        "members are never drawn twice"
    );
    assert!(
        !ids(&m).contains(&"team:x"),
        "a kind with no floor is not on one"
    );
}

#[test]
fn a_group_atom_carries_its_count_from_two() {
    let (m, _) = mini_model(&tied_type(TIED_OK), Audience::Editor);
    let q = |id: &str| m.nodes.iter().find(|n| n.id == id).unwrap().quantity;
    assert_eq!(q("bank:20"), Some(20));
    assert_eq!(q("bank:1"), None, "a count under 2 is no group");
    assert_eq!(q("host:a"), None);
}

#[test]
fn proposals_show_marked_to_editors_and_never_to_published_readers() {
    let (m, _) = mini_model(&tied_type(TIED_OK), Audience::Editor);
    assert!(m.nodes.iter().find(|n| n.id == "vm:p").unwrap().proposed);
    assert!(!ids(&m).contains(&"vm:r"), "rejected: only on request");
    let (p, _) = mini_model(&tied_type(TIED_OK), Audience::Published);
    assert!(!ids(&p).contains(&"vm:p") && !ids(&p).contains(&"vm:r"));
    assert!(!p.anchors.contains_key("vm:p"));
}

#[test]
fn only_the_covering_path_ties_and_via_names_the_step() {
    let (m, notes) = mini_model(&tied_type(TIED_OK), Audience::Editor);
    assert!(notes.is_empty(), "{notes:?}");
    let ties: Vec<(&str, &str, Vec<&str>)> = m
        .tie_links
        .iter()
        .map(|l| {
            (
                l.src.as_str(),
                l.dst.as_str(),
                l.via.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        ties,
        vec![
            ("proc:a", "host:a", vec!["step:1"]),
            ("proc:b", "vm:1", vec![]),
            ("step:1", "host:a", vec![]),
        ],
        "proc:b's body mention of host:b and proc:c's body-origin covers never tie"
    );
    let g = &m.tied[0];
    assert_eq!(g.group, "documents");
    let facets = |id: &str| g.nodes.iter().find(|n| n.id == id).unwrap().facets["layer"].clone();
    assert_eq!(facets("proc:a"), ["layer:physical"]);
    assert_eq!(facets("proc:b"), ["layer:platform"]);
    assert!(facets("proc:c").is_empty());
    assert_eq!(m.covered_by["host:a"].len(), 2);
}

#[test]
fn a_tied_kb_that_does_not_tie_in_is_left_out_and_said() {
    for (extra, why) in [
        (":TIES_TO: type:mini@1\n:COVERS: covers\n", "MAP_GROUP"),
        (
            ":TIES_TO: type:mini@2\n:COVERS: covers\n:MAP_GROUP: documents\n",
            "does not tie",
        ),
        (":TIES_TO: type:mini@1\n:MAP_GROUP: documents\n", "COVERS"),
        (
            ":TIES_TO: type:mini@1\n:COVERS: covers inverse depth 99\n:MAP_GROUP: documents\n",
            "COVERS",
        ),
    ] {
        let (m, notes) = mini_model(&tied_type(extra), Audience::Editor);
        assert!(m.tied.is_empty() && m.tie_links.is_empty(), "{extra}");
        assert_eq!(notes.len(), 1, "{extra}");
        assert!(notes[0].why.contains(why), "{extra}: {:?}", notes[0]);
    }
}

// ---- from the review: nothing excluded or foreign is named or followed ----

#[test]
fn a_node_is_external_only_when_its_kind_says_true() {
    let mut nodes = mini_nodes();
    nodes.push(n("site:far", "offsite", &[], ""));
    // a value other than true is not external, nor is a kind with no flag
    nodes.push(n("site:near", "nearsite", &[], ""));
    let docs = docs_nodes();
    let ok = tied_type(TIED_OK);
    let (m, _) = mini_model_with(
        nodes,
        &[(DOCS, &ok, &docs)],
        Vec::new(),
        Audience::Published,
    );
    let ext: Vec<&str> = m
        .nodes
        .iter()
        .filter(|n| n.external)
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ext, ["site:far"]);
    assert!(m.nodes.iter().any(|n| n.id == "site:near"));
    let json = serde_json::to_value(&m).unwrap();
    valid(&json).unwrap();
    // written only when true
    let near = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "site:near")
        .unwrap();
    assert!(near.get("external").is_none());
}

#[test]
fn a_hidden_or_excluded_placement_target_is_never_named() {
    let mut nodes = mini_nodes();
    nodes.push(n("vm:9", "vm", &[("hosted_on", "[[id:vm:p][p]]")], ""));
    nodes.push(n("vm:10", "vm", &[("hosted_on", "[[id:vm:r][r]]")], ""));
    let docs = docs_nodes();
    let secret = || vec![n("host:secret", "host", &[], "")];
    let ok = tied_type(TIED_OK);
    let (p, _) = mini_model_with(
        nodes.clone(),
        &[(DOCS, &ok, &docs)],
        secret(),
        Audience::Published,
    );
    let json = serde_json::to_string(&p).unwrap();
    assert!(
        !json.contains("vm:p") && !json.contains("vm:r"),
        "{:?}",
        p.unanchored
    );
    let (e, _) = mini_model_with(
        nodes.clone(),
        &[(DOCS, &ok, &docs)],
        secret(),
        Audience::Editor,
    );
    assert_eq!(
        e.anchors.get("vm:9"),
        Some(&vec!["vm:p".to_string()]),
        "an editor sees it"
    );
    assert!(
        !serde_json::to_string(&e).unwrap().contains("vm:r"),
        "rejected: for no one"
    );
    // No existence oracle: whether the unreadable KB holds the host or not,
    // the model is the same.
    let (with, _) = mini_model_with(
        nodes.clone(),
        &[(DOCS, &ok, &docs)],
        secret(),
        Audience::Editor,
    );
    let (without, _) = mini_model_with(nodes, &[(DOCS, &ok, &docs)], Vec::new(), Audience::Editor);
    assert_eq!(
        serde_json::to_value(&with).unwrap(),
        serde_json::to_value(&without).unwrap()
    );
}

#[test]
fn a_tie_ends_on_the_covering_relation_and_never_through_another_kb() {
    let mut docs = docs_nodes();
    // has-step straight to a host: no step covers it, so nothing is covered.
    docs.push(n(
        "proc:s",
        "procedure",
        &[("has_step", "[[id:host:b][b]]")],
        "",
    ));
    // A step written as another KB's is not this KB's step:1.
    docs.push(n(
        "proc:f",
        "procedure",
        &[("has_step", &format!("[[id:step:1?kb={SECRET}][1]]"))],
        "",
    ));
    let ok = tied_type(TIED_OK);
    let (m, _) = mini_model_with(
        mini_nodes(),
        &[(DOCS, &ok, &docs)],
        Vec::new(),
        Audience::Editor,
    );
    let from = |src: &str| m.tie_links.iter().filter(|l| l.src == src).count();
    assert_eq!(from("proc:s"), 0, "{:?}", m.tie_links);
    assert_eq!(from("proc:f"), 0, "{:?}", m.tie_links);
    assert_eq!(from("proc:a"), 1, "the composed path still ties");
}

#[test]
fn a_region_member_qualified_to_another_kb_is_not_this_kbs_node() {
    let mut nodes = mini_nodes();
    nodes.push(n(
        "cluster:q",
        "cluster",
        &[(
            "has_member",
            &format!("[[id:vm:1?kb={SECRET}][1]] [[id:vm:2][2]]"),
        )],
        "",
    ));
    let ok = tied_type(TIED_OK);
    let docs = docs_nodes();
    let (m, _) = mini_model_with(nodes, &[(DOCS, &ok, &docs)], Vec::new(), Audience::Editor);
    let q = m.regions.iter().find(|r| r.id == "cluster:q").unwrap();
    assert_eq!(q.members, ["vm:2"]);
}

#[test]
fn tied_groups_come_out_in_one_order_whatever_order_they_are_given() {
    const DOCS2: &str = "d9e8f7a6-5b4c-4d3e-8f2a-1b0c9d8e7f44";
    let ok = tied_type(TIED_OK);
    let docs = docs_nodes();
    let other = vec![n(
        "proc:z",
        "procedure",
        &[("covers", "[[id:host:b][b]]")],
        "",
    )];
    let order = |m: &FloorModel| m.tied.iter().map(|g| g.kb.clone()).collect::<Vec<_>>();
    let (a, _) = mini_model_with(
        mini_nodes(),
        &[(DOCS, &ok, &docs), (DOCS2, &ok, &other)],
        Vec::new(),
        Audience::Editor,
    );
    let (b, _) = mini_model_with(
        mini_nodes(),
        &[(DOCS2, &ok, &other), (DOCS, &ok, &docs)],
        Vec::new(),
        Audience::Editor,
    );
    assert_eq!(order(&a), order(&b));
    assert_eq!(
        serde_json::to_value(&a).unwrap(),
        serde_json::to_value(&b).unwrap()
    );
}

#[test]
fn only_a_node_in_the_model_can_hide_something() {
    // A world with nothing hidden from the model's own nodes...
    let nodes: Vec<Node> = mini_nodes()
        .into_iter()
        .filter(|n| n.id != "vm:3")
        .collect();
    let mut docs: Vec<Node> = docs_nodes()
        .into_iter()
        .filter(|n| n.id != "proc:h")
        .collect();
    // ... and a note that is no member (no kind of the tied type) linking
    // into the unreadable KB, reached through a member's step.
    let secret = format!("[[id:host:secret?kb={SECRET}][s]]");
    docs.push(n("note:x", "note", &[("covers", &secret)], ""));
    docs.push(n(
        "proc:n",
        "procedure",
        &[("has_step", "[[id:note:x][x]]")],
        "",
    ));
    let ok = tied_type(TIED_OK);
    let (m, _) = mini_model_with(
        nodes.clone(),
        &[(DOCS, &ok, &docs)],
        Vec::new(),
        Audience::Editor,
    );
    assert!(
        !m.some_hidden,
        "a link from outside the model hides nothing in it"
    );
    // The same link from a member does.
    docs.push(n("proc:m", "procedure", &[("covers", &secret)], ""));
    let (m, _) = mini_model_with(nodes, &[(DOCS, &ok, &docs)], Vec::new(), Audience::Editor);
    assert!(m.some_hidden);
}

// ---- D4: a vocabulary's values may be nodes of its kind, anywhere ----

fn bare_vocab_type() -> KbType {
    let text = [
        ":PROPERTIES:\n:ID: type:nodes\n:KIND: kb-type\n:TYPE_VERSION: 1\n:MAP: in\n:MAP_FACET: layer\n:END:\n#+title: N\n".to_string(),
        "* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:FACET: ordered\n:END:\n\
         ** Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\n"
            .to_string(),
        decl("Kind", "host", ":FACET_LAYER: layer:physical\n"),
        decl("Kind", "vm", ":FACET_LAYER: Platform\n"),
    ]
    .concat();
    let r = mae_kbtypes::read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    r.ty
}

fn nodes_model(nodes: Vec<Node>) -> Result<(FloorModel, Vec<MapNote>), MapRefusal> {
    let ty = bare_vocab_type();
    let mem = in_memory(&nodes);
    let all = |_: &str| true;
    let r = Resolver::new(
        vec![ResolverKb {
            name: MINI.into(),
            kb_id: Some(MINI.into()),
            nodes: &mem,
        }],
        &all,
    )
    .unwrap();
    let map = KbNodes {
        kb: MINI,
        ty: &ty,
        nodes: &nodes,
    };
    floor_model(&map, &[], &r, Audience::Editor)
}

#[test]
fn floors_come_from_the_type_note_and_from_nodes_of_the_vocabularys_kind() {
    let mut platform = n("layer:platform", "layer", &[("order", "2")], "");
    platform.title = "Platform".into();
    let nodes = vec![
        platform,
        // The type note's own value, also written as a node: one floor.
        n("layer:physical", "layer", &[("order", "9")], ""),
        // A proposed value is no floor.
        n(
            "layer:service",
            "layer",
            &[("order", "3"), ("proposal", "proposed")],
            "",
        ),
        n("host:a", "host", &[], ""),
        n("vm:1", "vm", &[], ""),
    ];
    let (m, notes) = nodes_model(nodes).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let floors: Vec<(&str, i64)> = m.floors.iter().map(|f| (f.id.as_str(), f.order)).collect();
    assert_eq!(floors, [("layer:physical", 1), ("layer:platform", 2)]);
    // A kind's floor resolves among node values too, by label as by id.
    assert_eq!(
        m.nodes.iter().find(|n| n.id == "vm:1").unwrap().floor,
        "layer:platform"
    );
    assert_eq!(
        m.nodes.iter().find(|n| n.id == "host:a").unwrap().floor,
        "layer:physical"
    );
    assert!(
        !m.nodes.iter().any(|n| n.kind == "layer"),
        "a value is no node on a floor"
    );
}

#[test]
fn a_value_node_without_an_order_refuses_the_map() {
    let nodes = vec![n("layer:x", "layer", &[], "")];
    assert_eq!(
        nodes_model(nodes).unwrap_err(),
        MapRefusal::FloorOrder {
            value: "layer:x".into()
        }
    );
}

// ---- D10 through the anchor index: ties to anchors, and conflicts ----

/// A body holding headlines with these ids, as a seed stores a note.
fn headlines(ids: &[&str]) -> String {
    ids.iter()
        .map(|id| format!("* Part\n:PROPERTIES:\n:ID: {id}\n:END:\nText.\n"))
        .collect()
}

/// A tie to an anchor inside a floor node ties to that node. A tie whose
/// target two KBs hold, or two nodes of one KB claim as an anchor, is drawn
/// nowhere and listed in `ambiguous`, never dropped and never picked.
#[test]
fn a_tie_to_an_anchor_ties_its_node_and_an_ambiguous_tie_is_reported() {
    const OTHER: &str = "e1f2a3b4-c5d6-4e7f-8a9b-0c1d2e3f4a55";
    let mut nodes = mini_nodes();
    for node in nodes.iter_mut() {
        match node.id.as_str() {
            "host:a" => node.body = headlines(&["rack:1"]),
            "host:b" | "vm:1" => node.body = headlines(&["part:x"]),
            _ => {}
        }
    }
    nodes.push(n("dup:x", "note", &[], ""));
    let docs = vec![
        n("proc:z", "procedure", &[("covers", "[[id:rack:1][r]]")], ""),
        n("proc:y", "procedure", &[("covers", "[[id:part:x][p]]")], ""),
        n("proc:w", "procedure", &[("covers", "[[id:dup:x][d]]")], ""),
    ];
    let other = vec![n("dup:x", "note", &[], "")];
    let ok = tied_type(TIED_OK);
    let (m, _) = mini_model_with(
        nodes,
        &[(DOCS, &ok, &docs), (OTHER, &ok, &other)],
        Vec::new(),
        Audience::Editor,
    );
    let ties: Vec<(&str, &str)> = m
        .tie_links
        .iter()
        .map(|l| (l.src.as_str(), l.dst.as_str()))
        .collect();
    assert!(ties.contains(&("proc:z", "host:a")), "{ties:?}");
    assert!(
        !ties.iter().any(|(s, _)| *s == "proc:y" || *s == "proc:w"),
        "an ambiguous tie was drawn: {ties:?}"
    );
    let mut kbs_w = vec![MINI.to_string(), OTHER.to_string()];
    kbs_w.sort();
    assert_eq!(
        m.ambiguous,
        vec![
            AmbiguousTarget {
                src_kb: DOCS.into(),
                src: "proc:w".into(),
                target: "dup:x".into(),
                kbs: kbs_w,
                nodes: Vec::new(),
            },
            AmbiguousTarget {
                src_kb: DOCS.into(),
                src: "proc:y".into(),
                target: "part:x".into(),
                kbs: vec![MINI.into()],
                nodes: vec!["host:b".into(), "vm:1".into()],
            },
        ]
    );
    // Reported in the model a reader receives.
    let v = serde_json::to_value(&m).unwrap();
    assert_eq!(v["ambiguous"].as_array().map(Vec::len), Some(2));
}
