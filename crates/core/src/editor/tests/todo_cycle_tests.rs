//! TODO cycling follows the buffer's declared sequences (#463) and never
//! writes a second keyword onto a heading.

use super::*;
use crate::syntax::Language;

const SIX: &str = "TODO NEXT WAIT | DONE CANCELLED DEFERRED";

fn org(text: &str) -> Editor {
    let mut editor = Editor::new();
    editor.buffers[0].insert_text_at(0, text);
    editor.syntax.set_language(0, Language::Org);
    editor
}

fn text(editor: &Editor) -> String {
    editor.buffers[0].rope().to_string()
}

fn cycle_at(editor: &mut Editor, row: usize) -> String {
    editor.window_mgr.focused_window_mut().cursor_row = row;
    editor.org_todo_cycle()
}

/// Cycles a heading with `header` above it through `states` and back to none,
/// with `keywords` as the `org_todo_keywords` option (`None`: its default).
fn assert_cycles(keywords: Option<&str>, header: &str, states: &[&str], tail: &str) {
    let org = |text: &str| {
        let mut editor = org(text);
        if let Some(value) = keywords {
            editor.set_option("org_todo_keywords", value).unwrap();
        }
        editor
    };
    let head = |state: &str| {
        let kw = if state.is_empty() {
            String::new()
        } else {
            format!("{state} ")
        };
        format!("{header}** {kw}{tail}\n")
    };
    let row = header.lines().count();
    for (i, state) in states.iter().enumerate() {
        let next = states.get(i + 1).copied().unwrap_or("");
        let mut editor = org(&head(state));
        let status = cycle_at(&mut editor, row);
        assert_eq!(text(&editor), head(next), "from {state}");
        assert_eq!(status, if next.is_empty() { "none" } else { next });
    }
    let mut editor = org(&head(""));
    cycle_at(&mut editor, row);
    assert_eq!(text(&editor), head(states[0]), "from no keyword");
}

#[test]
fn default_sequence_is_todo_done() {
    assert_eq!(
        Editor::new().get_option("org-todo-keywords").unwrap().0,
        "TODO | DONE"
    );
    assert_cycles(None, "", &["TODO", "DONE"], "Deploy");
    assert_cycles(None, "", &["TODO", "DONE"], "[#A] Déploiement :ops:");
}

#[test]
fn the_option_sets_the_sequence() {
    let states = ["TODO", "NEXT", "WAIT", "DONE", "CANCELLED", "DEFERRED"];
    assert_cycles(Some(SIX), "", &states, "Deploy");
    assert_cycles(
        Some("IDEA(i) SHIPPED(s!)"),
        "",
        &["IDEA", "SHIPPED"],
        "Post",
    );
}

#[test]
fn a_files_todo_line_overrides_the_option() {
    assert_cycles(
        Some(SIX),
        "#+TODO: IDEA DRAFT | SHIPPED\n",
        &["IDEA", "DRAFT", "SHIPPED"],
        "Post",
    );
    assert_cycles(
        None,
        "#+SEQ_TODO: OPEN CLOSED\n",
        &["OPEN", "CLOSED"],
        "Ticket",
    );
    assert_cycles(
        None,
        "#+TODO: TODO(t) WAIT(w@/!) | DONE(d!) KILL(k)\n",
        &["TODO", "WAIT", "DONE", "KILL"],
        "Fast keys",
    );
}

#[test]
fn an_invalid_option_value_is_refused() {
    for value in [
        "",
        "   ",
        "|",
        "TODO |",
        "TODO|DONE",
        "A | B | C",
        "TODO | TODO",
        "TODO(t) TODO | DONE",
    ] {
        let mut editor = Editor::new();
        let err = editor.set_option("org_todo_keywords", value).unwrap_err();
        assert!(err.contains("org_todo_keywords"), "{value:?}: {err}");
        assert_eq!(
            editor.get_option("org_todo_keywords").unwrap().0,
            "TODO | DONE"
        );
    }
}

#[test]
fn each_of_several_sequences_cycles_within_itself() {
    let header = "#+TODO: TODO | DONE\n#+TODO: REPORT BUG | FIXED\n";
    for (state, next) in [
        ("TODO", "DONE "),
        ("DONE", ""),
        ("REPORT", "BUG "),
        ("BUG", "FIXED "),
        ("FIXED", ""),
    ] {
        let mut editor = org(&format!("{header}* {state} x\n"));
        cycle_at(&mut editor, 2);
        assert_eq!(
            text(&editor),
            format!("{header}* {next}x\n"),
            "from {state}"
        );
    }
    let mut editor = org(&format!("{header}* x\n"));
    cycle_at(&mut editor, 2);
    assert_eq!(text(&editor), format!("{header}* TODO x\n"));
}

#[test]
fn an_undeclared_state_keyword_is_replaced_by_its_done_ness() {
    let header = "#+TODO: IDEA DRAFT | SHIPPED DROPPED\n";
    // (keyword, forward, backward)
    for (keyword, forward, backward) in [
        ("TODO", "SHIPPED", ""),
        ("NEXT", "SHIPPED", ""),
        ("WAIT", "SHIPPED", ""),
        ("DONE", "", "DRAFT"),
        ("CANCELLED", "", "DRAFT"),
        ("DEFERRED", "", "DRAFT"),
    ] {
        for (command, next) in [("org-todo-next", forward), ("org-todo-prev", backward)] {
            let line = |state: &str, tail: &str| match state {
                "" => format!("{header}* {tail}\n"),
                _ if tail.is_empty() => format!("{header}* {state}\n"),
                _ => format!("{header}* {state} {tail}\n"),
            };
            for tail in ["x", ""] {
                let mut editor = org(&line(keyword, tail));
                editor.window_mgr.focused_window_mut().cursor_row = 1;
                editor.dispatch_builtin(command);
                assert_eq!(text(&editor), line(next, tail), "{keyword} {command}");
            }
        }
    }
}

#[test]
fn an_unrecognised_word_is_not_taken_for_a_keyword() {
    let mut editor = org("* STARTED x\n");
    cycle_at(&mut editor, 0);
    assert_eq!(text(&editor), "* TODO STARTED x\n");
}

#[test]
fn enter_and_priority_see_an_undeclared_state_keyword() {
    let mut editor = org("* WAIT x\n");
    editor.org_priority_up();
    assert_eq!(text(&editor), "* WAIT [#A] x\n");
    editor.smart_enter();
    assert_eq!(text(&editor), "* DONE [#A] x\n");
}

#[test]
fn only_the_leading_keyword_is_replaced() {
    for (before, after) in [
        ("* Write TODO list\n", "* TODO Write TODO list\n"),
        ("* TODOS for DONE work\n", "* TODO TODOS for DONE work\n"),
        ("* TODO read the DONE pile", "* DONE read the DONE pile"),
        ("*  TODO two spaces\r\n", "*  DONE two spaces\r\n"),
        ("* DONE\n", "* \n"),
        ("* \n", "* TODO \n"),
    ] {
        let mut editor = org(before);
        cycle_at(&mut editor, 0);
        assert_eq!(text(&editor), after, "from {before:?}");
    }
}

#[test]
fn a_comment_line_in_an_org_buffer_is_not_a_heading() {
    let mut editor = org("# a comment\n");
    assert_eq!(cycle_at(&mut editor, 0), "Not a heading");
    assert_eq!(text(&editor), "# a comment\n");
}

#[test]
fn cycle_and_parent_cookie_undo_together() {
    let before = "* Project [/]\n** NEXT a\n** DONE b\n** plain\n";
    let mut editor = org(before);
    editor.set_option("org_todo_keywords", SIX).unwrap();
    cycle_at(&mut editor, 1);
    assert_eq!(
        text(&editor),
        "* Project [1/2]\n** WAIT a\n** DONE b\n** plain\n"
    );
    cycle_at(&mut editor, 1);
    assert_eq!(
        text(&editor),
        "* Project [2/2]\n** DONE a\n** DONE b\n** plain\n"
    );
    editor.dispatch_builtin("undo");
    editor.dispatch_builtin("undo");
    assert_eq!(text(&editor), before);
}

#[test]
fn enter_cycles_a_declared_keyword() {
    let mut editor = org("#+TODO: IDEA | SHIPPED\n* IDEA x\n");
    editor.window_mgr.focused_window_mut().cursor_row = 1;
    editor.smart_enter();
    assert_eq!(text(&editor), "#+TODO: IDEA | SHIPPED\n* SHIPPED x\n");
}

#[test]
fn priority_stays_behind_a_declared_keyword() {
    let header = "#+TODO: IDEA | SHIPPED\n";
    let mut editor = org(&format!("{header}* IDEA x\n"));
    editor.window_mgr.focused_window_mut().cursor_row = 1;
    editor.org_priority_up();
    assert_eq!(text(&editor), format!("{header}* IDEA [#A] x\n"));
    editor.org_priority_up();
    assert_eq!(text(&editor), format!("{header}* IDEA [#B] x\n"));
}

#[test]
fn backward_is_the_inverse_of_forward() {
    let header = "#+TODO: A B | C\n#+TODO: D | E\n";
    for state in ["", "A ", "B ", "C ", "D ", "E "] {
        let before = format!("{header}* {state}x\n");
        let mut editor = org(&before);
        editor.window_mgr.focused_window_mut().cursor_row = 2;
        editor.dispatch_builtin("org-todo-next");
        // None belongs to the first sequence, so a later one cannot return.
        if state != "E " {
            editor.dispatch_builtin("org-todo-prev");
            assert_eq!(text(&editor), before, "from {state:?}");
        }
    }
    let mut editor = org(&format!("{header}* x\n"));
    editor.window_mgr.focused_window_mut().cursor_row = 2;
    editor.dispatch_builtin("org-todo-prev");
    assert_eq!(text(&editor), format!("{header}* C x\n"));
}

#[test]
fn the_set_command_takes_a_sequence_with_spaces() {
    let mut editor = org("* IDEA x\n");
    editor.execute_command("set org_todo_keywords IDEA | SHIPPED");
    assert_eq!(
        editor.get_option("org_todo_keywords").unwrap().0,
        "IDEA | SHIPPED"
    );
    cycle_at(&mut editor, 0);
    assert_eq!(text(&editor), "* SHIPPED x\n");
}

/// An agent's cycle does not come through `dispatch_builtin`: it must still be
/// its own undo step on a shared buffer.
#[test]
fn a_direct_todo_step_does_not_merge_into_the_edit_before_it() {
    let mut editor = Editor::new();
    editor.buffers[0].insert_text_at(0, "* Heading\nbody text\n");
    editor.buffers[0].enable_sync(7);
    editor.window_mgr.focused_window_mut().cursor_row = 1;
    editor.dispatch_builtin("delete-char-forward");
    let after_x = editor.buffers[0].text();
    editor.window_mgr.focused_window_mut().cursor_row = 0;
    editor.org_todo_step(true);
    assert_ne!(editor.buffers[0].text(), after_x);
    editor.dispatch_builtin("undo");
    assert_eq!(editor.buffers[0].text(), after_x);
}
