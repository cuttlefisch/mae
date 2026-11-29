//! Bodies that hold their own drawer are repaired in the store, on open (#1075).
//! The old parser stored a node's whole file text as its body; a native KB
//! has no file to re-read, so the open-time pass repairs the stored body, and
//! the edges re-derived after it come from the repaired body.

use super::rederive::DERIVATION_VERSION_KEY;
use super::*;
use std::collections::HashMap;

const A: &str = "6f1c2a8e-4b1d-4c55-9a3e-0d8f7b1e2c11";
const B: &str = "b7e0d3f2-9c4a-4e1b-8f6d-2a5c9e8b1d22";
const C: &str = "c2d4e6f8-1a3b-4c5d-8e7f-9a0b1c2d3e33";

/// The old parser's body for a file node: its drawer (a property holding a
/// link), its title keyword, then the text, with a nested node kept.
fn old_body(id: &str) -> String {
    format!(
        ":PROPERTIES:\n:ID: {id}\n:KIND: procedure\n:SEE: [[{B}]]\n:END:\n#+title: T\n\nStep one, see [[{C}|c]].\n* Child\nchild text\n"
    )
}

const REPAIRED: &str =
    "Step one, see [[c2d4e6f8-1a3b-4c5d-8e7f-9a0b1c2d3e33|c]].\n* Child\nchild text\n";

fn old_node(id: &str) -> Node {
    let mut n = Node::new(id, "T", NodeKind::Note, old_body(id));
    n.properties = HashMap::from([("see".to_string(), format!("[[{B}]]"))]);
    n
}

fn unstamp(store: &CozoKbStore) {
    store
        .run_mut_params(
            "?[key] <- [[$k]] :rm instance_meta {key}",
            BTreeMap::from([("k".to_string(), DataValue::from(DERIVATION_VERSION_KEY))]),
        )
        .unwrap();
}

fn links_from(store: &CozoKbStore, src: &str) -> Vec<(String, String)> {
    let mut v: Vec<_> = store
        .load_all_links()
        .unwrap()
        .into_iter()
        .filter(|l| l.src == src)
        .map(|l| (l.dst, l.rel_type))
        .collect();
    v.sort();
    v
}

#[test]
fn a_native_store_is_repaired_on_open_and_its_edges_come_from_the_repaired_body() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("kb");
    {
        let store = CozoKbStore::open(&path).unwrap();
        for id in [B, C] {
            store
                .insert_node(&Node::new(id, id, NodeKind::Note, ""))
                .unwrap();
        }
        store.insert_node(&old_node(A)).unwrap();
        // The defect's own edges: the drawer's link is a body edge too.
        assert!(links_from(&store, A).contains(&(B.to_string(), "references".to_string())));
        unstamp(&store);
    }
    let store = CozoKbStore::open(&path).unwrap();
    let a = store.get_node(A).unwrap().unwrap();
    assert_eq!(
        a.body, REPAIRED,
        "the drawer and title keyword go; the rest stays byte for byte"
    );
    assert_eq!(
        a.kind_str(),
        "procedure",
        "the kind the row lost comes back from the drawer"
    );
    // Re-derived AFTER the repair: the drawer's link is no longer a body edge,
    // and it is still a property edge.
    assert_eq!(
        links_from(&store, A),
        vec![(C.to_string(), "references".to_string())]
    );
    assert!(store
        .load_all_prop_links()
        .unwrap()
        .iter()
        .any(|l| l.src == A && l.dst == B));
    let history = store.node_history(A, 10).unwrap();
    assert_eq!(history.len(), 1, "one version: the body replaced");
    assert_eq!(history[0].body, old_body(A));
    let backups: Vec<_> = std::fs::read_dir(tmp.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .contains(".pre-drawer-repair.bak-")
        })
        .collect();
    assert_eq!(backups.len(), 1, "a backup before the first change");
    // Stamped: the next open does nothing.
    drop(store);
    let store = CozoKbStore::open(&path).unwrap();
    assert_eq!(store.node_history(A, 10).unwrap().len(), 1);
}

#[test]
fn file_backed_crdt_seed_and_refused_nodes_are_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let store = CozoKbStore::open(tmp.path().join("kb")).unwrap();
    let ids = [
        "f-file",
        "g-gone",
        "e-crdt",
        "s-seed",
        "r-refused",
        "l-relative",
    ];
    let file = tmp.path().join("f.org");
    std::fs::write(&file, "x").unwrap();
    for id in ids {
        let mut n = old_node(id);
        match id {
            "e-crdt" => {
                n.crdt_doc =
                    Some(mae_sync::kb::KbNodeDoc::new(id, "T", &n.body, &[]).encode_state())
            }
            "s-seed" => n.source = Some(crate::NodeSource::Seed),
            "r-refused" => n.body = format!("# a comment\n{}", n.body),
            _ => {}
        }
        store.insert_node(&n).unwrap();
    }
    store
        .record_source_file(&file.to_string_lossy(), "h", 0, &["f-file".to_string()])
        .unwrap();
    let gone = tmp.path().join("gone.org");
    store
        .record_source_file(&gone.to_string_lossy(), "h", 0, &["g-gone".to_string()])
        .unwrap();
    // A relative path would resolve against the cwd, which differs between
    // the editor and the daemon: it counts as existing.
    store
        .record_source_file("notes/l.org", "h", 0, &["l-relative".to_string()])
        .unwrap();
    let before: HashMap<String, String> = ids
        .iter()
        .map(|id| (id.to_string(), store.get_node(id).unwrap().unwrap().body))
        .collect();

    let r = store.repair_own_drawers(true).unwrap();
    assert_eq!(r.repaired, 1, "only the node whose source file is gone");
    assert_eq!(r.file_backed, 2);
    assert_eq!(r.crdt_skipped, 1);
    assert_eq!(r.refused.get("TextBeforeDrawer"), Some(&1));
    assert_eq!(r.kinds_restored, 1);
    for id in ids {
        let now = store.get_node(id).unwrap().unwrap().body;
        if id == "g-gone" {
            assert_eq!(now, REPAIRED);
        } else {
            assert_eq!(now, before[id], "{id} must be unchanged");
        }
    }
    // Idempotent.
    assert!(store.repair_own_drawers(true).unwrap().is_noop());

    // Detach: the store becomes the truth while the archive is on disk.
    let r = store.repair_own_drawers(false).unwrap();
    assert_eq!(
        r.repaired, 2,
        "the existing and the relative file-backed node"
    );
    assert_eq!(store.get_node("f-file").unwrap().unwrap().body, REPAIRED);
    assert_eq!(
        store.get_node("e-crdt").unwrap().unwrap().body,
        before["e-crdt"]
    );
}
