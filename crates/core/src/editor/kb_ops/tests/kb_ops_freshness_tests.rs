//! Research 126, R1/R1b/R1c: a registered KB stays current with its files —
//! across a burst larger than one tick's budget, across a restart, and without
//! taking a scratch copy or an agent's worktree for the canonical note.
//!
//! These use the real watcher, so they poll with a deadline: the deadline
//! bounds a hang, it is not a performance budget.

use super::*;
use std::time::{Duration, Instant};

fn note(id: &str, title: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\n\nBody.\n")
}

fn title_of(editor: &Editor, uuid: &str, id: &str) -> Option<String> {
    editor.kb.instances[uuid].get(id).map(|n| n.title.clone())
}

/// Run the KB tick until `done` holds or the deadline passes.
fn tick_until(editor: &mut Editor, secs: u64, mut done: impl FnMut(&Editor) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        editor.drain_kb_background();
        if done(editor) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done(editor)
}

fn registered(dir: &std::path::Path) -> (Editor, tempfile::TempDir, String) {
    let mut editor = Editor::new();
    let tmp = with_test_dirs(&mut editor);
    editor.set_option("kb_watcher_debounce_ms", "0").unwrap();
    let uuid = editor.kb_register("Fresh", dir).unwrap().uuid;
    (editor, tmp, uuid)
}

/// A watcher on an empty scratch directory: the instance has a watcher (the
/// drain only visits watched instances) that will never deliver an event of
/// its own, so what the test puts in the backlog is all there is.
fn silence_watcher(editor: &mut Editor, uuid: &str) -> tempfile::TempDir {
    let quiet = tempfile::tempdir().unwrap();
    let w = mae_kb::watch::OrgDirWatcher::new(quiet.path()).unwrap();
    editor.kb.watchers.insert(uuid.to_string(), w);
    quiet
}

/// R1b. A `git checkout` rewrites hundreds of files at once. The drain applied
/// the first `kb_max_drain_events` and dropped the rest, counting them only.
/// Deterministic: the changes go straight into the backlog (no OS events, no
/// clock), and ticks run until it is empty under an iteration cap.
#[test]
fn a_burst_larger_than_a_tick_is_applied_in_full() {
    let dir = create_test_org_dir();
    let (mut editor, _tmp, uuid) = registered(dir.path());
    let _quiet = silence_watcher(&mut editor, &uuid);
    const N: usize = 1000;
    let backlog = editor.kb.watch_backlog.entry(uuid.clone()).or_default();
    for i in 0..N {
        let p = dir.path().join(format!("burst-{i}.org"));
        std::fs::write(&p, note(&format!("burst-{i}"), &format!("Burst {i}"))).unwrap();
        backlog.push_back(mae_kb::watch::OrgChange::Upserted(p));
    }
    let mut ticks = 0;
    while editor
        .kb
        .watch_backlog
        .get(&uuid)
        .is_some_and(|b| !b.is_empty())
    {
        editor.drain_kb_watchers();
        ticks += 1;
        assert!(ticks < 100_000, "the backlog never drained");
    }
    assert!(
        ticks >= N / 100,
        "the tick cap was not exercised ({ticks} ticks)"
    );
    let missing = (0..N)
        .filter(|i| {
            editor.kb.instances[&uuid]
                .get(&format!("burst-{i}"))
                .is_none()
        })
        .count();
    assert_eq!(missing, 0, "{missing} of {N} changes never reached the KB");
    // And the store, not only the mirror: a restart reads the store.
    let store = editor.kb.instance_stores[&uuid].clone();
    assert!(store.get_node("burst-999").unwrap().is_some());
}

/// The OS dropped events (inotify's queue overflowed): the watcher reports
/// `Rescan`, and the editor re-reads the directory. Before, the overflow
/// event was routed to no one and the changes were lost until a restart.
#[test]
fn a_rescan_re_reads_the_directory() {
    let dir = create_test_org_dir();
    let (mut editor, _tmp, uuid) = registered(dir.path());
    let _quiet = silence_watcher(&mut editor, &uuid);
    // Changes no event will report.
    std::fs::write(
        dir.path().join("note1.org"),
        note("test-note-1", "Lost Edit"),
    )
    .unwrap();
    std::fs::write(dir.path().join("lost.org"), note("lost-add", "Lost Add")).unwrap();
    editor
        .kb
        .watch_backlog
        .entry(uuid.clone())
        .or_default()
        .push_back(mae_kb::watch::OrgChange::Rescan);
    assert!(
        tick_until(&mut editor, 30, |e| {
            e.kb.catching_up.is_empty()
                && title_of(e, &uuid, "test-note-1").as_deref() == Some("Lost Edit")
        }),
        "a rescan did not re-read the directory"
    );
    assert_eq!(
        title_of(&editor, &uuid, "lost-add").as_deref(),
        Some("Lost Add")
    );
}

/// R1. After a restart no KB was watched, and an edit made while the editor
/// was down stayed invisible until a manual `:kb-reimport`.
#[test]
fn a_restart_watches_again_and_catches_up_with_edits_made_while_down() {
    let dir = create_test_org_dir();
    let (mut editor, _tmp, uuid) = registered(dir.path());

    // "Shut down": no watcher, nothing draining.
    editor.kb.watchers.clear();
    std::fs::write(
        dir.path().join("note1.org"),
        note("test-note-1", "Edited While Down"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("new.org"),
        note("added-while-down", "Added"),
    )
    .unwrap();
    std::fs::remove_file(dir.path().join("subdir/note2.org")).unwrap();

    // "Start": what bootstrap does once the registry is loaded.
    editor.kb_queue_startup_watch();
    let caught_up = tick_until(&mut editor, 30, |e| {
        e.kb.catching_up.is_empty()
            && title_of(e, &uuid, "test-note-1").as_deref() == Some("Edited While Down")
    });
    assert!(
        caught_up,
        "the catch-up never applied the edit made while down"
    );
    assert!(
        editor.kb.watchers.contains_key(&uuid),
        "no watcher after restart"
    );
    assert_eq!(
        title_of(&editor, &uuid, "added-while-down").as_deref(),
        Some("Added")
    );
    assert!(
        title_of(&editor, &uuid, "test-note-2").is_none(),
        "deleted file's node kept"
    );

    // An edit after the restart reaches the KB through the watcher.
    std::fs::write(
        dir.path().join("note1.org"),
        note("test-note-1", "Edited After"),
    )
    .unwrap();
    assert!(
        tick_until(&mut editor, 10, |e| {
            title_of(e, &uuid, "test-note-1").as_deref() == Some("Edited After")
        }),
        "an edit after restart was not seen"
    );
    // The removal map was re-derived: deleting a file now removes its node.
    std::fs::remove_file(dir.path().join("new.org")).unwrap();
    assert!(
        tick_until(&mut editor, 10, |e| title_of(e, &uuid, "added-while-down")
            .is_none()),
        "a deletion after restart left its node behind"
    );
}

/// R1c, at import. A KB root that holds a gitignored scratch copy and an
/// agent's worktree served whichever copy the walk reached first.
#[test]
fn registration_takes_only_the_canonical_copy() {
    let dir = create_test_org_dir();
    std::fs::write(dir.path().join(".gitignore"), "scratch/\n").unwrap();
    std::fs::create_dir_all(dir.path().join("scratch")).unwrap();
    std::fs::write(
        dir.path().join("scratch/note1.org"),
        note("test-note-1", "Scratch"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join(".claude/wt")).unwrap();
    std::fs::write(
        dir.path().join(".claude/wt/note1.org"),
        note("test-note-1", "Worktree"),
    )
    .unwrap();

    let mut editor = Editor::new();
    let _tmp = with_test_dirs(&mut editor);
    let result = editor.kb_register("Scoped", dir.path()).unwrap();
    assert!(
        result.report.duplicate_ids.is_empty(),
        "copies outside the KB's scope were read: {:?}",
        result.report.duplicate_ids
    );
    let node = editor.kb.instances[&result.uuid]
        .get("test-note-1")
        .unwrap();
    assert_eq!(node.title, "Note One");
    // Compared canonical: registration canonicalizes the KB's root (macOS
    // `/var` -> `/private/var`, Windows `\\?\` and long names), so the raw
    // temp path is the same file under another name.
    let canon = |p: &std::path::Path| std::fs::canonicalize(p).unwrap();
    assert_eq!(
        node.source_file.as_deref().map(canon),
        Some(canon(&dir.path().join("note1.org")))
    );
}

/// R1c, live. An agent editing its worktree copy must not rewrite the
/// canonical node. A sentinel file written afterwards proves the watcher had
/// time to see the copies.
#[test]
fn a_worktree_edit_does_not_overwrite_the_canonical_node() {
    let dir = create_test_org_dir();
    std::fs::write(dir.path().join(".gitignore"), "scratch/\n").unwrap();
    let (mut editor, _tmp, uuid) = registered(dir.path());

    std::fs::create_dir_all(dir.path().join(".claude/wt")).unwrap();
    std::fs::create_dir_all(dir.path().join("scratch")).unwrap();
    std::fs::write(
        dir.path().join(".claude/wt/note1.org"),
        note("test-note-1", "Worktree"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("scratch/note1.org"),
        note("test-note-1", "Scratch"),
    )
    .unwrap();
    std::fs::write(dir.path().join("sentinel.org"), note("sentinel", "S")).unwrap();
    assert!(tick_until(&mut editor, 10, |e| title_of(
        e, &uuid, "sentinel"
    )
    .is_some()));
    for _ in 0..5 {
        editor.drain_kb_background();
    }
    assert_eq!(
        title_of(&editor, &uuid, "test-note-1").as_deref(),
        Some("Note One")
    );
}

/// A file removed and recreated while the drain is behind must end present:
/// the coalescing must not drop the recreate as a duplicate of an upsert
/// queued before the removal.
#[test]
fn coalescing_keeps_an_upsert_that_follows_a_removal() {
    use mae_kb::watch::OrgChange;
    use std::collections::VecDeque;
    use std::path::PathBuf;
    let p = PathBuf::from("/kb/a.org");
    let q = PathBuf::from("/kb/b.org");
    let mut backlog: VecDeque<OrgChange> = VecDeque::new();
    crate::editor::kb_ops::watchers::coalesce_into(
        &mut backlog,
        vec![
            OrgChange::Upserted(p.clone()),
            OrgChange::Upserted(q.clone()),
            OrgChange::Upserted(p.clone()), // duplicate: dropped
        ],
    );
    assert_eq!(backlog.len(), 2);
    crate::editor::kb_ops::watchers::coalesce_into(
        &mut backlog,
        vec![
            OrgChange::Removed(vec!["a".into()]),
            OrgChange::Upserted(p.clone()), // after a removal: kept
            OrgChange::Upserted(p.clone()), // duplicate of that: dropped
        ],
    );
    let kinds: Vec<String> = backlog
        .iter()
        .map(|c| match c {
            OrgChange::Upserted(p) => format!("U:{}", p.display()),
            OrgChange::Removed(ids) => format!("R:{}", ids.join(",")),
            OrgChange::Rescan => "S".to_string(),
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["U:/kb/a.org", "U:/kb/b.org", "R:a", "U:/kb/a.org"]
    );
}

/// Review finding: unregistering while the startup catch-up runs must not
/// bring the KB back when the import lands.
#[test]
fn a_catch_up_landing_after_unregister_does_not_resurrect_the_kb() {
    let dir = create_test_org_dir();
    let (mut editor, _tmp, uuid) = registered(dir.path());
    editor.kb.watchers.clear();
    editor.kb_queue_startup_watch();
    editor.drain_kb_startup_watch();
    assert!(editor.kb.catching_up.contains(&uuid));
    editor.kb_unregister("Fresh");
    assert!(tick_until(&mut editor, 30, |e| e.kb.catching_up.is_empty()));
    assert!(!editor.kb.instances.contains_key(&uuid), "the KB came back");
}

/// Review finding: detaching while the catch-up imports files into the store
/// would let that import write over the store that just became the truth.
#[test]
fn detaching_is_refused_while_the_catch_up_runs() {
    let dir = create_test_org_dir();
    let (mut editor, _tmp, uuid) = registered(dir.path());
    editor.kb.catching_up.insert(uuid.clone());
    let refused =
        editor.kb_set_ingest_policy("Fresh", mae_kb::federation::IngestPolicy::StoreIsTruth);
    assert!(refused.is_err(), "detached mid catch-up");
    editor.kb.catching_up.remove(&uuid);
}
