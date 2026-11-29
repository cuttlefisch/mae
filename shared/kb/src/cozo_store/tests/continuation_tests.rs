//! A node's continuation (mae-org's: the text of its element after its nested
//! nodes, in no node's body) is the node's: stored, searched, linked from,
//! shown, never written through the node, and folded into the body when the
//! store becomes the truth.

use super::rederive::DERIVATION_VERSION_KEY;
use super::*;

const P: &str = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";
const C: &str = "b7e0d3f2-9c4a-4e1b-8f6d-2a5c9e8b1d22";
const T: &str = "c2d4e6f8-1a3b-4c5d-8e7f-9a0b1c2d3e33";
const U: &str = "d9e8f7a6-5b4c-4d3e-8f2a-1b0c9d8e7f44";

/// The measured shape: an ID'd parent, an ID'd child, then a heading with
/// no ID whose text (and link) belonged to no node before.
fn file() -> String {
    format!(
        ":PROPERTIES:\n:ID: {P}\n:END:\n#+title: Parent\n\nIntro, see [[id:{T}][t]].\n\
         * Child\n:PROPERTIES:\n:ID: {C}\n:END:\nChild text.\n\
         * Plain heading\nqwertyuiop text after the child, see [[id:{U}][u]].\n\
         #+TRANSCLUDE: [[id:{T}][t]]\n"
    )
}

fn parsed() -> Vec<Node> {
    crate::org_ingest::parse_file(&file()).nodes
}

fn by_id<'a>(nodes: &'a [Node], id: &str) -> &'a Node {
    nodes.iter().find(|n| n.id == id).unwrap()
}

#[test]
fn ingest_gives_a_node_the_text_after_its_nested_nodes() {
    let nodes = parsed();
    let p = by_id(&nodes, P);
    assert!(
        !p.body.contains("Plain heading"),
        "the body is unchanged: one splice of one range"
    );
    assert!(p
        .continuation_text()
        .contains("* Plain heading\nqwertyuiop"));
    assert!(!by_id(&nodes, C).continuation_text().contains("qwertyuiop"));
    let edges = p.edges();
    let targets: Vec<&str> = edges.iter().map(|l| l.target.as_str()).collect();
    assert_eq!(
        targets,
        vec![T, U],
        "edges: the body's, then the continuation's"
    );
    // The edit form is the body only: a node-buffer save can never take it.
    let org = crate::export::node_to_org(p);
    assert!(!org.contains("qwertyuiop"));
}

#[test]
fn the_store_keeps_searches_and_links_from_the_continuation() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        for id in [T, U] {
            store
                .insert_node(&Node::new(id, id, NodeKind::Note, ""))
                .unwrap();
        }
        for n in parsed() {
            store.insert_node(&n).unwrap();
        }
        let p = store.get_node(P).unwrap().unwrap();
        assert!(p.continuation_text().contains("qwertyuiop"));
        let all = store.load_all().unwrap();
        assert!(by_id(&all, P).continuation_text().contains("qwertyuiop"));
        // Found by a word only the continuation holds.
        let hits = store.fts_search("qwertyuiop", 10).unwrap();
        assert_eq!(
            hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
            vec![P]
        );
        // Its link is the node's edge, with its own origin.
        assert!(store.links_from(P).unwrap().iter().any(|l| l.dst == U));
        let meta = store
            .run_immut_params(
                "?[origin] := *link_meta{src, dst, origin}, src = $p, dst = $u",
                BTreeMap::from([
                    ("p".to_string(), DataValue::from(P)),
                    ("u".to_string(), DataValue::from(U)),
                ]),
            )
            .unwrap();
        assert_eq!(
            meta.rows[0][0].get_str(),
            Some(crate::org_ingest::ORIGIN_CONTINUATION)
        );
        // A re-derivation keeps it (it reads the continuation too).
        store
            .run_mut_params(
                "?[key] <- [[$k]] :rm instance_meta {key}",
                BTreeMap::from([("k".to_string(), DataValue::from(DERIVATION_VERSION_KEY))]),
            )
            .unwrap();
    }
    let store = CozoKbStore::open(&path).unwrap();
    assert!(
        store.links_from(P).unwrap().iter().any(|l| l.dst == U),
        "kept by the re-derivation"
    );
}

#[test]
fn a_writer_that_never_read_the_continuation_leaves_it() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    let p = by_id(&parsed(), P).clone();
    store.insert_node(&p).unwrap();
    // A node built without reading it (a CRDT materialization, say): kept.
    let mut fresh = Node::new(P, "Parent", NodeKind::Note, "New body.\n");
    assert!(fresh.continuation.is_none());
    store.insert_node(&fresh).unwrap();
    assert!(store
        .get_node(P)
        .unwrap()
        .unwrap()
        .continuation_text()
        .contains("qwertyuiop"));
    // ...and what is derived from it: its edge and its member stay too.
    assert!(
        store.links_from(P).unwrap().iter().any(|l| l.dst == U),
        "continuation edge kept"
    );
    let members = store
        .run_immut_params(
            "?[m] := *meta_members{meta_id, member_id: m}, meta_id = $p",
            BTreeMap::from([("p".to_string(), DataValue::from(P))]),
        )
        .unwrap();
    assert_eq!(members.rows.len(), 1, "continuation member kept");
    // A writer that knows there is none removes it.
    fresh.continuation = Some(String::new());
    store.insert_node(&fresh).unwrap();
    assert_eq!(store.get_node(P).unwrap().unwrap().continuation_text(), "");
    assert!(store.fts_search("qwertyuiop", 10).unwrap().is_empty());
    // Deleting the node removes its row.
    store.insert_node(&p).unwrap();
    store.delete_node(P).unwrap();
    let left = store.run_immut("?[id] := *node_continuations{id}").unwrap();
    assert!(left.rows.is_empty());
}

#[test]
fn detach_folds_the_continuation_into_the_body() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    let p = by_id(&parsed(), P).clone();
    store.insert_node(&p).unwrap();
    let r = store.fold_continuations().unwrap();
    assert_eq!(r.folded, 1);
    let now = store.get_node(P).unwrap().unwrap();
    assert_eq!(now.body, format!("{}{}", p.body, p.continuation_text()));
    assert_eq!(now.continuation_text(), "");
    assert!(
        store.links_from(P).unwrap().iter().any(|l| l.dst == U),
        "the edge stays, now the body's"
    );
    assert_eq!(store.node_history(P, 10).unwrap().len(), 1);
    assert_eq!(store.fold_continuations().unwrap().folded, 0, "idempotent");
}

#[test]
fn a_migrated_store_keeps_each_continuation() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    let p = by_id(&parsed(), P).clone();
    store.bulk_import(&[p], &[]).unwrap();
    assert!(store
        .get_node(P)
        .unwrap()
        .unwrap()
        .continuation_text()
        .contains("qwertyuiop"));
    assert_eq!(store.fts_search("qwertyuiop", 10).unwrap().len(), 1);
}

#[test]
fn a_continuation_link_is_never_taken_for_one_inside_a_body_drawer() {
    // The body holds a drawer (under a heading with no ID) linking X; the
    // continuation links X at an offset that, read as a BODY offset, falls
    // inside that drawer. X is declared outside a drawer, so it is not a
    // drawer-only row.
    let x = "e1f2a3b4-c5d6-4e7f-8a9b-0c1d2e3f4a55";
    let body = format!("* H\n:PROPERTIES:\n:SEE: [[{x}]]\n:END:\n");
    let mut n = Node::new(P, "P", NodeKind::Note, body);
    n.continuation = Some(format!("abcdefghijklmnopqrstu[[{x}]]\n"));
    let props = CozoKbStore::derived_prop_links(&n);
    assert!(
        !props.drawer_only.iter().any(|(d, _)| d == x),
        "the continuation declares {x} outside any drawer"
    );
}

#[test]
fn a_continuation_match_never_outranks_a_body_match() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    // T matches in its body; C only in its continuation (a small index,
    // whose scores run high).
    let mut c = Node::new(C, "C", NodeKind::Note, "nothing here\n");
    c.continuation = Some("zxcvbnm\n".into());
    store.insert_node(&c).unwrap();
    store
        .insert_node(&Node::new(T, "T", NodeKind::Note, "zxcvbnm zxcvbnm\n"))
        .unwrap();
    let hits = store.fts_search("zxcvbnm", 10).unwrap();
    assert_eq!(
        hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(),
        vec![T, C]
    );
}
