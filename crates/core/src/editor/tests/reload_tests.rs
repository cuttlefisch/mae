//! What `Editor::reload_buffer` drops: state holding offsets into the old text.

use super::*;

/// An editor with `name` on disk holding `text`, open in the active buffer.
fn visiting(dir: &std::path::Path, name: &str, text: &str) -> (Editor, std::path::PathBuf) {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    let mut editor = Editor::new();
    editor.open_file(&path);
    (editor, path)
}

fn reload_with(editor: &mut Editor, path: &std::path::Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let idx = editor.active_buffer_idx();
    editor.reload_buffer(idx).unwrap();
    editor.clamp_all_cursors();
}

/// Contracting after a reload to a shorter file must not apply the old ranges.
#[test]
fn a_reload_drops_the_expanded_selections() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.rs", "fn main() { let x = 1; }\n");
    let idx = editor.active_buffer_idx();
    editor
        .syntax
        .set_language(idx, crate::syntax::Language::Rust);
    editor.window_mgr.focused_window_mut().cursor_col = 16;
    assert!(editor.syntax_select_node());
    assert!(editor.syntax_expand_selection());
    assert!(editor.syntax_expand_selection());

    // Longer than before, so the old ranges would still fit the new text.
    reload_with(
        &mut editor,
        &path,
        "struct Other { field: u32, more: u32 }\n",
    );

    assert!(!editor.syntax_contract_selection());
    assert!(
        editor.status_msg.contains("No prior"),
        "{}",
        editor.status_msg
    );
}

/// The edit buffer's body range points into the text as it was: committing it
/// after a reload would write over something else.
#[test]
fn a_babel_commit_after_the_source_was_reloaded_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let org = "#+begin_src python\nx = 1\n#+end_src\n";
    let (mut editor, path) = visiting(dir.path(), "a.org", org);
    let source = editor.active_buffer_idx();
    editor.window_mgr.focused_window_mut().cursor_row = 1;
    editor.babel_edit_special();
    let edit = editor.active_buffer_idx();
    assert_ne!(edit, source, "{}", editor.status_msg);
    editor.buffers[edit].insert_text_at(0, "y = 2\n");

    let moved = format!("* a new heading\n\n{org}");
    std::fs::write(&path, &moved).unwrap();
    editor.reload_buffer(source).unwrap();
    let buffers = editor.buffers.len();
    for _ in 0..2 {
        editor.babel_edit_commit();
        assert!(
            editor.status_msg.contains("reloaded"),
            "{}",
            editor.status_msg
        );
        assert_eq!(editor.buffers[source].text(), moved);
        assert_eq!(editor.buffers.len(), buffers, "the edit buffer is kept");
        assert!(editor.buffers[edit].text().contains("y = 2"));
    }
}

/// Search matches are offsets: after a reload they are those of the new text.
#[test]
fn a_reload_recomputes_the_search_matches() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.txt", "aa bb aa bb aa\n");
    editor.search_input = "aa".to_string();
    editor.execute_search();
    assert_eq!(editor.search_state.matches.len(), 3);

    reload_with(&mut editor, &path, "b aa\n");

    let starts: Vec<usize> = editor
        .search_state
        .matches
        .iter()
        .map(|m| m.start)
        .collect();
    assert_eq!(starts, [2]);
}

const ORG: &str = "#+begin_src python\nx = 1\n#+end_src\n";

/// Opens the block of `ORG` in an edit buffer; returns (source, edit).
fn edit_block(editor: &mut Editor) -> (usize, usize) {
    let source = editor.active_buffer_idx();
    editor.window_mgr.focused_window_mut().cursor_row = 1;
    editor.babel_edit_special();
    let edit = editor.active_buffer_idx();
    assert_ne!(edit, source, "{}", editor.status_msg);
    editor.buffers[edit].insert_text_at(0, "y = 2\n");
    (source, edit)
}

fn assert_commit_refused(editor: &mut Editor, source: usize, expected: &str) {
    let buffers = editor.buffers.len();
    editor.babel_edit_commit();
    assert!(
        editor.status_msg.contains("Not committed"),
        "{}",
        editor.status_msg
    );
    assert_eq!(editor.buffers[source].text(), expected);
    assert_eq!(editor.buffers.len(), buffers, "the edit buffer is kept");
}

fn expand_selection_in_rust(editor: &mut Editor) {
    let idx = editor.active_buffer_idx();
    editor
        .syntax
        .set_language(idx, crate::syntax::Language::Rust);
    editor.window_mgr.focused_window_mut().cursor_col = 16;
    assert!(editor.syntax_select_node());
    assert!(editor.syntax_expand_selection());
    assert!(editor.syntax_expand_selection());
}

const RUST: &str = "fn main() { let x = 1; }\n";

#[test]
fn a_babel_commit_after_revert_buffer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.org", ORG);
    let (source, edit) = edit_block(&mut editor);
    let moved = format!("* a new heading\n\n{ORG}");
    std::fs::write(&path, &moved).unwrap();
    assert!(editor.switch_to_buffer(source));
    editor.dispatch_builtin("revert-buffer");
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, &moved);
}

#[test]
fn contracting_after_revert_buffer_to_a_shorter_file_selects_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.rs", RUST);
    expand_selection_in_rust(&mut editor);
    std::fs::write(&path, "\n").unwrap();
    editor.set_mode(Mode::Normal);
    editor.dispatch_builtin("revert-buffer");
    assert!(editor.vi.syntax_selection_stack.is_empty());
    assert!(!editor.syntax_contract_selection());
}

/// Swaps the active buffer's text for `text` through `:recover`.
fn recover(editor: &mut Editor, dir: &std::path::Path, path: &std::path::Path, text: &str) {
    editor.swap_directory = dir.join("swap").display().to_string();
    let swap_dir = dir.join("swap");
    crate::swap::write_swap(path, &ropey::Rope::from_str(text), Some(&swap_dir)).unwrap();
    editor.execute_command("recover");
    assert!(
        editor.status_msg.contains("Recovered"),
        "{}",
        editor.status_msg
    );
}

#[test]
fn a_babel_commit_after_recover_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.org", ORG);
    let (source, edit) = edit_block(&mut editor);
    // The block itself survives: only the replacement refuses the commit.
    let recovered = format!("* a new heading\n\n{ORG}");
    assert!(editor.switch_to_buffer(source));
    recover(&mut editor, dir.path(), &path, &recovered);
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, &recovered);
}

#[test]
fn recover_drops_the_expanded_selections_and_clamps_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.rs", RUST);
    expand_selection_in_rust(&mut editor);
    recover(&mut editor, dir.path(), &path, "\n");
    assert!(editor.window_mgr.focused_window().cursor_col == 0);
    assert!(!editor.syntax_contract_selection());
}

#[test]
fn formatting_the_source_refuses_the_babel_commit_and_marks_it_modified() {
    let dir = tempfile::tempdir().unwrap();
    // A shell script: formatting goes by language id, which `.org` has not.
    let (mut editor, _path) = visiting(dir.path(), "a.sh", ORG);
    editor.format_config.formatters.insert(
        "bash".to_string(),
        mae_format::ExternalFormatter {
            command: "tr".to_string(),
            args: vec!["x".to_string(), "z".to_string()],
            stdin: true,
        },
    );
    let (source, edit) = edit_block(&mut editor);
    assert!(editor.switch_to_buffer(source));
    editor.dispatch_builtin("format-buffer");
    let formatted = ORG.replace('x', "z");
    assert_eq!(
        editor.buffers[source].text(),
        formatted,
        "{}",
        editor.status_msg
    );
    assert!(editor.buffers[source].modified);
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, &formatted);
}

/// A range that no longer fits the buffer is refused, whatever left it there.
#[test]
fn contracting_to_a_range_outside_the_buffer_is_refused() {
    let mut editor = Editor::new();
    editor.vi.syntax_selection_stack.push((3, 40));
    assert!(!editor.syntax_contract_selection());
    assert!(editor.vi.syntax_selection_stack.is_empty());
}

/// Index-keyed state follows the buffers when one below is removed.
#[test]
fn a_babel_commit_writes_to_its_source_after_a_lower_buffer_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, lower) = visiting(dir.path(), "lower.txt", "lower\n");
    let org = dir.path().join("a.org");
    std::fs::write(&org, ORG).unwrap();
    editor.open_file(&org);
    let (source, edit) = edit_block(&mut editor);
    let lower = editor.buffer_visiting(&lower).unwrap();
    editor.kill_buffer_at(lower);
    assert!(editor.switch_to_buffer(edit - 1));
    editor.babel_edit_commit();
    assert_eq!(
        editor.buffers[source - 1].text(),
        "#+begin_src python\ny = 2\nx = 1\n#+end_src\n",
        "{}",
        editor.status_msg
    );
}

/// With the source gone, whatever takes its slot is never written to.
#[test]
fn a_babel_commit_after_the_source_was_killed_writes_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, _path) = visiting(dir.path(), "a.org", ORG);
    let (source, edit) = edit_block(&mut editor);
    let other = dir.path().join("b.txt");
    std::fs::write(&other, "other file, long enough to be written over\n").unwrap();
    editor.open_file(&other);
    editor.kill_buffer_at(source);
    assert!(editor.switch_to_buffer(edit - 1));
    let before: Vec<String> = editor.buffers.iter().map(|b| b.text()).collect();
    editor.babel_edit_commit();
    assert!(
        editor.status_msg.contains("no longer exists"),
        "{}",
        editor.status_msg
    );
    let after: Vec<String> = editor.buffers.iter().map(|b| b.text()).collect();
    assert_eq!(after, before);
}

#[test]
fn a_reload_drops_folds_and_narrowing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.txt", "a\nb\nc\nd\ne\nf\n");
    let idx = editor.active_buffer_idx();
    editor.buffers[idx].folded_ranges.push((1, 4));
    editor.buffers[idx].narrow_to(2, 5);
    reload_with(&mut editor, &path, "a\n");
    assert!(editor.buffers[idx].folded_ranges.is_empty());
    assert_eq!(editor.buffers[idx].narrowed_range, None);
}

#[test]
fn a_reload_tells_the_language_server_about_the_new_text() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.rs", RUST);
    editor.lsp.pending_requests.clear();
    reload_with(&mut editor, &path, "fn other() {}\n");
    let sent: Vec<&str> = editor
        .lsp
        .pending_requests
        .iter()
        .filter_map(|r| match r {
            crate::lsp_intent::LspIntent::DidChange { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(sent, ["fn other() {}\n"]);
}

/// Makes buffer `idx` a shared document and applies a peer's edit to it.
fn share_with_peer(editor: &mut Editor, idx: usize) -> String {
    editor.buffers[idx].enable_sync(1);
    let state = editor.buffers[idx]
        .sync_doc
        .as_ref()
        .unwrap()
        .encode_state();
    let mut peer = mae_sync::text::TextSync::from_state_with_client_id(&state, 2).unwrap();
    let update = peer.insert(0, "from a peer\n");
    editor.buffers[idx].apply_sync_update(&update).unwrap();
    editor.buffers[idx].pending_sync_updates.clear();
    editor.buffers[idx].text()
}

/// The shared document is what it was, and nothing was queued for the peers.
fn assert_shared_unchanged(editor: &Editor, idx: usize, expected: &str) {
    let buf = &editor.buffers[idx];
    assert_eq!(buf.text(), expected, "{}", editor.status_msg);
    assert_eq!(buf.sync_doc.as_ref().unwrap().content(), expected);
    assert!(buf.pending_sync_updates.is_empty(), "nothing is published");
}

#[test]
fn reloading_a_shared_buffer_from_disk_is_refused() {
    for command in ["revert-buffer", "e"] {
        let dir = tempfile::tempdir().unwrap();
        let (mut editor, path) = visiting(dir.path(), "a.txt", "mine\n");
        let idx = editor.active_buffer_idx();
        let shared = share_with_peer(&mut editor, idx);
        std::fs::write(&path, "on disk\n").unwrap();
        editor.execute_command(command);
        assert_shared_unchanged(&editor, idx, &shared);
        assert!(
            editor.status_msg.contains("is shared")
                && editor.status_msg.contains(":force-kill-buffer"),
            "{command}: {}",
            editor.status_msg
        );
        // The way out the message names does take the file's text.
        editor.execute_command("force-kill-buffer");
        editor.open_file(&path);
        assert_eq!(editor.active_buffer().text(), "on disk\n");
    }
}

#[test]
fn a_disk_change_under_a_shared_buffer_offers_no_reload() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.txt", "mine\n");
    let idx = editor.active_buffer_idx();
    let shared = share_with_peer(&mut editor, idx);
    editor.buffers[idx].modified = false;
    std::fs::write(&path, "on disk\n").unwrap();
    editor.buffers[idx].file_mtime = Some(std::time::UNIX_EPOCH);
    editor.check_and_reload_buffer(idx);
    assert!(editor.mini_dialog.is_none(), "no reload prompt");
    assert!(
        editor.status_msg.contains("changed on disk"),
        "{}",
        editor.status_msg
    );
    assert_shared_unchanged(&editor, idx, &shared);
}

#[test]
fn recovering_over_a_shared_buffer_is_refused_and_keeps_the_swap_file() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, path) = visiting(dir.path(), "a.txt", "mine\n");
    let idx = editor.active_buffer_idx();
    let shared = share_with_peer(&mut editor, idx);
    let swap_dir = dir.path().join("swap");
    editor.swap_directory = swap_dir.display().to_string();
    crate::swap::write_swap(&path, &ropey::Rope::from_str("swapped\n"), Some(&swap_dir)).unwrap();
    editor.execute_command("recover");
    assert_shared_unchanged(&editor, idx, &shared);
    assert!(
        editor.status_msg.contains("is shared"),
        "{}",
        editor.status_msg
    );
    assert!(crate::swap::swap_exists(&path, Some(&swap_dir)));
}

/// Formatting inside an insert session leaves no undo action of the old text.
#[test]
fn undo_after_formatting_during_an_insert_session_keeps_the_formatted_text() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, _path) = visiting(dir.path(), "a.sh", "aaaaaaaaaaaaaaaa\n");
    editor.format_config.formatters.insert(
        "bash".to_string(),
        mae_format::ExternalFormatter {
            command: "tr".to_string(),
            args: vec!["-d".to_string(), "a".to_string()],
            stdin: true,
        },
    );
    let idx = editor.active_buffer_idx();
    editor.window_mgr.focused_window_mut().cursor_col = 16;
    editor.dispatch_builtin("enter-insert-mode");
    for ch in "bb".chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[idx].insert_char(win, ch);
    }
    editor.dispatch_builtin("format-buffer");
    editor.dispatch_builtin("enter-normal-mode");
    editor.dispatch_builtin("undo");
    assert_eq!(editor.buffers[idx].text(), "bb\n");
    assert!(editor.buffers[idx].modified);
}

#[test]
fn a_babel_commit_lands_on_the_block_after_lines_were_added_above_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, _path) = visiting(dir.path(), "a.org", ORG);
    let (source, edit) = edit_block(&mut editor);
    editor.buffers[source].insert_text_at(0, "* a new heading\n\n");
    assert!(editor.switch_to_buffer(edit));
    editor.babel_edit_commit();
    assert_eq!(
        editor.buffers[source].text(),
        "* a new heading\n\n#+begin_src python\ny = 2\nx = 1\n#+end_src\n",
        "{}",
        editor.status_msg
    );
}

#[test]
fn a_babel_commit_into_a_block_that_changed_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, _path) = visiting(dir.path(), "a.org", ORG);
    let (source, edit) = edit_block(&mut editor);
    let at = "#+begin_src python\n".len();
    editor.buffers[source].insert_text_at(at, "z = 3\n");
    let changed = editor.buffers[source].text();
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, &changed);
}

/// With two identical blocks, a changed source cannot say which one was opened.
#[test]
fn a_babel_commit_is_refused_when_the_block_cannot_be_told_from_another() {
    let dir = tempfile::tempdir().unwrap();
    let org = format!("{ORG}\n{ORG}");
    let (mut editor, _path) = visiting(dir.path(), "a.org", &org);
    let source = editor.active_buffer_idx();
    editor.window_mgr.focused_window_mut().cursor_row = 5;
    editor.babel_edit_special();
    let edit = editor.active_buffer_idx();
    assert_ne!(edit, source, "{}", editor.status_msg);
    let at = org.rfind("x = 1").unwrap();
    editor.buffers[source].insert_text_at(at, "z = 3\n");
    let changed = editor.buffers[source].text();
    assert_commit_refused(&mut editor, source, &changed);
}

/// Unchanged, the block opened is the one committed to, twins or not.
#[test]
fn a_babel_commit_into_an_unchanged_source_takes_the_block_that_was_opened() {
    let dir = tempfile::tempdir().unwrap();
    let org = format!("{ORG}\n{ORG}");
    let (mut editor, _path) = visiting(dir.path(), "a.org", &org);
    let source = editor.active_buffer_idx();
    editor.window_mgr.focused_window_mut().cursor_row = 5;
    editor.babel_edit_special();
    let edit = editor.active_buffer_idx();
    editor.buffers[edit].insert_text_at(0, "y = 2\n");
    editor.babel_edit_commit();
    assert_eq!(
        editor.buffers[source].text(),
        format!("{ORG}\n#+begin_src python\ny = 2\nx = 1\n#+end_src\n"),
        "{}",
        editor.status_msg
    );
}

#[test]
fn spell_results_follow_their_buffer_when_a_lower_one_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, lower) = visiting(dir.path(), "lower.txt", "lower\n");
    let upper = dir.path().join("upper.txt");
    std::fs::write(&upper, "upper\n").unwrap();
    editor.open_file(&upper);
    let idx = editor.active_buffer_idx();
    editor.spell_results.insert(idx, Vec::new());
    let lower = editor.buffer_visiting(&lower).unwrap();
    editor.kill_buffer_at(lower);
    let keys: Vec<usize> = editor.spell_results.keys().copied().collect();
    assert_eq!(keys, [idx - 1]);
}

#[test]
fn a_pending_path_prompt_follows_its_buffer_and_goes_with_it() {
    use crate::command_palette::{MiniDialogContext, MiniDialogState};
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, lower) = visiting(dir.path(), "lower.txt", "lower\n");
    let upper = dir.path().join("upper.txt");
    std::fs::write(&upper, "upper\n").unwrap();
    editor.open_file(&upper);
    let idx = editor.active_buffer_idx();
    editor.mini_dialog = Some(MiniDialogState::confirm(
        "Save here?".to_string(),
        MiniDialogContext::CollabResolvePath {
            buf_idx: idx,
            resolved_path: upper.clone(),
        },
    ));
    let lower = editor.buffer_visiting(&lower).unwrap();
    editor.kill_buffer_at(lower);
    match editor.mini_dialog.as_ref().map(|d| &d.context) {
        Some(MiniDialogContext::CollabResolvePath { buf_idx, .. }) => {
            assert_eq!(*buf_idx, idx - 1)
        }
        other => panic!("{other:?}"),
    }
    editor.kill_buffer_at(idx - 1);
    assert!(editor.mini_dialog.is_none());
}
