//! Auto-revert against real files with real mtime changes. Each case is one
//! the old behaviour got wrong (a prompt or nothing) or one a naive reload
//! would get wrong (a dirty or shared buffer overwritten, a notice repeated).

use super::*;

/// A file whose mtime is far in the past, so the next write is a real change
/// to the mtime check without any sleep.
fn old_file(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(past)
        .unwrap();
    path
}

/// An editor showing `path` in its focused window.
fn showing(path: &std::path::Path) -> (Editor, usize) {
    let mut editor = Editor::new();
    let idx = editor.open_file_hidden(path).unwrap();
    editor.window_mgr.focused_window_mut().buffer_idx = idx;
    (editor, idx)
}

fn outstanding(editor: &Editor, title: &str) -> usize {
    editor
        .notifications
        .active_sorted()
        .iter()
        .filter(|n| n.resolved.is_none() && n.title.contains(title))
        .count()
}

#[test]
fn a_clean_shown_buffer_takes_the_files_new_text_and_keeps_its_line() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "one\ntwo\nthree\nfour\n");
    let (mut editor, idx) = showing(&path);
    editor.window_mgr.focused_window_mut().cursor_row = 2;

    std::fs::write(&path, "one\ntwo\nTHREE\nfour\nfive\n").unwrap();
    assert!(editor.auto_revert_visible_buffers());

    assert_eq!(editor.buffers[idx].text(), "one\ntwo\nTHREE\nfour\nfive\n");
    assert!(!editor.buffers[idx].modified);
    assert_eq!(editor.window_mgr.focused_window().cursor_row, 2);
    assert!(editor.mini_dialog.is_none(), "no prompt for a clean buffer");
}

#[test]
fn a_cursor_past_the_new_end_is_clamped() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "1\n2\n3\n4\n5\n6\n");
    let (mut editor, idx) = showing(&path);
    editor.window_mgr.focused_window_mut().cursor_row = 5;

    std::fs::write(&path, "only\n").unwrap();
    editor.auto_revert_visible_buffers();

    assert_eq!(editor.buffers[idx].text(), "only\n");
    let row = editor.window_mgr.focused_window().cursor_row;
    assert!(
        row < editor.buffers[idx].line_count(),
        "cursor row {row} past the reloaded buffer's end"
    );
}

#[test]
fn a_dirty_buffer_is_never_reloaded_and_is_reported_once_per_change() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "original\n");
    let (mut editor, idx) = showing(&path);
    editor.buffers[idx].insert_text_at(0, "mine\n");
    let mine = editor.buffers[idx].text();

    std::fs::write(&path, "theirs\n").unwrap();
    editor.auto_revert_visible_buffers();
    assert_eq!(
        editor.buffers[idx].text(),
        mine,
        "unsaved edits overwritten"
    );
    assert_eq!(outstanding(&editor, "changed on disk"), 1);

    // Checks keep running; the same change is not reported again.
    editor.auto_revert.last_check = None;
    let ids: Vec<u64> = editor
        .notifications
        .active_sorted()
        .iter()
        .map(|n| n.id)
        .collect();
    for id in ids {
        editor.notifications.dismiss(id);
    }
    editor.auto_revert_visible_buffers();
    assert_eq!(outstanding(&editor, "changed on disk"), 0, "reported twice");

    // A further change on disk is a new report.
    let later = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    editor.auto_revert.last_check = None;
    editor.auto_revert_visible_buffers();
    assert_eq!(outstanding(&editor, "changed on disk"), 1);
    assert_eq!(editor.buffers[idx].text(), mine);
}

#[test]
fn a_shared_buffer_is_never_reloaded() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "original\n");
    let (mut editor, idx) = showing(&path);
    editor.buffers[idx].enable_sync(7);

    std::fs::write(&path, "theirs\n").unwrap();
    editor.auto_revert_visible_buffers();
    assert_eq!(editor.buffers[idx].text(), "original\n");
    assert_eq!(outstanding(&editor, "changed on disk"), 1);
}

#[test]
fn with_auto_revert_off_a_clean_buffer_is_asked_about_not_reloaded() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "original\n");
    let (mut editor, idx) = showing(&path);
    editor.set_option("auto_revert", "false").unwrap();

    std::fs::write(&path, "theirs\n").unwrap();
    // The idle check is off entirely; a buffer switch still asks.
    assert!(!editor.auto_revert_visible_buffers());
    editor.check_and_reload_buffer(idx);
    assert_eq!(editor.buffers[idx].text(), "original\n");
    assert!(editor.mini_dialog.is_some());
}

#[test]
fn a_buffer_switch_reloads_a_hidden_clean_buffer() {
    let d = tempfile::tempdir().unwrap();
    let shown = old_file(d.path(), "shown.txt", "s\n");
    let hidden = old_file(d.path(), "hidden.txt", "h\n");
    let (mut editor, _) = showing(&shown);
    let h = editor.open_file_hidden(&hidden).unwrap();

    std::fs::write(&hidden, "h2\n").unwrap();
    // Not shown: the idle check leaves it alone (one stat per shown buffer).
    editor.auto_revert_visible_buffers();
    assert_eq!(editor.buffers[h].text(), "h\n");
    // Shown again: brought current.
    editor.check_and_reload_buffer(h);
    assert_eq!(editor.buffers[h].text(), "h2\n");
}

#[test]
fn checks_wait_for_the_interval() {
    let d = tempfile::tempdir().unwrap();
    let path = old_file(d.path(), "a.txt", "original\n");
    let (mut editor, idx) = showing(&path);
    editor
        .set_option("auto_revert_interval_ms", "600000")
        .unwrap();
    editor.auto_revert_visible_buffers(); // the first check is due at once

    std::fs::write(&path, "theirs\n").unwrap();
    assert!(!editor.auto_revert_visible_buffers());
    assert_eq!(editor.buffers[idx].text(), "original\n");
}
