//! A watcher change one tick does not reach waits for a later one (#1283).
//!
//! Ticks are driven by hand with a zero time budget, so each applies one
//! change however fast the machine is. Changes are queued directly and the
//! instance's watcher is moved to an empty directory, so no filesystem event
//! arrives at a time the test does not choose.

use super::*;
use mae_kb::watch::{OrgChange, OrgDirWatcher};
use std::path::PathBuf;
use std::time::Duration;

fn write_note(dir: &std::path::Path, i: usize) -> PathBuf {
    let path = dir.join(format!("{i}.org"));
    let text = format!(":PROPERTIES:\n:ID: n:{i}\n:END:\n#+title: {i}\n\nbody\n");
    std::fs::write(&path, text).unwrap();
    path.canonicalize().unwrap()
}

struct Fixture {
    editor: Editor,
    uuid: String,
    dir: TempDir,
    _data: TempDir,
    _quiet: TempDir,
}

/// A registered KB holding `existing` notes, deaf to the filesystem.
fn fixture(existing: usize) -> Fixture {
    let dir = TempDir::new().unwrap();
    let quiet = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let data = with_test_dirs(&mut editor);
    for i in 0..existing {
        write_note(dir.path(), i);
    }
    let uuid = editor.kb_register("Backlog", dir.path()).unwrap().uuid;
    let deaf = OrgDirWatcher::new(quiet.path()).unwrap();
    editor.kb.watchers.insert(uuid.clone(), deaf);
    editor.kb.drain_time_budget = Duration::ZERO;
    Fixture {
        editor,
        uuid,
        dir,
        _data: data,
        _quiet: quiet,
    }
}

impl Fixture {
    fn queue(&mut self, changes: Vec<OrgChange>) {
        self.editor
            .kb
            .watch_backlog
            .entry(self.uuid.clone())
            .or_default()
            .extend(changes);
    }

    fn waiting(&self) -> usize {
        let backlog = self.editor.kb.watch_backlog.get(&self.uuid);
        backlog.map_or(0, |b| b.len())
    }

    fn stored(&self, n: usize) -> usize {
        let store = &self.editor.kb.instance_stores[&self.uuid];
        (0..n)
            .filter(|i| store.get_node(&format!("n:{i}")).unwrap().is_some())
            .count()
    }
}

#[test]
fn changes_past_the_time_box_are_applied_by_later_ticks() {
    let mut f = fixture(0);
    // A backlog is not held back by the debounce between watcher reads.
    f.editor.kb.watcher_debounce_ms = 60_000;
    let paths = (0..5).map(|i| write_note(f.dir.path(), i));
    let changes = paths.map(OrgChange::Upserted).collect();
    f.queue(changes);
    for tick in 1..=5 {
        f.editor.drain_kb_watchers();
        assert_eq!(f.stored(5), tick, "one change per tick");
        assert_eq!(f.waiting(), 5 - tick);
    }
}

#[test]
fn changes_past_the_per_tick_cap_are_applied_by_later_ticks() {
    let mut f = fixture(0);
    f.editor.kb.drain_time_budget = Duration::from_secs(3600);
    f.editor.kb.max_drain_events = 2;
    let paths = (0..5).map(|i| write_note(f.dir.path(), i));
    let changes = paths.map(OrgChange::Upserted).collect();
    f.queue(changes);
    for stored in [2, 4, 5] {
        f.editor.drain_kb_watchers();
        assert_eq!(f.stored(5), stored);
    }
    assert_eq!(f.waiting(), 0);
}

#[test]
fn a_flood_on_one_path_is_one_reprocess() {
    let mut f = fixture(0);
    let a = write_note(f.dir.path(), 0);
    let b = write_note(f.dir.path(), 1);
    for _ in 0..1000 {
        f.queue(vec![
            OrgChange::Upserted(a.clone()),
            OrgChange::Upserted(b.clone()),
        ]);
    }
    assert_eq!(f.waiting(), 2);
    f.editor.drain_kb_watchers();
    f.editor.drain_kb_watchers();
    assert_eq!(f.waiting(), 0);
    assert_eq!(f.editor.kb.watcher_stats.events_upserted, 2);
    assert_eq!(f.stored(2), 2);
    // Applied, a path may wait again.
    f.queue(vec![OrgChange::Upserted(a)]);
    assert_eq!(f.waiting(), 1);
}

#[test]
fn a_removal_carried_over_still_deletes() {
    let mut f = fixture(2);
    let added = write_note(f.dir.path(), 2);
    for i in 0..2 {
        std::fs::remove_file(f.dir.path().join(format!("{i}.org"))).unwrap();
    }
    f.queue(vec![
        OrgChange::Upserted(added),
        OrgChange::Removed(vec!["n:0".into()]),
        OrgChange::Removed(vec!["n:1".into()]),
    ]);
    assert_eq!(f.stored(2), 2, "control: both notes are stored");
    for left in [2, 1, 0] {
        f.editor.drain_kb_watchers();
        assert_eq!(f.stored(2), left);
    }
    assert_eq!(f.stored(3), 1, "the added note stays");
}

/// A detached KB's waiting changes are dropped, as its new events are.
#[test]
fn a_detached_instance_keeps_no_backlog() {
    let mut f = fixture(0);
    let path = write_note(f.dir.path(), 0);
    f.queue(vec![OrgChange::Upserted(path)]);
    f.editor.dispatch_ex_command("kb-detach", Some("Backlog"));
    let kb = f.editor.kb.registry.find("Backlog").unwrap();
    assert!(!kb.allows_ingest(), "control: detached");
    f.editor.drain_kb_watchers();
    assert_eq!(f.waiting(), 0);
    assert_eq!(f.stored(1), 0);
}

/// The whole path, from filesystem events: more files than one tick takes.
#[test]
fn files_saved_together_all_arrive_through_the_watcher() {
    let dir = TempDir::new().unwrap();
    let mut editor = Editor::new();
    let _data = with_test_dirs(&mut editor);
    let uuid = editor.kb_register("Backlog", dir.path()).unwrap().uuid;
    editor.kb.watcher_debounce_ms = 0;
    editor.kb.drain_time_budget = Duration::ZERO;
    for i in 0..5 {
        write_note(dir.path(), i);
    }
    let deadline = std::time::Instant::now() + super::WATCHER_EVENT_DEADLINE;
    loop {
        editor.drain_kb_watchers();
        let store = &editor.kb.instance_stores[&uuid];
        let all = (0..5).all(|i| {
            let node = store.get_node(&format!("n:{i}")).unwrap();
            node.is_some_and(|n| n.body.trim() == "body")
        });
        if all {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "stats: {:?}",
            editor.kb.watcher_stats
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
