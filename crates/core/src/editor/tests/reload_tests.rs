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

    reload_with(&mut editor, &path, "\n");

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
