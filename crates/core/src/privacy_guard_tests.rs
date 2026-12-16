//! The guard's index follows the stores it reads, and withholds what it cannot
//! check.

use super::*;
use mae_kb::{KbStore, Node, NodeKind};

const BODY: &str = "A body that only this private note holds, long enough for its \
    windows to match wherever it is quoted.";

fn guard_over(store: Arc<CozoKbStore>) -> PrivacyGuard {
    let g = PrivacyGuard::default();
    g.set_stores(vec![GuardedStore {
        name: "t".into(),
        store,
        org_dir: None,
    }]);
    g
}

/// A note made private after the index was built is found on the next
/// result: the store's write moves its generation, which rebuilds the index.
#[test]
fn a_note_made_private_after_the_index_was_built_is_withheld() {
    let store = Arc::new(CozoKbStore::open_mem().unwrap());
    let mut n = Node::new("fresh-note-0001", "Fresh", NodeKind::Note, BODY);
    store.insert_node(&n).unwrap();
    let g = guard_over(store.clone());
    assert_eq!(g.withhold(false, BODY), None, "public: sent");

    mae_kb::privacy::mark(&mut n);
    store.insert_node(&n).unwrap();
    assert!(g.withhold(false, BODY).is_some(), "private now: withheld");
    assert_eq!(g.withhold(true, BODY), None, "a local client still gets it");
}

/// An attached KB whose store is not stamped yet: a private file's note is
/// withheld from what its file says, though the store has no mark.
#[test]
fn an_unstamped_kb_is_checked_against_its_files() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("n.private.org"),
        format!(":PROPERTIES:\n:ID: file-note-0001\n:END:\n#+title: F\n\n{BODY}\n"),
    )
    .unwrap();
    let store = Arc::new(CozoKbStore::open_mem().unwrap());
    let g = PrivacyGuard::default();
    g.set_stores(vec![GuardedStore {
        name: "t".into(),
        store,
        org_dir: Some(dir.path().to_path_buf()),
    }]);
    assert!(g.withhold(false, BODY).is_some());
}

/// A note private by its tag alone, with no mark, is withheld too.
#[test]
fn a_note_tagged_private_is_withheld() {
    let store = Arc::new(CozoKbStore::open_mem().unwrap());
    let n = Node::new("tagged-note-0001", "Tagged", NodeKind::Note, BODY)
        .with_tags(vec!["private".to_string()]);
    store.insert_node(&n).unwrap();
    assert!(guard_over(store).withhold(false, BODY).is_some());
}
