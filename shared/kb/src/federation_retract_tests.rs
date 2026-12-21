//! Retraction: a pass deletes an id its file stopped declaring only when no
//! listed file declares it any more (#1277).
//!
//! The failure this guards: a file's record listed only the ids it claimed
//! first, so when it dropped an id that a copy also declared, the store saw no
//! other claimant and deleted the node, and the copy, unchanged and so
//! skipped, never put it back.

use super::*;
use tempfile::TempDir;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

fn ingest(dir: &Path, store: &crate::CozoKbStore, mode: IngestMode) -> ImportReport {
    import_org_dir_to_store(dir, store, &mode)
        .expect("ingest")
        .1
}

fn body_of(store: &crate::CozoKbStore, id: &str) -> Option<String> {
    use crate::store::KbStore as _;
    store.get_node(id).unwrap().map(|n| n.body)
}

/// Rewrite `file`'s record without `id`, as a record written before
/// duplicates were recorded holds it. Deletes nothing.
fn record_without(store: &crate::CozoKbStore, file: &Path, id: &str) {
    let key = file.to_string_lossy();
    let ids: Vec<String> = store
        .get_source_file_node_ids(&key)
        .unwrap()
        .into_iter()
        .filter(|i| i != id)
        .collect();
    let hash = store.get_source_file_hash(&key).unwrap().expect("tracked");
    store
        .record_source_file_deferred(&key, &hash, source_mtime_secs(file), &ids)
        .unwrap();
}

const MODES: [IngestMode; 3] = [IngestMode::Full, IngestMode::Sync, IngestMode::Incremental];

/// #1277: the note's `:ID:` is edited away while a copy still declares it.
/// The node survives, with the copy's text, whether the copy's record lists
/// the id (as this version writes records) or not (as earlier ones did).
#[test]
fn an_edit_that_drops_an_id_a_copy_still_declares_keeps_the_node() {
    for (mode, old_records) in MODES
        .into_iter()
        .flat_map(|m| [(m.clone(), false), (m, true)])
    {
        let org = TempDir::new().unwrap();
        let (notes, copies) = (org.path().join("notes"), org.path().join("copies"));
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::create_dir_all(&copies).unwrap();
        let (n, c) = (notes.join("n.org"), copies.join("n.org"));
        std::fs::write(&n, note("n:shared", "the note")).unwrap();
        std::fs::write(&c, note("n:shared", "the copy")).unwrap();
        std::fs::write(org.path().join("other.org"), note("n:other", "x")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);
        if old_records {
            record_without(&store, &c, "n:shared");
        }

        std::fs::write(&n, note("n:renamed", "the note")).unwrap();
        let r = ingest(org.path(), &store, mode.clone());
        let mode = format!("{mode:?}, old records {old_records}");

        assert_eq!(
            body_of(&store, "n:shared").as_deref().map(str::trim),
            Some("the copy"),
            "{mode}: {r:?}"
        );
        assert!(body_of(&store, "n:renamed").is_some(), "{mode}");
        if !mode.starts_with("Full") {
            assert!(r.nodes_unchanged > 0, "{mode}: the fast path never ran");
        }
        // Taking the copy's text reports nothing twice: the watcher seeds
        // its path->ids map from `path_to_ids`.
        assert!(r.duplicate_ids.is_empty(), "{mode}: {:?}", r.duplicate_ids);
        let mut paths: Vec<_> = r.path_to_ids.iter().map(|(p, _)| p).collect();
        let n_paths = paths.len();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), n_paths, "{mode}: a path reported twice");
        // The copy's record now lists the id, so the next pass has it.
        let rec = store
            .get_source_file_node_ids(&c.to_string_lossy())
            .unwrap();
        assert!(rec.contains(&"n:shared".to_string()), "{mode}: {rec:?}");
    }
}

/// The ghost-node fix this must not undo: an id no file declares is still
/// retracted, even when another file links to it (a mention is not a
/// declaration).
#[test]
fn an_id_no_file_declares_is_still_retracted() {
    for mode in MODES {
        let org = TempDir::new().unwrap();
        let p = org.path().join("a.org");
        std::fs::write(&p, note("n:old", "text")).unwrap();
        std::fs::write(
            org.path().join("links.org"),
            note("n:links", "see [[id:n:old][the old one]]"),
        )
        .unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);

        std::fs::write(&p, note("n:new", "text")).unwrap();
        ingest(org.path(), &store, mode.clone());

        assert_eq!(body_of(&store, "n:old"), None, "{mode:?}");
        assert!(body_of(&store, "n:new").is_some(), "{mode:?}");
    }
}

/// An unreadable listed file might declare the dropped id, so nothing is
/// retracted, and the pass says why.
#[test]
fn nothing_is_retracted_while_a_listed_file_cannot_be_read() {
    let org = TempDir::new().unwrap();
    let p = org.path().join("a.org");
    std::fs::write(&p, note("n:old", "text")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);

    std::fs::write(&p, note("n:new", "text")).unwrap();
    let mut bad = note("n:unread", "x").into_bytes();
    bad.extend_from_slice(&[0xff, 0xfe]);
    std::fs::write(org.path().join("unread.org"), bad).unwrap();
    let r = ingest(org.path(), &store, IngestMode::Sync);

    assert!(body_of(&store, "n:old").is_some(), "{r:?}");
    assert!(
        r.errors
            .iter()
            .any(|(_, e)| e.starts_with("retracted nothing")),
        "{:?}",
        r.errors
    );
}

/// A record lists every id its file declares, those another file claimed
/// first included, so the next pass's records already know the copy.
#[test]
fn a_record_lists_ids_another_file_claimed_first() {
    let org = TempDir::new().unwrap();
    let (a, b) = (org.path().join("a.org"), org.path().join("b.org"));
    std::fs::write(&a, note("n:shared", "one")).unwrap();
    std::fs::write(&b, note("n:shared", "two")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    for f in [&a, &b] {
        let rec = store
            .get_source_file_node_ids(&f.to_string_lossy())
            .unwrap();
        assert_eq!(rec, ["n:shared"], "{}", f.display());
    }
}

#[test]
fn still_declared_names_declarers_only_and_refuses_on_an_unread_file() {
    let org = TempDir::new().unwrap();
    std::fs::write(org.path().join("a.org"), note("n:a", "x")).unwrap();
    std::fs::write(
        org.path().join("mention.org"),
        note("n:m", "[[id:n:b][n:b]]"),
    )
    .unwrap();
    let ids: std::collections::HashSet<String> =
        ["n:a", "n:b"].iter().map(|s| s.to_string()).collect();
    let found = still_declared(org.path(), &ids).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, ["n:a"]);

    std::fs::write(org.path().join("bad.org"), [0xffu8, 0xfe]).unwrap();
    assert!(still_declared(org.path(), &ids).is_none());
}

/// Taking a node's text from a file whose bytes differ from its stored hash
/// (it changed after the walk, or the walk could not read it) must not
/// record the new hash: only the wanted ids were inserted, and a recorded
/// hash would let the next pass skip the file's other nodes for good.
#[test]
fn taking_text_from_a_changed_file_leaves_its_record_for_the_next_pass() {
    let org = TempDir::new().unwrap();
    let a = org.path().join("a.org");
    std::fs::write(&a, note("n:x", "old")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    let key = a.to_string_lossy().into_owned();
    let old_hash = store.get_source_file_hash(&key).unwrap();

    std::fs::write(
        &a,
        format!(
            "{}* Added\n:PROPERTIES:\n:ID: n:y\n:END:\nadded\n",
            note("n:x", "new")
        ),
    )
    .unwrap();
    let (mut kb, mut report) = (KnowledgeBase::new(), ImportReport::default());
    let mut seen = std::collections::HashSet::new();
    let wanted: std::collections::HashSet<String> = ["n:x".to_string()].into();
    take_text_from(&store, (&mut kb, &mut report, &mut seen), &a, &wanted).unwrap();
    assert_eq!(
        body_of(&store, "n:x").as_deref().map(str::trim),
        Some("new")
    );
    assert_eq!(store.get_source_file_hash(&key).unwrap(), old_hash);

    let r = ingest(org.path(), &store, IngestMode::Sync);
    assert!(
        body_of(&store, "n:y").is_some(),
        "the next pass skipped it: {r:?}"
    );
}

/// A file gone from the directory takes its notes out of the store, never out
/// of their history: the text the store held (here an edit that never reached
/// the file) is a version after the pass, restorable. Before the fix the
/// vanished-file removal deleted the node directly and kept nothing.
#[test]
fn a_vanished_files_notes_keep_their_text_as_a_version() {
    use crate::store::KbStore as _;
    for mode in [IngestMode::Full, IngestMode::Sync] {
        let org = TempDir::new().unwrap();
        let gone = org.path().join("gone.org");
        std::fs::write(&gone, note("n:gone", "the file's text")).unwrap();
        std::fs::write(org.path().join("stays.org"), note("n:stays", "kept")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);

        // Text only the store holds: what a reread or a removal could lose.
        let mut n = store.get_node("n:gone").unwrap().expect("ingested");
        let only_here = format!("only in the store, {mode:?}");
        n.body = only_here.clone();
        store.update_node(&n).unwrap();
        let had = |s: &crate::CozoKbStore| {
            s.node_history("n:gone", 1000)
                .unwrap()
                .iter()
                .any(|v| v.body == only_here)
        };
        assert!(
            !had(&store),
            "{mode:?}: no version holds the edit before the pass"
        );

        std::fs::remove_file(&gone).unwrap();
        let report = ingest(org.path(), &store, mode.clone());

        assert_eq!(
            body_of(&store, "n:gone"),
            None,
            "{mode:?}: the node is removed"
        );
        assert_eq!(report.nodes_removed, 1, "{mode:?}");
        assert!(
            had(&store),
            "{mode:?}: the removed node's text is a version"
        );
        assert_eq!(
            body_of(&store, "n:stays").as_deref().map(str::trim),
            Some("kept"),
            "{mode:?}"
        );
        assert!(
            store.node_history("n:stays", 1000).unwrap().is_empty(),
            "{mode:?}: a node the pass kept gains no version"
        );
    }
}
