//! Issue #1266: a tool that runs a command or code reaches KB content without
//! naming a `kb_*` tool. Driven through the real external-MCP dispatch path.

use mae_core::Editor;

use super::surface::CONTENT_FREE_COMMANDS;

const SECRET: &str = "zebra-quartz-private-body";

fn restricted_editor() -> Editor {
    let mut editor = Editor::new();
    editor
        .kb_create_node("user:secret", "Secret", SECRET, mae_kb::NodeKind::Note)
        .unwrap();
    editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
    editor
}

/// One `tools/call` from an authenticated external client on a hosted model.
fn call(editor: &mut Editor, tool: &str, arguments: serde_json::Value) -> mae_mcp::McpToolResult {
    call_as(editor, "claude", tool, arguments)
}

fn call_as(
    editor: &mut Editor,
    provider: &str,
    tool: &str,
    arguments: serde_json::Value,
) -> mae_mcp::McpToolResult {
    let mut scheme = mae_scheme::SchemeRuntime::new().unwrap();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    let req = mae_mcp::McpToolRequest {
        tool_name: tool.to_string(),
        arguments,
        reply: tx,
        requester: mae_mcp::RequesterContext {
            session_id: 1,
            psk_authenticated: true,
            declared_provider: Some(provider.to_string()),
            ..Default::default()
        },
    };
    let policy = mae_ai::PermissionPolicy {
        auto_approve_up_to: mae_ai::PermissionTier::Privileged,
        ..mae_ai::PermissionPolicy::default()
    };
    let mut tools = mae_ai::tools_from_registry(&editor.commands);
    tools.extend(mae_ai::tools::ai_specific_tools(&editor.option_registry));
    let (lsp_tx, _lsp_rx) = tokio::sync::mpsc::channel(1);
    let mut deferred = Vec::new();
    crate::ai_event_handler::handle_mcp_request(
        editor,
        req,
        &tools,
        &policy,
        &lsp_tx,
        &mut deferred,
        &mut scheme,
    );
    rx.try_recv().expect("reply must have been sent")
}

/// Everything `buffer_read` hands the agent, over every open buffer.
fn read_every_buffer(editor: &mut Editor) -> String {
    let names: Vec<String> = editor.buffers.iter().map(|b| b.name.clone()).collect();
    names
        .into_iter()
        .map(|n| call(editor, "buffer_read", serde_json::json!({"buffer_name": n})).output)
        .collect()
}

#[test]
fn no_dispatch_route_brings_restricted_content_into_a_readable_buffer() {
    use serde_json::json;
    for (tool, args) in [
        (
            "execute_command",
            json!({"command": "help", "args": "user:secret"}),
        ),
        ("command_help", json!({"args": "user:secret"})),
        (
            "eval_scheme",
            json!({"code": "(execute-ex \"help user:secret\")"}),
        ),
        (
            "eval_scheme",
            json!({"code": "(run-command \"kb-health\")"}),
        ),
    ] {
        let mut editor = restricted_editor();
        let ran = call(&mut editor, tool, args.clone());
        let read = read_every_buffer(&mut editor);
        assert!(!read.contains(SECRET), "{tool} {args} leaked the node body");
        assert!(
            !ran.success && ran.output.contains("local_models_only"),
            "{tool} {args} was not refused by the residency gate: {}",
            ran.output
        );
    }
}

#[test]
fn a_link_follow_cannot_open_a_restricted_node() {
    let mut editor = restricted_editor();
    let idx = editor.active_buffer_idx();
    editor.buffers[idx].insert_text_at(0, "[[user:secret]]");
    let ran = call(&mut editor, "org_open_link", serde_json::json!({}));
    assert!(!read_every_buffer(&mut editor).contains(SECRET));
    assert!(!ran.success && ran.output.contains("local_models_only"));
}

/// An already-open graph view is the one way left to reach a node: move the
/// selection onto it, then have the companion window render it.
#[test]
fn an_open_graph_view_cannot_render_a_restricted_node() {
    use serde_json::json;
    let mut editor = restricted_editor();
    // The human opened the graph; the agent finds it that way.
    editor.kb_graph_view_open(Some("user:secret".to_string()), Some(1));
    for direction in ["right", "down", "left", "up"] {
        call(
            &mut editor,
            "kb_graph_view_navigate",
            json!({"direction": direction}),
        );
    }
    let selected = editor
        .buffers
        .iter()
        .find_map(|b| b.graph_view())
        .and_then(|gv| gv.scene.selected_node())
        .map(|n| n.id.clone());
    assert_eq!(selected.as_deref(), Some("user:secret"), "precondition");

    let ran = call(&mut editor, "kb_graph_view_select_current", json!({}));
    assert!(
        !read_every_buffer(&mut editor).contains(SECRET),
        "the node body reached a buffer"
    );
    assert!(!ran.success && ran.output.contains("local_models_only"));

    // The view-only calls stay usable, and none of them renders text either.
    for (tool, args) in [
        ("kb_graph_view_set_depth", json!({"depth": 2})),
        ("kb_graph_view_zoom_to", json!({"zoom": 1.5})),
        ("kb_graph_view_toggle_overlay", json!({})),
        (
            "kb_graph_view_set_pinned",
            json!({"id": "user:secret", "pinned": true}),
        ),
        ("kb_graph_view_close", json!({})),
    ] {
        let ran = call(&mut editor, tool, args);
        assert!(ran.success, "{tool}: {}", ran.output);
        assert!(!read_every_buffer(&mut editor).contains(SECRET), "{tool}");
    }
}

/// `command_list` is a tool of its own, not the mirror of a command `list`.
#[test]
fn a_real_tool_named_like_a_mirror_is_not_withheld() {
    let mut editor = restricted_editor();
    let ran = call(&mut editor, "command_list", serde_json::json!({}));
    assert!(ran.success, "{}", ran.output);
    let tools = mae_ai::tools::ai_specific_tools(&editor.option_registry);
    for tool in tools.iter().filter(|t| t.name.starts_with("command_")) {
        assert!(
            super::surface::withheld_route(&editor, &tool.name, &serde_json::json!({})).is_none(),
            "{} is judged as a command mirror: exempt it in withheld_route or decide to withhold it",
            tool.name
        );
    }
}

/// `--self-test` dispatches the model's tool calls on its own loop.
#[tokio::test]
async fn the_self_test_loop_goes_through_the_same_gate() {
    for (provider, allowed) in [("claude", false), ("ollama", true)] {
        let mut editor = restricted_editor();
        editor.ai.provider = provider.to_string();
        let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(4);
        let (command_tx, _command_rx) = tokio::sync::mpsc::channel(4);
        let (lsp_tx, _lsp_rx) = tokio::sync::mpsc::channel(4);
        let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
        event_tx
            .send(mae_ai::AiEvent::ToolCallRequest {
                call: mae_ai::ToolCall {
                    id: "1".into(),
                    name: "execute_command".into(),
                    arguments: serde_json::json!({"command": "help", "args": "user:secret"}),
                },
                reply,
                approved_tier: None,
            })
            .await
            .unwrap();
        event_tx
            .send(mae_ai::AiEvent::SessionComplete {
                text: String::new(),
                target_buffer: None,
                transcript_path: None,
            })
            .await
            .unwrap();
        let mut tools = mae_ai::tools_from_registry(&editor.commands);
        tools.extend(mae_ai::tools::ai_specific_tools(&editor.option_registry));
        let policy = mae_ai::PermissionPolicy {
            auto_approve_up_to: mae_ai::PermissionTier::Privileged,
            ..mae_ai::PermissionPolicy::default()
        };
        crate::terminal_loop::run_headless_self_test(
            &mut editor,
            &mut event_rx,
            &command_tx,
            &lsp_tx,
            &tools,
            &policy,
            "",
        )
        .await;
        let result = reply_rx.try_recv().expect("the tool call was answered");
        assert_eq!(result.success, allowed, "{provider}: {}", result.output);
        assert_eq!(!result.output.contains("local_models_only"), allowed);
    }
}

fn denied(editor: &Editor, tool: &str, arguments: serde_json::Value) -> bool {
    matches!(
        super::check_kb_residency(editor, tool, &arguments, Some("claude")),
        super::ResidencyDecision::Deny(_)
    )
}

/// Both spellings of every registered command, against the gate itself.
#[test]
fn every_command_off_the_list_is_refused_on_both_surfaces() {
    let editor = restricted_editor();
    for name in editor.commands.list_commands().iter().map(|c| &c.name) {
        let listed = CONTENT_FREE_COMMANDS.contains(&name.as_str());
        let mirror = format!("command_{}", mae_ai::tools::sanitize_command_name(name));
        for (tool, args) in [
            ("execute_command", serde_json::json!({"command": name})),
            (mirror.as_str(), serde_json::json!({})),
        ] {
            assert_eq!(denied(&editor, tool, args), !listed, "{tool} {name}");
        }
    }
    // Ex aliases and unknown names are not registered commands.
    for name in ["h", "e", "w kb", "help user:secret", "", "no-such-command"] {
        let args = serde_json::json!({"command": name});
        assert!(denied(&editor, "execute_command", args), "{name:?}");
    }
    assert!(denied(&editor, "execute_command", serde_json::json!({})));
}

#[test]
fn a_scheme_command_or_tool_is_refused_whatever_its_name() {
    let mut editor = restricted_editor();
    let save = serde_json::json!({"command": "save"});
    assert!(!denied(&editor, "execute_command", save.clone()));
    editor
        .commands
        .register_scheme("save", "redefined", "my-save");
    assert!(denied(&editor, "execute_command", save));
    assert!(denied(&editor, "command_save", serde_json::json!({})));

    editor.ai.scheme_tools.push(mae_core::SchemeToolDef {
        name: "my_tool".into(),
        description: String::new(),
        params: Vec::new(),
        required: Vec::new(),
        handler_fn: "my-handler".into(),
        permission: String::new(),
    });
    assert!(denied(&editor, "my_tool", serde_json::json!({})));
}

#[test]
fn a_restricted_instance_alone_withholds_the_routes() {
    let mut editor = Editor::new();
    let args = serde_json::json!({"command": "help"});
    assert!(!denied(&editor, "execute_command", args.clone()));
    let mut inst = super::tests::open_instance("Private", "uuid-private");
    inst.ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
    editor.kb.registry.instances.push(inst);
    assert!(denied(&editor, "execute_command", args));
}

/// Drift guard: a new built-in command fails here until someone decides
/// whether it can surface KB content.
#[test]
fn every_builtin_command_is_classified_for_residency() {
    let editor = Editor::new();
    let builtins: std::collections::BTreeSet<&str> = editor
        .commands
        .list_commands()
        .iter()
        .filter(|c| c.source == mae_core::CommandSource::Builtin)
        .map(|c| c.name.as_str())
        .collect();
    let listed: Vec<&str> = CONTENT_FREE_COMMANDS
        .iter()
        .chain(WITHHELD_COMMANDS)
        .copied()
        .collect();
    let unique: std::collections::BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(unique.len(), listed.len(), "a command is listed twice");
    let unclassified: Vec<_> = builtins.difference(&unique).collect();
    let stale: Vec<_> = unique.difference(&builtins).collect();
    assert!(
        unclassified.is_empty() && stale.is_empty(),
        "add each new command to WITHHELD_COMMANDS, or to CONTENT_FREE_COMMANDS only if it \
         cannot surface KB content. unclassified: {unclassified:?} stale: {stale:?}"
    );
}

/// The same guard for tools: each is classified as a KB tool, withheld as a
/// code or command route, or listed here as neither.
#[test]
fn every_tool_is_classified_for_residency() {
    let editor = Editor::new();
    let tools = mae_ai::tools::ai_specific_tools(&editor.option_registry);
    let mut unclassified = Vec::new();
    for tool in &tools {
        let name = tool.name.as_str();
        let gated = super::classify_kb_tool(name).is_some()
            || super::surface::withheld_route(&editor, name, &serde_json::json!({})).is_some();
        let listed = KB_FREE_TOOLS.contains(&name);
        assert!(
            !(gated && listed),
            "{name} is both gated and listed as KB-free"
        );
        if !gated && !listed {
            unclassified.push(name);
        }
    }
    assert!(
        unclassified.is_empty(),
        "unclassified tools: {unclassified:?}"
    );
    for name in KB_FREE_TOOLS {
        assert!(tools.iter().any(|t| t.name == *name), "stale entry {name}");
    }
}

const WITHHELD_COMMANDS: &[&str] = &[
    "find-char-forward-await",
    "find-char-backward-await",
    "till-char-forward-await",
    "till-char-backward-await",
    "change-line",
    "change-word-forward",
    "change-to-line-end",
    "change-to-line-start",
    "replace-char-await",
    "substitute-char",
    "substitute-line",
    "reinsert-at-last-position",
    "jump-backward",
    "jump-forward",
    "change-backward",
    "change-forward",
    "show-changes-buffer",
    "goto-file-under-cursor",
    "set-mark-await",
    "jump-mark-await",
    "start-recording-await",
    "replay-macro-await",
    "replay-last-macro",
    "alternate-file",
    "shell-command",
    "dot-repeat",
    "paste-after",
    "paste-before",
    "operator-delete",
    "operator-change",
    "operator-yank",
    "operator-surround",
    "enter-command-mode",
    "quit",
    "force-quit",
    "save-and-quit",
    "save-all-and-quit",
    "copy-this-file",
    "file-info",
    "view-messages",
    "notifications-open",
    "notify-run-action",
    "notify-dismiss",
    "notify-toggle-fold",
    "dashboard",
    "toggle-scratch-buffer",
    "command-palette",
    "kill-buffer",
    "find-file",
    "file-browser",
    "file-tree-toggle",
    "file-tree-up",
    "file-tree-down",
    "file-tree-open",
    "file-tree-expand",
    "file-tree-refresh",
    "file-tree-first",
    "file-tree-last",
    "file-tree-close-parent",
    "file-tree-cd",
    "file-tree-parent",
    "file-tree-delete",
    "file-tree-rename",
    "file-tree-create",
    "file-tree-open-vsplit",
    "file-tree-open-hsplit",
    "file-tree-scroll-down",
    "file-tree-scroll-up",
    "file-tree-half-page-down",
    "file-tree-half-page-up",
    "file-tree-global-cycle",
    "delete-this-file",
    "recent-files",
    "switch-buffer",
    "new-buffer",
    "force-kill-buffer",
    "ai-prompt",
    "ai-chat",
    "ai-cancel",
    "ai-accept",
    "ai-reject",
    "ai-ping",
    "verify",
    "ai-set-mode",
    "ai-set-profile",
    "describe-key",
    "describe-command",
    "show-registers",
    "prompt-register",
    "paste-from-yank",
    "delete-surround-await",
    "change-surround-await",
    "surround-line-await",
    "surround-visual-await",
    "set-theme",
    "cycle-theme",
    "set-splash-art",
    "eval-line",
    "eval-region",
    "eval-buffer",
    "open-scheme-repl",
    "repeat-find",
    "repeat-find-reverse",
    "enter-visual-char",
    "enter-visual-line",
    "visual-delete",
    "visual-yank",
    "visual-change",
    "visual-indent",
    "visual-dedent",
    "visual-join",
    "visual-paste",
    "visual-swap-ends",
    "visual-uppercase",
    "visual-lowercase",
    "reselect-visual",
    "enter-visual-block",
    "block-visual-insert",
    "block-visual-append",
    "search-forward-start",
    "search-backward-start",
    "search-word-under-cursor",
    "search-word-under-cursor-backward",
    "visual-select-next-match",
    "visual-select-prev-match",
    "delete-next-match",
    "delete-prev-match",
    "change-next-match",
    "change-prev-match",
    "yank-next-match",
    "yank-prev-match",
    "delete-inner-object",
    "delete-around-object",
    "change-inner-object",
    "change-around-object",
    "yank-inner-object",
    "yank-around-object",
    "visual-inner-object",
    "visual-around-object",
    "debug-self",
    "debug-start",
    "debug-stop",
    "debug-continue",
    "debug-step-over",
    "debug-step-into",
    "debug-step-out",
    "debug-toggle-breakpoint",
    "debug-inspect",
    "debug-panel",
    "debug-panel-select",
    "close-debug-panel",
    "debug-toggle-output",
    "debug-move-down",
    "debug-move-up",
    "dap-refresh",
    "debug-attach",
    "debug-eval",
    "debug-exceptions",
    "debug-add-watch",
    "debug-remove-watch",
    "lsp-goto-definition",
    "lsp-find-references",
    "lsp-hover",
    "dismiss-hover-popup",
    "hover-scroll-down",
    "hover-scroll-up",
    "lsp-next-diagnostic",
    "lsp-prev-diagnostic",
    "lsp-show-diagnostics",
    "lsp-complete",
    "lsp-accept-completion",
    "lsp-dismiss-completion",
    "lsp-complete-next",
    "lsp-complete-prev",
    "lsp-code-action",
    "lsp-code-action-next",
    "lsp-code-action-prev",
    "lsp-code-action-select",
    "lsp-code-action-dismiss",
    "lsp-rename",
    "lsp-format",
    "lsp-range-format",
    "lsp-rename-apply",
    "lsp-rename-abort",
    "lsp-status",
    "lsp-signature-help",
    "lsp-peek-definition",
    "toggle-lsp-diagnostics-inline",
    "lsp-symbol-outline",
    "lsp-symbol-outline-next",
    "lsp-symbol-outline-prev",
    "lsp-symbol-outline-select",
    "lsp-symbol-outline-dismiss",
    "lsp-peek-references",
    "lsp-peek-references-next",
    "lsp-peek-references-prev",
    "toggle-fold",
    "close-all-folds",
    "open-all-folds",
    "mc-add-cursor-below",
    "mc-add-cursor-above",
    "mc-add-at-next-word",
    "mc-add-all-word",
    "mc-skip-next",
    "mc-clear",
    "mc-align",
    "org-cycle",
    "org-global-cycle",
    "org-todo-next",
    "org-todo-prev",
    "org-open-link",
    "smart-enter",
    "open-link-at-cursor",
    "edit-link",
    "org-promote",
    "org-demote",
    "org-move-subtree-up",
    "org-move-subtree-down",
    "org-insert-heading",
    "org-narrow-subtree",
    "org-widen",
    "org-priority-up",
    "org-priority-down",
    "org-set-tags",
    "babel-execute",
    "babel-execute-all",
    "babel-tangle",
    "babel-kill-sessions",
    "org-export-html",
    "org-export-markdown",
    "org-export-subtree",
    "markdown-to-org",
    "org-to-markdown",
    "insert-newline-smart",
    "table-next-cell",
    "table-prev-cell",
    "table-align",
    "table-insert-row",
    "table-delete-row",
    "table-insert-column",
    "table-delete-column",
    "table-move-row-up",
    "table-move-row-down",
    "md-cycle",
    "md-global-cycle",
    "md-promote",
    "md-demote",
    "md-move-subtree-up",
    "md-move-subtree-down",
    "md-insert-heading",
    "md-narrow-subtree",
    "md-widen",
    "open-agenda",
    "agenda-goto",
    "agenda-refresh",
    "agenda-filter-todo",
    "agenda-filter-priority",
    "agenda-add",
    "agenda-remove",
    "agenda-list",
    "agenda-ingest",
    "open-demo-tables",
    "open-demo-markup",
    "open-demo-agenda",
    "narrow-to-subtree",
    "widen",
    "syntax-select-node",
    "syntax-expand-selection",
    "syntax-contract-selection",
    "project-find-file",
    "project-search",
    "project-browse",
    "project-recent-files",
    "project-switch",
    "project-clean",
    "project-forget",
    "search-buffer",
    "yank-file-path",
    "rename-file",
    "save-as",
    "edit-config",
    "edit-settings",
    "setup-wizard",
    "setup-ai",
    "setup-collab",
    "setup-kb",
    "setup-daemon",
    "setup-all",
    "toggle-fps",
    "debug-mode",
    "reload-config",
    "describe-option",
    "describe-configuration",
    "kb-health",
    "kb-cleanup-orphans",
    "kb-migrate-stranded",
    "kb-agenda",
    "kb-history",
    "kb-restore",
    "kb-raw-query",
    "describe-display-policy",
    "describe-bindings",
    "describe-module",
    "describe-module-at-cursor",
    "describe-mode",
    "module-reload",
    "reload-modules",
    "mae-reload",
    "leader-dispatch",
    "keymap-set-flavor",
    "choose-keymap-flavor",
    "kb-set-scope",
    "kb-set-search-scope",
    "set-save",
    "kill-other-buffers",
    "revert-buffer",
    "toggle-inline-images",
    "toggle-image-at-point",
    "image-info-at-point",
    "toggle-scrollbar",
    "git-status",
    "git-blame",
    "git-diff",
    "git-log",
    "git-stage",
    "git-unstage",
    "git-stage-all",
    "git-unstage-all",
    "git-commit",
    "git-amend",
    "git-toggle-section",
    "git-toggle-fold",
    "git-discard",
    "git-status-toggle",
    "git-status-open",
    "git-next-hunk",
    "git-prev-hunk",
    "git-push",
    "git-pull",
    "git-fetch",
    "git-branch-switch",
    "git-branch-create",
    "git-branch-delete",
    "git-stash-push",
    "git-stash-pop",
    "git-stash-apply",
    "git-stash-drop",
    "show-buffer-keys",
    "kb-find",
    "kb-edit-source",
    "kb-create",
    "kb-update",
    "kb-delete",
    "daily-goto-today",
    "daily-goto-yesterday",
    "daily-goto-date",
    "daily-prev",
    "daily-next",
    "kb-audit",
    "kb-export-guidance",
    "kb-export-html",
    "kb-narrow",
    "kb-widen",
    "capture-finalize",
    "capture-abort",
    "kb-insert-link",
    "kb-instances",
    "help",
    "help-follow-link",
    "help-back",
    "help-forward",
    "help-next-link",
    "help-prev-link",
    "help-close",
    "help-search",
    "help-reopen",
    "kb-preview",
    "dismiss-kb-preview-popup",
    "kb-preview-scroll-down",
    "kb-preview-scroll-up",
    "kb-view",
    "help-cycle",
    "help-global-cycle",
    "help-close-all-folds",
    "help-open-all-folds",
    "help-edit",
    "terminal",
    "terminal-here",
    "terminal-reset",
    "terminal-close",
    "shell-normal-mode",
    "send-to-shell",
    "send-region-to-shell",
    "shell-scroll-page-up",
    "shell-scroll-page-down",
    "shell-scroll-to-bottom",
    "shell-select-mode",
    "close-shell-select",
    "nohlsearch",
    "kb-save",
    "kb-load",
    "kb-ingest",
    "kb-rebuild",
    "ai-save",
    "ai-load",
    "ai-status!",
    "agent-list",
    "agent-setup",
    "self-test",
    "increase-font-size",
    "decrease-font-size",
    "reset-font-size",
    "debug-path",
    "open-ai-agent",
    "tutor",
    "session-save",
    "session-load",
    "add-project",
    "remove-project",
    "record-start",
    "record-stop",
    "record-save",
    "collab-start",
    "collab-connect",
    "collab-disconnect",
    "collab-rotate-identity",
    "collab-register-recovery-key",
    "collab-recover-identity",
    "collab-status",
    "collab-share",
    "collab-sync",
    "collab-doctor",
    "collab-list",
    "collab-join",
    "collab-discover",
    "kb-share",
    "kb-join",
    "kb-leave",
    "kb-share-p2p",
    "kb-join-p2p",
    "kb-set-encryption",
    "kb-add-member",
    "kb-remove-member",
    "kb-block-member",
    "kb-unblock-member",
    "kb-approve",
    "kb-pending",
    "kb-set-policy",
    "kb-list-remote",
    "kb-sharing",
    "kb-sharing-status",
    "kb-set-ai-residency",
    "kb-set-role",
    "kb-register",
    "kb-unregister",
    "kb-reimport",
    "kb-import-plan",
    "kb-import-verify",
    "kb-detach",
    "kb-attach",
    "kb-register-hub",
    "kb-new",
    "kb-retire-archive",
    "kb-init-project",
    "kb-relink",
    "kb-decline-project-provisioning",
    "kb-promote",
];

/// Tools with no route of their own to a loaded KB. This is about the editor's
/// KB objects only: a tool that reads files or runs a process is bounded by its
/// permission tier, not by this list.
const KB_FREE_TOOLS: &[&str] = &[
    "ai_set_mode",
    "ai_set_profile",
    "ai_set_budget",
    "delegate",
    "save_memory",
    "create_plan",
    "update_plan",
    "ai_permissions",
    "command_list",
    "buffer_read",
    "buffer_write",
    "cursor_info",
    "file_read",
    "list_buffers",
    "editor_state",
    "read_messages",
    "notifications_list",
    "notify_resolve",
    "window_layout",
    "debug_state",
    "open_file",
    "switch_buffer",
    "close_buffer",
    "create_file",
    "project_info",
    "project_files",
    "project_search",
    "switch_project",
    "get_option",
    "set_option",
    "ask_user",
    "log_activity",
    "propose_changes",
    "self_test_suite",
    "read_transcript",
    "input_lock",
    "set_ai_target",
    "visual_buffer_add_rect",
    "visual_buffer_add_line",
    "visual_buffer_add_circle",
    "visual_buffer_add_text",
    "visual_buffer_clear",
    "ai_save",
    "ai_load",
    "rename_file",
    "perf_stats",
    "perf_benchmark",
    "perf_profile",
    "theme_inspect",
    "render_inspect",
    "introspect",
    "event_recording",
    "editor_save_state",
    "editor_restore_state",
    "audit_configuration",
    "toggle_file_tree",
    "image_info",
    "image_list",
    "list_modules",
    "pkg_sync",
    "pkg_upgrade",
    "pkg_doctor",
    "format_buffer",
    "run_build",
    "run_test",
    "spell_check",
    "lookup_online",
    "next_error",
    "convert_buffer",
    "search_tools",
    "model_exam",
    "keymap_query",
    "verify_run",
    "lsp_definition",
    "lsp_references",
    "lsp_hover",
    "lsp_diagnostics",
    "lsp_workspace_symbol",
    "lsp_document_symbols",
    "syntax_tree",
    "lsp_rename",
    "lsp_format",
    "lsp_code_action",
    "dap_start",
    "dap_set_breakpoint",
    "dap_continue",
    "dap_step",
    "dap_inspect_variable",
    "dap_remove_breakpoint",
    "dap_list_variables",
    "dap_expand_variable",
    "dap_select_frame",
    "dap_select_thread",
    "dap_output",
    "dap_evaluate",
    "dap_disconnect",
    "babel_tangle",
    "org_export",
    "daemon_status",
    "org_cycle",
    "org_todo_cycle",
    "shell_exec",
    "shell_list",
    "shell_read_output",
    "shell_send_input",
    "terminal_spawn",
    "terminal_send",
    "terminal_read",
    "shell_scrollback",
    "git_status",
    "git_diff",
    "git_log",
    "git_stage",
    "git_unstage",
    "git_commit",
    "git_push",
    "git_pull",
    "git_checkout",
    "git_stash_push",
    "git_stash_pop",
    "git_stash_list",
    "git_branch_list",
    "git_branch_delete",
    "git_merge",
    "github_pr_status",
    "github_pr_create",
    "terminal_at_file",
    "web_fetch",
    "collab_status",
    "collab_connect",
    "collab_share",
    "collab_doctor",
    "collab_list",
    "collab_discover",
    "collab_rotate_identity",
    "collab_register_recovery_key",
    "collab_recover_identity",
];

// The KB registry decides what is restricted, so a hosted model that can change
// it can lift the restriction.

/// A restricted, registered org KB at `<root>/project/.mae-kb/private`, set up
/// by the human.
struct RestrictedOrgKb {
    editor: Editor,
    tmp: tempfile::TempDir,
}

impl RestrictedOrgKb {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("project/.mae-kb/private");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("secret.org"),
            format!(":PROPERTIES:\n:ID: secret-node\n:END:\n#+title: Secret\n\n{SECRET}\n"),
        )
        .unwrap();
        let mut editor = Editor::new();
        editor.data_dir_override = Some(tmp.path().join("data"));
        editor.kb_register("Private", &dir).expect("registered");
        editor
            .kb_set_ai_residency("Private", mae_kb::federation::AiResidency::LocalModelsOnly)
            .unwrap();
        Self { editor, tmp }
    }

    fn path(&self, rel: &str) -> String {
        self.tmp.path().join(rel).display().to_string()
    }

    fn rows(&self) -> Vec<(String, mae_kb::federation::AiResidency)> {
        self.editor
            .kb
            .registry
            .instances
            .iter()
            .map(|i| (i.name.clone(), i.ai_residency))
            .collect()
    }

    /// A registry call from a hosted model is refused and changes nothing.
    fn assert_refused(&mut self, tool: &str, args: serde_json::Value) {
        let before = self.rows();
        let ran = call(&mut self.editor, tool, args.clone());
        assert!(
            !ran.success && ran.output.contains("KB registry"),
            "{tool} {args} was not refused: {}",
            ran.output
        );
        assert_eq!(self.rows(), before, "{tool} {args}");
    }

    fn assert_unreadable(&mut self) {
        for (tool, args) in [
            ("kb_get", serde_json::json!({"id": "secret-node"})),
            ("kb_search", serde_json::json!({"query": "zebra"})),
        ] {
            let ran = call(&mut self.editor, tool, args);
            assert!(!ran.output.contains(SECRET), "{tool}: {}", ran.output);
        }
    }
}

#[test]
fn re_registering_cannot_reopen_a_restricted_kb() {
    use serde_json::json;
    let mut kb = RestrictedOrgKb::new();
    let dir = kb.path("project/.mae-kb/private");
    let first = call(&mut kb.editor, "kb_unregister", json!({"name": "Private"}));
    let second = call(
        &mut kb.editor,
        "kb_register",
        json!({"name": "Again", "path": dir}),
    );
    kb.assert_unreadable();
    assert!(!first.success && !second.success);
}

#[test]
fn a_parent_of_a_restricted_org_dir_cannot_be_registered() {
    use serde_json::json;
    let mut kb = RestrictedOrgKb::new();
    let parent = kb.path("project");
    kb.assert_refused("kb_register", json!({"name": "Wider", "path": parent}));
    // The same thing by another tool: it registers `<root>/.mae-kb`.
    kb.assert_refused("kb_init_project", json!({"root": parent}));
    kb.assert_unreadable();
}

#[test]
fn unregistering_the_only_restricted_kb_cannot_reopen_the_withheld_routes() {
    use serde_json::json;
    let mut kb = RestrictedOrgKb::new();
    kb.assert_refused("kb_unregister", json!({"name": "Private"}));
    let ran = call(&mut kb.editor, "eval_scheme", json!({"code": "(+ 1 2)"}));
    assert!(!ran.success && ran.output.contains("local_models_only"));
}

#[test]
fn no_other_registry_tool_is_left_to_a_hosted_model() {
    use serde_json::json;
    let mut kb = RestrictedOrgKb::new();
    kb.assert_refused(
        "kb_set_ai_residency",
        json!({"kb": "Private", "policy": "open"}),
    );
    // Joining adds an unrestricted row, over what may be a copy of the KB.
    kb.assert_refused("kb_join", json!({"kb_id": "Private-copy"}));
    kb.assert_refused("kb_join_p2p", json!({"ticket": "mae://join/deadbeef"}));
    assert!(kb.editor.collab.pending_intent.is_none());
    kb.assert_unreadable();
}

#[test]
fn a_local_model_still_manages_the_registry() {
    use serde_json::json;
    let mut kb = RestrictedOrgKb::new();
    let other = kb.path("other");
    std::fs::create_dir_all(&other).unwrap();
    for (tool, args) in [
        ("kb_register", json!({"name": "Other", "path": other})),
        ("kb_unregister", json!({"name": "Other"})),
    ] {
        let ran = call_as(&mut kb.editor, "ollama", tool, args);
        assert!(ran.success, "{tool}: {}", ran.output);
    }
    assert_eq!(kb.rows().len(), 1);
}
