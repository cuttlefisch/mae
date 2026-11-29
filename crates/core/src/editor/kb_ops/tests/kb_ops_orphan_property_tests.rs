//! #1106: `kb_cleanup_orphans` counts property references. A note another note
//! reaches only through a property link is not an orphan, and survives; a note
//! nothing reaches is still removed; a layer that cannot read property links
//! refuses rather than delete on `links` alone.

use super::*;
use mae_kb::query::{CozoQueryLayer, KbQueryLayer};
use mae_kb::store::{HealthReport, KbStoreError, Link, SearchHit, SubGraph};
use mae_kb::{KbStore, Node, NodeKind};
use std::sync::Arc;

/// `svc:cart` names `team:x` only in its own property drawer; `user:alone`
/// is linked by nothing and links nothing.
fn nodes() -> Vec<Node> {
    let mut cart = Node::new("svc:cart", "Cart", NodeKind::Note, "The cart.");
    cart.properties
        .insert("owned_by".into(), "[[id:team:x][X]]".into());
    vec![
        cart,
        Node::new("team:x", "Team X", NodeKind::Note, "The team."),
        Node::new("user:alone", "Alone", NodeKind::Note, "Nothing links here."),
    ]
}

fn editor_with_store(tmp: &TempDir) -> (Editor, Arc<mae_kb::CozoKbStore>) {
    let mut editor = Editor::new();
    let store = Arc::new(mae_kb::CozoKbStore::open(tmp.path().join("primary.cozo")).unwrap());
    for n in nodes() {
        store.insert_node(&n).unwrap();
        editor.kb.primary.insert(n);
    }
    editor.kb.primary_cozo = Some(store.clone());
    editor.kb.rebuild_query_layer();
    assert!(
        editor.kb.query_layer().is_some(),
        "the query-layer path is under test"
    );
    (editor, store)
}

#[test]
fn a_note_reached_only_by_a_property_link_survives_the_cleanup() {
    let tmp = TempDir::new().unwrap();
    let (mut editor, store) = editor_with_store(&tmp);
    let removed = editor.kb_cleanup_orphans().unwrap();
    assert!(
        editor.kb.primary.contains("team:x"),
        "a property reference is a reference"
    );
    assert!(
        store.get_node("team:x").unwrap().is_some(),
        "nor is it deleted from the store"
    );
    assert!(
        !editor.kb.primary.contains("user:alone"),
        "a genuine orphan is still removed"
    );
    assert_eq!(removed, 1);
}

#[test]
fn the_in_memory_cleanup_counts_property_links_too() {
    let mut editor = Editor::new();
    // An empty mirror, so the seeded corpus does not decide the count.
    editor.kb.primary = mae_kb::KnowledgeBase::new();
    for n in nodes() {
        editor.kb.primary.insert(n);
    }
    assert!(
        editor.kb.query_layer().is_none(),
        "the in-memory path is under test"
    );
    let report_orphans = editor.kb.primary.health_report().orphan_ids;
    assert!(
        report_orphans.contains(&"team:x".to_string()),
        "the in-memory report alone would delete it"
    );
    let removed = editor.kb_cleanup_orphans().unwrap();
    assert!(editor.kb.primary.contains("team:x"));
    assert!(!editor.kb.primary.contains("user:alone"));
    assert_eq!(removed, 1, "only the genuine orphan");
}

/// A layer that reads `links` only (the daemon client's shape today).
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
fn a_layer_that_cannot_read_property_links_refuses_and_deletes_nothing() {
    let tmp = TempDir::new().unwrap();
    let (mut editor, store) = editor_with_store(&tmp);
    editor
        .kb
        .set_daemon_query_layer(Some(Arc::new(LinksOnly(CozoQueryLayer::new(
            store.clone(),
        )))));
    let err = editor.kb_cleanup_orphans().unwrap_err();
    assert!(
        err.contains("refused") && err.contains("property links"),
        "{err}"
    );
    for id in ["team:x", "user:alone", "svc:cart"] {
        assert!(editor.kb.primary.contains(id), "{id} kept");
        assert!(
            store.get_node(id).unwrap().is_some(),
            "{id} kept in the store"
        );
    }
}

#[test]
fn the_refusal_reaches_the_status_line() {
    let tmp = TempDir::new().unwrap();
    let (mut editor, store) = editor_with_store(&tmp);
    editor
        .kb
        .set_daemon_query_layer(Some(Arc::new(LinksOnly(CozoQueryLayer::new(store)))));
    editor.dispatch_builtin("kb-cleanup-orphans");
    assert!(
        editor.status_msg.contains("refused"),
        "{}",
        editor.status_msg
    );
    assert!(
        !editor.status_msg.contains("No orphan"),
        "{}",
        editor.status_msg
    );
}

/// A federated instance that fails every report (a timeout, a locked store).
struct Failing;
impl KbQueryLayer for Failing {
    fn get(&self, _: &str) -> Option<Node> {
        None
    }
    fn contains(&self, _: &str) -> bool {
        false
    }
    fn search(&self, _: &str, _: usize) -> Result<Vec<SearchHit>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn links_from(&self, _: &str) -> Result<Vec<Link>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn links_to(&self, _: &str) -> Result<Vec<Link>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn list_ids(&self, _: Option<&str>) -> Result<Vec<String>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn id_title_pairs(&self, _: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn health_report(&self) -> Result<Option<HealthReport>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn neighborhood(&self, _: &str, _: u32) -> Result<Option<SubGraph>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn health_report_for(
        &self,
        _: mae_kb::PropertyEdgeReading,
    ) -> Result<Option<HealthReport>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
    fn linked_in_degree_for(
        &self,
        _: mae_kb::PropertyEdgeReading,
    ) -> Result<std::collections::HashMap<String, usize>, KbStoreError> {
        Err(KbStoreError::Transient("timed out".into()))
    }
}

#[test]
fn a_federation_missing_an_instance_refuses_and_deletes_nothing() {
    // The missing instance may hold the only link to `user:alone`.
    let tmp = TempDir::new().unwrap();
    let (mut editor, store) = editor_with_store(&tmp);
    let mut fed = mae_kb::FederatedQuery::new(Arc::new(CozoQueryLayer::new(store.clone())));
    fed.add_instance("sibling".into(), 1, Arc::new(Failing));
    editor.kb.set_daemon_query_layer(Some(Arc::new(fed)));
    let err = editor.kb_cleanup_orphans().unwrap_err();
    assert!(err.contains("refused") && err.contains("sibling"), "{err}");
    for id in ["team:x", "user:alone", "svc:cart"] {
        assert!(editor.kb.primary.contains(id), "{id} kept");
        assert!(
            store.get_node(id).unwrap().is_some(),
            "{id} kept in the store"
        );
    }
}

#[test]
fn a_layer_with_no_health_report_refuses_rather_than_report_no_orphans() {
    let tmp = TempDir::new().unwrap();
    let (mut editor, _store) = editor_with_store(&tmp);
    let mut mem = mae_kb::KnowledgeBase::new();
    for n in nodes() {
        mem.insert(n);
    }
    editor
        .kb
        .set_daemon_query_layer(Some(Arc::new(mae_kb::InMemoryQueryLayer::new(mem))));
    let err = editor.kb_cleanup_orphans().unwrap_err();
    assert!(err.contains("no health report"), "{err}");
    assert!(editor.kb.primary.contains("user:alone"));
}
