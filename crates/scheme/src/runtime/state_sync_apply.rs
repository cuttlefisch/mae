//! Scheme -> Editor state application: `apply_to_editor` drains
//! `SharedState`'s pending-mutation queues into the live `Editor` (called
//! after eval). This file holds the dispatcher plus the first half of the
//! per-concern methods (keymap/command registration through CRDT/sync);
//! `state_sync_apply2.rs` holds the rest (key removals through splash
//! arts).
//!
//! Split out of `runtime.rs` (CLAUDE.md architecture debt reduction pass)
//! -- pure code motion, no behavior change. `apply_to_editor` drains its
//! queues in a specific, DOCUMENTED order (e.g. keymaps must be created
//! before bindings are applied -- see the comment on
//! `apply_keymap_and_context`). The methods below are called from
//! `apply_to_editor` in EXACTLY the original order; do not reorder them
//! without re-verifying the ordering comments inline.
//!
//! @ai-caution: [architecture-debt] 814 lines, 14 over the 800-line ceiling, accepted in
//! `docs/AUDIT_BASELINE.json`. It crossed the line mechanically — ADR-084 D3 added a required
//! tier argument to every `register_fn` call — not by accreting logic. See ROADMAP.md.

use mae_core::parse_key_seq_spaced;
use mae_core::{CommandSource, Editor};

use tracing::{debug, error, info, warn};

use super::{SchemeRuntime, SharedState};

impl SchemeRuntime {
    /// Dispatch a command by name, Scheme-aware (#363). `editor.dispatch_builtin`
    /// alone only knows about Rust-implemented builtins and silently no-ops for
    /// a `CommandSource::Scheme` name — this is the shared helper that fixes
    /// that for every non-interactive dispatch path (`(run-command ...)`'s
    /// drain loop below, and the `execute_command` MCP tool in
    /// `crates/mae/src/ai_event_handler.rs`). Mirrors the ONE dispatch path
    /// that already got this right, `dispatch_command` in
    /// `crates/mae/src/key_handling/mod.rs` (the interactive keystroke/
    /// command-palette path) -- specifically its `CommandSource::Scheme` arm
    /// (`inject_editor_state` -> `call_function` -> `apply_to_editor`) --
    /// without replicating that function's hook/advice/autoload-re-dispatch
    /// machinery, which is specific to the interactive UX and was never fired
    /// by `run-command`/`execute_command` before either. Returns whether a
    /// command was actually dispatched (found + run), matching
    /// `dispatch_builtin`'s existing return contract.
    pub fn dispatch_command_by_name(&mut self, editor: &mut Editor, name: &str) -> bool {
        let source = editor.commands.get(name).map(|c| c.source.clone());
        match source {
            Some(CommandSource::Scheme(fn_name)) => {
                self.inject_editor_state(editor);
                match self.call_function(&fn_name) {
                    Ok(result) => {
                        self.apply_to_editor(editor);
                        if !result.is_empty() {
                            editor.set_status(result);
                        }
                        true
                    }
                    Err(e) => {
                        error!(command = name, scheme_fn = %fn_name, error = %e, "scheme command failed");
                        editor.set_status(format!("Scheme error: {}", e));
                        false
                    }
                }
            }
            _ => editor.dispatch_builtin(name),
        }
    }

    pub fn apply_to_editor(&mut self, editor: &mut Editor) {
        let mut state = self.shared.lock();

        Self::apply_keymap_and_context(&mut state, editor);
        let binding_count = Self::apply_keymap_bindings(&mut state, editor);
        let cmd_count = Self::apply_command_defs(&mut state, editor);
        Self::apply_autoload_dynopts_unregisters(&mut state, editor);
        Self::apply_hooks(&mut state, editor);
        Self::apply_display_policy(&mut state, editor);
        Self::apply_kb_mutations(&mut state, editor);
        Self::apply_kb_lifecycle(&mut state, editor);
        Self::apply_async_tool_requests(&mut state, editor);
        Self::apply_options_status_theme(&mut state, editor);
        Self::apply_live_editing(&mut state, editor);
        Self::apply_round2_buffer_editing(&mut state, editor);
        Self::apply_advice_and_undo(&mut state, editor);
        Self::apply_crdt_sync(&mut state, editor);
        Self::apply_key_removals_and_group_names(&mut state, editor);
        let (commands, ex_commands) = Self::take_pending_commands(&mut state);
        Self::apply_messages_shell_recent_agenda(&mut state, editor);
        Self::apply_visual_buffer_ops(&mut state, editor);
        Self::apply_local_options(&mut state, editor);
        Self::apply_ai_tools(&mut state, editor);
        Self::apply_splash_arts(&mut state, editor);

        // Drop the lock before dispatching commands (which may call
        // back into Scheme via user-defined commands).
        drop(state);

        for name in commands {
            self.dispatch_command_by_name(editor, &name);
        }

        for cmd in ex_commands {
            editor.execute_command(&cmd);
        }

        if binding_count > 0 || cmd_count > 0 {
            info!(
                keybindings = binding_count,
                commands = cmd_count,
                "scheme config applied to editor"
            );
        }

        // Note: We do NOT call inject_editor_state here — the caller
        // is responsible for calling it before eval if needed.

        // Update cached scheme stats for MCP introspection
        self.update_editor_scheme_stats(editor);
    }

    /// Create new Scheme-defined keymaps (must come before bindings so
    /// `define-key` can target them), then apply context routing (buffer
    /// kind / language -> context keymap).
    fn apply_keymap_and_context(state: &mut SharedState, editor: &mut Editor) {
        // Create new keymaps (must come before bindings so define-key can target them)
        for (name, parent) in state.keymap_defs.drain(..) {
            if !editor.keymaps.contains_key(&name) {
                debug!(keymap = %name, parent = %parent, "creating scheme keymap");
                editor
                    .keymaps
                    .insert(name.clone(), mae_core::Keymap::with_parent(&name, &parent));
            }
        }

        // Apply context routing (buffer kind / language -> context keymap).
        for (sel_type, sel_value, keymap) in state.context_bindings.drain(..) {
            if let Err(e) = editor
                .keymap_registry
                .apply_binding(&sel_type, &sel_value, &keymap)
            {
                warn!(
                    selector_type = %sel_type,
                    selector_value = %sel_value,
                    keymap = %keymap,
                    "ignoring bind-context-keymap: {e}"
                );
            }
        }
    }

    /// Apply keymap bindings queued via `define-key`. Returns the count for
    /// the summary log at the end of `apply_to_editor`.
    fn apply_keymap_bindings(state: &mut SharedState, editor: &mut Editor) -> usize {
        // Apply keymap bindings
        let binding_count = state.keymap_bindings.len();
        for (map_name, key_str, cmd_name) in state.keymap_bindings.drain(..) {
            if let Some(keymap) = editor.keymaps.get_mut(&map_name) {
                let seq = parse_key_seq_spaced(&key_str);
                if seq.is_empty() {
                    warn!(keymap = %map_name, key = %key_str, command = %cmd_name,
                          "scheme keybinding produced empty key sequence, skipping");
                } else {
                    let prev = keymap.bind(seq, &cmd_name);
                    if let Some(ref prev_cmd) = prev {
                        if prev_cmd != &cmd_name {
                            warn!(keymap = %map_name, key = %key_str, command = %cmd_name,
                                   previous = %prev_cmd, "keybinding conflict: overwriting");
                            editor.message_log.push(
                                mae_core::MessageLevel::Warn,
                                "keybinding",
                                format!(
                                    "Key conflict in '{}': {} was '{}', now '{}' (module load order)",
                                    map_name, key_str, prev_cmd, cmd_name
                                ),
                            );
                        }
                    } else {
                        debug!(keymap = %map_name, key = %key_str, command = %cmd_name,
                               "applying scheme keybinding");
                    }
                }
            } else {
                warn!(keymap = %map_name, key = %key_str, command = %cmd_name, "scheme keybinding targets unknown keymap");
            }
        }

        binding_count
    }

    /// Register Scheme-defined commands. Returns the count for the summary
    /// log at the end of `apply_to_editor`.
    fn apply_command_defs(state: &mut SharedState, editor: &mut Editor) -> usize {
        // Register Scheme-defined commands
        let cmd_count = state.command_defs.len();
        for (name, doc, scheme_fn) in state.command_defs.drain(..) {
            debug!(command = %name, scheme_fn = %scheme_fn, "registering scheme command");
            let overwrote = editor.commands.register_scheme(&name, &doc, &scheme_fn);
            if overwrote {
                editor.message_log.push(
                    mae_core::MessageLevel::Warn,
                    "command",
                    format!(
                        "Module overrides builtin command '{}' with Scheme function '{}'",
                        name, scheme_fn
                    ),
                );
            }
        }

        cmd_count
    }

    /// Register autoload commands + dynamic options, and process command/
    /// option unregistration (module unload).
    fn apply_autoload_dynopts_unregisters(state: &mut SharedState, editor: &mut Editor) {
        // Register autoload commands
        for (cmd_name, feature, doc) in state.pending_autoloads.drain(..) {
            debug!(command = %cmd_name, feature = %feature, "registering autoload command");
            editor.commands.register_autoload(&cmd_name, &doc, &feature);
        }

        // Register dynamic options from (define-option!)
        for (name, kind_str, default, doc) in state.pending_dynamic_options.drain(..) {
            let kind = match kind_str.as_str() {
                "bool" | "boolean" => mae_core::options::OptionKind::Bool,
                "int" | "integer" => mae_core::options::OptionKind::Int,
                "string" => mae_core::options::OptionKind::String,
                other => {
                    warn!(name = %name, kind = %other, "define-option! unknown kind, defaulting to string");
                    mae_core::options::OptionKind::String
                }
            };
            editor
                .option_registry
                .register_dynamic(name.clone(), vec![], doc, kind, default, None);
            debug!(option = %name, "registered dynamic option from module");
        }

        // Unregister commands (for module unload)
        for name in state.pending_command_unregisters.drain(..) {
            if editor.commands.unregister(&name) {
                debug!(command = %name, "unregistered command");
            }
        }

        // Unregister options (for module unload)
        for name in state.pending_option_unregisters.drain(..) {
            if editor.option_registry.unregister(&name) {
                debug!(option = %name, "unregistered option");
            }
        }
    }

    /// Apply hook add/remove registrations.
    fn apply_hooks(state: &mut SharedState, editor: &mut Editor) {
        // Apply hook registrations
        for (hook, fn_name) in state.pending_hook_adds.drain(..) {
            editor.hooks.add(&hook, &fn_name);
            debug!(hook = %hook, fn_name = %fn_name, "hook registered");
        }
        for (hook, fn_name) in state.pending_hook_removes.drain(..) {
            if editor.hooks.remove(&hook, &fn_name) {
                debug!(hook = %hook, fn_name = %fn_name, "hook removed");
            }
        }
    }

    /// Apply display-rule overrides and replaceable-kind changes.
    fn apply_display_policy(state: &mut SharedState, editor: &mut Editor) {
        // Apply display-rule overrides from (set-display-rule!)
        for (kind_str, action_str) in state.pending_display_rules.drain(..) {
            use mae_core::display_policy::{parse_action, parse_buffer_kind};
            match (parse_buffer_kind(&kind_str), parse_action(&action_str)) {
                (Some(kind), Some(action)) => {
                    editor.display_policy.set_override(kind, action);
                    debug!(kind = %kind_str, action = %action_str, "display rule override applied");
                }
                _ => {
                    warn!(kind = %kind_str, action = %action_str, "invalid set-display-rule! args");
                    editor.set_status(format!(
                        "Invalid display rule: kind='{}', action='{}'",
                        kind_str, action_str
                    ));
                }
            }
        }

        // Apply replaceable-kind changes from (set-buffer-kind-replaceable!)
        for (kind_str, enable) in state.pending_replaceable_kinds.drain(..) {
            use mae_core::display_policy::parse_buffer_kind;
            match parse_buffer_kind(&kind_str) {
                Some(kind) => {
                    if enable {
                        if !editor.replaceable_kinds.contains(&kind) {
                            editor.replaceable_kinds.push(kind);
                        }
                    } else {
                        editor.replaceable_kinds.retain(|k| *k != kind);
                    }
                    debug!(kind = %kind_str, enable = %enable, "replaceable kind updated");
                }
                None => {
                    warn!(kind = %kind_str, "invalid set-buffer-kind-replaceable! arg");
                    editor.set_status(format!("Unknown buffer kind: '{}'", kind_str));
                }
            }
        }
    }

    /// Apply KB nodes, KB collaboration lifecycle actions, and typed link
    /// mutations (add/remove link, add/remove meta member).
    fn apply_kb_mutations(state: &mut SharedState, editor: &mut Editor) {
        // Apply KB nodes registered from Scheme via (define-kb-node! ID TITLE BODY)
        for (id, title, body) in state.pending_kb_nodes.drain(..) {
            let node = mae_core::KbNode::new(id.clone(), title, mae_core::KbNodeKind::Note, body)
                .with_tags(["scheme"]);
            editor.kb.primary.insert(node);
            debug!(id = %id, "kb node registered from scheme");
        }

        // Apply KB collaboration lifecycle actions from `(kb-share)` etc. — lowered
        // to the SAME CollabIntent the commands + MCP tools use.
        for action in state.pending_kb_collab_actions.drain(..) {
            editor.queue_kb_collab_action(action);
        }

        // Apply KB registration requests from `(kb-register NAME DIR)` — the
        // same `Editor::kb_register` the `:kb-register` ex-command calls.
        for (name, dir) in state.pending_kb_register_requests.drain(..) {
            editor.kb_register(&name, std::path::Path::new(&dir));
        }

        // Apply native KB graph-view intents from `(kb-graph-view-open)` etc.
        // (Part C Phase 1) — each variant maps 1:1 onto the same
        // `Editor::kb_graph_view_*` method the human keybindings + MCP tools
        // call, per CLAUDE.md principle #3 (AI/human parity).
        for intent in state.pending_graph_view_intents.drain(..) {
            match intent {
                mae_core::GraphViewIntent::Open { center, depth } => {
                    editor.kb_graph_view_open(center, depth);
                }
                mae_core::GraphViewIntent::Close => editor.kb_graph_view_close(),
                mae_core::GraphViewIntent::Refresh => editor.kb_graph_view_refresh_if_open(),
                mae_core::GraphViewIntent::SetDepth(depth) => {
                    editor.kb_graph_view_set_depth(depth);
                }
                mae_core::GraphViewIntent::Navigate(dir) => editor.kb_graph_view_navigate(dir),
                mae_core::GraphViewIntent::SelectCurrent => editor.kb_graph_view_select_current(),
                mae_core::GraphViewIntent::ZoomTo(target) => {
                    editor.kb_graph_view_zoom_to(target);
                }
                mae_core::GraphViewIntent::SetPinned { id, pinned, pos } => {
                    editor.kb_graph_view_set_pinned(&id, pinned, pos);
                }
                mae_core::GraphViewIntent::ToggleOverlay => {
                    editor.kb_graph_view_toggle_overlay();
                }
            }
        }

        // Apply KB-link hover preview intents from `(kb-preview-show)` /
        // `(kb-preview-dismiss)` (Part D) — same 1:1 mapping onto
        // `Editor::kb_preview_*` as the graph-view intents above.
        for intent in state.pending_kb_preview_intents.drain(..) {
            match intent {
                mae_core::KbPreviewIntent::Show(id) => editor.kb_preview_show(&id),
                mae_core::KbPreviewIntent::Dismiss => editor.kb_preview_dismiss(),
            }
        }

        // Apply `(kb-export-subgraph-html ...)` requests — the SAME
        // `mae_ai::execute_kb_export_subgraph_html` function the
        // `kb_export_subgraph_html` MCP tool and `:kb-export-html`
        // colon-command call, per CLAUDE.md principle #3 (AI/human parity).
        for args in state.pending_kb_export_requests.drain(..) {
            // `requester_provider: None` -- this Scheme-eval bridge has no
            // AI-provider tracking (unlike the MCP tool call path, which
            // threads the real requester through). `None` is the safe
            // default: `filter_residency_exempt_by` only skips its
            // guidance_ids residency filter for a CONFIRMED local
            // provider, so an unknown caller here still gets filtered,
            // never bypassed.
            match mae_ai::execute_kb_export_subgraph_html(editor, &args, None) {
                Ok(msg) => editor.set_status(msg),
                Err(e) => editor.set_status(format!("kb-export-subgraph-html error: {e}")),
            }
        }

        // Apply KB node CRUD from `(kb-create)`/`(kb-update)`/`(kb-delete)` —
        // the SAME `Editor::kb_*_node` methods `execute_kb_create`/`_update`/
        // `_delete` call for the AI, so seed protection, KB write policy
        // (ADR-048 residency, epoch fencing) and federated-instance routing
        // are decided in exactly one place (CLAUDE.md principles #3 + #15).
        for op in state.pending_kb_node_ops.drain(..) {
            let (label, result) = apply_kb_node_op(editor, op);
            match result {
                Ok(()) => debug!(op = %label, "kb node op applied from scheme"),
                Err(e) => {
                    warn!(op = %label, "kb node op error: {}", e);
                    editor.set_status(format!("{label}: {e}"));
                }
            }
        }

        // Typed link additions from (kb-add-link! SRC DST REL_TYPE [KB]): the same
        // text-is-truth path as the kb_add_link MCP tool, so a named KB is honoured
        // and the edge is derived from `SRC`'s body rather than written to the store.
        for (src, dst, rel_type, kb) in state.pending_kb_links.drain(..) {
            match editor.kb_add_link_target(kb.as_deref(), &src, &dst, &rel_type, 1.0) {
                Ok(()) => {
                    debug!(src = %src, dst = %dst, rel = %rel_type, "typed link added from scheme")
                }
                Err(e) => {
                    warn!(src = %src, dst = %dst, rel = %rel_type, "kb-add-link! error: {}", e);
                    editor.set_status(format!("kb-add-link! {src}: {e}"));
                }
            }
        }
        if let Some(ref store) = editor.kb.store {
            for (src, dst) in state.pending_kb_link_removals.drain(..) {
                if let Err(e) = store.remove_link(&src, &dst) {
                    warn!(src = %src, dst = %dst, "kb-remove-link! error: {}", e);
                } else {
                    debug!(src = %src, dst = %dst, "link removed from scheme");
                }
            }
            for (meta_id, member_id, role) in state.pending_kb_meta_adds.drain(..) {
                if let Err(e) = store.add_meta_member(&meta_id, &member_id, 0, &role) {
                    warn!(meta = %meta_id, member = %member_id, "kb-add-meta-member! error: {}", e);
                } else {
                    debug!(meta = %meta_id, member = %member_id, role = %role, "meta member added from scheme");
                }
            }
            for (meta_id, member_id) in state.pending_kb_meta_removes.drain(..) {
                if let Err(e) = store.remove_meta_member(&meta_id, &member_id) {
                    warn!(meta = %meta_id, member = %member_id, "kb-remove-meta-member! error: {}", e);
                } else {
                    debug!(meta = %meta_id, member = %member_id, "meta member removed from scheme");
                }
            }
        } else {
            // No store — just drain to avoid accumulating
            state.pending_kb_link_removals.clear();
            state.pending_kb_meta_adds.clear();
            state.pending_kb_meta_removes.clear();
        }
    }

    /// Apply editor options (via the OptionRegistry), status message, and
    /// theme change requests.
    fn apply_options_status_theme(state: &mut SharedState, editor: &mut Editor) {
        // Apply editor options via the OptionRegistry (single source of truth)
        for (key, value) in state.pending_options.drain(..) {
            match editor.set_option(&key, &value) {
                Ok(_) => {}
                Err(e) => {
                    warn!(key = key.as_str(), "set-option! error: {}", e);
                    editor.set_status(e);
                }
            }
        }

        // Apply `(set-option-save! KEY VALUE)` — set THEN persist, the same
        // order and the same two `Editor` methods `:set-save` and the
        // `set_option` MCP tool's `persist` flag use. A failed set must not
        // be followed by a persist: writing a value into `init.scm` that the
        // registry just rejected would make the next startup fail too.
        for (key, value) in state.pending_option_saves.drain(..) {
            match editor.set_option(&key, &value) {
                Ok(_) => match editor.save_option_to_init(&key) {
                    Ok(msg) => editor.set_status(msg),
                    Err(e) => {
                        warn!(key = key.as_str(), "set-option-save! persist error: {}", e);
                        editor.set_status(format!("set-option-save! {key}: {e}"));
                    }
                },
                Err(e) => {
                    warn!(key = key.as_str(), "set-option-save! error: {}", e);
                    editor.set_status(format!("set-option-save! {key}: {e}"));
                }
            }
        }

        // Apply status message
        if let Some(msg) = state.status_message.take() {
            editor.set_status(msg);
        }

        // Apply theme change
        if let Some(theme_name) = state.theme_request.take() {
            info!(theme = %theme_name, "applying scheme theme request");
            editor.set_theme_by_name(&theme_name);
        }
    }

    /// Live editing primitives: buffer-insert, cursor-goto/goto-char,
    /// open-file.
    fn apply_live_editing(state: &mut SharedState, editor: &mut Editor) {
        // --- Live editing primitives ---

        // (buffer-insert TEXT)
        if let Some(text) = state.pending_insert.take() {
            let idx = editor.active_buffer_idx();
            let win = editor.window_mgr.focused_window();
            let offset = editor.buffers[idx].char_offset_at(win.cursor_row, win.cursor_col);
            editor.buffers[idx].insert_text_at(offset, &text);
            // Advance cursor past inserted text.
            let end = offset + text.chars().count();
            let rope = editor.buffers[idx].rope();
            let new_row = rope.char_to_line(end.min(rope.len_chars()));
            // ADR-087 Rule 4: char offset -> BYTE column, via the one helper.
            let new_col = editor.buffers[idx].byte_col_of_char_offset(new_row, end);
            let win = editor.window_mgr.focused_window_mut();
            win.cursor_row = new_row;
            win.cursor_col = new_col;
            editor.fire_hook("after-insert");
        }

        // (cursor-goto ROW COL) or (goto-char OFFSET)
        if let Some((row, col)) = state.pending_cursor.take() {
            let idx = editor.active_buffer_idx();
            let win = editor.window_mgr.focused_window_mut();
            if row == usize::MAX {
                // goto-char mode: col holds the char offset
                let offset = col.min(editor.buffers[idx].rope().len_chars());
                let rope = editor.buffers[idx].rope();
                let new_row = rope.char_to_line(offset);
                let line_start_byte = rope.line_to_byte(new_row);
                win.cursor_row = new_row;
                win.cursor_col = rope.char_to_byte(offset).saturating_sub(line_start_byte);
            } else {
                // (cursor-goto ROW COL): COL is a CHARACTER column on the
                // Scheme surface (see `*cursor-col*` in state_sync_inject.rs).
                win.cursor_row = row;
                win.cursor_col = editor.buffers[idx].char_col_to_byte_col(row, col);
            }
            win.clamp_cursor(&editor.buffers[idx]);
        }

        // (open-file PATH)
        if let Some(path) = state.pending_open_file.take() {
            editor.open_file(&path);
        }
    }

    /// Round 2 buffer editing primitives: delete-range, replace-range,
    /// create-buffer, kill-buffer-by-name.
    fn apply_round2_buffer_editing(state: &mut SharedState, editor: &mut Editor) {
        // --- Round 2: buffer editing primitives ---

        // (buffer-delete-range START END)
        if let Some((start, end)) = state.pending_delete_range.take() {
            let idx = editor.active_buffer_idx();
            let len = editor.buffers[idx].rope().len_chars();
            let start = start.min(len);
            let end = end.min(len);
            if start < end {
                editor.buffers[idx].delete_range(start, end);
                editor.fire_hook("after-delete");
            }
        }

        // (buffer-replace-range START END TEXT)
        if let Some((start, end, text)) = state.pending_replace_range.take() {
            let idx = editor.active_buffer_idx();
            let len = editor.buffers[idx].rope().len_chars();
            let start = start.min(len);
            let end = end.min(len);
            if start <= end {
                if start < end {
                    editor.buffers[idx].delete_range(start, end);
                }
                editor.buffers[idx].insert_text_at(start, &text);
            }
        }

        // (create-buffer NAME)
        if let Some(name) = state.pending_create_buffer.take() {
            let mut buf = mae_core::Buffer::new();
            buf.name = name;
            editor.buffers.push(buf);
            let new_idx = editor.buffers.len() - 1;
            editor.display_buffer(new_idx);
        }

        // (kill-buffer-by-name NAME)
        if let Some(name) = state.pending_kill_buffer.take() {
            if let Some(idx) = editor.buffers.iter().position(|b| b.name == name) {
                if editor.buffers.len() > 1 {
                    editor.buffers.remove(idx);
                    editor.notify_buffer_removed(idx);
                    for w in editor.window_mgr.iter_windows_mut() {
                        if w.buffer_idx == idx {
                            w.buffer_idx = 0;
                        } else if w.buffer_idx > idx {
                            w.buffer_idx -= 1;
                        }
                    }
                }
            }
        }
    }

    /// Advice registrations/removals, then buffer-undo / buffer-redo /
    /// buffer-undo-boundary.
    fn apply_advice_and_undo(state: &mut SharedState, editor: &mut Editor) {
        // Apply advice registrations
        for (command, kind_str, fn_name) in state.pending_advice_adds.drain(..) {
            let kind = match kind_str.as_str() {
                ":before" | "before" => mae_core::hooks::AdviceKind::Before,
                ":after" | "after" => mae_core::hooks::AdviceKind::After,
                other => {
                    warn!(kind = %other, "advice-add! unknown kind, defaulting to :before");
                    mae_core::hooks::AdviceKind::Before
                }
            };
            editor.hooks.add_advice(&command, kind, &fn_name);
            debug!(command = %command, kind = %kind_str, fn_name = %fn_name, "advice registered");
        }

        // Apply advice removals
        for (command, fn_name) in state.pending_advice_removes.drain(..) {
            editor.hooks.remove_advice(&command, &fn_name);
            debug!(command = %command, fn_name = %fn_name, "advice removed");
        }

        // (buffer-undo)
        if state.pending_undo {
            state.pending_undo = false;
            let idx = editor.active_buffer_idx();
            let win = editor.window_mgr.focused_window_mut();
            editor.buffers[idx].undo(win);
        }

        // (buffer-redo)
        if state.pending_redo {
            state.pending_redo = false;
            let idx = editor.active_buffer_idx();
            let win = editor.window_mgr.focused_window_mut();
            editor.buffers[idx].redo(win);
        }

        // (buffer-undo-boundary)
        if state.pending_undo_boundary {
            state.pending_undo_boundary = false;
            let idx = editor.active_buffer_idx();
            editor.buffers[idx].sync_undo_boundary();
        }
    }

    /// CRDT/sync operations: enable/disable-sync, load-sync-state, apply
    /// sync updates, encode-state-vector, compute-diff, reconcile-to,
    /// switch-to-buffer.
    fn apply_crdt_sync(state: &mut SharedState, editor: &mut Editor) {
        // --- CRDT/sync operations ---

        // (buffer-enable-sync CLIENT-ID)
        if let Some(client_id) = state.pending_enable_sync.take() {
            let idx = editor.active_buffer_idx();
            editor.buffers[idx].enable_sync(client_id);
            debug!(client_id = client_id, "sync enabled on active buffer");
        }

        // (buffer-disable-sync)
        if state.pending_disable_sync {
            state.pending_disable_sync = false;
            let idx = editor.active_buffer_idx();
            editor.buffers[idx].disable_sync();
            debug!("sync disabled on active buffer");
        }

        // (buffer-load-sync-state STATE-BYTES CLIENT-ID)
        if let Some((state_bytes, client_id)) = state.pending_load_sync_state.take() {
            let idx = editor.active_buffer_idx();
            match editor.buffers[idx].load_sync_state(&state_bytes, client_id) {
                Ok(()) => debug!(client_id = client_id, "sync state loaded on active buffer"),
                Err(e) => warn!(error = %e, "failed to load sync state"),
            }
        }

        // (buffer-drain-updates) — now handled by capture_pending_sync_updates(),
        // which must run before drain_and_broadcast in the test runner.

        // (buffer-apply-update BUFFER-NAME UPDATE-BYTES)
        let sync_applies: Vec<(String, Vec<u8>)> = std::mem::take(&mut state.pending_sync_applies);
        for (buf_name, update_bytes) in sync_applies {
            if let Some(idx) = editor.buffers.iter().position(|b| b.name == buf_name) {
                // Adjust cursor positions for every window viewing this
                // buffer, matching the collab-bridge remote-update path — this
                // test-harness apply path used to do no cursor adjustment at
                // all (buffer.rs's shared method makes that correctness free).
                let window_cursors: Vec<(mae_core::WindowId, usize)> = editor
                    .window_mgr
                    .iter_windows()
                    .filter(|w| w.buffer_idx == idx)
                    .map(|w| {
                        (
                            w.id,
                            editor.buffers[idx].char_offset_at(w.cursor_row, w.cursor_col),
                        )
                    })
                    .collect();
                let old_offsets: Vec<usize> = window_cursors.iter().map(|(_, o)| *o).collect();

                match editor.buffers[idx]
                    .apply_sync_update_with_cursors(&update_bytes, &old_offsets)
                {
                    Ok(adjusted_offsets) => {
                        for ((win_id, _), adjusted) in window_cursors.iter().zip(adjusted_offsets) {
                            if let Some(win) = editor.window_mgr.window_mut(*win_id) {
                                let (row, col) = editor.buffers[idx].row_col_from_offset(adjusted);
                                win.cursor_row = row;
                                win.cursor_col = col;
                                win.clamp_cursor(&editor.buffers[idx]);
                            }
                        }
                        debug!(buffer = %buf_name, "sync update applied");
                    }
                    Err(e) => warn!(buffer = %buf_name, error = %e, "failed to apply sync update"),
                }
            } else {
                warn!(buffer = %buf_name, "buffer not found for sync update");
            }
        }

        // (buffer-encode-state-vector) — encode active buffer's state vector.
        if state.pending_encode_state_vector {
            state.pending_encode_state_vector = false;
            let idx = editor.active_buffer_idx();
            if let Some(ref sync) = editor.buffers[idx].sync_doc {
                use base64::Engine as _;
                let sv = sync.state_vector();
                state.encoded_state_vector =
                    Some(base64::engine::general_purpose::STANDARD.encode(&sv));
            } else {
                state.encoded_state_vector = None;
            }
        }

        // (buffer-compute-diff SV-BASE64) — compute diff from remote state vector.
        if let Some(sv_b64) = state.pending_compute_diff.take() {
            use base64::Engine as _;
            use mae_sync::yrs::updates::decoder::Decode;
            use mae_sync::yrs::{ReadTxn, Transact};
            let idx = editor.active_buffer_idx();
            if let Some(ref sync) = editor.buffers[idx].sync_doc {
                match base64::engine::general_purpose::STANDARD.decode(&sv_b64) {
                    Ok(sv_bytes) => {
                        let txn = sync.doc().transact();
                        match mae_sync::yrs::StateVector::decode_v1(&sv_bytes) {
                            Ok(sv) => {
                                let diff = txn.encode_state_as_update_v1(&sv);
                                state.computed_diff =
                                    Some(base64::engine::general_purpose::STANDARD.encode(&diff));
                            }
                            Err(e) => {
                                warn!(error = %e, "failed to decode state vector");
                                state.computed_diff = None;
                            }
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "failed to base64-decode state vector");
                        state.computed_diff = None;
                    }
                }
            } else {
                state.computed_diff = None;
            }
        }

        // (buffer-reconcile-to TEXT) — reconcile sync doc to target text.
        if let Some(target) = state.pending_reconcile_to.take() {
            use base64::Engine as _;
            let idx = editor.active_buffer_idx();
            let has_sync = editor.buffers[idx].sync_doc.is_some();
            if has_sync {
                let update = editor.buffers[idx]
                    .sync_doc
                    .as_mut()
                    .unwrap()
                    .reconcile_to(&target);
                if update.is_empty() {
                    state.reconcile_result = Some(String::new());
                } else {
                    state.reconcile_result =
                        Some(base64::engine::general_purpose::STANDARD.encode(&update));
                }
                // Rebuild the buffer rope from the sync doc.
                editor.buffers[idx].rebuild_rope_from_sync();
            } else {
                state.reconcile_result = None;
            }
        }

        // (switch-to-buffer IDX)
        if let Some(idx) = state.pending_switch_buffer.take() {
            if idx < editor.buffers.len() {
                let prev = editor.active_buffer_idx();
                editor.vi.alternate_buffer_idx = Some(prev);
                editor.display_buffer(idx);
            }
        }
    }
}

/// Drain the KB cutover lifecycle queue (ADR-110).
///
/// A helper rather than an inline loop because its caller is far over the
/// per-function ceiling already, and a new inline block would push it further.
impl SchemeRuntime {
    fn apply_kb_lifecycle(state: &mut SharedState, editor: &mut Editor) {
        for (op, kb) in state.pending_kb_lifecycle.drain(..) {
            use mae_kb::federation::IngestPolicy;
            let outcome = match op.as_str() {
                "detach" => editor.kb_set_ingest_policy(&kb, IngestPolicy::StoreIsTruth),
                "attach" => editor.kb_set_ingest_policy(&kb, IngestPolicy::FromOrgDir),
                "new" => editor.kb_new(&kb),
                "retire-plan" => editor.kb_retire_plan(&kb).map(|p| p.describe()),
                "retire-confirm" => editor.kb_retire_archive(&kb),
                _ => continue,
            };
            match outcome {
                Ok(msg) | Err(msg) => editor.set_status(msg),
            }
        }
    }
}

/// One queued Scheme KB node op, applied through the same `Editor` methods the
/// MCP tools use; the op's label for logging and its result.
fn apply_kb_node_op(
    editor: &mut mae_core::Editor,
    op: crate::runtime::kb_crud::KbNodeOp,
) -> (String, Result<(), String>) {
    match op {
        crate::runtime::kb_crud::KbNodeOp::Create {
            id,
            title,
            body,
            kind,
            kb,
        } => {
            let kind = mae_core::KbNodeKind::from_str_lossy(&kind);
            let r = editor.kb_create_node_target(kb.as_deref(), &id, &title, &body, kind);
            (format!("kb-create {id}"), r)
        }
        crate::runtime::kb_crud::KbNodeOp::Update {
            id,
            title,
            body,
            tags,
            kb,
        } => {
            let r = editor.kb_update_node_target(
                kb.as_deref(),
                &id,
                title.as_deref(),
                body.as_deref(),
                tags,
            );
            (format!("kb-update {id}"), r)
        }
        crate::runtime::kb_crud::KbNodeOp::Delete { id, kb } => {
            let r = editor.kb_delete_node_target(kb.as_deref(), &id);
            (format!("kb-delete {id}"), r)
        }
        crate::runtime::kb_crud::KbNodeOp::SetSource { id, text, kb } => {
            let r = write_type_note(editor, kb.as_deref(), &id, &text);
            (format!("define-kb-type {id}"), r)
        }
        crate::runtime::kb_crud::KbNodeOp::SetRole { id, role, kb } => {
            // `kb_set_role_target` reports its outcome on the status line itself.
            let r = editor
                .kb_set_role_target(kb.as_deref(), &id, &role)
                .map(|_| ());
            (format!("kb-set-role {id}"), r)
        }
        crate::runtime::kb_crud::KbNodeOp::SetProperty { id, key, value, kb } => {
            let r = editor
                .kb_set_property_target(kb.as_deref(), &id, &key, value.as_deref())
                .map(|_| ());
            (format!("kb-set-node-property! {id}"), r)
        }
    }
}

/// `define-kb-type`'s write, judged when it is applied: a note that exists and
/// holds prose or lines a type note does not keep is refused, not rewritten
/// (ADR-121 D2). Read from the editor here, in the tick that writes, so the
/// check and the write see one note.
fn write_type_note(
    editor: &mut mae_core::Editor,
    kb: Option<&str>,
    id: &str,
    text: &str,
) -> Result<(), String> {
    if let Some(old) = editor.kb_resolve_node(id) {
        if !mae_kbtypes::tree::rewrite_keeps_text(&mae_kb::export::node_to_org(&old)) {
            return Err(format!(
                "'{id}' holds prose or lines a type note does not keep; edit the note itself, \
                 since rewriting it from its declarations would lose them"
            ));
        }
    }
    editor.kb_write_node_source(kb, id, text).map(|_| ())
}
