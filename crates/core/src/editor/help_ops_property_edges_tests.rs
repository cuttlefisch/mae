//! ADR-121 T1b: the editor's graph surfaces follow `kb_show_property_edges`.
//! Under the default (`declared`) every surface is what it was; under `all`
//! each shows the property edges; a layer that cannot read them says so.

use super::{render_kb_node_for_query, render_kb_node_with_store};
use crate::editor::Editor;
use mae_kb::query::{CozoQueryLayer, KbQueryLayer};
use mae_kb::store::{HealthReport, KbStore, KbStoreError, Link, SearchHit, SubGraph};
use mae_kb::{CozoKbStore, KnowledgeBase, Node, NodeKind, PropertyEdgeReading};
use std::sync::Arc;

const DECLARED: PropertyEdgeReading = PropertyEdgeReading::Declared;
const ALL: PropertyEdgeReading = PropertyEdgeReading::All;

/// `svc:cart` names its owner only in its own drawer, and links the db in
/// prose; `team:x` is reached by nothing else.
fn nodes() -> Vec<Node> {
    let mut cart = Node::new(
        "svc:cart",
        "Cart",
        NodeKind::Note,
        "Calls [[id:svc:db][the db]].",
    );
    cart.properties
        .insert("owned_by".into(), "[[id:team:x][X]]".into());
    cart.properties
        .insert("see_also".into(), "[[id:doc:gone]]".into());
    vec![
        cart,
        Node::new("team:x", "Team X", NodeKind::Note, "The team."),
        Node::new("svc:db", "Database", NodeKind::Note, "The db."),
    ]
}

fn store() -> (tempfile::TempDir, Arc<CozoKbStore>) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(CozoKbStore::open(tmp.path().join("kb")).unwrap());
    for n in nodes() {
        store.insert_node(&n).unwrap();
    }
    (tmp, store)
}

fn kb() -> KnowledgeBase {
    let mut kb = KnowledgeBase::new();
    for n in nodes() {
        kb.insert(n);
    }
    kb
}

fn editor() -> Editor {
    let mut e = Editor::new();
    for n in nodes() {
        e.kb.primary.insert(n);
    }
    e
}

#[test]
fn the_option_is_declared_by_default_and_refuses_a_typo() {
    let mut e = Editor::new();
    assert_eq!(
        e.get_option("kb_show_property_edges").unwrap().0,
        "declared"
    );
    assert_eq!(e.kb.property_edges, DECLARED);
    e.set_option("kb-show-property-edges", "ALL").unwrap();
    assert_eq!(e.kb.property_edges, ALL);
    assert_eq!(e.get_option("kb_show_property_edges").unwrap().0, "all");
    assert!(e.set_option("kb_show_property_edges", "every").is_err());
    assert_eq!(e.kb.property_edges, ALL, "a refused value changes nothing");
    e.set_option("kb_show_property_edges", "declared").unwrap();
    assert_eq!(e.kb.property_edges, DECLARED);
}

#[test]
fn the_help_page_shows_a_property_backlink_only_under_all() {
    let (_t, store) = store();
    let layer = CozoQueryLayer::new(store);
    let (declared, _) = render_kb_node_for_query(&layer, "team:x", DECLARED);
    assert!(!declared.contains("svc:cart"), "{declared}");
    let (all, links) = render_kb_node_for_query(&layer, "team:x", ALL);
    assert!(all.contains("owned_by ← svc:cart"), "{all}");
    assert!(all.contains("Backlinks (1)"), "{all}");
    assert!(
        links.iter().any(|l| l.target == "svc:cart"),
        "the backlink is followable"
    );

    let (out, _) = render_kb_node_for_query(&layer, "svc:cart", ALL);
    assert!(
        out.contains("owned_by → team:x") && out.contains("svc:db"),
        "{out}"
    );
    let (out, _) = render_kb_node_for_query(&layer, "svc:cart", DECLARED);
    assert!(!out.contains("team:x"), "{out}");
}

#[test]
fn the_in_memory_help_page_follows_the_reading() {
    let kb = kb();
    let (declared, _) = render_kb_node_with_store(&kb, "team:x", |_| None, None, DECLARED);
    assert!(!declared.contains("svc:cart"), "{declared}");
    let (all, _) = render_kb_node_with_store(&kb, "team:x", |_| None, None, ALL);
    assert!(all.contains("owned_by ← svc:cart"), "{all}");
}

/// A layer that reads `links` only: every `*_for` reader is the trait's
/// default, so `all` answers `NotSupported`.
struct LinksOnly(CozoQueryLayer);
impl KbQueryLayer for LinksOnly {
    fn get(&self, id: &str) -> Option<Node> {
        self.0.get(id)
    }
    fn contains(&self, id: &str) -> bool {
        self.0.contains(id)
    }
    fn search(&self, q: &str, n: usize) -> Result<Vec<SearchHit>, KbStoreError> {
        self.0.search(q, n)
    }
    fn links_from(&self, id: &str) -> Result<Vec<Link>, KbStoreError> {
        self.0.links_from(id)
    }
    fn links_to(&self, id: &str) -> Result<Vec<Link>, KbStoreError> {
        self.0.links_to(id)
    }
    fn list_ids(&self, p: Option<&str>) -> Result<Vec<String>, KbStoreError> {
        self.0.list_ids(p)
    }
    fn id_title_pairs(&self, p: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        self.0.id_title_pairs(p)
    }
    fn health_report(&self) -> Result<Option<HealthReport>, KbStoreError> {
        self.0.health_report()
    }
    fn neighborhood(&self, id: &str, d: u32) -> Result<Option<SubGraph>, KbStoreError> {
        self.0.neighborhood(id, d)
    }
}

#[test]
fn a_layer_without_property_edges_shows_links_and_says_so() {
    let (_t, store) = store();
    let layer = LinksOnly(CozoQueryLayer::new(store));
    let (page, _) = render_kb_node_for_query(&layer, "svc:cart", ALL);
    assert!(page.contains("(property links not shown:"), "{page}");
    assert!(
        page.contains("kb_show_property_edges"),
        "the note names the option: {page}"
    );
    assert!(
        page.contains("svc:db"),
        "the note-text links are still shown: {page}"
    );
    let (page, _) = render_kb_node_for_query(&layer, "svc:cart", DECLARED);
    assert!(!page.contains("property links not shown"), "{page}");
}

fn graph_ids(e: &Editor) -> std::collections::BTreeSet<String> {
    e.buffers
        .iter()
        .find_map(|b| b.graph_view())
        .map(|gv| gv.scene.nodes.iter().map(|n| n.id.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn the_graph_view_walks_property_edges_only_under_all() {
    let mut e = editor();
    e.kb_graph_include_backlinks = true;
    e.kb_graph_view_open(Some("team:x".into()), Some(1));
    assert!(!graph_ids(&e).contains("svc:cart"), "{:?}", graph_ids(&e));
    e.kb_graph_view_close();

    e.set_option("kb_show_property_edges", "all").unwrap();
    e.kb_graph_view_open(Some("team:x".into()), Some(1));
    assert!(graph_ids(&e).contains("svc:cart"), "{:?}", graph_ids(&e));
}

#[test]
fn the_health_report_counts_property_edges_only_under_all() {
    let (_t, store) = store();
    let mut e = Editor::new();
    e.kb.store = Some(store);
    let (declared, note) = e.kb_health_report_for_display();
    let declared = declared.expect("the store has a report");
    assert!(note.is_none());
    assert!(declared.orphan_ids.contains(&"team:x".to_string()));
    assert!(declared.broken_links.is_empty());

    e.set_option("kb_show_property_edges", "all").unwrap();
    let (all, note) = e.kb_health_report_for_display();
    let all = all.unwrap();
    assert!(note.is_none(), "a local store reads property edges");
    assert!(!all.orphan_ids.contains(&"team:x".to_string()));
    assert_eq!(all.broken_links.len(), 1);
    assert_eq!(all.broken_links[0].target, "doc:gone");

    e.show_kb_health_report();
    let text = e
        .buffers
        .iter()
        .find(|b| b.name == "*KB Health*")
        .unwrap()
        .text();
    assert!(text.contains("Property links: all"), "{text}");
}

#[test]
fn the_default_health_report_says_nothing_new() {
    let (_t, store) = store();
    let mut e = Editor::new();
    e.kb.store = Some(store);
    e.show_kb_health_report();
    let text = e
        .buffers
        .iter()
        .find(|b| b.name == "*KB Health*")
        .unwrap()
        .text();
    assert!(!text.contains("Property links"), "{text}");
}

#[test]
fn the_broken_link_warning_sees_a_broken_property_link_only_under_all() {
    let mut e = editor();
    let mut daily = Node::new(
        "daily:2026-11-29",
        "Today",
        NodeKind::Note,
        "Fine [[id:svc:db]].",
    );
    daily
        .properties
        .insert("blocked_by".into(), "[[id:task:gone]]".into());
    e.kb.primary.insert(daily);
    let mut buf = crate::buffer::Buffer::new();
    buf.name = "daily:2026-11-29".into();
    e.buffers.push(buf);
    let idx = e.buffers.len() - 1;
    e.switch_to_buffer(idx);

    e.set_status("");
    e.validate_kb_links_on_save();
    assert!(!e.status_msg.contains("broken link"), "{}", e.status_msg);

    e.set_option("kb_show_property_edges", "all").unwrap();
    e.validate_kb_links_on_save();
    assert!(e.status_msg.contains("1 broken link"), "{}", e.status_msg);
}
