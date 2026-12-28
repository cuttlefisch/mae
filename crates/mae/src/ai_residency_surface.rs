//! Tools that run a command or code (issue #1266).
//!
//! The `kb_*` classification bounds what a KB tool returns. A command or a piece
//! of code can instead put KB content into a buffer, which `buffer_read` then
//! returns unfiltered. There is no result to filter and no single point where a
//! KB is read, so while a KB is residency-restricted a hosted model is not given
//! these routes at all, except the commands listed here.
//!
//! @ai-caution: [security] [`CONTENT_FREE_COMMANDS`] fails closed: a command not
//! on it is refused. Add one only if neither the command nor its argument can
//! load, render or replay KB content in any buffer kind, and it does not run
//! another command, keys or code.

use mae_core::{CommandSource, Editor};

/// Built-in commands that only move, edit or arrange what is already open.
pub(super) const CONTENT_FREE_COMMANDS: &[&str] = &[
    "move-up",
    "move-down",
    "move-left",
    "move-right",
    "move-to-line-start",
    "move-to-line-end",
    "move-display-down",
    "move-display-up",
    "move-display-line-start",
    "move-display-line-end",
    "move-to-first-line",
    "move-to-last-line",
    "move-word-forward",
    "move-word-backward",
    "move-word-end",
    "move-big-word-forward",
    "move-big-word-backward",
    "move-big-word-end",
    "move-word-end-backward",
    "move-big-word-end-backward",
    "move-to-first-non-blank",
    "move-line-next-non-blank",
    "move-line-prev-non-blank",
    "move-matching-bracket",
    "move-paragraph-forward",
    "move-paragraph-backward",
    "scroll-half-up",
    "scroll-half-down",
    "scroll-page-up",
    "scroll-page-down",
    "scroll-center",
    "scroll-top",
    "scroll-bottom",
    "scroll-down-line",
    "scroll-up-line",
    "move-screen-top",
    "move-screen-middle",
    "move-screen-bottom",
    "delete-char-forward",
    "delete-char-backward",
    "delete-line",
    "delete-word-forward",
    "delete-to-line-end",
    "delete-to-line-start",
    "open-line-below",
    "open-line-above",
    "join-lines",
    "indent-line",
    "dedent-line",
    "fill-paragraph",
    "toggle-case",
    "uppercase-line",
    "lowercase-line",
    "undo",
    "redo",
    "enter-insert-mode",
    "enter-insert-mode-after",
    "enter-insert-mode-eol",
    "enter-insert-mode-bol",
    "enter-normal-mode",
    "yank-line",
    "yank-word-forward",
    "yank-to-line-end",
    "yank-to-line-start",
    "save",
    "save-all-buffers",
    "split-vertical",
    "split-horizontal",
    "close-window",
    "focus-left",
    "focus-right",
    "focus-up",
    "focus-down",
    "focus-next-window",
    "window-grow",
    "window-shrink",
    "window-grow-width",
    "window-shrink-width",
    "window-grow-height",
    "window-shrink-height",
    "window-balance",
    "window-maximize",
    "window-move-left",
    "window-move-right",
    "window-move-up",
    "window-move-down",
    "next-buffer",
    "prev-buffer",
    "search-next",
    "search-prev",
    "clear-search-highlight",
    "toggle-line-numbers",
    "toggle-relative-line-numbers",
    "toggle-word-wrap",
];

fn is_content_free(editor: &Editor, command: &str) -> bool {
    CONTENT_FREE_COMMANDS.contains(&command)
        && editor
            .commands
            .get(command)
            // A Scheme redefinition of a listed name runs arbitrary code.
            .is_some_and(|c| c.source == CommandSource::Builtin)
}

/// What `tool_name` would run, if it is a route this policy withholds.
pub(super) fn withheld_route(
    editor: &Editor,
    tool_name: &str,
    arguments: &serde_json::Value,
) -> Option<String> {
    let command = match tool_name {
        // Scheme source, and the ways to reach it or to follow a KB link.
        "eval_scheme" | "babel_execute" | "trigger_hook" | "org_open_link" | "mouse_event" => {
            return Some(format!("'{tool_name}'"))
        }
        "execute_command" => arguments
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        // A tool of its own, not the mirror of a command named `list`.
        "command_list" => return None,
        name => match name.strip_prefix("command_") {
            Some(suffix) => mae_ai::unsanitize_command_name(suffix),
            None => {
                let scheme_tool = editor.ai.scheme_tools.iter().any(|t| t.name == name);
                return scheme_tool.then(|| format!("the Scheme tool '{name}'"));
            }
        },
    };
    (!is_content_free(editor, &command)).then(|| format!("the command '{command}'"))
}
