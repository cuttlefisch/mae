//! The editor deletes a node because of a file only when no file under the KB
//! still declares its id (#1277).
//!
//! A watcher event or a save names one file. A copy elsewhere in the KB (an
//! agent's worktree, a scratch export) may declare the same id, and the
//! watcher's `Removed` arm and both upsert paths used to delete it anyway.
//! Each test pairs the copy case with a control id that no other file
//! declares, which must still go: otherwise a test passes because the event
//! never arrived. And each runs twice: with records as this version writes
//! them (every declared id, so a live record keeps the id) and as earlier
//! versions wrote them (first claims only, so only reading the files can).

use super::*;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

/// Records as this version writes them, or as earlier versions did.
const SHAPES: [Records; 2] = [Records::Current, Records::FirstClaimsOnly];

#[derive(Debug, Clone, Copy)]
enum Records {
    Current,
    FirstClaimsOnly,
}

/// A KB with `notes/n.org` and `copies/n.org` declaring `n:shared`, and
/// `solo.org` declaring `n:solo` alone, registered with a live watcher.
/// With `FirstClaimsOnly`, the copy's record does not list `n:shared`.
fn kb_with_a_copy(editor: &mut Editor, dir: &std::path::Path, records: Records) -> String {
    std::fs::create_dir_all(dir.join("notes")).unwrap();
    std::fs::create_dir_all(dir.join("copies")).unwrap();
    std::fs::write(dir.join("notes/n.org"), note("n:shared", "the note")).unwrap();
    std::fs::write(dir.join("copies/n.org"), note("n:shared", "the copy")).unwrap();
    std::fs::write(dir.join("solo.org"), note("n:solo", "alone")).unwrap();
    let uuid = editor.kb_register("RetractTest", dir).unwrap().uuid;
    editor.kb.watcher_debounce_ms = 0;
    if let Records::FirstClaimsOnly = records {
        // Record keys are native paths: compare components, not strings, so
        // Windows' separator matches too.
        let store = &editor.kb.instance_stores[&uuid];
        let ids: std::collections::HashSet<String> = ["n:shared".to_string()].into();
        let keys = store
            .files_recording(&ids)
            .unwrap()
            .remove("n:shared")
            .unwrap();
        let copy = keys
            .iter()
            .find(|k| std::path::Path::new(k).ends_with("copies/n.org"))
            .expect("copy recorded");
        let _note = keys
            .iter()
            .find(|k| std::path::Path::new(k).ends_with("notes/n.org"))
            .expect("note recorded");
        let hash = store.get_source_file_hash(copy).unwrap().unwrap();
        let mtime = mae_kb::federation::source_mtime_secs(std::path::Path::new(copy));
        store
            .record_source_file_deferred(copy, &hash, mtime, &[])
            .unwrap();
    }
    uuid
}

fn stored_body(editor: &Editor, uuid: &str, id: &str) -> Option<String> {
    use mae_kb::store::KbStore as _;
    editor.kb.instance_stores[uuid]
        .get_node(id)
        .unwrap()
        .map(|n| n.body.trim().to_string())
}

fn drain_until(editor: &mut Editor, done: impl Fn(&Editor) -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        editor.drain_kb_watchers();
        if done(editor) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// The watcher's `Removed` arm: the note is deleted, the copy is not.
/// Every file the watcher knows maps to every id it declares, not only the
/// ids it was the first to declare: which file is first is the platform's
/// walk order (Windows lists `copies/` before `notes/`, ext4 need not), and a
/// file mapped to no ids has its deletion pass unseen.
#[test]
fn the_watcher_maps_each_file_to_every_id_it_declares() {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = kb_with_a_copy(&mut editor, dir.path(), Records::Current);
    let w = &editor.kb.watchers[&uuid];
    for file in ["notes/n.org", "copies/n.org"] {
        let ids = w.ids_for_path(dir.path().join(file).canonicalize().unwrap());
        assert!(
            ids.as_ref()
                .is_some_and(|ids| ids.iter().any(|i| i == "n:shared")),
            "{file}: {ids:?}; keys: {:?}",
            w.recorded_paths()
        );
    }
}

#[test]
fn deleting_a_file_keeps_an_id_a_copy_still_declares() {
    for records in SHAPES {
        deleting_a_file_keeps_an_id_a_copy_still_declares_with(records);
    }
}

fn deleting_a_file_keeps_an_id_a_copy_still_declares_with(records: Records) {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = kb_with_a_copy(&mut editor, dir.path(), records);
    let keys_before = editor.kb.watchers[&uuid].recorded_paths();

    std::fs::remove_file(dir.path().join("notes/n.org")).unwrap();
    std::fs::remove_file(dir.path().join("solo.org")).unwrap();
    let control = drain_until(&mut editor, |e| {
        stored_body(e, &uuid, "n:solo").is_none() && e.kb.watcher_stats.events_removed >= 2
    });
    if !control {
        // What the watcher saw, so a platform that misses the removals says
        // which step it missed: no event, an event for a key the store does
        // not hold, or a removal that left the id.
        let store = &editor.kb.instance_stores[&uuid];
        let ids: std::collections::HashSet<String> =
            ["n:solo".to_string(), "n:shared".to_string()].into();
        let keys = store.files_recording(&ids).unwrap();
        let w = &editor.kb.watchers[&uuid];
        panic!(
            "control: both removals must arrive, and the lone id go\n\
             stats: {:?}\nn:solo stored: {:?}\nrecorded keys: {:?}\norg dir: {:?}\n\
             watcher keys: {:?}\nmissed removals (raw, keyed): {:?}\n\
             watcher keys before the removals: {:?}\nevents received: {:#?}",
            editor.kb.watcher_stats,
            stored_body(&editor, &uuid, "n:solo"),
            keys,
            dir.path().canonicalize(),
            w.recorded_paths(),
            w.missed_removals(),
            keys_before,
            w.recent_events(),
        );
    }

    assert_eq!(
        stored_body(&editor, &uuid, "n:shared").as_deref(),
        Some("the copy"),
        "{records:?}"
    );
    assert!(
        editor.kb.instances[&uuid].get("n:shared").is_some(),
        "the mirror lost it"
    );
}

/// The watcher's upsert: the note's `:ID:` is edited away, the copy keeps it.
#[test]
fn an_edit_that_drops_an_id_keeps_it_while_a_copy_declares_it() {
    for records in SHAPES {
        an_edit_that_drops_an_id_keeps_it_while_a_copy_declares_it_with(records);
    }
}

fn an_edit_that_drops_an_id_keeps_it_while_a_copy_declares_it_with(records: Records) {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = kb_with_a_copy(&mut editor, dir.path(), records);

    std::fs::write(dir.path().join("solo.org"), note("n:solo-renamed", "alone")).unwrap();
    let control = drain_until(&mut editor, |e| stored_body(e, &uuid, "n:solo").is_none());
    assert!(
        control,
        "control: an id edited away with no copy must go (solo {:?}, renamed {:?}, \
         mirror solo {}, upserted {}, removed {})",
        stored_body(&editor, &uuid, "n:solo"),
        stored_body(&editor, &uuid, "n:renamed"),
        editor.kb.instances[&uuid].get("n:solo").is_some(),
        editor.kb.watcher_stats.events_upserted,
        editor.kb.watcher_stats.events_removed,
    );

    std::fs::write(
        dir.path().join("notes/n.org"),
        note("n:renamed", "the note"),
    )
    .unwrap();
    let landed = drain_until(&mut editor, |e| {
        stored_body(e, &uuid, "n:renamed").is_some()
    });
    assert!(landed, "the note's edit never arrived");
    assert_eq!(
        stored_body(&editor, &uuid, "n:shared").as_deref(),
        Some("the copy"),
        "{records:?}"
    );
    assert!(
        editor.kb.instances[&uuid].get("n:shared").is_some(),
        "the mirror lost it"
    );
}

/// The save path (`kb_reimport_file`), with the watcher off.
#[test]
fn a_save_that_drops_an_id_keeps_it_while_a_copy_declares_it() {
    for records in SHAPES {
        a_save_that_drops_an_id_keeps_it_while_a_copy_declares_it_with(records);
    }
}

fn a_save_that_drops_an_id_keeps_it_while_a_copy_declares_it_with(records: Records) {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    editor.set_option("kb_watcher_enabled", "false").unwrap();
    let uuid = kb_with_a_copy(&mut editor, dir.path(), records);

    let n = dir.path().join("notes/n.org");
    std::fs::write(&n, note("n:renamed", "the note")).unwrap();
    editor.kb_reimport_file(&n);
    let solo = dir.path().join("solo.org");
    std::fs::write(&solo, note("n:solo-renamed", "alone")).unwrap();
    editor.kb_reimport_file(&solo);

    assert!(stored_body(&editor, &uuid, "n:solo").is_none(), "control");
    assert!(stored_body(&editor, &uuid, "n:renamed").is_some());
    assert_eq!(
        stored_body(&editor, &uuid, "n:shared").as_deref(),
        Some("the copy"),
        "{records:?}"
    );
}

/// A file the watcher cannot read (mid-write, a bad encoding) declares
/// nothing anyone knows; its ids stay.
#[test]
fn an_unreadable_file_retracts_nothing() {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _dirs = with_test_dirs(&mut editor);
    let uuid = kb_with_a_copy(&mut editor, dir.path(), Records::Current);

    let mut bad = note("n:solo", "alone").into_bytes();
    bad.extend_from_slice(&[0xff, 0xfe]);
    std::fs::write(dir.path().join("solo.org"), bad).unwrap();
    std::fs::write(dir.path().join("notes/n.org"), note("n:shared", "edited")).unwrap();
    let control = drain_until(&mut editor, |e| {
        stored_body(e, &uuid, "n:shared").as_deref() == Some("edited")
    });
    assert!(control, "control: the readable edit must land");
    let skipped = drain_until(&mut editor, |e| e.kb.watcher_stats.events_unreadable >= 1);
    assert!(skipped, "the unreadable file's event never arrived");

    assert!(stored_body(&editor, &uuid, "n:solo").is_some());
}
