//! `IngestMode::Sync`: the daemon watcher's mode after its first `Full`.
//!
//! The claim it must keep is "what `Full` would produce, at an incremental
//! pass's cost", so the oracle is `Full` itself: after any mix of edits,
//! additions, deletions and renames, a store brought forward by `Sync` holds
//! exactly what a fresh `Full` of the same directory holds. And the cost
//! claim is checked where it matters: an unchanged directory commits nothing.

use super::*;
use crate::store::KbStore as _;
use tempfile::TempDir;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

fn ingest(dir: &Path, store: &crate::CozoKbStore, mode: IngestMode) -> ImportReport {
    import_org_dir_to_store(dir, store, &mode)
        .expect("ingest")
        .1
}

/// Every node as `(id, title, body)`, sorted: what a reader of the store sees.
fn contents(store: &crate::CozoKbStore) -> Vec<(String, String, String)> {
    let mut out: Vec<_> = store
        .load_all()
        .unwrap()
        .into_iter()
        .map(|n| (n.id, n.title, n.body))
        .collect();
    out.sort();
    out
}

fn sqlite_store(dir: &TempDir) -> (crate::CozoKbStore, std::path::PathBuf) {
    let path = dir.path().join("kb.sqlite");
    (crate::CozoKbStore::open(&path).unwrap(), path)
}

#[test]
fn sync_ends_where_a_fresh_full_ingest_would() {
    let org = TempDir::new().unwrap();
    let p = |f: &str| org.path().join(f);
    std::fs::write(p("edit.org"), note("n:edit", "old")).unwrap();
    std::fs::write(p("keep.org"), note("n:keep", "same")).unwrap();
    std::fs::write(p("gone.org"), note("n:gone", "bye")).unwrap();
    std::fs::write(p("old-name.org"), note("n:moved", "moves")).unwrap();
    std::fs::write(
        p("leaves.org"),
        format!("{}{}", note("n:stays-here", "one"), note("n:leaves", "two")),
    )
    .unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);

    std::fs::write(p("edit.org"), note("n:edit", "new")).unwrap();
    std::fs::remove_file(p("gone.org")).unwrap();
    std::fs::write(p("added.org"), note("n:added", "hi")).unwrap();
    std::fs::rename(p("old-name.org"), p("new-name.org")).unwrap();
    // A node moves out of one file (which stays) into a new one.
    std::fs::write(p("leaves.org"), note("n:stays-here", "one")).unwrap();
    std::fs::write(p("arrived.org"), note("n:leaves", "two")).unwrap();
    let report = ingest(org.path(), &store, IngestMode::Sync);

    let fresh = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &fresh, IngestMode::Full);
    assert_eq!(contents(&store), contents(&fresh));
    assert!(contents(&store)
        .iter()
        .any(|(id, _, b)| id == "n:edit" && b.contains("new")));
    assert_eq!(
        report.nodes_removed, 1,
        "only n:gone is removed: {report:?}"
    );
}

/// Incremental keeps a deleted file's nodes, Sync removes them: the one
/// difference between the two, pinned so neither drifts into the other.
#[test]
fn sync_removes_a_deleted_files_nodes_and_incremental_still_does_not() {
    for (mode, kept) in [(IngestMode::Incremental, true), (IngestMode::Sync, false)] {
        let org = TempDir::new().unwrap();
        std::fs::write(org.path().join("gone.org"), note("n:gone", "x")).unwrap();
        std::fs::write(org.path().join("stay.org"), note("n:stay", "y")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);
        std::fs::remove_file(org.path().join("gone.org")).unwrap();
        ingest(org.path(), &store, mode.clone());
        assert_eq!(
            store.get_node("n:gone").unwrap().is_some(),
            kept,
            "{mode:?}"
        );
        assert!(store.get_node("n:stay").unwrap().is_some(), "{mode:?}");
    }
}

/// Sync deletes, so a directory that is gone (moved, unmounted) must be
/// refused as Full's is, not read as "every file was deleted".
#[test]
fn sync_of_a_missing_directory_is_refused_and_deletes_nothing() {
    let org = TempDir::new().unwrap();
    std::fs::write(org.path().join("a.org"), note("n:a", "x")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    let gone = org.path().to_path_buf();
    drop(org);
    assert!(import_org_dir_to_store(&gone, &store, &IngestMode::Sync).is_err());
    assert!(store.get_node("n:a").unwrap().is_some());
}

/// The cost claim, measured by SQLite itself: `PRAGMA data_version` (read on
/// a separate connection) changes only when another connection commits. A
/// Sync over an unchanged directory commits nothing; a Full of the same
/// directory rewrites it (the write amplification Sync exists to avoid).
#[test]
fn sync_of_an_unchanged_directory_commits_nothing() {
    let org = TempDir::new().unwrap();
    for i in 0..20 {
        std::fs::write(
            org.path().join(format!("n{i}.org")),
            note(&format!("n:{i}"), "x"),
        )
        .unwrap();
    }
    let db_dir = TempDir::new().unwrap();
    let (store, path) = sqlite_store(&db_dir);
    ingest(org.path(), &store, IngestMode::Full);

    let observer = sqlite::Connection::open(&path).unwrap();
    let version = || {
        let mut v = 0i64;
        observer
            .iterate("PRAGMA data_version;", |row| {
                v = row[0].1.unwrap().parse().unwrap();
                true
            })
            .unwrap();
        v
    };
    let before = version();
    // Rows carry a whole-second timestamp, and SQLite skips rewriting a row
    // whose bytes are identical: without moving the clock, a Sync that wrongly
    // re-wrote everything would still look like it committed nothing.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    ingest(org.path(), &store, IngestMode::Sync);
    assert_eq!(
        version(),
        before,
        "a Sync of an unchanged directory wrote to the store"
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    ingest(org.path(), &store, IngestMode::Full);
    assert_ne!(
        version(),
        before,
        "premise: a Full of the same directory does write"
    );
}

/// A node split out of a file that still exists, into a new file the walk
/// reaches first, survives a reimport in every mode. The old file's ingest
/// used to retract the id it no longer holds, deleting a node that is still
/// on disk — under `Full` until the next pass, under `Sync` indefinitely.
#[test]
fn a_node_moved_into_a_file_walked_earlier_survives_a_reimport() {
    for mode in [IngestMode::Full, IngestMode::Sync, IngestMode::Incremental] {
        let org = TempDir::new().unwrap();
        let p = |f: &str| org.path().join(f);
        let both = format!("{}{}", note("n:stays-here", "one"), note("n:leaves", "two"));
        std::fs::write(p("leaves.org"), both).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);
        std::fs::write(p("leaves.org"), note("n:stays-here", "one")).unwrap();
        std::fs::write(p("arrived.org"), note("n:leaves", "two")).unwrap();
        ingest(org.path(), &store, mode.clone());
        assert!(
            store.get_node("n:leaves").unwrap().is_some(),
            "{mode:?} lost the moved node"
        );
    }
}

/// Control: retraction still works. An `:ID:` changed in place removes the
/// old id when no other file claims it.
#[test]
fn an_id_no_file_claims_any_more_is_still_retracted() {
    for mode in [IngestMode::Full, IngestMode::Sync] {
        let org = TempDir::new().unwrap();
        std::fs::write(org.path().join("a.org"), note("n:old", "x")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        ingest(org.path(), &store, IngestMode::Full);
        std::fs::write(org.path().join("a.org"), note("n:new", "x")).unwrap();
        ingest(org.path(), &store, mode.clone());
        assert!(
            store.get_node("n:old").unwrap().is_none(),
            "{mode:?} kept a retracted id"
        );
        assert!(store.get_node("n:new").unwrap().is_some(), "{mode:?}");
    }
}

/// A node copied into a second file, picked up by an `Incremental` pass (so
/// both files' records list it), survives `Sync` after the original file is
/// deleted: the copy is unchanged, so `Sync` does not re-parse it, and must
/// count the ids its record lists as still on disk before sweeping.
#[test]
fn sync_keeps_a_node_an_unchanged_file_still_declares_when_another_is_deleted() {
    let org = TempDir::new().unwrap();
    std::fs::write(org.path().join("a.org"), note("n:copied", "text")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    std::fs::write(org.path().join("b.org"), note("n:copied", "text")).unwrap();
    ingest(org.path(), &store, IngestMode::Incremental);
    std::fs::remove_file(org.path().join("a.org")).unwrap();
    ingest(org.path(), &store, IngestMode::Sync);
    assert!(
        store.get_node("n:copied").unwrap().is_some(),
        "Sync removed a node b.org declares"
    );
}

/// Two files declare one id and one `Full` pass reads both: the id is
/// recorded against whichever file the walk reached first, and the other
/// file's record does not list it. When the first file goes, the other one
/// is unchanged and is skipped by the fast path. `Sync` must still keep the
/// node it declares, with that file's text, as a fresh `Full` would.
///
/// The shape of a real loss: copies of notes (an agent worktree, a scratch
/// export) that the walk reached before the notes, then deleted. Every
/// node the notes declared was removed, and no later `Sync` re-created it.
#[test]
fn sync_keeps_an_id_whose_record_went_with_a_deleted_copy() {
    let org = TempDir::new().unwrap();
    let p = |f: &str| org.path().join(f);
    for d in ["copies", "notes"] {
        std::fs::create_dir_all(p(d)).unwrap();
    }
    std::fs::write(p("copies/n.org"), note("n:shared", "the copy")).unwrap();
    std::fs::write(p("copies/only.org"), note("n:copy-only", "x")).unwrap();
    std::fs::write(p("notes/n.org"), note("n:shared", "the note")).unwrap();
    std::fs::write(p("notes/other.org"), note("n:other", "y")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);

    // A store written before records listed duplicates: the copy, reached
    // first, holds the record and the note does not. Delete the copy.
    old_store_shape(&org, &store, &["copies/n.org", "notes/n.org"], "n:shared");
    let (owner, survivor) = ("copies", "notes");
    std::fs::remove_dir_all(p(owner)).unwrap();
    let report = ingest(org.path(), &store, IngestMode::Sync);

    assert!(
        report.nodes_unchanged > 0,
        "the fast path never ran: {report:?}"
    );
    let shared = store.get_node("n:shared").unwrap();
    assert!(
        shared.is_some(),
        "Sync removed a node {survivor}/n.org declares: {report:?}"
    );
    let fresh = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &fresh, IngestMode::Full);
    assert_eq!(contents(&store), contents(&fresh), "Sync and Full disagree");
}

/// Leave `id` on the record of `files[0]` only, as a store written before
/// records listed duplicates holds it: there, a file's record listed only the
/// ids it claimed first. Deletes nothing. `AtRisk` exists for these stores.
pub(super) fn old_store_shape(org: &TempDir, store: &crate::CozoKbStore, files: &[&str], id: &str) {
    for f in &files[1..] {
        let file = org.path().join(f);
        let key = file.to_string_lossy();
        let ids: Vec<String> = store
            .get_source_file_node_ids(&key)
            .unwrap()
            .into_iter()
            .filter(|i| i != id)
            .collect();
        let hash = store.get_source_file_hash(&key).unwrap().expect("tracked");
        store
            .record_source_file_deferred(&key, &hash, source_mtime_secs(&file), &ids)
            .unwrap();
    }
}

/// Delete the file the shared id is recorded against; return the survivors.
fn delete_owner_of(
    org: &TempDir,
    store: &crate::CozoKbStore,
    files: &[&str],
    id: &str,
) -> Vec<String> {
    let owner = files
        .iter()
        .find(|f| {
            let key = org.path().join(f).to_string_lossy().into_owned();
            store
                .get_source_file_node_ids(&key)
                .unwrap()
                .iter()
                .any(|i| i == id)
        })
        .expect("one file holds the record");
    std::fs::remove_file(org.path().join(owner)).unwrap();
    files
        .iter()
        .filter(|f| *f != owner)
        .map(|f| f.to_string())
        .collect()
}

/// The survivor cannot be read this pass (bytes that are not UTF-8: a file
/// mid-write, or a bad encoding). Nothing says what it declares, so a pass
/// with an unread file removes nothing; once it reads again, the next one
/// ends where `Full` would.
#[test]
fn sync_removes_nothing_while_a_listed_file_cannot_be_read() {
    let org = TempDir::new().unwrap();
    let files = ["a.org", "b.org"];
    for f in files {
        std::fs::write(org.path().join(f), note("n:shared", f)).unwrap();
    }
    std::fs::write(org.path().join("gone.org"), note("n:gone", "g")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    old_store_shape(&org, &store, &files, "n:shared");
    let survivor = delete_owner_of(&org, &store, &files, "n:shared").remove(0);
    std::fs::remove_file(org.path().join("gone.org")).unwrap();
    let text = std::fs::read(org.path().join(&survivor)).unwrap();
    let mut broken = text.clone();
    broken.extend_from_slice(&[0xff, 0xfe]);
    std::fs::write(org.path().join(&survivor), &broken).unwrap();

    let report = ingest(org.path(), &store, IngestMode::Sync);
    assert_eq!(report.nodes_removed, 0, "{report:?}");
    assert!(store.get_node("n:shared").unwrap().is_some());
    assert!(
        store.get_node("n:gone").unwrap().is_some(),
        "removal ran despite an unread file"
    );

    std::fs::write(org.path().join(&survivor), &text).unwrap();
    ingest(org.path(), &store, IngestMode::Sync);
    let fresh = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &fresh, IngestMode::Full);
    assert_eq!(contents(&store), contents(&fresh));
}

/// Two files still declare the id after the one holding its record goes:
/// the node survives once, and a file naming no id at risk keeps its fast path.
#[test]
fn sync_keeps_a_shared_id_two_survivors_declare_and_skips_unrelated_files() {
    let org = TempDir::new().unwrap();
    let files = ["a.org", "b.org", "c.org"];
    for f in files {
        std::fs::write(org.path().join(f), note("n:shared", "same")).unwrap();
    }
    std::fs::write(org.path().join("unrelated.org"), note("n:unrelated", "u")).unwrap();
    let store = crate::CozoKbStore::open_mem().unwrap();
    ingest(org.path(), &store, IngestMode::Full);
    old_store_shape(&org, &store, &files, "n:shared");
    let survivors = delete_owner_of(&org, &store, &files, "n:shared");
    let report = ingest(org.path(), &store, IngestMode::Sync);

    assert!(store.get_node("n:shared").unwrap().is_some(), "{report:?}");
    assert!(
        !report
            .path_to_ids
            .iter()
            .any(|(p, _)| p.ends_with("unrelated.org")),
        "a file naming no id at risk was parsed: {report:?}"
    );
    let recorded: Vec<String> = survivors
        .iter()
        .flat_map(|f| {
            store
                .get_source_file_node_ids(&org.path().join(f).to_string_lossy())
                .unwrap()
        })
        .collect();
    assert_eq!(
        recorded,
        ["n:shared", "n:shared"],
        "every survivor's record lists the id it declares"
    );
}

/// #1281: every mode a caller can name parses to that mode, and anything else
/// is refused with the valid values named. The lossy parser this replaced ran
/// `Full` for `"sync"` and for any typo, so the cases that matter are exactly
/// `"sync"` and the unknown ones: each must NOT come back as `Full`.
#[test]
fn ingest_mode_parse_is_strict() {
    for (input, want) in [
        ("full", "Full"),
        ("FULL", "Full"),
        (" full ", "Full"),
        ("sync", "Sync"),
        ("Sync", "Sync"),
        ("incremental", "Incremental"),
        ("incr", "Incremental"),
    ] {
        let got = IngestMode::parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}"));
        assert_eq!(format!("{got:?}"), want, "{input:?}");
    }
    for bad in ["", "fulll", "syncs", "fast", "none", "full sync"] {
        let err = IngestMode::parse(bad).expect_err(bad);
        assert!(
            err.contains("full, sync or incremental"),
            "{bad:?}: the refusal must name the valid modes, got {err:?}"
        );
    }
}
