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
    assert!(editor.switch_to_buffer(source));
    recover(&mut editor, dir.path(), &path, "short\n");
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, "short\n");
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
fn a_babel_edit_buffer_follows_its_source_when_a_lower_buffer_is_killed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut editor, lower) = visiting(dir.path(), "lower.txt", "lower\n");
    let org = dir.path().join("a.org");
    std::fs::write(&org, ORG).unwrap();
    editor.open_file(&org);
    let (source, edit) = edit_block(&mut editor);
    let lower = editor.buffer_visiting(&lower).unwrap();
    assert!(lower < source);
    editor.kill_buffer_at(lower);

    let (source, edit) = (source - 1, edit - 1);
    editor.reload_buffer(source).unwrap();
    assert!(editor.switch_to_buffer(edit));
    assert_commit_refused(&mut editor, source, ORG);
}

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
    assert!(
        editor.buffers[source - 1].text().contains("y = 2"),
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
