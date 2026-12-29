// Test modules split from monolithic tests.rs (339 tests)

pub(crate) use super::*;
pub(crate) use crate::buffer::Buffer;

mod buffer_tests;
mod change_tests;
mod command_tests;
mod count_tests;
mod dot_repeat_undo_tests;
mod editing_tests;
mod lsp_tests;
mod misc_tests;
mod mouse_tests;
mod navigation_tests;
mod operator_tests;
mod option_set_save_tests;
mod option_tests;
mod org_checkbox_tests;
mod org_rendering_tests;
mod performance_tests;
mod project_tests;
mod reload_tests;
mod search_tests;
mod setlocal_tests;
mod shell_tests;
mod table_tests;
mod text_index_domain_tests;
mod text_object_tests;
mod tilde_tests;
mod todo_cycle_tests;
mod visual_tests;

// Shared test helpers used across multiple test modules

/// Create an editor with text inserted char-by-char (simulates input mode).
/// Use when testing input processing, mode transitions, or cursor behavior
/// that depends on how characters were entered.
pub(crate) fn editor_with_text(text: &str) -> Editor {
    let mut editor = Editor::new();
    for ch in text.chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[0].insert_char(win, ch);
    }
    editor.window_mgr.focused_window_mut().cursor_row = 0;
    editor.window_mgr.focused_window_mut().cursor_col = 0;
    editor
}

/// Create an editor with a `.rs` file path and text inserted char-by-char.
/// Use when testing syntax highlighting, LSP features, or language-specific behavior.
pub(crate) fn editor_with_rust(src: &str) -> Editor {
    let mut buf = Buffer::new();
    buf.set_file_path(std::path::PathBuf::from("/tmp/x.rs"));
    let mut editor = Editor::with_buffer(buf);
    for ch in src.chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[0].insert_char(win, ch);
    }
    editor.syntax.invalidate(0);
    let win = editor.window_mgr.focused_window_mut();
    win.cursor_row = 0;
    win.cursor_col = 0;
    editor
}

/// Create an editor with text inserted in bulk via `insert_text_at()`.
/// Bypasses input mode — use when you need multi-line content without
/// input-mode side effects (no mode transitions, no per-char hooks).
pub(crate) fn editor_with_bulk_text(text: &str) -> Editor {
    let mut buf = Buffer::new();
    buf.insert_text_at(0, text);
    let mut editor = Editor::with_buffer(buf);
    let win = editor.window_mgr.focused_window_mut();
    win.cursor_row = 0;
    win.cursor_col = 0;
    editor
}
