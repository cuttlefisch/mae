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
    typed("reinsert-at-last-position", "again "),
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
    editor.vi.insert_mode_oneshot_normal = true; // C-o
    editor.set_mode(Mode::Normal);
    editor.dispatch_builtin("dot-repeat");
    assert!(editor.active_buffer().in_undo_group());
    editor.vi.insert_mode_oneshot_normal = false;
    editor.set_mode(Mode::Insert);
    type_text(&mut editor, "typed last ");
    editor.dispatch_builtin("enter-normal-mode");

    editor.dispatch_builtin("undo");
    assert_eq!(text(&editor), before);
}

/// Every way focus can leave an insert session without ending it.
#[derive(Debug, Clone, Copy)]
enum Leave {
    BufferSwitch,
    WindowCommand,
    Mouse,
    Agent,
}

const LEAVES: &[Leave] = &[
    Leave::BufferSwitch,
    Leave::WindowCommand,
    Leave::Mouse,
    Leave::Agent,
];

/// `[scratch]` (A) holds `TEXT` in the focused left window; B is on the right.
fn two_windows(crdt: bool) -> Editor {
    let mut editor = Editor::new();
    editor.buffers[0].insert_text_at(0, TEXT);
    if crdt {
        editor.buffers[0].enable_sync(7);
    }
    let mut b = crate::Buffer::new();
    b.name = "b".into();
    b.insert_text_at(0, "other\n");
    editor.buffers.push(b);
    let area = crate::window::Rect {
        x: 0,
        y: 0,
        width: 120,
        height: 40,
    };
    editor.last_layout_area = area;
    editor
        .window_mgr
        .split(crate::window::SplitDirection::Vertical, 1, area)
        .unwrap();
    assert_eq!(editor.active_buffer_idx(), 0);
    editor
}

fn leave(editor: &mut Editor, how: Leave) {
    match how {
        Leave::BufferSwitch => {
            editor.switch_to_buffer(1);
        }
        Leave::WindowCommand => {
            editor.dispatch_builtin("focus-right");
        }
        Leave::Mouse => {
            assert!(editor.focus_window_at(100, 5));
        }
        // An agent that puts another buffer in the user's window.
        Leave::Agent => {
            let user = editor.window_mgr.focused_id();
            editor.with_ai_dispatch_scope(|e| {
                e.window_mgr.set_focused(user);
                e.switch_to_buffer(1);
            });
        }
    }
}

#[test]
fn leaving_an_insert_session_leaks_no_group() {
    for crdt in [false, true] {
        for &how in LEAVES {
            let case = format!("crdt={crdt} {how:?}");
            let mut editor = two_windows(crdt);
            editor.dispatch_builtin("enter-insert-mode");
            type_text(&mut editor, "typed ");
            let session = editor.buffers[0].text();
            leave(&mut editor, how);
            assert_eq!(editor.active_buffer_idx(), 1, "{case}");
            assert!(!editor.buffers[0].in_undo_group(), "{case}");
            // A later change of A, not by the departed session.
            editor.buffers[0].sync_undo_boundary();
            editor.buffers[0].insert_text_at(0, "later ");
            let mut win = editor.window_mgr.focused_window().clone();
            editor.buffers[0].undo(&mut win);
            assert_eq!(editor.buffers[0].text(), session, "{case}");
        }
    }
}

#[test]
fn a_resumed_insert_session_is_grouped_again() {
    for &how in &[Leave::BufferSwitch, Leave::WindowCommand, Leave::Mouse] {
        let mut editor = two_windows(false);
        editor.dispatch_builtin("enter-insert-mode");
        type_text(&mut editor, "first ");
        let first = editor.buffers[0].text();
        leave(&mut editor, how);
        editor.switch_to_buffer(0);
        editor.set_mode(Mode::Insert);
        editor.sync_mode_to_buffer();
        type_text(&mut editor, "second ");
        editor.dispatch_builtin("enter-normal-mode");
        editor.dispatch_builtin("undo");
        assert_eq!(editor.buffers[0].text(), first, "{how:?}");
        assert!(!editor.buffers.iter().any(|b| b.in_undo_group()), "{how:?}");
    }
}

/// A grouped command inside an insert session (`C-t`) must not end it.
#[test]
fn a_grouped_command_inside_insert_keeps_the_session_one_unit() {
    let mut editor = editor_with_text("");
    editor.buffers[0].insert_text_at(0, "- one\n- two\n");
    let before = text(&editor);
    go(&mut editor, 0, 5);
    editor.dispatch_builtin("enter-insert-mode");
    type_text(&mut editor, " a");
    editor.dispatch_builtin("join-lines");
    assert!(editor.active_buffer().in_undo_group());
    type_text(&mut editor, " b");
    editor.dispatch_builtin("enter-normal-mode");
    editor.dispatch_builtin("undo");
    assert_eq!(text(&editor), before);
}

/// Bring focus back to the window and buffer `leave` took it from.
fn come_back(editor: &mut Editor, how: Leave) {
    match how {
        Leave::BufferSwitch | Leave::Agent => {
            editor.switch_to_buffer(0);
        }
        Leave::WindowCommand => {
            editor.dispatch_builtin("focus-left");
        }
        Leave::Mouse => {
            assert!(editor.focus_window_at(10, 5));
        }
    }
}

/// `dd`, then `cw` and some typing that focus leaves half way; Esc back home.
/// Returns the text `.` then produces on the third line, and the text before.
fn repeat_after(how: Option<Leave>, crdt: bool, wander: bool) -> (String, String) {
    let mut editor = two_windows(crdt);
    editor.dispatch_builtin("delete-line");
    go(&mut editor, 0, 0);
    editor.dispatch_builtin("change-word-forward");
    type_text(&mut editor, "néw ");
    if wander {
        go(&mut editor, 1, 2);
    }
    if let Some(how) = how {
        leave(&mut editor, how);
        come_back(&mut editor, how);
    }
    editor.dispatch_builtin("enter-normal-mode");
    assert_eq!(editor.active_buffer_idx(), 0, "{how:?}");
    go(&mut editor, 1, 0);
    let before = editor.buffers[0].text();
    editor.dispatch_builtin("dot-repeat");
    (editor.buffers[0].text(), before)
}

#[test]
fn a_departed_change_is_what_dot_repeats() {
    for crdt in [false, true] {
        let (want, before) = repeat_after(None, crdt, false);
        assert_ne!(want, before);
        for &how in LEAVES {
            let (got, _) = repeat_after(Some(how), crdt, false);
            assert_eq!(got, want, "crdt={crdt} {how:?}");
        }
    }
}

/// The session's end cannot be told from any window: `.` must do nothing
/// rather than replay the older `dd`.
#[test]
fn a_departed_change_that_cannot_be_recorded_repeats_nothing() {
    for &how in LEAVES {
        let (got, before) = repeat_after(Some(how), false, true);
        assert_eq!(got, before, "{how:?}");
    }
}

/// A full state replace discards the history an open group refers to.
#[test]
fn loading_sync_state_leaves_no_group_open() {
    let mut source = crate::Buffer::new();
    source.insert_text_at(0, TEXT);
    source.enable_sync(3);
    let state = source.sync_doc.as_ref().unwrap().encode_state();

    let mut editor = editor_with_text("");
    // A level nothing will ever end, as a panic mid-command would leave.
    editor.buffers[0].begin_undo_group();
    editor.buffers[0].load_sync_state(&state, 9).unwrap();
    assert!(!editor.buffers[0].in_undo_group());

    // An insert session live across the replace is grouped again.
    editor.dispatch_builtin("enter-insert-mode");
    editor.buffers[0].load_sync_state(&state, 9).unwrap();
    editor.dispatch_builtin("indent-line");
    type_text(&mut editor, "one two ");
    assert!(editor.buffers[0].in_undo_group());
    editor.dispatch_builtin("enter-normal-mode");
    assert!(!editor.buffers[0].in_undo_group());
}

#[test]
fn a_session_that_moves_with_focus_is_grouped() {
    let mut editor = two_windows(false);
    editor.dispatch_builtin("enter-insert-mode");
    type_text(&mut editor, "here ");
    leave(&mut editor, Leave::Mouse);
    assert_eq!(editor.mode, Mode::Insert);
    let before = editor.buffers[1].text();
    type_text(&mut editor, "there ");
    editor.dispatch_builtin("enter-normal-mode");
    editor.dispatch_builtin("undo");
    assert_eq!(editor.buffers[1].text(), before);
}

/// The rows of a block selection belong to the buffer it was made in.
#[test]
fn a_departed_block_insert_touches_no_other_buffer() {
    let run = |block: bool| {
        let mut editor = two_windows(false);
        editor.buffers[1].insert_text_at(0, TEXT);
        if block {
            editor.set_mode(Mode::Visual(crate::VisualType::Block));
            editor.vi.visual_anchor_row = 0;
            editor.vi.visual_anchor_col = 0;
            go(&mut editor, 2, 0);
            editor.dispatch_builtin("block-visual-insert");
            assert!(editor.vi.pending_block_insert.is_some());
            type_text(&mut editor, "|");
            editor.switch_to_buffer(1);
        } else {
            editor.switch_to_buffer(1);
        }
        apply(&mut editor, typed("change-word-forward", "Z "));
        editor.buffers[1].text()
    };
    assert_eq!(run(true), run(false));
}
