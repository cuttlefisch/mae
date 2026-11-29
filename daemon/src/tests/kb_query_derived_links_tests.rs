//! #1119: the query surface's links are the ones the text holds, derived by
//! the one derivation the editor and the projector use
//! (`CozoKbStore::derived_links`, ADR-030), not the node document's `links`
//! field, which no writer fills. Every KB written by the seed or shared from
//! the editor read as having no links at all.
//!
//! Each node is stored two ways, as the seed writes it (a node document built
//! from the file) and as the editor shares it (`Node::to_crdt_doc`); neither
//! fills the `links` field. The oracle is the derivation itself.

use std::collections::BTreeSet;
use std::sync::Arc;

use mae_daemon::kb_query;
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use super::kb_query_tests::{fresh_doc_store, generous_limits};

const KB: &str = "kbl";
const VIEWER: &str = "oauth:viewer@example.com";
const BY: mae_daemon::doc_editors::Attribution<'static> =
    mae_daemon::doc_editors::Attribution::Principal("test-editor");

/// `a` links to `b` (described) and `c` (typed), and holds an external URL and
/// a link inside an org comment, neither of which is an edge; `b` links back
/// to `a`; `c` links nowhere.
const NODES: [(&str, &str, &str); 3] = [
    (
        "a",
        "A",
        "See [[id:b][the B note]] and [[id:c?rel=part-of]].\nAlso https://example.com.\n# [[id:hidden]] in a comment\n",
    ),
    ("b", "B", "Back to [[id:a]].\n"),
    ("c", "C", "Nothing.\n"),
];

#[derive(Clone, Copy, Debug)]
enum Writer {
    Seed,
    Editor,
}

fn doc_for(w: Writer, (id, title, body): (&str, &str, &str)) -> KbNodeDoc {
    match w {
        Writer::Seed => KbNodeDoc::new_created_at(id, title, body, &[], 1_700_000_000),
        Writer::Editor => mae_kb::Node::new(id, title, mae_kb::NodeKind::Note, body)
            .to_crdt_doc()
            .unwrap(),
    }
}

async fn kb(w: Writer) -> Arc<mae_daemon::doc_store::DocStore> {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(KB, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(VIEWER, "viewer", Role::Viewer);
    for (id, title, _) in NODES {
        let _ = coll.add_node(id, title);
    }
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), BY)
        .await
        .unwrap();
    for n in NODES {
        let doc = doc_for(w, n);
        assert!(doc.links().is_empty(), "{w:?}: the links field stays empty");
        store
            .share_doc(
                &mae_sync::kb_node_doc_name(KB, n.0),
                &doc.encode_state(),
                BY,
            )
            .await
            .unwrap();
    }
    store
}

/// The derivation's own answer: each node's outgoing targets.
fn oracle(w: Writer) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for n in NODES {
        let doc = doc_for(w, n);
        let node = mae_kb::Node::from_crdt_doc(
            &doc,
            mae_kb::NodeKind::Note,
            mae_kb::NodeSource::Federation,
        );
        for (dst, ..) in mae_kb::CozoKbStore::derived_links(&node) {
            out.insert((n.0.to_string(), dst));
        }
    }
    out
}

async fn call(store: &mae_daemon::doc_store::DocStore, method: &str, params: Value) -> Value {
    let r = kb_query::dispatch(method, &params, store, Some(VIEWER), generous_limits()).await;
    r.unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn graph_edges_are_the_derivations_links_for_a_seeded_and_a_shared_kb() {
    for w in [Writer::Seed, Writer::Editor] {
        let want = oracle(w);
        let mut expected = BTreeSet::new();
        for (a, b) in [("a", "b"), ("a", "c"), ("b", "a")] {
            expected.insert((a.to_string(), b.to_string()));
        }
        assert_eq!(want, expected, "{w:?}: the derivation itself");
        let store = kb(w).await;
        let g = call(&store, "kb/query.graph", json!({"kb_id": KB})).await;
        let got: BTreeSet<(String, String)> = g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e[0].as_str().unwrap().into(), e[1].as_str().unwrap().into()))
            .collect();
        assert_eq!(got, want, "{w:?}");
        assert_eq!(g["edges_truncated"], false);
    }
}

#[tokio::test]
async fn links_in_and_out_and_get_agree_with_the_edges() {
    for w in [Writer::Seed, Writer::Editor] {
        let store = kb(w).await;
        let a = call(
            &store,
            "kb/query.links",
            json!({"kb_id": KB, "node_id": "a"}),
        )
        .await;
        assert_eq!(strings(&a["links_from"]), ["b", "c"], "{w:?}: out");
        assert_eq!(strings(&a["links_to"]), ["b"], "{w:?}: in");
        let c = call(
            &store,
            "kb/query.links",
            json!({"kb_id": KB, "node_id": "c"}),
        )
        .await;
        assert!(strings(&c["links_from"]).is_empty(), "{w:?}");
        assert_eq!(strings(&c["links_to"]), ["a"], "{w:?}");
        let got = call(&store, "kb/query.get", json!({"kb_id": KB, "node_id": "a"})).await;
        assert_eq!(strings(&got["links"]), ["b", "c"], "{w:?}: get");
        let n = call(
            &store,
            "kb/query.neighborhood",
            json!({"kb_id": KB, "node_id": "c"}),
        )
        .await;
        let ids: BTreeSet<String> = n["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_str().unwrap().to_string())
            .collect();
        assert!(
            ids.contains("a"),
            "{w:?}: c's neighbour through its backlink: {n}"
        );
    }
}
