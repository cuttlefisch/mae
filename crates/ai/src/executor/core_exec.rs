use mae_core::Editor;

use crate::tool_impls::{
    execute_audit_configuration, execute_buffer_read, execute_buffer_write, execute_close_buffer,
    execute_command_list, execute_create_file, execute_cursor_info, execute_debug_state,
    execute_editor_restore_state, execute_editor_save_state, execute_editor_state,
    execute_file_read, execute_get_option, execute_image_info, execute_image_list,
    execute_keymap_query, execute_list_buffers, execute_list_modules, execute_notifications_list,
    execute_notify_resolve, execute_open_file, execute_pkg_command, execute_project_files,
    execute_project_info, execute_project_search, execute_read_messages, execute_rename_file,
    execute_set_option, execute_switch_buffer, execute_switch_project, execute_syntax_tree,
    execute_window_layout,
};
use crate::types::ToolCall;

/// Queue a Scheme expression for evaluation. The actual eval happens in the
/// AI event handler where the SchemeRuntime is available. The result replaces
/// the "queued" placeholder before being sent back to the AI.
fn execute_eval_scheme(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let code = args
        .get("code")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'code' argument")?;

    editor.pending_scheme_eval.push(code.to_string());
    // Placeholder — replaced by drain_pending_scheme_evals in ai_event_handler.
    Ok("eval_scheme: queued".into())
}

/// Execute a registered editor command by name (MCP tool handler). Plain
/// `dispatch_builtin` is correct here -- `execute_tool_with_requester`'s
/// enclosing `with_ai_dispatch_scope` call has already focused the AI
/// target/companion window, if one was needed, before this ever runs
/// (issue #372's enforced dispatch boundary; superseded the older
/// opt-in-per-caller `dispatch_builtin_in_target`).
fn execute_command_dispatch(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let cmd = args
        .get("command")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'command' argument")?;
    let cmd_args = args
        .get("args")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // `dispatch_ex_command`, NOT `execute_command`: the latter parses a whole
    // ex LINE, and a line can be `!rm -rf`. This one is addressed by command
    // name, so the raw-line forms are structurally unreachable.
    if editor.dispatch_ex_command(cmd, cmd_args) {
        Ok(command_outcome(editor, cmd))
    } else {
        Err(unknown_command_error(editor, cmd, cmd_args))
    }
}

/// The refusal for a command name that dispatched nothing. When the name is a
/// real command followed by its arguments in the same string (agents sent
/// `{"command": "goto-line 118"}`), say where the arguments go instead: the
/// name is never parsed out of the string and run, so an argument can never
/// become a second command.
fn unknown_command_error(editor: &Editor, cmd: &str, cmd_args: Option<&str>) -> String {
    if cmd_args.is_none() {
        if let Some((name, rest)) = cmd.trim().split_once(char::is_whitespace) {
            if editor.commands.get(name).is_some() {
                return format!(
                    "Unknown command: '{cmd}'. Arguments go in `args`, not in the name: \
                     {}",
                    serde_json::json!({"command": name, "args": rest.trim()})
                );
            }
        }
    }
    format!("Unknown command: {}", cmd)
}

/// What actually happened, not merely that dispatch returned.
///
/// Most commands report a refusal or an error on the STATUS LINE and still
/// return `true` from dispatch, so `Executed: {cmd}` told the caller nothing:
/// success, refusal and silent no-op were one string. ADR-086 requires the
/// result to state whether the caller's requested postcondition holds, and
/// `execute_dispatch_command` below already did this -- one surface had it and
/// the other did not (principle #8).
pub(super) fn command_outcome(editor: &Editor, cmd: &str) -> String {
    let status = editor.status_msg.clone();
    if status.is_empty() {
        format!("Executed: {}", cmd)
    } else {
        status
    }
}

/// Dispatch a builtin command by name (no arguments). See
/// `execute_command_dispatch`'s doc comment -- same reasoning applies.
fn execute_dispatch_command(editor: &mut Editor, cmd: &str) -> Result<String, String> {
    if editor.dispatch_builtin(cmd) {
        Ok(command_outcome(editor, cmd))
    } else {
        Err(format!("Unknown command: {}", cmd))
    }
}

/// Set the AI's target buffer/window for subsequent tool calls.
fn execute_set_ai_target(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    // Clear targeting if requested.
    if args.get("clear").and_then(|v| v.as_bool()).unwrap_or(false) {
        editor.ai.target_buffer_idx = None;
        editor.ai.target_window_id = None;
        return Ok("AI target cleared (using focused window)".into());
    }

    // Target by buffer name.
    if let Some(name) = args.get("buffer_name").and_then(|v| v.as_str()) {
        let idx = editor
            .find_buffer_by_name(name)
            .ok_or_else(|| format!("No buffer named '{}'", name))?;
        editor.ai.target_buffer_idx = Some(idx);
        // Also set window target if a window shows this buffer.
        if let Some(win) = editor
            .window_mgr
            .iter_windows()
            .find(|w| w.buffer_idx == idx)
        {
            editor.ai.target_window_id = Some(win.id);
        }
        return Ok(format!("AI target set to buffer '{}'", name));
    }

    // Target by window ID.
    if let Some(wid) = args.get("window_id").and_then(|v| v.as_u64()) {
        let wid = wid as u32;
        let win = editor
            .window_mgr
            .iter_windows()
            .find(|w| w.id == wid)
            .ok_or_else(|| format!("No window with id {}", wid))?;
        let buf_idx = win.buffer_idx;
        editor.ai.target_window_id = Some(wid);
        editor.ai.target_buffer_idx = Some(buf_idx);
        return Ok(format!(
            "AI target set to window {} (buffer '{}')",
            wid, editor.buffers[buf_idx].name
        ));
    }

    Err("Provide 'buffer_name', 'window_id', or 'clear: true'".into())
}

/// Dispatch core editor tools: buffer, cursor, file, project, editor state, options.
/// Returns `Some(result)` if the tool was handled, `None` otherwise.
pub(super) fn dispatch(editor: &mut Editor, call: &ToolCall) -> Option<Result<String, String>> {
    let result = match call.name.as_str() {
        "buffer_read" => execute_buffer_read(editor, &call.arguments),
        "buffer_write" => execute_buffer_write(editor, &call.arguments),
        "cursor_info" => execute_cursor_info(editor),
        "file_read" => execute_file_read(editor, &call.arguments),
        "list_buffers" => execute_list_buffers(editor),
        "editor_state" => execute_editor_state(editor),
        "read_messages" => execute_read_messages(editor, &call.arguments),
        "notifications_list" => execute_notifications_list(editor),
        "notify_resolve" => execute_notify_resolve(editor, &call.arguments),
        "window_layout" => execute_window_layout(editor),
        "command_list" => execute_command_list(editor, &call.arguments),
        "debug_state" => execute_debug_state(editor),
        "open_file" => execute_open_file(editor, &call.arguments),
        "switch_buffer" => execute_switch_buffer(editor, &call.arguments),
        "close_buffer" => execute_close_buffer(editor, &call.arguments),
        "create_file" => execute_create_file(editor, &call.arguments),
        "project_files" => execute_project_files(&call.arguments),
        "project_info" => execute_project_info(editor),
        "project_search" => execute_project_search(&call.arguments),
        "switch_project" => execute_switch_project(editor, &call.arguments),
        "syntax_tree" => execute_syntax_tree(editor, &call.arguments),
        "get_option" => execute_get_option(editor, &call.arguments),
        "set_option" => execute_set_option(editor, &call.arguments),
        "rename_file" => execute_rename_file(editor, &call.arguments),
        "editor_save_state" => execute_editor_save_state(editor),
        "editor_restore_state" => execute_editor_restore_state(editor),
        "eval_scheme" => execute_eval_scheme(editor, &call.arguments),
        "audit_configuration" => execute_audit_configuration(editor),
        "execute_command" => execute_command_dispatch(editor, &call.arguments),
        "toggle_file_tree" => {
            editor.dispatch_builtin("file-tree-toggle");
            Ok("File tree toggled".into())
        }
        "image_info" => execute_image_info(&call.arguments),
        "verify_run" => crate::tool_impls::execute_verify_run(&call.arguments),
        "image_list" => execute_image_list(editor),
        "set_ai_target" => execute_set_ai_target(editor, &call.arguments),
        "list_modules" => execute_list_modules(editor),
        "pkg_sync" | "pkg_upgrade" | "pkg_doctor" => execute_pkg_command(editor, &call.name),
        "format_buffer" => execute_dispatch_command(editor, "format-buffer"),
        "run_build" => execute_dispatch_command(editor, "run-build"),
        "run_test" => execute_dispatch_command(editor, "run-test"),
        "spell_check" => execute_dispatch_command(editor, "spell-check-buffer"),
        "lookup_online" => execute_dispatch_command(editor, "lookup-online"),
        "next_error" => execute_dispatch_command(editor, "next-error"),
        "convert_buffer" => {
            let fmt = call
                .arguments
                .get("target_format")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match fmt {
                "org" => execute_dispatch_command(editor, "markdown-to-org"),
                "markdown" => execute_dispatch_command(editor, "org-to-markdown"),
                _ => Err("target_format must be 'org' or 'markdown'".into()),
            }
        }
        "keymap_query" => execute_keymap_query(editor, &call.arguments),
        _ => return None,
    };
    Some(result)
}
