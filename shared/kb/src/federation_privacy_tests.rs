//! Private notes through the org-directory pass (`crate::privacy`).
//!
//! The claims: every node a private file declares carries the mark after any
//! pass, and a store written before the mark existed gets it from its next
//! ordinary pass, with no `Full` reimport. The second is the one that fails
//! open if it is wrong (design gap 1), so it is shown failing without the
//! re-read that provides it.

use super::*;
use crate::privacy::{is_private, is_stamped, STAMP_META_KEY, VISIBILITY_KEY};
use crate::store::KbStore as _;
use tempfile::TempDir;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

fn heading(id: &str, extra: &str) -> String {
    format!("* {id}\n:PROPERTIES:\n:ID: {id}\n{extra}:END:\ntext of {id}\n")
}

fn ingest(
    dir: &Path,
    store: &crate::CozoKbStore,
    mode: IngestMode,
) -> (KnowledgeBase, ImportReport) {
    import_org_dir_to_store(dir, store, &mode).expect("ingest")
}

/// The ids the store holds marked private, sorted.
fn stored_private(store: &crate::CozoKbStore) -> Vec<String> {
    let mut ids: Vec<_> = store
        .load_all()
        .unwrap()
        .into_iter()
        .filter(is_private)
        .map(|n| n.id)
        .collect();
    ids.sort();
    ids
}

fn mem_private(kb: &KnowledgeBase, ids: &[&str]) -> Vec<bool> {
    ids.iter()
        .map(|id| kb.get(id).is_some_and(is_private))
        .collect()
}

/// A directory with every way a note can be, or look, private.
fn fixture(org: &Path) {
    // By name: its file node, a heading, and a heading that says `public`
    // (the file's name wins).
    std::fs::write(
        org.join("a.private.org"),
        format!(
            "{}{}{}",
            note("n:a", "secret a"),
            heading("n:a-child", ""),
            heading("n:a-public", ":MAE_VISIBILITY: public\n")
        ),
    )
    .unwrap();
    // By file tag.
    std::fs::write(
        org.join("b.org"),
        ":PROPERTIES:\n:ID: n:b\n:END:\n#+filetags: :private:\n#+title: n:b\n\nsecret b\n",
    )
    .unwrap();
    // Says "private" in its text, and is not.
    std::fs::write(org.join("c.org"), note("n:c", "a private matter, in prose")).unwrap();
    // A heading's own tag makes that heading private, not its file's node.
    std::fs::write(
        org.join("d.org"),
        format!(
            "{}* Tagged :private:\n:PROPERTIES:\n:ID: n:d-child\n:END:\nx\n",
            note("n:d", "d")
        ),
    )
    .unwrap();
    // A plain file, so a pass has something to fast-path.
    std::fs::write(org.join("e.org"), note("n:e", "plain")).unwrap();
}

const PRIVATE: [&str; 5] = ["n:a", "n:a-child", "n:a-public", "n:b", "n:d-child"];

#[test]
fn a_full_pass_marks_the_private_files_nodes_and_no_others() {
    let org = TempDir::new().unwrap();
    fixture(org.path());
    let store = crate::CozoKbStore::open_mem().unwrap();
    let (kb, _) = ingest(org.path(), &store, IngestMode::Full);

    // The fixture is what it claims: every id it writes is a node.
    let mut all: Vec<_> = store
        .load_all()
        .unwrap()
        .into_iter()
        .map(|n| n.id)
        .collect();
    all.sort();
    assert_eq!(
        all,
        [
            "n:a",
            "n:a-child",
            "n:a-public",
            "n:b",
            "n:c",
            "n:d",
            "n:d-child",
            "n:e"
        ]
    );
    assert_eq!(stored_private(&store), PRIVATE);
    assert_eq!(mem_private(&kb, &PRIVATE), [true; 5]);
    for public in ["n:c", "n:d", "n:e"] {
        assert!(kb.get(public).is_some_and(|n| !is_private(n)), "{public}");
    }
    assert!(is_stamped(&store).unwrap());
}

/// A store as a version before the mark left it: the same rows, no mark on
/// any node, and no stamp.
fn as_written_before_the_mark(store: &crate::CozoKbStore) {
    for mut n in store.load_all().unwrap() {
        n.properties
            .retain(|k, _| !k.eq_ignore_ascii_case(VISIBILITY_KEY));
        store.insert_node(&n).unwrap();
    }
    store.set_meta(STAMP_META_KEY, "0").unwrap();
}

#[test]
fn an_old_store_is_marked_by_its_next_sync_without_a_full() {
    let org = TempDir::new().unwrap();
    fixture(org.path());
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    as_written_before_the_mark(&store);
    // The old shape holds no mark: only what its tags make private, which
    // a store always kept. The file named private is what the stamp is for.
    assert_eq!(
        stored_private(&store),
        ["n:b", "n:d-child"],
        "the old shape holds no mark"
    );
    assert!(!is_stamped(&store).unwrap());

    let (kb, report) = ingest(org.path(), &store, IngestMode::Sync);
    assert_eq!(stored_private(&store), PRIVATE);
    assert_eq!(mem_private(&kb, &PRIVATE), [true; 5]);
    assert!(is_stamped(&store).unwrap());
    // The fast path ran for the file that cannot be private, so the test is
    // of the pass as it really runs, not of a pass that re-read everything.
    assert!(report.nodes_unchanged >= 1, "{report:?}");

    // Stamped, the next pass trusts its rows again, and they hold the mark.
    let (kb, report) = ingest(org.path(), &store, IngestMode::Sync);
    assert_eq!(report.nodes_updated, 0, "{report:?}");
    assert_eq!(mem_private(&kb, &PRIVATE), [true; 5]);
}

#[cfg(unix)]
#[test]
fn a_pass_that_cannot_read_a_file_leaves_the_store_unstamped() {
    use std::os::unix::fs::PermissionsExt;
    let org = TempDir::new().unwrap();
    fixture(org.path());
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    as_written_before_the_mark(&store);

    // An unread file may be private by its tag: nothing says it is not.
    let b = org.path().join("b.org");
    std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_to_string(&b).is_ok() {
        return; // running as root: permissions cannot make a file unreadable
    }
    ingest(org.path(), &store, IngestMode::Sync);
    assert!(!is_stamped(&store).unwrap());

    std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o644)).unwrap();
    ingest(org.path(), &store, IngestMode::Sync);
    assert!(is_stamped(&store).unwrap());
    assert_eq!(stored_private(&store), PRIVATE);
}

#[test]
fn the_watchers_single_file_ingest_marks_a_private_file() {
    let org = TempDir::new().unwrap();
    let path = org.path().join("new.private.org");
    std::fs::write(
        &path,
        format!("{}{}", note("n:new", "x"), heading("n:new-child", "")),
    )
    .unwrap();
    let mut kb = KnowledgeBase::new();
    let ids = kb.ingest_org_file(&path);
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|id| kb.get(id).is_some_and(is_private)));
}
