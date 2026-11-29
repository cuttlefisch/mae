//! ADR-121 T1b: every reader of the graph under a `PropertyEdgeReading`.
//! `Declared` is `links` alone, unchanged on every reader; `All` adds the
//! property edges, each fact once; the store, the in-memory KB and every
//! query layer agree; and the `links` readers kb_build and the typed repair
//! use never see a property edge.

use super::*;
use crate::query::{CozoQueryLayer, FederatedQuery, InMemoryQueryLayer, KbQueryLayer};
use crate::store::SearchHit;
use crate::{KnowledgeBase, OffThreadQueryLayer, PropertyEdgeReading};
use proptest::prelude::*;
use std::collections::BTreeSet;
use std::sync::Arc;

const DECLARED: PropertyEdgeReading = PropertyEdgeReading::Declared;
const ALL: PropertyEdgeReading = PropertyEdgeReading::All;

/// A link as every column a reader returns, so "equal" means equal.
type Row = (String, String, String, Option<String>, String, String);

fn row(l: &Link) -> Row {
    (
        l.src.clone(),
        l.dst.clone(),
        l.rel_type.clone(),
        l.display.clone(),
        format!("{:.3}", l.weight),
        format!("{:.3}", l.confidence),
    )
}

fn rows(links: &[Link]) -> Vec<Row> {
    let mut v: Vec<Row> = links.iter().map(row).collect();
    v.sort();
    v
}

fn facts(links: &[Link]) -> BTreeSet<(String, String, String)> {
    links
        .iter()
        .map(|l| (l.src.clone(), l.dst.clone(), l.rel_type.clone()))
        .collect()
}

fn fact(s: &str, d: &str, r: &str) -> (String, String, String) {
    (s.into(), d.into(), r.into())
}

fn node(id: &str, body: &str, props: &[(&str, &str)]) -> Node {
    let mut n = Node::new(id, id, NodeKind::Note, body);
    for (k, v) in props {
        n.properties.insert((*k).into(), (*v).into());
    }
    n
}

/// - `svc:cart` writes `depends-on` to the db in prose and `DEPENDS_ON` in
///   its own drawer (one fact), and a headline drawer's `RUNS_ON` (the body
///   row it also makes is the same written link);
/// - `svc:pay` reaches `host:a` and a missing node only through properties;
/// - `team:x` is reached only through a property: an orphan of `links`.
fn shop() -> Vec<Node> {
    vec![
        node(
            "svc:cart",
            "Calls [[id:svc:pay][pay]] and [[id:svc:db?rel=depends-on][db]].\n\n\
             * Ops\n:PROPERTIES:\n:RUNS_ON: [[id:host:a][a]]\n:END:\n",
            &[
                ("owned_by", "[[id:team:x][X]]"),
                ("DEPENDS_ON", "[[id:svc:db][db]]"),
            ],
        ),
        node(
            "svc:pay",
            "Pays.",
            &[
                ("runs_on", "[[id:host:a]]"),
                ("see_also", "[[id:doc:gone]]"),
            ],
        ),
        node("team:x", "The team.", &[]),
        node("host:a", "A host.", &[]),
        node("svc:db", "The database.", &[]),
    ]
}

fn store_of(nodes: &[Node]) -> (tempfile::TempDir, Arc<CozoKbStore>) {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    for n in nodes {
        store.insert_node(n).unwrap();
    }
    (tmp, Arc::new(store))
}

fn kb_of(nodes: &[Node]) -> KnowledgeBase {
    let mut kb = KnowledgeBase::new();
    for n in nodes {
        kb.insert(n.clone());
    }
    kb
}

#[test]
fn all_adds_exactly_the_property_facts_each_once() {
    let (_t, store) = store_of(&shop());
    assert_eq!(
        facts(&store.all_edges(DECLARED).unwrap()),
        [
            fact("svc:cart", "host:a", "references"),
            fact("svc:cart", "svc:db", "depends-on"),
            fact("svc:cart", "svc:pay", "references"),
        ]
        .into(),
        "the default reading is links"
    );
    assert_eq!(
        facts(&store.all_edges(ALL).unwrap()),
        [
            // The drawer link's body row is the same written link as its
            // property row: one fact, the property's relation.
            fact("svc:cart", "host:a", "runs_on"),
            // Prose `depends-on` and drawer `DEPENDS_ON` match: one fact,
            // the body's spelling.
            fact("svc:cart", "svc:db", "depends-on"),
            fact("svc:cart", "svc:pay", "references"),
            fact("svc:cart", "team:x", "owned_by"),
            fact("svc:pay", "doc:gone", "see_also"),
            fact("svc:pay", "host:a", "runs_on"),
        ]
        .into()
    );
}

#[test]
fn the_three_store_readers_agree_on_every_node() {
    let (_t, store) = store_of(&shop());
    for reading in [DECLARED, ALL] {
        let all = store.all_edges(reading).unwrap();
        for id in [
            "svc:cart", "svc:pay", "team:x", "host:a", "svc:db", "doc:gone",
        ] {
            let from: Vec<Link> = all.iter().filter(|l| l.src == id).cloned().collect();
            let to: Vec<Link> = all.iter().filter(|l| l.dst == id).cloned().collect();
            assert_eq!(
                rows(&store.edges_from(id, reading).unwrap()),
                rows(&from),
                "{id} {reading:?}"
            );
            assert_eq!(
                rows(&store.edges_to(id, reading).unwrap()),
                rows(&to),
                "{id} {reading:?}"
            );
        }
    }
}

/// A health report's edge half: total links, orphans, broken links, hubs.
type Parts = (usize, Vec<String>, Vec<Row>, Vec<(String, usize)>);

/// The health report of `links` as it was computed before T1b: Datalog over
/// `links` and `nodes`. The oracle for the default report.
fn datalog_oracle(store: &CozoKbStore) -> Parts {
    let q = |s: &str| store.run_immut(s).unwrap().rows;
    let str_at = |r: &Vec<DataValue>, i: usize| r[i].get_str().unwrap().to_string();
    let total_links = q("?[src, dst, rt] := *links{src, dst, rel_type: rt}").len();
    let orphans: Vec<String> = q(
        "has_links[id] := *links{src: id}\nhas_links[id] := *links{dst: id}\n\
         ?[id] := *nodes{id, title}, not has_links[id], title != ''",
    )
    .iter()
    .map(|r| str_at(r, 0))
    .collect();
    let broken: Vec<Row> = q("exists[id] := *nodes{id, title}, title != ''\n\
         ?[src, dst, rt] := *links{src, dst, rel_type: rt}, not exists[dst]")
    .iter()
    .map(|r| {
        (
            str_at(r, 0),
            str_at(r, 1),
            str_at(r, 2),
            None,
            String::new(),
            String::new(),
        )
    })
    .collect();
    let mut in_deg: std::collections::HashMap<String, usize> = Default::default();
    for r in q("in_deg[dst, id] := *links{dst, src: id}\n?[dst, id] := in_deg[dst, id]") {
        *in_deg.entry(str_at(&r, 0)).or_default() += 1;
    }
    (
        total_links,
        orphans,
        broken,
        crate::top_hubs(in_deg.into_iter().collect()),
    )
}

fn report_parts(r: &HealthReport) -> Parts {
    let broken = r
        .broken_links
        .iter()
        .map(|b| {
            (
                b.source.clone(),
                b.target.clone(),
                b.rel_type.clone(),
                None,
                String::new(),
                String::new(),
            )
        })
        .collect();
    (
        r.total_links,
        r.orphan_ids.clone(),
        broken,
        r.hub_nodes.clone(),
    )
}

#[test]
fn the_default_health_report_is_the_datalog_report_of_links() {
    // A dangling body link too, so the broken-link half is not vacuous.
    let mut nodes = shop();
    nodes.push(node("note:n", "See [[id:nowhere]] and [[id:svc:db]].", &[]));
    let (_t, store) = store_of(&nodes);
    let report = store.health_report().unwrap();
    assert_eq!(report_parts(&report), datalog_oracle(&store));
    assert!(!report.broken_links.is_empty() && !report.orphan_ids.is_empty());
    let declared = store.health_report_for(DECLARED).unwrap();
    assert_eq!(report_parts(&declared), report_parts(&report));
}

#[test]
fn the_all_health_report_counts_property_facts() {
    let (_t, store) = store_of(&shop());
    let declared = store.health_report_for(DECLARED).unwrap();
    assert_eq!(declared.orphan_ids, vec!["team:x".to_string()]);
    assert!(declared.broken_links.is_empty());

    let all = store.health_report_for(ALL).unwrap();
    assert_eq!(all.total_links, 6, "facts, never origins");
    assert!(all.orphan_ids.is_empty(), "team:x is reached by a property");
    let broken: Vec<(&str, &str, &str)> = all
        .broken_links
        .iter()
        .map(|b| (b.source.as_str(), b.target.as_str(), b.rel_type.as_str()))
        .collect();
    assert_eq!(broken, vec![("svc:pay", "doc:gone", "see_also")]);
    assert_eq!(all.hub_nodes.first(), Some(&("host:a".to_string(), 2)));
    assert_eq!(all.by_rel_type.get("runs_on"), Some(&2));
    assert_eq!(all.total_nodes, declared.total_nodes);
}

#[test]
fn the_links_readers_never_see_a_property_edge() {
    // kb_build counts and the typed repair read these; the union must never
    // reach them, whatever a surface reads.
    let (_t, store) = store_of(&shop());
    let links = facts(&store.load_all_links().unwrap());
    assert!(links
        .iter()
        .all(|(_, _, rel)| rel == "references" || rel == "depends-on"));
    assert_eq!(
        facts(&KbStore::links_from(&*store, "svc:pay").unwrap()),
        BTreeSet::new()
    );
    assert_eq!(
        facts(&KbStore::links_to(&*store, "team:x").unwrap()),
        BTreeSet::new()
    );
    assert_eq!(
        store.health_report().unwrap().orphan_ids,
        vec!["team:x".to_string()]
    );
    assert!(!store
        .compute_in_degree_map()
        .unwrap()
        .contains_key("team:x"));
    let n = store.neighborhood("svc:pay", 2).unwrap();
    assert!(n.edges.iter().all(|(_, _, rel)| rel != "runs_on"));
    let layer = CozoQueryLayer::new(store.clone());
    assert_eq!(
        facts(&layer.links_from("svc:pay").unwrap()),
        BTreeSet::new()
    );
    assert!(layer.linked_in_degree().unwrap().get("host:a") == Some(&1));
}

#[test]
fn the_neighborhood_follows_the_reading() {
    let (_t, store) = store_of(&shop());
    let ids = |g: &SubGraph| {
        g.nodes
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<BTreeSet<_>>()
    };
    let declared = store.neighborhood_for("team:x", 2, DECLARED).unwrap();
    assert_eq!(ids(&declared), ["team:x".to_string()].into());
    let all = store.neighborhood_for("team:x", 1, ALL).unwrap();
    assert_eq!(
        ids(&all),
        ["team:x".to_string(), "svc:cart".to_string()].into()
    );
    assert!(all
        .edges
        .contains(&("svc:cart".into(), "team:x".into(), "owned_by".into())));
}

#[test]
fn every_local_layer_answers_all_with_the_stores_edges() {
    let nodes = shop();
    let (_t, store) = store_of(&nodes);
    let cozo = Arc::new(CozoQueryLayer::new(store.clone()));
    let cached =
        crate::cache::CachedQueryLayer::new(Box::new(CozoQueryLayer::new(store.clone())), 8);
    let s2 = store.clone();
    let off = OffThreadQueryLayer::spawn("t1b", move || CozoQueryLayer::new(s2)).unwrap();
    let fed = FederatedQuery::new(cozo.clone());
    let layers: Vec<(&str, &dyn KbQueryLayer)> = vec![
        ("cozo", &*cozo),
        ("cached", &cached),
        ("off-thread", &off),
        ("federated", &fed),
    ];
    for (name, l) in layers {
        for id in ["svc:cart", "host:a", "team:x"] {
            assert_eq!(
                rows(&l.edges_from(id, ALL).unwrap()),
                rows(&store.edges_from(id, ALL).unwrap()),
                "{name} edges_from {id}"
            );
            assert_eq!(
                rows(&l.edges_to(id, ALL).unwrap()),
                rows(&store.edges_to(id, ALL).unwrap()),
                "{name} edges_to {id}"
            );
            assert_eq!(
                rows(&l.edges_from(id, DECLARED).unwrap()),
                rows(&l.links_from(id).unwrap()),
                "{name}: declared is links"
            );
        }
        let h = l
            .health_report_for(ALL)
            .unwrap()
            .expect("a store has a report");
        assert_eq!(h.orphan_ids, Vec::<String>::new(), "{name}");
        assert_eq!(
            h.hub_nodes.first(),
            Some(&("host:a".to_string(), 2)),
            "{name}"
        );
        let g = l
            .neighborhood_for("team:x", 1, ALL)
            .unwrap()
            .expect("root exists");
        assert_eq!(g.nodes.len(), 2, "{name}");
        let in_degree = l.linked_in_degree_for(ALL).unwrap();
        if name == "federated" {
            // A federation sums its instances' maps in its health report and
            // keeps none of its own, under either reading.
            assert_eq!(in_degree, l.linked_in_degree().unwrap());
        } else {
            assert_eq!(in_degree.get("team:x"), Some(&1), "{name}");
        }
    }

    let mem = InMemoryQueryLayer::new(kb_of(&nodes));
    assert_eq!(
        rows(&mem.edges_to("host:a", ALL).unwrap()),
        rows(&store.edges_to("host:a", ALL).unwrap())
    );
    assert_eq!(
        mem.linked_in_degree_for(ALL).unwrap().get("team:x"),
        Some(&1)
    );
}

/// A layer that overrides no reader: what the trait's defaults answer.
/// `links_from` and its kin answer, so `Declared` is seen to reach them.
struct LinksOnly;
impl KbQueryLayer for LinksOnly {
    fn get(&self, _: &str) -> Option<Node> {
        None
    }
    fn contains(&self, _: &str) -> bool {
        false
    }
    fn search(&self, _: &str, _: usize) -> Result<Vec<SearchHit>, KbStoreError> {
        Ok(Vec::new())
    }
    fn links_from(&self, id: &str) -> Result<Vec<Link>, KbStoreError> {
        Ok(vec![Link {
            src: id.into(),
            dst: "x".into(),
            rel_type: "references".into(),
            display: None,
            weight: 1.0,
            confidence: 1.0,
        }])
    }
    fn links_to(&self, _: &str) -> Result<Vec<Link>, KbStoreError> {
        Ok(Vec::new())
    }
    fn list_ids(&self, _: Option<&str>) -> Result<Vec<String>, KbStoreError> {
        Ok(Vec::new())
    }
    fn id_title_pairs(&self, _: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        Ok(Vec::new())
    }
    fn health_report(&self) -> Result<Option<HealthReport>, KbStoreError> {
        Ok(None)
    }
    fn neighborhood(&self, _: &str, _: u32) -> Result<Option<SubGraph>, KbStoreError> {
        Ok(None)
    }
}

fn assert_unsupported(e: KbStoreError) {
    assert!(
        matches!(&e, KbStoreError::NotSupported(m) if m.contains("kb_show_property_edges")),
        "{e:?}"
    );
}

#[test]
fn a_layer_that_cannot_read_property_edges_says_so() {
    let l = LinksOnly;
    assert_eq!(
        facts(&l.edges_from("a", DECLARED).unwrap()),
        [fact("a", "x", "references")].into()
    );
    assert!(l.health_report_for(DECLARED).unwrap().is_none());
    assert_unsupported(l.edges_from("a", ALL).unwrap_err());
    assert_unsupported(l.edges_to("a", ALL).unwrap_err());
    assert_unsupported(l.health_report_for(ALL).unwrap_err());
    assert_unsupported(l.neighborhood_for("a", 1, ALL).unwrap_err());
    assert_unsupported(l.linked_in_degree_for(ALL).unwrap_err());
}

#[cfg(feature = "remote-hub")]
#[test]
fn the_remote_hub_cannot_read_property_edges_and_says_so() {
    let hub = crate::remote_hub::RemoteHubQueryLayer::new(crate::federation::RemoteHubConfig {
        base_url: "http://127.0.0.1:9".to_string(),
        hub_kb_id: "k".to_string(),
        auth: crate::federation::RemoteHubAuth::Command("true".to_string()),
    });
    assert_unsupported(hub.edges_from("a", ALL).unwrap_err());
    assert_unsupported(hub.edges_to("a", ALL).unwrap_err());
    assert_unsupported(hub.health_report_for(ALL).unwrap_err());
}

#[test]
fn the_in_memory_graph_follows_the_reading() {
    let kb = kb_of(&shop());
    let spec = crate::SubgraphSpec {
        starter_nodes: vec!["team:x".into()],
        max_depth: 1,
        include_backlinks: true,
        node_cap: None,
        include_body: false,
        required_tag: None,
    };
    let ids = |r: &crate::SubgraphResult| {
        r.nodes
            .iter()
            .map(|n| n.id.clone())
            .collect::<BTreeSet<_>>()
    };
    for declared in [
        kb.extract_subgraph(&spec),
        kb.extract_subgraph_for(&spec, DECLARED),
    ] {
        assert_eq!(ids(&declared), ["team:x".to_string()].into());
    }
    let all = kb.extract_subgraph_for(&spec, ALL);
    assert_eq!(
        ids(&all),
        ["team:x".to_string(), "svc:cart".to_string()].into()
    );
    assert!(all
        .links
        .iter()
        .any(|l| l.source == "svc:cart" && l.target == "team:x" && l.rel_type == "owned_by"));

    let d = kb.hop_distances_from_for("team:x", ALL);
    assert_eq!(d.get("svc:pay"), Some(&2), "team:x <- cart -> pay");
    assert_eq!(kb.hop_distances_from("team:x").len(), 1);

    let full = kb.extract_full_corpus_for(None, &Default::default(), false, ALL);
    let edge = |r: &crate::SubgraphResult, s: &str, t: &str| {
        r.links
            .iter()
            .chain(&r.boundary_links)
            .any(|l| l.source == s && l.target == t)
    };
    assert!(edge(&full, "svc:pay", "host:a"));
    assert!(
        edge(&full, "svc:pay", "doc:gone"),
        "a dangling property edge is a boundary link"
    );
    let plain = kb.extract_full_corpus(None, &Default::default(), false);
    assert!(!edge(&plain, "svc:pay", "host:a"));
}

// --- Generated KBs: the store, the in-memory KB and the graph adjacency
// agree on every reader, for both readings. ---

const IDS: [&str; 5] = ["n:a", "n:b", "n:c", "n:d", "n:e"];
const RELS: [&str; 5] = [
    "depends-on",
    "depends_on",
    "DEPENDS_ON",
    "runs_on",
    "see-also",
];

fn link_text(dst: usize, rel: Option<usize>) -> String {
    match rel {
        Some(r) => format!("[[id:{}?rel={}]]", IDS[dst], RELS[r]),
        None => format!("[[id:{}]]", IDS[dst]),
    }
}

prop_compose! {
    fn arb_node(i: usize)(
        prose in proptest::collection::vec((0..IDS.len(), proptest::option::of(0..RELS.len())), 0..3),
        own in proptest::collection::vec((0..RELS.len(), 0..IDS.len()), 0..3),
        drawer in proptest::collection::vec((0..RELS.len(), 0..IDS.len()), 0..3),
        drawer_id in proptest::option::of(proptest::bool::ANY),
    ) -> Node {
        let mut body: String = prose.iter().map(|(d, r)| link_text(*d, *r) + " ").collect();
        if !drawer.is_empty() {
            body.push_str("\n* Part\n:PROPERTIES:\n");
            match drawer_id {
                // Some(true): this node's own ID (#1075's shape); Some(false):
                // another node's, so the drawer is not this node's.
                Some(true) => body.push_str(&format!(":ID: {}\n", IDS[i])),
                Some(false) => body.push_str(":ID: other\n"),
                None => {}
            }
            for (k, d) in &drawer {
                body.push_str(&format!(":{}: {}\n", RELS[*k].replace('-', "_"), link_text(*d, None)));
            }
            body.push_str(":END:\n");
        }
        let mut n = Node::new(IDS[i], IDS[i], NodeKind::Note, body);
        for (k, d) in own {
            n.properties.insert(RELS[k].replace('-', "_"), link_text(d, None));
        }
        n
    }
}

fn arb_kb() -> impl Strategy<Value = Vec<Node>> {
    (arb_node(0), arb_node(1), arb_node(2), arb_node(3)).prop_map(|(a, b, c, d)| vec![a, b, c, d])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, ..ProptestConfig::default() })]

    #[test]
    fn the_store_and_the_in_memory_kb_read_the_same_graph(nodes in arb_kb()) {
        let (_t, store) = store_of(&nodes);
        let kb = kb_of(&nodes);
        for reading in [DECLARED, ALL] {
            prop_assert_eq!(rows(&kb.all_edges(reading)), rows(&store.all_edges(reading).unwrap()));
            for id in IDS {
                prop_assert_eq!(rows(&kb.edges_from(id, reading)), rows(&store.edges_from(id, reading).unwrap()));
                prop_assert_eq!(rows(&kb.edges_to(id, reading)), rows(&store.edges_to(id, reading).unwrap()));
            }
        }
        // Declared is links, and All only adds: every links fact is in All
        // under its match key.
        let key = |l: &Link| (l.src.clone(), l.dst.clone(), crate::rel_match_key(&l.rel_type));
        let all: BTreeSet<_> = store.all_edges(ALL).unwrap().iter().map(key).collect();
        let drawer = store.drawer_dups(None).unwrap();
        for l in store.load_all_links().unwrap() {
            if !drawer.contains(&(l.src.clone(), l.dst.clone(), l.rel_type.clone())) {
                prop_assert!(all.contains(&key(&l)), "{:?}", l);
            }
        }
        prop_assert_eq!(rows(&store.all_edges(DECLARED).unwrap()), rows(&store.load_all_links().unwrap()));
    }

    #[test]
    fn the_graph_adjacency_reaches_exactly_the_readings_targets(nodes in arb_kb()) {
        let kb = kb_of(&nodes);
        for reading in [DECLARED, ALL] {
            let adj = kb.adjacency(reading);
            for n in &nodes {
                let targets: BTreeSet<String> = kb.edges_from(&n.id, reading).into_iter().map(|l| l.dst).collect();
                let out: Vec<String> = adj.out_ids(n);
                prop_assert_eq!(out.len(), targets.len(), "one edge per target: {:?}", out);
                prop_assert_eq!(out.into_iter().collect::<BTreeSet<_>>(), targets);
                let sources: BTreeSet<String> = kb.edges_to(&n.id, reading).into_iter().map(|l| l.src).collect();
                prop_assert_eq!(adj.in_ids(&n.id).into_iter().collect::<BTreeSet<_>>(), sources);
            }
        }
    }
}

/// An instance that reads `links` only and records one incoming link to
/// `p:lone`, a node of the primary.
struct LinksOnlyInstance;
impl KbQueryLayer for LinksOnlyInstance {
    fn get(&self, _: &str) -> Option<Node> {
        None
    }
    fn contains(&self, _: &str) -> bool {
        false
    }
    fn search(&self, _: &str, _: usize) -> Result<Vec<SearchHit>, KbStoreError> {
        Ok(Vec::new())
    }
    fn links_from(&self, _: &str) -> Result<Vec<Link>, KbStoreError> {
        Ok(Vec::new())
    }
    fn links_to(&self, _: &str) -> Result<Vec<Link>, KbStoreError> {
        Ok(Vec::new())
    }
    fn list_ids(&self, _: Option<&str>) -> Result<Vec<String>, KbStoreError> {
        Ok(Vec::new())
    }
    fn id_title_pairs(&self, _: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        Ok(Vec::new())
    }
    fn health_report(&self) -> Result<Option<HealthReport>, KbStoreError> {
        Ok(None)
    }
    fn neighborhood(&self, _: &str, _: u32) -> Result<Option<SubGraph>, KbStoreError> {
        Ok(None)
    }
    fn linked_in_degree(&self) -> Result<std::collections::HashMap<String, usize>, KbStoreError> {
        Ok([("p:lone".to_string(), 1)].into())
    }
}

#[test]
fn an_instance_without_property_edges_still_counts_its_links_in_degree() {
    // Orphan cleanup deletes what this report lists (#1106): an instance that
    // cannot read `all` must not drop the incoming links it does know.
    let (_t, store) = store_of(&[node("p:lone", "Linked from the instance only.", &[])]);
    let mut fed = FederatedQuery::new(Arc::new(CozoQueryLayer::new(store)));
    fed.add_instance("inst".into(), 1, Arc::new(LinksOnlyInstance));
    let declared = fed.health_report_for(DECLARED).unwrap().unwrap();
    assert!(declared.orphan_ids.is_empty(), "{:?}", declared.orphan_ids);
    let all = fed.health_report_for(ALL).unwrap().unwrap();
    assert!(all.orphan_ids.is_empty(), "{:?}", all.orphan_ids);
}
