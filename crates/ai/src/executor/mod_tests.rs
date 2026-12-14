//! Unit tests for the executor module (extracted from mod.rs to keep the
//! source under the file-size ceiling — idiomatic sibling `#[path]` test module).

use super::*;
use crate::tools::{ai_specific_tools, tools_from_registry};
fn make_editor_with_text(text: &str) -> Editor {
    let mut editor = Editor::new();
    for ch in text.chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[0].insert_char(win, ch);
    }
    editor
}

fn all_tools() -> Vec<ToolDefinition> {
    let mut tools = tools_from_registry(&mae_core::CommandRegistry::with_builtins());
    tools.extend(ai_specific_tools(&mae_core::OptionRegistry::new()));
    tools
}

/// The ceiling the tool-behaviour tests in this file run under.
///
/// They assert what each tool *does* (does `buffer_write` insert, does
/// `close_buffer` refuse a modified buffer), not what the policy decides, so
/// they state a permissive ceiling explicitly. Inheriting
/// `PermissionPolicy::default()` would couple every one of them to ADR-090's
/// shipped default and turn them into approval-prompt tests the moment it
/// moves. The tests that ARE about permissions build their policies by hand
/// and say so; ADR-090's own live in `approval_tests.rs`.
fn tool_behaviour_policy() -> PermissionPolicy {
    PermissionPolicy {
        auto_approve_up_to: PermissionTier::Privileged,
        ..PermissionPolicy::default()
    }
}

fn unwrap_immediate(result: ExecuteResult) -> ToolResult {
    match result {
        ExecuteResult::Immediate(r) => r,
        ExecuteResult::Deferred { .. } => ToolResult {
            tool_call_id: "deferred".into(),
            tool_name: "deferred".into(),
            success: true,
            output: "deferred".into(),
        },
        // A test that reached here wanted a result, not a prompt. Surface it
        // as the loud failure it is rather than as a plausible-looking
        // `success: false` that a weak assertion could swallow.
        ExecuteResult::NeedsApproval(req) => panic!(
            "unexpected approval prompt for {} ({:?} tier) -- give the test an \
             explicit policy rather than relying on the shipped default",
            req.tool_name, req.tier
        ),
    }
}

fn make_call(name: &str, args: serde_json::Value) -> ToolCall {
    ToolCall {
        id: "test_call".into(),
        name: name.into(),
        arguments: args,
    }
}

/// **ADR-086.** `execute_command` returned `Executed: {cmd}` unconditionally,
/// so success, refusal and silent no-op were one indistinguishable string —
/// while its sibling in the same file already returned the status line. Most
/// commands report a refusal ON THE STATUS LINE and still return `true` from
/// dispatch, so this was not a rare corner: it was the normal way a caller
/// learned nothing.
#[test]
fn execute_command_reports_the_outcome_not_merely_that_it_dispatched() {
    let mut editor = Editor::new();
    // `:ai-save` with no path refuses with a usage message on the status line
    // and still dispatches successfully.
    let call = make_call("execute_command", serde_json::json!({"command": "ai-save"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(
        result.output.to_lowercase().contains("usage"),
        "the refusal must reach the caller; got {:?}",
        result.output
    );
    assert!(
        !result.output.starts_with("Executed:"),
        "`Executed:` here is the defect -- it reports dispatch, not outcome"
    );
}

/// The other half: a command that says nothing still gets an acknowledgement,
/// so the fix above did not turn quiet success into an empty result.
#[test]
fn a_silent_command_still_acknowledges() {
    let mut editor = make_editor_with_text("a\nb\nc\n");
    let call = make_call(
        "execute_command",
        serde_json::json!({"command": "move-to-last-line"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(
        !result.output.is_empty(),
        "a quiet command must still return something"
    );
}

/// `kb_set_property` is reachable through the real dispatch (its own
/// `kb_exec::dispatch_more` arm), and `kb_get` reads the result back.
#[test]
fn kb_set_property_dispatches_and_kb_get_reads_it_back() {
    let mut editor = make_editor_with_text("");
    editor
        .kb_create_node("note:dispatch-props", "P", "Body.", mae_kb::NodeKind::Note)
        .unwrap();
    let set = make_call(
        "kb_set_property",
        serde_json::json!({"id": "note:dispatch-props", "key": "Provides", "value": "dns"}),
    );
    let r = unwrap_immediate(execute_tool(
        &mut editor,
        &set,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(r.success, "{}", r.output);
    let get = make_call("kb_get", serde_json::json!({"id": "note:dispatch-props"}));
    let r = unwrap_immediate(execute_tool(
        &mut editor,
        &get,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    let node: serde_json::Value = serde_json::from_str(&r.output).unwrap();
    assert_eq!(node["properties"]["provides"], "dns", "{}", r.output);
}

#[test]
fn buffer_read_full() {
    let mut editor = make_editor_with_text("hello\nworld\n");
    let call = make_call("buffer_read", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("hello"));
    assert!(result.output.contains("world"));
}

#[test]
fn buffer_read_range() {
    let mut editor = make_editor_with_text("aaa\nbbb\nccc\n");
    let call = make_call(
        "buffer_read",
        serde_json::json!({"start_line": 2, "end_line": 2}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("bbb"));
    assert!(!result.output.contains("aaa"));
    assert!(!result.output.contains("ccc"));
}

#[test]
fn buffer_read_empty() {
    let mut editor = Editor::new();
    let call = make_call("buffer_read", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
}

#[test]
fn cursor_info_returns_json() {
    let mut editor = make_editor_with_text("hello");
    let call = make_call("cursor_info", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let info: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert!(info["cursor_row"].is_number());
    assert!(info["line_count"].is_number());
}

#[test]
fn registry_command_move_down() {
    let mut editor = make_editor_with_text("line1\nline2\n");
    editor.window_mgr.focused_window_mut().cursor_row = 0;
    editor.window_mgr.focused_window_mut().cursor_col = 0;
    let call = make_call("command_move_down", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert_eq!(editor.window_mgr.focused_window().cursor_row, 1);
}

#[test]
fn registry_command_unknown() {
    let mut editor = Editor::new();
    let call = make_call("command_nonexistent", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("Unknown command"));
}

#[test]
fn a_privileged_tool_above_the_ceiling_asks_rather_than_running() {
    let mut editor = Editor::new();
    let call = make_call("command_quit", serde_json::json!({}));
    // Explicitly Shell, which is what this test always meant by "the default".
    // ADR-090 changed the answer's *shape*, not the outcome that matters:
    // `command_quit` is Privileged, so it does not run. It now comes back as
    // an approval request instead of a flat denial — the editor must not
    // silently quit, and a human gets the chance to say yes.
    let policy = PermissionPolicy {
        auto_approve_up_to: PermissionTier::Shell,
        ..PermissionPolicy::default()
    };
    match execute_tool(&mut editor, &call, &all_tools(), &policy) {
        ExecuteResult::NeedsApproval(req) => {
            assert_eq!(req.tier, PermissionTier::Privileged);
            assert!(!req.clone().into_denied("a headless surface").success);
        }
        ExecuteResult::Immediate(r) => {
            panic!(
                "a Privileged tool must not resolve immediately: {}",
                r.output
            )
        }
        ExecuteResult::Deferred { .. } => panic!("unexpected deferral"),
    }
}

#[test]
fn unknown_tool_returns_error() {
    let mut editor = Editor::new();
    let call = make_call("totally_fake_tool", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("Unknown tool"));
}

#[test]
fn list_buffers_returns_metadata() {
    let mut editor = Editor::new();
    let call = make_call("list_buffers", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let buffers: Vec<serde_json::Value> = serde_json::from_str(&result.output).unwrap();
    assert_eq!(buffers.len(), 1);
    assert_eq!(buffers[0]["name"], "[scratch]");
    assert_eq!(buffers[0]["active"], true);
}

#[test]
fn buffer_write_insert() {
    let mut editor = make_editor_with_text("line1\nline2\n");
    let call = make_call(
        "buffer_write",
        serde_json::json!({"start_line": 1, "content": "new\n"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let text = editor.active_buffer().text();
    assert!(text.starts_with("new\n"));
}

#[test]
fn buffer_write_replace() {
    let mut editor = make_editor_with_text("aaa\nbbb\nccc\n");
    let call = make_call(
        "buffer_write",
        serde_json::json!({"start_line": 2, "end_line": 2, "content": "XXX\n"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let text = editor.active_buffer().text();
    assert!(text.contains("XXX"));
    assert!(!text.contains("bbb"));
}

#[test]
fn editor_state_returns_valid_json() {
    let mut editor = Editor::new();
    let call = make_call("editor_state", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let info: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert!(info["buffer_count"].is_number());
    assert!(info["window_count"].is_number());
    assert_eq!(info["active_buffer"], "[scratch]");
    assert_eq!(info["debug_session_active"], false);
}

#[test]
fn window_layout_returns_valid_json() {
    let mut editor = Editor::new();
    let call = make_call("window_layout", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let out: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    let windows = out["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["buffer_name"], "[scratch]");
    assert!(windows[0]["window_id"].is_number());
    // A single window can't share its buffer with anything.
    assert!(out["shared_buffer_groups"].as_array().unwrap().is_empty());
}

#[test]
fn kb_sync_status_returns_valid_json() {
    let mut editor = Editor::new();
    let call = make_call("kb_sync_status", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let out: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert!(out["instances"].as_array().unwrap().is_empty());
    assert_eq!(out["kb_notes_dir"], serde_json::Value::Null);
    assert_eq!(
        out["kb_notes_dir_resolves_to_instance"],
        serde_json::Value::Null
    );
}

/// `kb_sync_status` must answer "which KB does the notes dir belong to" the
/// way dailies and capture actually decide it (`kb_dir_write_owner`): a subdir
/// of an attached KB, and a retired KB's origin, both belong to that KB. It
/// used canonical EQUALITY against `org_dir` only, so it reported "none" in
/// exactly the case that wrote stub files into a retired origin (#825, #832).
#[test]
fn kb_sync_status_resolves_the_notes_dir_the_way_writes_do() {
    use mae_kb::federation::{IngestPolicy, KbImportRecord, KbInstance};
    let attached = tempfile::TempDir::new().unwrap();
    let retired_origin = tempfile::TempDir::new().unwrap();
    let mut editor = Editor::new();
    editor.kb.registry.instances.push(KbInstance::local(
        "u-attached".into(),
        "Attached".into(),
        attached.path().canonicalize().unwrap(),
        attached.path().join("kb.sqlite"),
    ));
    let mut retired = KbInstance::local(
        "u-retired".into(),
        "Retired".into(),
        std::path::PathBuf::new(),
        retired_origin.path().join("kb.sqlite"),
    );
    retired.ingest_policy = IngestPolicy::StoreIsTruth;
    retired.import_record = Some(KbImportRecord {
        origin: retired_origin.path().canonicalize().unwrap(),
        ..Default::default()
    });
    editor.kb.registry.instances.push(retired);

    for (notes_dir, want) in [
        (attached.path().join("notes"), "Attached"),
        (retired_origin.path().to_path_buf(), "Retired"),
    ] {
        std::fs::create_dir_all(&notes_dir).unwrap();
        editor.kb.notes_dir = Some(notes_dir.clone());
        let out: serde_json::Value =
            serde_json::from_str(&crate::tool_impls::execute_kb_sync_status(&editor).unwrap())
                .unwrap();
        assert_eq!(
            out["kb_notes_dir_resolves_to_instance"],
            want,
            "{}",
            notes_dir.display()
        );
    }
}

#[test]
fn window_layout_flags_windows_sharing_a_buffer() {
    // ADR/bug fix regression: two windows pointing at the same buffer_idx
    // (whether by the intentional *Help*-style singleton or, before the
    // per-window-buffer-bleed fix, an unintended KB buffer alias) must show
    // up in shared_buffer_groups instead of requiring a manual cross-check
    // against list_buffers' window_ids.
    let mut editor = Editor::new();
    editor.dispatch_builtin("split-vertical");
    let call = make_call("window_layout", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let out: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    let windows = out["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 2, "split-vertical must produce two windows");
    let groups = out["shared_buffer_groups"].as_array().unwrap();
    assert_eq!(
        groups.len(),
        1,
        "the freshly-split windows share one buffer"
    );
    assert_eq!(groups[0]["window_ids"].as_array().unwrap().len(), 2);
}

#[test]
fn command_list_includes_expected_commands() {
    let mut editor = Editor::new();
    let call = make_call("command_list", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "command_list failed: {}", result.output);
    let commands: Vec<serde_json::Value> = serde_json::from_str(&result.output).unwrap();
    let names: Vec<&str> = commands
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"save"));
    assert!(names.contains(&"move-up"));
    assert!(names.contains(&"undo"));
}

#[test]
fn debug_state_no_session() {
    let mut editor = Editor::new();
    let call = make_call("debug_state", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert_eq!(result.output, "No active debug session");
}

#[test]
fn debug_state_with_self_debug() {
    let mut editor = Editor::new();
    editor.dispatch_builtin("debug-self");
    let call = make_call("debug_state", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let info: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(info["target"], "SelfDebug");
    assert!(info["threads"].is_array());
    assert!(info["stack_frames"].is_array());
}

#[test]
fn file_read_temp_file() {
    let dir = std::env::temp_dir();
    let path = dir.join("mae_test_file_read.txt");
    std::fs::write(&path, "hello\nworld\n").unwrap();

    let mut editor = Editor::new();
    let call = make_call(
        "file_read",
        serde_json::json!({"path": path.to_str().unwrap()}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("hello"));
    assert!(result.output.contains("world"));

    std::fs::remove_file(&path).ok();
}

// --- Phase 3f M1: Multi-buffer AI tools ---

#[test]
fn open_file_creates_buffer() {
    let dir = std::env::temp_dir();
    let path = dir.join("mae_test_open_file.txt");
    std::fs::write(&path, "line1\nline2\n").unwrap();

    let mut editor = Editor::new();
    let call = make_call(
        "open_file",
        serde_json::json!({"path": path.to_str().unwrap()}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "open_file failed: {}", result.output);
    assert_eq!(editor.buffers.len(), 2);
    let target_idx = editor.ai.target_buffer_idx.expect("should have AI target");
    assert!(editor.buffers[target_idx].text().contains("line1"));

    std::fs::remove_file(&path).ok();
}

#[test]
fn open_file_deduplicates() {
    let dir = std::env::temp_dir();
    let path = dir.join("mae_test_open_dedup.txt");
    std::fs::write(&path, "content\n").unwrap();

    let mut editor = Editor::new();
    // Open twice
    let call = make_call(
        "open_file",
        serde_json::json!({"path": path.to_str().unwrap()}),
    );
    unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("already open"));
    assert_eq!(editor.buffers.len(), 2); // scratch + the file, not 3

    std::fs::remove_file(&path).ok();
}

#[test]
fn switch_buffer_by_name() {
    let mut editor = Editor::new();
    let mut b = mae_core::Buffer::new();
    b.name = "second".into();
    editor.buffers.push(b);

    let call = make_call("switch_buffer", serde_json::json!({"name": "second"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let target_idx = editor.ai.target_buffer_idx.expect("should have AI target");
    assert_eq!(editor.buffers[target_idx].name, "second");
}

#[test]
fn switch_buffer_nonexistent() {
    let mut editor = Editor::new();
    let call = make_call("switch_buffer", serde_json::json!({"name": "nope"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("No buffer named"));
}

#[test]
fn close_buffer_by_name() {
    let mut editor = Editor::new();
    let mut b = mae_core::Buffer::new();
    b.name = "tobeclosed".into();
    editor.buffers.push(b);
    assert_eq!(editor.buffers.len(), 2);

    let call = make_call("close_buffer", serde_json::json!({"name": "tobeclosed"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "close_buffer failed: {}", result.output);
    assert_eq!(editor.buffers.len(), 1);
}

#[test]
fn close_buffer_modified_fails() {
    let mut editor = Editor::new();
    let win = editor.window_mgr.focused_window_mut();
    editor.buffers[0].insert_char(win, 'x');

    let call = make_call("close_buffer", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("unsaved"));
}

#[test]
fn close_buffer_modified_with_force() {
    let mut editor = Editor::new();
    let win = editor.window_mgr.focused_window_mut();
    editor.buffers[0].insert_char(win, 'x');
    assert!(editor.buffers[0].modified);

    // With force=true, close should succeed even though buffer is modified
    let call = make_call("close_buffer", serde_json::json!({"force": true}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(
        result.success,
        "close_buffer with force failed: {}",
        result.output
    );
}

#[test]
fn self_test_suite_lsp_has_readiness_check() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({"categories": "lsp"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let plan: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    let cats = plan["categories"].as_array().unwrap();
    let lsp_cat = &cats[0];
    // Setup should create fixture files in sandbox (not rely on test_fixtures/)
    let setup = serde_json::to_string(&lsp_cat["setup"]).unwrap();
    assert!(
        setup.contains("lsp-fixture"),
        "setup should create fixture in sandbox"
    );
    // Precondition steps should use lsp_document_symbols as functional readiness check
    let precondition = serde_json::to_string(&lsp_cat["precondition_steps"]).unwrap();
    assert!(
        precondition.contains("lsp_document_symbols"),
        "precondition should use lsp_document_symbols for readiness"
    );
    // First test should be introspect (LSP readiness check)
    let tests = lsp_cat["tests"].as_array().unwrap();
    assert_eq!(tests[0]["tool"], "introspect");
}

#[test]
fn ai_save_load_rename_tools_exist() {
    let tools = ai_specific_tools(&mae_core::OptionRegistry::new());
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"ai_save"),
        "ai_save should be in ai_specific_tools(&mae_core::OptionRegistry::new())"
    );
    assert!(
        names.contains(&"ai_load"),
        "ai_load should be in ai_specific_tools(&mae_core::OptionRegistry::new())"
    );
    assert!(
        names.contains(&"rename_file"),
        "rename_file should be in ai_specific_tools(&mae_core::OptionRegistry::new())"
    );
}

#[test]
fn buffer_read_by_name() {
    let mut editor = Editor::new();
    let mut b = mae_core::Buffer::new();
    b.name = "other".into();
    editor.buffers.push(b);
    // Insert text into the "other" buffer
    let win = editor.window_mgr.focused_window_mut();
    editor.buffers[1].insert_char(win, 'X');

    let call = make_call("buffer_read", serde_json::json!({"buffer_name": "other"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("X"));
}

#[test]
fn buffer_write_by_name() {
    let mut editor = Editor::new();
    let mut b = mae_core::Buffer::new();
    b.name = "target".into();
    editor.buffers.push(b);

    let call = make_call(
        "buffer_write",
        serde_json::json!({"buffer_name": "target", "start_line": 1, "content": "hello\n"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(editor.buffers[1].text().contains("hello"));
    // Active buffer (scratch) should be unchanged
    assert!(!editor.buffers[0].text().contains("hello"));
}

#[test]
fn create_file_and_open() {
    let dir = std::env::temp_dir();
    let path = dir.join("mae_test_create_file.txt");
    // Clean up first
    std::fs::remove_file(&path).ok();

    let mut editor = Editor::new();
    let call = make_call(
        "create_file",
        serde_json::json!({"path": path.to_str().unwrap(), "content": "new file\n"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "create_file failed: {}", result.output);
    assert_eq!(editor.buffers.len(), 2);
    let target_idx = editor.ai.target_buffer_idx.expect("should have AI target");
    assert!(editor.buffers[target_idx].text().contains("new file"));
    // File should exist on disk
    assert!(path.exists());

    std::fs::remove_file(&path).ok();
}

#[test]
fn project_files_returns_results() {
    // We're in a git repo, so this should work
    let mut editor = Editor::new();
    let call = make_call("project_files", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "project_files failed: {}", result.output);
    assert!(result.output.contains("Cargo.toml"));
}

#[test]
fn project_files_with_pattern() {
    let mut editor = Editor::new();
    let call = make_call("project_files", serde_json::json!({"pattern": "*.toml"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(result.output.contains("Cargo.toml"));
    // Should not contain .rs files
    assert!(!result.output.contains(".rs"));
}

#[test]
fn project_search_finds_pattern() {
    let mut editor = Editor::new();
    let call = make_call(
        "project_search",
        serde_json::json!({"pattern": "mae-core", "glob": "*.toml"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "project_search failed: {}", result.output);
    assert!(result.output.contains("mae-core"));
}

#[test]
fn project_search_with_max_results() {
    let mut editor = Editor::new();
    let call = make_call(
        "project_search",
        serde_json::json!({"pattern": "fn", "max_results": 3}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    // Should have at most 3 result lines (not counting truncation message)
    let non_truncation_lines: Vec<&str> = result
        .output
        .lines()
        .filter(|l| !l.starts_with("..."))
        .collect();
    assert!(non_truncation_lines.len() <= 3);
}

#[test]
fn find_buffer_by_name_helper() {
    let mut editor = Editor::new();
    assert_eq!(editor.find_buffer_by_name("[scratch]"), Some(0));
    assert_eq!(editor.find_buffer_by_name("nonexistent"), None);

    let mut b = mae_core::Buffer::new();
    b.name = "test".into();
    editor.buffers.push(b);
    assert_eq!(editor.find_buffer_by_name("test"), Some(1));
}

#[test]
fn lsp_diagnostics_tool_returns_structured_json() {
    use mae_core::{Buffer, Diagnostic, DiagnosticSeverity};
    use std::path::PathBuf;
    let mut b = Buffer::new();
    b.set_file_path(PathBuf::from("/tmp/a.rs"));
    let mut editor = Editor::with_buffer(b);
    editor.lsp.diagnostics.set(
        "file:///tmp/a.rs".into(),
        vec![Diagnostic {
            line: 2,
            col_start: 4,
            col_end: 7,
            end_line: 2,
            severity: DiagnosticSeverity::Error,
            message: "bad".into(),
            source: Some("rustc".into()),
            code: Some("E0001".into()),
        }],
    );
    let call = make_call("lsp_diagnostics", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "lsp_diagnostics failed: {}", result.output);
    let v: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(v["counts"]["error"], 1);
    assert_eq!(v["files"][0]["diagnostics"][0]["line"], 3);
    assert_eq!(v["files"][0]["diagnostics"][0]["code"], "E0001");
}

#[test]
fn syntax_tree_tool_returns_sexp() {
    use mae_core::Buffer;
    use std::path::PathBuf;
    let mut b = Buffer::new();
    b.set_file_path(PathBuf::from("/tmp/x.rs"));
    let mut editor = Editor::with_buffer(b);
    // Populate buffer with some Rust code.
    for ch in "fn main() {}".chars() {
        let win = editor.window_mgr.focused_window_mut();
        editor.buffers[0].insert_char(win, ch);
    }
    editor.syntax.invalidate(0);

    let call = make_call("syntax_tree", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success, "syntax_tree failed: {}", result.output);
    let v: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(v["language"], "rust");
    assert!(v["sexp"].as_str().unwrap().contains("function_item"));
}

#[test]
fn switch_to_buffer_sets_alternate() {
    let mut editor = Editor::new();
    let mut b = mae_core::Buffer::new();
    b.name = "other".into();
    editor.buffers.push(b);

    editor.switch_to_buffer(1);
    assert_eq!(editor.active_buffer_idx(), 1);
    assert_eq!(editor.vi.alternate_buffer_idx, Some(0));
}

// --- Phase 4c M4: AI DAP tools ---

/// Policy that allows Privileged tier — needed for `dap_start` since
/// it launches arbitrary programs under a debug adapter.
fn privileged_policy() -> PermissionPolicy {
    PermissionPolicy {
        auto_approve_up_to: PermissionTier::Privileged,
        ..PermissionPolicy::default()
    }
}

#[test]
fn dap_start_tool_queues_intent() {
    let mut editor = Editor::new();
    let call = make_call(
        "dap_start",
        serde_json::json!({"adapter": "lldb", "program": "/bin/ls"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &privileged_policy(),
    ));
    assert!(result.success, "dap_start failed: {}", result.output);
    assert_eq!(editor.dap.pending_intents.len(), 1);
    assert!(editor.dap.state.is_some());
}

#[test]
fn dap_start_tool_is_allowed_at_shell_tier() {
    let mut editor = Editor::new();
    let call = make_call(
        "dap_start",
        serde_json::json!({"adapter": "lldb", "program": "/bin/ls"}),
    );
    // `dap_start` launches an arbitrary program under a debug adapter, so it
    // is Shell tier. Under an explicit Shell ceiling it is auto-approved; the
    // point of the test is that it is not classified *above* Shell.
    let policy = PermissionPolicy {
        auto_approve_up_to: PermissionTier::Shell,
        ..PermissionPolicy::default()
    };
    let result = unwrap_immediate(execute_tool(&mut editor, &call, &all_tools(), &policy));
    assert!(result.success);
}

#[test]
fn dap_set_breakpoint_tool_returns_json() {
    let mut editor = Editor::new();
    let call = make_call(
        "dap_set_breakpoint",
        serde_json::json!({"source": "/a.rs", "line": 42}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(
        result.success,
        "dap_set_breakpoint failed: {}",
        result.output
    );
    let v: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(v["source"], "/a.rs");
    assert_eq!(v["line"], 42);
}

#[test]
fn dap_continue_tool_errors_without_session() {
    let mut editor = Editor::new();
    let call = make_call("dap_continue", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("No active"));
}

#[test]
fn dap_step_tool_rejects_unknown_direction() {
    let mut editor = Editor::new();
    editor.dap.state = Some(mae_core::DebugState::new(mae_core::DebugTarget::Dap {
        adapter_name: "lldb".into(),
        program: "/bin/ls".into(),
    }));
    let call = make_call("dap_step", serde_json::json!({"direction": "sideways"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    // Validation catches the bad enum value before the DAP executor
    assert!(
        result.output.contains("not in") || result.output.contains("Unknown step"),
        "expected validation or DAP error, got: {}",
        result.output
    );
}

#[test]
fn dap_inspect_variable_tool_errors_without_session() {
    let mut editor = Editor::new();
    let call = make_call("dap_inspect_variable", serde_json::json!({"name": "x"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(!result.success);
    assert!(result.output.contains("No active"));
}

// --- Phase 4a M5: Deferred LSP AI tools ---

#[test]
fn lsp_definition_returns_deferred() {
    let mut b = mae_core::Buffer::new();
    b.set_file_path(std::path::PathBuf::from("/tmp/test.rs"));
    let mut editor = Editor::with_buffer(b);
    let call = make_call("lsp_definition", serde_json::json!({}));
    let result = execute_tool(&mut editor, &call, &all_tools(), &tool_behaviour_policy());
    match result {
        ExecuteResult::Deferred { kind, .. } => {
            assert_eq!(kind, DeferredKind::LspDefinition);
        }
        ExecuteResult::Immediate(r) => panic!("expected Deferred, got Immediate: {}", r.output),
        ExecuteResult::NeedsApproval(req) => {
            panic!(
                "expected Deferred, got an approval prompt for {}",
                req.tool_name
            )
        }
    }
    assert_eq!(editor.lsp.pending_requests.len(), 1);
}

#[test]
fn lsp_references_returns_deferred() {
    let mut b = mae_core::Buffer::new();
    b.set_file_path(std::path::PathBuf::from("/tmp/test.rs"));
    let mut editor = Editor::with_buffer(b);
    let call = make_call("lsp_references", serde_json::json!({}));
    let result = execute_tool(&mut editor, &call, &all_tools(), &tool_behaviour_policy());
    assert!(matches!(
        result,
        ExecuteResult::Deferred {
            kind: DeferredKind::LspReferences,
            ..
        }
    ));
}

#[test]
fn lsp_hover_returns_deferred() {
    let mut b = mae_core::Buffer::new();
    b.set_file_path(std::path::PathBuf::from("/tmp/test.rs"));
    let mut editor = Editor::with_buffer(b);
    let call = make_call("lsp_hover", serde_json::json!({}));
    let result = execute_tool(&mut editor, &call, &all_tools(), &tool_behaviour_policy());
    assert!(matches!(
        result,
        ExecuteResult::Deferred {
            kind: DeferredKind::LspHover,
            ..
        }
    ));
}

#[test]
fn lsp_definition_returns_immediate_error_for_scratch() {
    let mut editor = Editor::new();
    let call = make_call("lsp_definition", serde_json::json!({}));
    let result = execute_tool(&mut editor, &call, &all_tools(), &tool_behaviour_policy());
    let result = match result {
        ExecuteResult::Immediate(r) => r,
        ExecuteResult::Deferred { .. } => panic!("expected Immediate error for scratch buffer"),
        ExecuteResult::NeedsApproval(req) => {
            panic!(
                "expected Immediate error, got an approval prompt for {}",
                req.tool_name
            )
        }
    };
    assert!(!result.success);
    assert!(result.output.contains("no file path"));
}

#[test]
fn ai_permissions_tool_returns_tier_info() {
    let mut editor = Editor::new();
    let call = make_call("ai_permissions", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    // ADR-090 D4: the report now spells tiers with `config_name()`, the one
    // vocabulary, so a Privileged ceiling reads "privileged" rather than the
    // legacy "full"/"trusted" aliases (still accepted on *input*).
    assert!(result.output.contains("privileged"), "{}", result.output);
    assert!(result.output.contains("Permission tiers"));
}

#[test]
fn ai_permissions_tool_reflects_policy() {
    let mut editor = Editor::new();
    let call = make_call("ai_permissions", serde_json::json!({}));
    let policy = PermissionPolicy {
        auto_approve_up_to: PermissionTier::ReadOnly,
        ..PermissionPolicy::default()
    };
    let result = unwrap_immediate(execute_tool(&mut editor, &call, &all_tools(), &policy));
    assert!(result.success);
    assert!(result.output.contains("readonly"));
}

#[test]
fn ai_permissions_tool_exists_in_definitions() {
    let tools = ai_specific_tools(&mae_core::OptionRegistry::new());
    assert!(
        tools.iter().any(|t| t.name == "ai_permissions"),
        "ai_permissions should be in ai_specific_tools(&mae_core::OptionRegistry::new())"
    );
}

#[test]
fn self_test_suite_returns_all_categories() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let plan: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(plan["version"], 3);
    let cats = plan["categories"].as_array().unwrap();
    let names: Vec<&str> = cats.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"introspection"));
    assert!(names.contains(&"editing"));
    assert!(names.contains(&"help"));
    assert!(names.contains(&"project"));
    assert!(names.contains(&"lsp"));
}

#[test]
fn self_test_plan_v3_has_setup_and_instructions() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    let plan: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    // Top-level instructions
    assert!(
        plan["instructions"].is_array(),
        "plan should have instructions"
    );
    let instr = plan["instructions"][0].as_str().unwrap();
    assert!(
        instr.contains("Do NOT call self_test_suite again"),
        "first instruction should warn against re-calling"
    );
    // Editing category has setup
    let cats = plan["categories"].as_array().unwrap();
    let editing = cats.iter().find(|c| c["name"] == "editing").unwrap();
    assert!(
        editing["setup"].is_array(),
        "editing should have setup steps"
    );
    assert!(
        editing["cleanup"].is_array(),
        "editing should have cleanup steps"
    );
}

#[test]
fn self_test_suite_filters_categories() {
    let mut editor = Editor::new();
    let call = make_call(
        "self_test_suite",
        serde_json::json!({"categories": "editing,help"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let plan: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    let cats = plan["categories"].as_array().unwrap();
    assert_eq!(cats.len(), 2);
    let names: Vec<&str> = cats.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"editing"));
    assert!(names.contains(&"help"));
    assert!(!names.contains(&"introspection"));
}

/// ADR-086 / audit #590.2: an unrecognised `action` is a refusal — the
/// requested postcondition (a plan or a grade report) does not hold — and
/// must report `success: false`. Previously this returned `success: true`
/// with the error text buried in `output`, which a stagnation-scoring AI
/// loop (`crates/ai/src/session/progress.rs`) would count as forward
/// progress. This is the failure path, per principle #14 — not the
/// already-covered happy path above.
#[test]
fn self_test_suite_unknown_action_reports_failure() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({"action": "bogus"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    // Two layers can reject this, and both must agree it's a failure:
    // schema validation (the "action" prop declares an enum of
    // ["plan", "grade"], so `execute_tool`'s pre-dispatch `validate_tool_args`
    // rejects "bogus" before dispatch ever runs) and, if that layer were ever
    // loosened, `tool_dispatch.rs`'s own `_ => (false, ...)` fallback arm.
    // This test only asserts the externally-observable contract (failure,
    // not a specific message), since which layer catches it is an
    // implementation detail either way must satisfy.
    assert!(
        !result.success,
        "an unrecognised action must not report success"
    );
}

/// Same ADR-086 class: `grade` with no `results` array is a refusal, not a
/// successful (empty) grade report.
#[test]
fn self_test_suite_grade_without_results_reports_failure() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({"action": "grade"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(
        !result.success,
        "grade with no results array must not report success"
    );
    assert!(result.output.contains("Missing 'results'"));
}

/// Round-trip / idempotent-retry guard (ADR-086 D2): the happy path for
/// `action: "plan"` must still report success after the refusal fix above,
/// so the fix doesn't over-correct into breaking the common case.
#[test]
fn self_test_suite_valid_plan_action_still_succeeds() {
    let mut editor = Editor::new();
    let call = make_call("self_test_suite", serde_json::json!({"action": "plan"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
}

/// Same ADR-086 class applied to the (deprecated but still dispatchable)
/// `model_exam` tool: an unrecognised action must not report success.
#[test]
fn model_exam_unknown_action_reports_failure() {
    let mut editor = Editor::new();
    let call = make_call("model_exam", serde_json::json!({"action": "bogus"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    // See self_test_suite_unknown_action_reports_failure's comment: schema
    // validation's enum check on "action" intercepts this before dispatch,
    // so only the failure contract (not a specific message) is asserted.
    assert!(
        !result.success,
        "an unrecognised model_exam action must not report success"
    );
}

/// Same class: `model_exam` `grade` with no `results` array is a refusal.
#[test]
fn model_exam_grade_without_results_reports_failure() {
    let mut editor = Editor::new();
    let call = make_call("model_exam", serde_json::json!({"action": "grade"}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(
        !result.success,
        "model_exam grade with no results array must not report success"
    );
    assert!(result.output.contains("Missing 'results'"));
}

#[test]
fn self_test_suite_exists_in_definitions() {
    let tools = ai_specific_tools(&mae_core::OptionRegistry::new());
    assert!(
        tools.iter().any(|t| t.name == "self_test_suite"),
        "self_test_suite should be in ai_specific_tools(&mae_core::OptionRegistry::new())"
    );
}

#[test]
fn self_test_suite_auto_saves_state() {
    let mut editor = Editor::new();
    assert!(!editor.self_test_active);
    assert!(editor.state_stack.is_empty());

    let call = make_call("self_test_suite", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert!(editor.self_test_active, "self_test_active should be set");
    assert_eq!(editor.state_stack.len(), 1, "state should be saved");

    // Calling again should NOT double-save
    let call2 = make_call("self_test_suite", serde_json::json!({}));
    let _ = unwrap_immediate(execute_tool(
        &mut editor,
        &call2,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert_eq!(editor.state_stack.len(), 1, "should not double-save");
}

#[test]
fn self_test_plan_instructions_no_manual_save_restore() {
    let plan_json = build_self_test_plan("", "", "");
    let plan: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let instructions = plan["instructions"].as_array().unwrap();
    let all_text: String = instructions
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !all_text.contains("Call editor_save_state"),
        "instructions should not tell agent to manually save state"
    );
    assert!(
        all_text.contains("Do NOT call editor_save_state"),
        "instructions should tell agent NOT to call save/restore"
    );
}

#[test]
fn self_test_plan_has_performance_category() {
    let mut editor = Editor::new();
    let call = make_call(
        "self_test_suite",
        serde_json::json!({"categories": "performance"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let plan: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    let categories = plan["categories"].as_array().unwrap();
    assert!(categories.iter().any(|c| c["name"] == "performance"));
}

#[test]
fn perf_stats_returns_valid_json() {
    let mut editor = Editor::new();
    let call = make_call("perf_stats", serde_json::json!({}));
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let stats: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert!(stats["rss_bytes"].is_number());
    assert!(stats["buffer_count"].is_number());
    assert!(stats["total_lines"].is_number());
}

#[test]
fn perf_benchmark_buffer_insert_measures_time() {
    let mut editor = Editor::new();
    let call = make_call(
        "perf_benchmark",
        serde_json::json!({"benchmark": "buffer_insert", "size": 100}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    let bench: serde_json::Value = serde_json::from_str(&result.output).unwrap();
    assert_eq!(bench["benchmark"], "buffer_insert");
    assert_eq!(bench["size"], 100);
    assert!(bench["duration_us"].as_u64().unwrap() > 0);
    assert!(bench["ops_per_sec"].as_u64().unwrap() > 0);
}

#[test]
fn trigger_hook_queues_hooks() {
    let mut editor = Editor::new();
    // Register a dummy function so fire_hook actually queues something
    editor.hooks.add("buffer-open", "my-fn");

    let call = make_call(
        "trigger_hook",
        serde_json::json!({"hook_name": "buffer-open"}),
    );
    let result = unwrap_immediate(execute_tool(
        &mut editor,
        &call,
        &all_tools(),
        &tool_behaviour_policy(),
    ));
    assert!(result.success);
    assert_eq!(editor.pending_hook_evals.len(), 1);
    assert_eq!(editor.pending_hook_evals[0].0, "buffer-open");
}

/// Regression: every tool referenced in the self-test plan must be
/// classified by `classify_tool_to_self_test_step` so the workflow
/// tracker can track progress correctly.
#[test]
fn self_test_plan_tools_all_classified() {
    let plan_json = build_self_test_plan("", "", "");
    let plan: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let categories = plan["categories"].as_array().unwrap();

    let mut unclassified = Vec::new();
    for cat in categories {
        if let Some(tests) = cat["tests"].as_array() {
            for test in tests {
                // Skip prompt-based tests (no tool field).
                let Some(tool) = test["tool"].as_str() else {
                    continue;
                };
                // shell_exec is a general utility (used for wait/sleep steps)
                if tool != "shell_exec"
                    && crate::session::workflow::classify_tool_to_self_test_step(tool).is_none()
                {
                    unclassified.push(tool.to_string());
                }
            }
        }
    }

    assert!(
        unclassified.is_empty(),
        "Self-test plan tools not classified by workflow tracker: {:?}",
        unclassified
    );
}

/// Regression: every tool in the self-test plan must actually exist
/// in the tool registry (or be a special tool like self_test_suite).
#[test]
fn self_test_plan_tools_match_registry() {
    let plan_json = build_self_test_plan("", "", "");
    let plan: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let categories = plan["categories"].as_array().unwrap();

    let tools = all_tools();
    let tool_names: std::collections::HashSet<&str> =
        tools.iter().map(|t| t.name.as_str()).collect();
    // Also add special tools that are handled outside the registry
    let special_tools = ["self_test_suite", "ai_permissions", "input_lock"];

    let mut missing = Vec::new();
    for cat in categories {
        if let Some(tests) = cat["tests"].as_array() {
            for test in tests {
                // Skip prompt-based tests (no tool field).
                let Some(tool) = test["tool"].as_str() else {
                    continue;
                };
                if !tool_names.contains(tool) && !special_tools.contains(&tool) {
                    missing.push(tool.to_string());
                }
            }
        }
    }

    assert!(
        missing.is_empty(),
        "Self-test plan references tools not in registry: {:?}",
        missing
    );
}

#[test]
fn guidance_category_exists() {
    let plan_json = build_self_test_plan("guidance", "", "");
    let plan: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let categories = plan["categories"].as_array().unwrap();
    assert_eq!(categories.len(), 1);
    assert_eq!(categories[0]["name"], "guidance");
}

#[test]
fn guidance_category_has_expected_test_count() {
    let plan_json = build_self_test_plan("guidance", "", "");
    let plan: serde_json::Value = serde_json::from_str(&plan_json).unwrap();
    let tests = plan["categories"][0]["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 5, "Guidance category should have 5 tests");
}

// --- Submodule split verification tests ---

#[test]
fn executor_submodule_permission_format() {
    use crate::tools::PermissionPolicy;
    let policy = PermissionPolicy::default();
    let output = super::permission::format_permissions_info(&policy);
    assert!(output.contains("auto-approve tier"));
}

#[test]
fn executor_submodule_self_test_plan_parses() {
    let json = super::self_test::build_self_test_plan("", "", "");
    let val: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(val["version"], 3);
    assert!(val["categories"].as_array().unwrap().len() >= 5);
}

#[test]
fn self_test_plan_has_project_root_field() {
    let json = build_self_test_plan("", "/tmp/sandbox", "/home/user/project");
    let plan: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(plan["project_root"], "/home/user/project");
}

#[test]
fn self_test_plan_has_step0_project_context() {
    let json = build_self_test_plan("", "", "");
    let plan: serde_json::Value = serde_json::from_str(&json).unwrap();
    let instructions = plan["instructions"].as_array().unwrap();
    let all_text: String = instructions
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        all_text.contains("project_info") || all_text.contains("switch_project"),
        "Instructions should mention project context verification"
    );
}

#[test]
fn self_test_scrolling_no_repeat_instructions() {
    let json = build_self_test_plan("scrolling", "", "");
    let plan: serde_json::Value = serde_json::from_str(&json).unwrap();
    let categories = plan["categories"].as_array().unwrap();
    let scrolling = categories
        .iter()
        .find(|c| c["name"] == "scrolling")
        .unwrap();
    let tests = scrolling["tests"].as_array().unwrap();
    for test in tests {
        let assert_str = test["assert"].as_str().unwrap_or("");
        assert!(
            !assert_str.to_lowercase().contains("repeat"),
            "Scrolling test {} assert should not contain 'repeat': {}",
            test["id"],
            assert_str
        );
    }
}

// ---- ADR-050 D2 / Phase A: MCP tool-annotation consistency audit ----
//
// Required by the Phase A definition of done (#376): every registered
// tool's `PermissionTier` must agree with its mechanically-derived
// `readOnlyHint` (and the other annotation hints), across the *entire*
// real tool set MAE serves over MCP -- not just the pure-function unit
// tests in `tools/categories.rs`. Since `crates/mae/src/main.rs`'s
// production `tools/list` construction calls the exact same
// `mae_ai::annotations_for_tier` this test calls, drift is structurally
// impossible today -- this test is the tripwire that keeps it that way if
// anyone ever adds a per-tool special case instead of going through the
// single source of truth.
#[test]
fn every_registered_tool_annotation_matches_its_permission_tier() {
    use crate::tools::annotations_for_tier;

    let tools = all_tools();
    assert!(
        tools.len() > 100,
        "sanity check: expected hundreds of registered tools, got {}",
        tools.len()
    );

    let mut audited = 0;
    for tool in &tools {
        let Some(tier) = tool.permission else {
            // No declared tier: no annotations should ever be derived for
            // this tool (callers must not guess `readOnlyHint: true`) --
            // nothing to check here, matches ADR-050 D2.
            continue;
        };
        let (read_only_hint, destructive_hint, idempotent_hint) = annotations_for_tier(tier);
        assert_eq!(
            read_only_hint,
            tier == PermissionTier::ReadOnly,
            "tool {:?} (tier {:?}): readOnlyHint must be true iff tier is ReadOnly",
            tool.name,
            tier
        );
        assert_eq!(
            destructive_hint,
            matches!(tier, PermissionTier::Shell | PermissionTier::Privileged),
            "tool {:?} (tier {:?}): destructiveHint must be true iff tier is Shell/Privileged",
            tool.name,
            tier
        );
        assert_eq!(
            idempotent_hint,
            tier == PermissionTier::ReadOnly,
            "tool {:?} (tier {:?}): idempotentHint must be true iff tier is ReadOnly",
            tool.name,
            tier
        );
        // The specific trust-regression case ADR-050/CLAUDE.md flags: a
        // mutating tool must never be marked safe-to-auto-approve.
        if tier != PermissionTier::ReadOnly {
            assert!(
                !read_only_hint,
                "trust regression: {:?} is {:?}-tier but readOnlyHint is true \
                 -- a client like VS Code would skip its confirmation dialog \
                 on a real mutation",
                tool.name, tier
            );
        }
        audited += 1;
    }
    assert!(
        audited > 100,
        "sanity check: expected hundreds of tiered tools to be audited, got {audited}"
    );
}

// ---- A3 hardening: readOnlyHint accuracy for real, high-value tools ----
//
// `every_registered_tool_annotation_matches_its_permission_tier` above proves
// the *mechanical* consistency between a tool's declared `PermissionTier` and
// its derived `readOnlyHint` -- it cannot catch a tool whose declared tier is
// itself WRONG for what the tool actually does. VS Code specifically reads
// `readOnlyHint` to decide whether to skip its confirmation dialog (found via
// research into VS Code's own MCP client behavior), so a tool that genuinely
// mutates buffer/file/git/process/identity state but is (today, or by a
// future accidental edit) declared `ReadOnly` would let an external client
// silently skip user confirmation on a real mutation -- the exact "trust
// regression" ADR-050 already names, just for the half the mechanical test
// structurally cannot see. This test names the highest-value real targets
// explicitly (the tools an attacker would most want auto-approved) rather
// than a generic name-pattern heuristic, which would be fragile against
// MAE's own deliberate design choice to treat UI/view-navigation state
// (`kb_graph_view_close`, `switch_buffer`, `command_move_*`, etc.) as
// legitimately ReadOnly.
#[test]
fn known_mutating_tools_are_never_declared_read_only() {
    use crate::tools::annotations_for_tier;

    let tools = all_tools();
    let by_name: std::collections::HashMap<&str, PermissionTier> = tools
        .iter()
        .filter_map(|t| t.permission.map(|p| (t.name.as_str(), p)))
        .collect();

    // Real, currently-registered tools spanning every category with a
    // genuine external/persistent effect -- buffer/file content, KB
    // membership/encryption/deletion, git history, arbitrary shell/process
    // execution, and identity/key rotation. If any of these is ever missing
    // from the registry the test fails loudly (via the unwrap) rather than
    // silently skipping -- a renamed/removed tool from this list is itself
    // worth noticing, not something to tolerate quietly.
    const MUST_NOT_BE_READ_ONLY: &[&str] = &[
        "buffer_write",
        "close_buffer",
        "create_file",
        "rename_file",
        "execute_command",
        "eval_scheme",
        "kb_delete",
        "kb_unregister",
        "kb_remove_member",
        "kb_block_member",
        "kb_set_encryption",
        "kb_set_policy",
        "kb_set_role",
        "kb_set_property",
        "git_commit",
        "git_push",
        "git_checkout",
        "git_merge",
        "git_branch_delete",
        "shell_exec",
        "shell_send_input",
        "collab_rotate_identity",
        "collab_recover_identity",
        "collab_register_recovery_key",
        "terminal_spawn",
        "terminal_send",
        "set_option",
        "propose_changes",
        "web_fetch",
    ];

    for name in MUST_NOT_BE_READ_ONLY {
        let tier = *by_name.get(name).unwrap_or_else(|| {
            panic!("expected tool {name:?} to be registered with a declared PermissionTier")
        });
        assert_ne!(
            tier,
            PermissionTier::ReadOnly,
            "trust regression: {name:?} is declared ReadOnly -- a client like VS Code \
             would skip its confirmation dialog on this real mutation"
        );
        let (read_only_hint, _, _) = annotations_for_tier(tier);
        assert!(
            !read_only_hint,
            "trust regression: {name:?} (tier {tier:?}) derives readOnlyHint: true"
        );
    }
}

/// Agents sent `execute_command {"command": "goto-line 118"}` twelve times
/// (docs/research/126-agent-tool-usage-study.md); there was no such command.
/// `goto-line` takes its 1-based line in `args`, through both the
/// execute_command path and the generated command mirror.
mod goto_line {
    use super::*;

    fn twenty_lines() -> Editor {
        let text: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        make_editor_with_text(&text)
    }

    fn run(editor: &mut Editor, tool: &str, args: serde_json::Value) -> ToolResult {
        let call = make_call(tool, args);
        unwrap_immediate(execute_tool(
            editor,
            &call,
            &all_tools(),
            &tool_behaviour_policy(),
        ))
    }

    fn row(editor: &Editor) -> usize {
        editor.window_mgr.focused_window().cursor_row
    }

    #[test]
    fn goto_line_moves_to_the_1_based_line_by_either_route() {
        let mut editor = twenty_lines();
        let r = run(
            &mut editor,
            "execute_command",
            serde_json::json!({"command": "goto-line", "args": "7"}),
        );
        assert!(r.success, "{}", r.output);
        assert_eq!(row(&editor), 6);
        let r = run(
            &mut editor,
            "command_goto_line",
            serde_json::json!({"args": "3"}),
        );
        assert!(r.success, "{}", r.output);
        assert_eq!(row(&editor), 2);
    }

    #[test]
    fn past_the_end_goes_to_the_last_line_and_a_bad_number_moves_nothing() {
        let mut editor = twenty_lines();
        run(
            &mut editor,
            "execute_command",
            serde_json::json!({"command": "goto-line", "args": "999"}),
        );
        let last = editor.buffers[0].display_line_count() - 1;
        assert_eq!(row(&editor), last);
        run(
            &mut editor,
            "execute_command",
            serde_json::json!({"command": "goto-line", "args": "2"}),
        );
        for bad in ["0", "abc", ""] {
            let r = run(
                &mut editor,
                "execute_command",
                serde_json::json!({"command": "goto-line", "args": bad}),
            );
            assert!(r.output.contains("Usage"), "{bad:?}: {}", r.output);
            assert_eq!(row(&editor), 1, "{bad:?} must not move the cursor");
        }
    }

    /// A cursor move, so the same tier as every `move-*`: under the shipped
    /// read-only default a non-interactive client is not refused it.
    #[test]
    fn goto_line_is_read_only_like_every_other_cursor_move() {
        assert_eq!(
            crate::tools::classify_command_permission("goto-line"),
            PermissionTier::ReadOnly
        );
    }

    #[test]
    fn arguments_inside_the_command_name_are_refused_saying_where_they_go() {
        let mut editor = twenty_lines();
        let before = row(&editor);
        let r = run(
            &mut editor,
            "execute_command",
            serde_json::json!({"command": "goto-line 3"}),
        );
        assert!(!r.success, "{}", r.output);
        assert!(r.output.contains(r#""args":"3""#), "{}", r.output);
        assert_eq!(row(&editor), before, "the string is never split and run");
    }
}
