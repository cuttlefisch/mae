//! Dot-repeat must leave exactly one undo unit behind (#576): an undo group
//! left open swallows every later edit, so `u` reverts the wrong text.

use super::*;

const TEXT: &str = "alpha beta gamma\ndelta épsilon zeta\neta theta iota\nkappa lambda mu\n";

/// One vi edit: the command, its count prefix, and the text typed when it
/// enters insert mode.
#[derive(Debug, Clone, Copy)]
struct Edit {
    command: &'static str,
    count: Option<usize>,
    typed: Option<&'static str>,
}

const fn typed(command: &'static str, typed: &'static str) -> Edit {
    Edit {
        command,
        count: None,
        typed: Some(typed),
    }
}

const fn counted(command: &'static str, count: usize) -> Edit {
    Edit {
        command,
        count: Some(count),
        typed: None,
    }
}

const EDITS: &[Edit] = &[
    typed("change-word-forward", "XX "),
    typed("change-word-forward", ""),
    typed("change-line", "a whole new line"),
    typed("change-to-line-end", "tail é"),
    typed("change-to-line-start", "head "),
    Edit {
        command: "substitute-char",
        count: Some(3),
        typed: Some("Q"),
    },
    typed("open-line-below", "opened below"),
    typed("open-line-above", "two\nlines"),
    counted("delete-line", 1),
    counted("delete-line", 2),
    counted("delete-char-forward", 3),
    counted("delete-word-forward", 2),
];

/// Edits made AFTER the repeat; each must be a unit of its own.
const LATER: &[Edit] = &[
    typed("enter-insert-mode-eol", " appended"),
    typed("change-word-forward", "Z"),
    typed("open-line-below", "later line"),
    counted("delete-line", 1),
];

fn text(editor: &Editor) -> String {
    editor.active_buffer().rope().to_string()
}

fn go(editor: &mut Editor, row: usize, col: usize) {
    let win = editor.window_mgr.focused_window_mut();
    win.cursor_row = row;
    win.cursor_col = col;
}

fn type_text(editor: &mut Editor, s: &str) {
    let idx = editor.active_buffer_idx();
    for ch in s.chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[idx].insert_char(win, ch);
    }
}

fn apply(editor: &mut Editor, edit: Edit) {
    editor.vi.count_prefix = edit.count;
    editor.dispatch_builtin(edit.command);
    if let Some(s) = edit.typed {
        assert_eq!(editor.mode, Mode::Insert, "{edit:?}");
        type_text(editor, s);
        editor.dispatch_builtin("enter-normal-mode");
    }
}

fn undo_redo_round_trip(crdt: bool, first: Edit, later: Edit) {
    let case = format!("crdt={crdt} first={first:?} later={later:?}");
    let mut editor = editor_with_text(TEXT);
    let mut editor = {
        // A fresh buffer history: the seed text is not an undo step.
        editor.buffers[0] = crate::Buffer::new();
        editor.buffers[0].insert_text_at(0, TEXT);
        if crdt {
            editor.buffers[0].enable_sync(7);
        }
        editor
    };
    go(&mut editor, 0, 6);
    let s0 = text(&editor);
    apply(&mut editor, first);
    let s1 = text(&editor);
    go(&mut editor, 1, 6);
    editor.dispatch_builtin("dot-repeat");
    let s2 = text(&editor);
    assert_ne!(s1, s2, "the repeat did nothing: {case}");
    assert_eq!(editor.mode, Mode::Normal, "{case}");
    assert!(!editor.active_buffer().in_undo_group(), "{case}");
    go(&mut editor, 0, 2);
    apply(&mut editor, later);
    let s3 = text(&editor);
    assert_ne!(s2, s3, "{case}");

    let step = |editor: &mut Editor, command: &str, want: &str| {
        editor.dispatch_builtin(command);
        assert_eq!(text(editor), want, "{command}: {case}");
    };
    step(&mut editor, "undo", &s2);
    step(&mut editor, "undo", &s1);
    // A counted command typed by the user is one unit on a shared buffer
    // only; every change/open command is one unit on both.
    if first.typed.is_some() {
        step(&mut editor, "undo", &s0);
        step(&mut editor, "redo", &s1);
    }
    step(&mut editor, "redo", &s2);
    step(&mut editor, "redo", &s3);
}

#[test]
fn dot_repeat_is_one_undo_unit_on_a_local_buffer() {
    for &first in EDITS {
        for &later in LATER {
            undo_redo_round_trip(false, first, later);
        }
    }
}

#[test]
fn dot_repeat_is_one_undo_unit_on_a_shared_buffer() {
    for &first in EDITS {
        for &later in LATER {
            undo_redo_round_trip(true, first, later);
        }
    }
}

/// `C-o .` runs while the insert session's group is open: the repeat must
/// neither close that group early nor discard what it holds.
#[test]
fn dot_repeat_inside_an_open_insert_session_keeps_the_session_one_unit() {
    let mut editor = editor_with_text("");
    editor.buffers[0].insert_text_at(0, TEXT);
    go(&mut editor, 0, 0);
    apply(&mut editor, typed("change-word-forward", "one "));
    let before = text(&editor);

    go(&mut editor, 2, 0);
    editor.dispatch_builtin("enter-insert-mode");
    type_text(&mut editor, "typed first ");
    editor.set_mode(Mode::Normal); // C-o
    editor.dispatch_builtin("dot-repeat");
    assert!(editor.active_buffer().in_undo_group());
    editor.set_mode(Mode::Insert);
    type_text(&mut editor, "typed last ");
    editor.dispatch_builtin("enter-normal-mode");

    editor.dispatch_builtin("undo");
    assert_eq!(text(&editor), before);
}
