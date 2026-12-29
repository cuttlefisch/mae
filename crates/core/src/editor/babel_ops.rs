//! Babel and export operations on the Editor.

use std::path::PathBuf;

use super::Editor;
use crate::babel::{self, execute::BabelExecutor, results, tangle};
use crate::export::{self, document::Exported, html::to_html_page, markdown::to_markdown};

impl Editor {
    /// Build a babel executor seeded from the editor's babel options: the
    /// persistent sessions, timeout, and the configurable compiler binaries /
    /// C++ standard for compiled blocks (principle #8 — no hardcoded `c++`/`cc`).
    fn new_babel_executor(&mut self) -> BabelExecutor {
        let mut executor = BabelExecutor {
            sessions: std::mem::take(&mut self.babel_sessions),
            timeout_secs: self.babel_timeout,
            ..BabelExecutor::default()
        };
        executor.compiled.cxx = self.babel_cxx_compiler.clone();
        executor.compiled.cc = self.babel_c_compiler.clone();
        executor.compiled.cxx_std = self.babel_cxx_std.clone();
        executor.shell_env_enabled = self.babel_inherit_shell_env;
        // `sessions` is REUSED (persistent across calls, per :session
        // semantics), not freshly constructed — its shell_env_enabled must
        // be re-applied here too, not just at SessionManager::default()
        // time, so a live `:set babel_inherit_shell_env` takes effect for
        // sessions created afterward even on an already-existing manager.
        executor.sessions.shell_env_enabled = self.babel_inherit_shell_env;
        executor
    }

    /// Execute the source block at the cursor position.
    /// Uses AI-aware buffer/cursor targeting so the AI agent can execute
    /// blocks in a non-focused buffer via `set_ai_target`.
    ///
    /// `interactive` distinguishes the human keybinding path from the
    /// AI/MCP tool-call path (#269) — it is NOT inferred from
    /// `self.ai.target_buffer_idx`, which is a buffer-*targeting*
    /// mechanism, not an invocation-source flag (a human could trigger this
    /// interactively while an AI target happens to be set from a prior
    /// session). This matters specifically for `NeedsConfirmation`: the
    /// interactive path can open a confirm dialog and wait; the AI/MCP path
    /// has no human to answer one, so it must refuse outright instead.
    pub fn babel_execute(&mut self, interactive: bool) -> Result<String, String> {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let cursor_line = self.ai_cursor_row();

        let blocks = babel::parse_src_blocks(&source);
        let block = match babel::find_block_at_line(&blocks, cursor_line) {
            Some(b) => b.clone(),
            None => {
                let msg = "No source block at cursor".to_string();
                self.set_status(msg.clone());
                return Err(msg);
            }
        };

        // Check eval policy
        let file_path = self.buffers[buf_idx].file_path().map(PathBuf::from);
        let policy = babel::safety::effective_eval_policy(
            &block.header_args.eval,
            file_path.as_deref(),
            &self.babel_trust_paths,
            self.babel_confirm,
        );

        match policy {
            babel::safety::EffectivePolicy::Blocked => {
                let msg = "Block execution blocked by :eval never".to_string();
                self.set_status(msg.clone());
                Err(msg)
            }
            babel::safety::EffectivePolicy::NeedsConfirmation => {
                if interactive {
                    self.mini_dialog = Some(crate::command_palette::MiniDialogState::confirm(
                        format!(
                            "Execute {} block? (:eval requires confirmation)",
                            block.language
                        ),
                        crate::command_palette::MiniDialogContext::BabelConfirm {
                            buf_idx,
                            block: Box::new(block),
                        },
                    ));
                    Ok("Waiting for confirmation…".to_string())
                } else {
                    Err("Block requires human confirmation (:eval query/confirm) — \
                         not available via AI/MCP call"
                        .to_string())
                }
            }
            babel::safety::EffectivePolicy::Allow => Ok(self.babel_run_block(buf_idx, &block)),
        }
    }

    /// Run a babel block for real (post-policy-check execution: resolve
    /// vars → execute → format results → edit the buffer → status).
    /// Shared by `babel_execute`'s immediate `Allow` path and the
    /// `MiniDialogContext::BabelConfirm` apply arm once the user confirms
    /// (#269) — avoids duplicating this logic between the two trigger
    /// points. Re-reads the buffer's *current* content rather than trusting
    /// anything captured when a confirm dialog was opened, since edits may
    /// have happened in between (the same staleness tradeoff every other
    /// MiniDialog confirm-then-effect context already accepts).
    pub fn babel_run_block(&mut self, buf_idx: usize, block: &babel::SrcBlock) -> String {
        let source = self.buffers[buf_idx].rope().to_string();
        let blocks = babel::parse_src_blocks(&source);
        let file_path = self.buffers[buf_idx].file_path().map(PathBuf::from);
        let resolved_vars = babel::vars::resolve_vars(block, &blocks, &source);

        let buf_dir = file_path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or_else(|| std::path::Path::new("."));

        let mut executor = self.new_babel_executor();
        let result = executor.execute_block(block, buf_dir, &resolved_vars);
        self.babel_sessions = executor.sessions;

        let output_text = match &result {
            babel::execute::ExecResult::Output(s) => s.clone(),
            babel::execute::ExecResult::Value(s) => s.clone(),
            babel::execute::ExecResult::File(p) => format!("[[file:{}]]", p.display()),
            babel::execute::ExecResult::PendingSchemeEval(code) => {
                self.pending_scheme_eval.push(code.clone());
                let msg = "Scheme block queued for evaluation".to_string();
                self.set_status(msg.clone());
                return msg;
            }
            babel::execute::ExecResult::PendingDatalogQuery(query) => {
                self.dispatch_kb_raw_query(query);
                return self.status_msg.clone();
            }
            babel::execute::ExecResult::Error(e) => {
                let msg = format!("Babel error: {}", e);
                self.set_status(msg.clone());
                return msg;
            }
        };

        let formatted = results::format_results(&output_text, &block.header_args.results);
        let (del_start, del_end, insert_text) = results::compute_results_edit(
            &source,
            block.line_range.1,
            block.name.as_deref(),
            &formatted,
        );

        // Apply edit atomically
        let buf = &mut self.buffers[buf_idx];
        buf.begin_undo_group();
        if del_start < del_end {
            buf.delete_range(del_start, del_end);
        }
        buf.insert_text_at(del_start, &insert_text);
        buf.end_undo_group();

        // Post-insertion fixups
        self.clamp_all_cursors();
        self.mark_full_redraw();
        let msg = format!("Executed {} block", block.language);
        self.set_status(msg.clone());
        msg
    }

    /// Execute all source blocks in the current buffer.
    /// Uses AI-aware buffer targeting.
    ///
    /// @ai-caution: [security] Every block MUST clear
    /// `babel::safety::effective_eval_policy`, exactly as the single-block
    /// `babel_execute` does. Testing only `header_args.eval == Never` (as this
    /// did before audit #596.1) silently ignored the two gates that actually
    /// protect a *file you did not write*: `:eval query` blocks, and `:eval yes`
    /// blocks in a file outside `babel_trust_paths` while `babel_confirm` is on.
    /// "Execute all" is precisely the operation a hostile org file wants you to
    /// run, so it must be the *stricter* path, never the looser one. Blocks that
    /// need a human answer are skipped and counted rather than executed — one
    /// command cannot open N sequential confirm dialogs.
    pub fn babel_execute_all(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let blocks = babel::parse_src_blocks(&source);

        if blocks.is_empty() {
            self.set_status("No source blocks in buffer");
            return;
        }

        let count = blocks.len();
        let mut executed = 0usize;
        let mut blocked = 0usize;
        let mut needs_confirm = 0usize;
        // Execute blocks in reverse order to preserve line offsets
        for i in (0..count).rev() {
            // Re-read source after each edit
            let current_source = self.buffers[buf_idx].rope().to_string();
            let current_blocks = babel::parse_src_blocks(&current_source);
            if i >= current_blocks.len() {
                continue;
            }
            let block = &current_blocks[i];

            let file_path = self.buffers[buf_idx].file_path().map(PathBuf::from);
            match babel::safety::effective_eval_policy(
                &block.header_args.eval,
                file_path.as_deref(),
                &self.babel_trust_paths,
                self.babel_confirm,
            ) {
                babel::safety::EffectivePolicy::Allow => {}
                babel::safety::EffectivePolicy::Blocked => {
                    blocked += 1;
                    continue;
                }
                babel::safety::EffectivePolicy::NeedsConfirmation => {
                    needs_confirm += 1;
                    continue;
                }
            }

            let buf_dir = file_path
                .as_ref()
                .and_then(|p| p.parent())
                .unwrap_or_else(|| std::path::Path::new("."));

            let resolved_vars = babel::vars::resolve_vars(block, &current_blocks, &current_source);
            let mut executor = self.new_babel_executor();

            let result = executor.execute_block(block, buf_dir, &resolved_vars);
            self.babel_sessions = executor.sessions;
            let output_text = match &result {
                babel::execute::ExecResult::Output(s) => s.clone(),
                babel::execute::ExecResult::Value(s) => s.clone(),
                babel::execute::ExecResult::File(p) => format!("[[file:{}]]", p.display()),
                babel::execute::ExecResult::PendingSchemeEval(_)
                | babel::execute::ExecResult::PendingDatalogQuery(_)
                | babel::execute::ExecResult::Error(_) => continue,
            };

            let formatted = results::format_results(&output_text, &block.header_args.results);
            let (del_start, del_end, insert_text) = results::compute_results_edit(
                &current_source,
                block.line_range.1,
                block.name.as_deref(),
                &formatted,
            );

            let buf = &mut self.buffers[buf_idx];
            buf.begin_undo_group();
            if del_start < del_end {
                buf.delete_range(del_start, del_end);
            }
            buf.insert_text_at(del_start, &insert_text);
            buf.end_undo_group();
            executed += 1;
        }

        self.clamp_all_cursors();
        self.mark_full_redraw();
        // Report what actually ran, not the block count (ADR-086: a skipped
        // block must not be indistinguishable from an executed one).
        let mut msg = format!("Executed {executed} of {count} block(s)");
        if blocked > 0 {
            msg.push_str(&format!("; {blocked} blocked by :eval never"));
        }
        if needs_confirm > 0 {
            msg.push_str(&format!(
                "; {needs_confirm} need confirmation (run babel-execute on each, \
                 or add this file to babel-trust-paths)"
            ));
        }
        self.set_status(msg);
    }

    /// Tangle all source blocks in the current buffer.
    /// Uses AI-aware buffer targeting.
    pub fn babel_tangle(&mut self) -> String {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();

        let file_path = self.buffers[buf_idx].file_path().map(PathBuf::from);
        let base_dir = file_path
            .as_ref()
            .and_then(|p| p.parent())
            .unwrap_or_else(|| std::path::Path::new("."));
        let base_name = file_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("untitled");

        let outputs = tangle::tangle_buffer(&source, base_dir, base_name);
        if outputs.is_empty() {
            let msg = "No blocks with :tangle directive".to_string();
            self.set_status(msg.clone());
            return msg;
        }

        // Every target is a write this command was asked for, so a tangle run
        // inside an AI dispatch is held to the same rule as a save (#969). A
        // `:tangle` header names any path, `.mae/init.scm` included: the
        // `create_file` escalation in one block. All or nothing: one refused
        // target and no file is written. A human tangling their own literate
        // config is unaffected.
        for out in &outputs {
            if let Err(e) = self.refuse_untrusted_write(&out.path, super::WriteOrigin::Command) {
                self.set_status(e.clone());
                return e;
            }
        }
        let results = tangle::write_tangle_outputs(&outputs, true);
        let mut success_count = 0;
        let mut errors = Vec::new();
        for result in results {
            match result {
                Ok(_) => success_count += 1,
                Err(e) => errors.push(e),
            }
        }

        let msg = if errors.is_empty() {
            format!("Tangled {} file(s)", success_count)
        } else {
            format!(
                "Tangled {} file(s), {} error(s): {}",
                success_count,
                errors.len(),
                errors[0]
            )
        };
        self.set_status(msg.clone());
        msg
    }

    /// Kill all babel session processes.
    pub fn babel_kill_sessions(&mut self) {
        let count = self.babel_sessions.len();
        self.babel_sessions.kill_all();
        if count > 0 {
            self.set_status(format!("Killed {} babel session(s)", count));
        } else {
            self.set_status("No active babel sessions");
        }
    }

    /// Open a source block in a dedicated edit buffer with proper language mode.
    /// Emacs equivalent: `C-c '` / `org-edit-special`. MAE uses `SPC m '`.
    pub fn babel_edit_special(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let cursor_line = self.ai_cursor_row();

        let blocks = babel::parse_src_blocks(&source);
        let block = match babel::find_block_at_line(&blocks, cursor_line) {
            Some(b) => b.clone(),
            None => {
                self.set_status("No source block at cursor");
                return;
            }
        };

        let buf_name = format!(
            "*babel-edit: {} [{}]*",
            block.name.as_deref().unwrap_or("src"),
            block.language
        );

        // Check if edit buffer already exists
        if self.buffers.iter().any(|b| b.name == buf_name) {
            self.set_status("Edit buffer already open for this block");
            return;
        }

        let ctx = crate::buffer::BabelEditContext {
            source_buffer: Some(buf_idx),
            block_line_range: block.line_range,
            body_char_range: block.body_char_range,
            source_epoch: self.buffers[buf_idx].text_epoch(),
            source_generation: self.buffers[buf_idx].generation,
            header: block_header(&source, &block).to_string(),
            body: block.body.clone(),
            unique: blocks
                .iter()
                .filter(|b| {
                    block_header(&source, b) == block_header(&source, &block)
                        && b.body == block.body
                })
                .count()
                == 1,
            block_name: block.name.clone(),
            language: block.language.clone(),
        };

        let mut edit_buf = crate::Buffer::new();
        edit_buf.name = buf_name.clone();
        edit_buf.insert_text_at(0, &block.body);
        edit_buf.modified = false;
        edit_buf.babel_edit_source = Some(ctx);

        self.buffers.push(edit_buf);
        let new_idx = self.buffers.len() - 1;

        // Switch to new buffer in the focused window
        let win = self.window_mgr.focused_window_mut();
        win.buffer_idx = new_idx;
        win.cursor_row = 0;
        win.cursor_col = 0;
        win.scroll_offset = 0;

        self.mark_full_redraw();
        self.set_status(format!(
            "Editing {} block — SPC m ' to commit",
            block.language
        ));
    }

    /// Commit changes from an edit-special buffer back to the source buffer.
    /// Emacs equivalent: `C-c '` in the edit buffer. MAE uses `SPC m '`.
    pub fn babel_edit_commit(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();

        let ctx = match self.buffers[buf_idx].babel_edit_source.take() {
            Some(ctx) => ctx,
            None => {
                self.set_status("Not in a babel edit buffer");
                return;
            }
        };

        let target = match ctx
            .source_buffer
            .and_then(|i| Some((i, self.buffers.get(i)?)))
        {
            None => Err("Not committed: the source buffer no longer exists"),
            Some((_, source)) if source.text_epoch() != ctx.source_epoch => Err(
                "Not committed: the source was reloaded or replaced since this block was \
                 opened. Copy your changes, kill this buffer and open the block again",
            ),
            Some((i, source)) => babel_body_range(source, &ctx).map(|r| (i, r)).ok_or(
                "Not committed: the block changed in the source since it was opened. Copy your \
                 changes, kill this buffer and open the block again",
            ),
        };
        let (source_idx, body_range) = match target {
            Ok(t) => t,
            Err(refusal) => {
                // Kept, so the edits can be copied out of it.
                self.buffers[buf_idx].babel_edit_source = Some(ctx);
                self.set_status(refusal);
                return;
            }
        };

        // Read the edited content
        let new_body = self.buffers[buf_idx].rope().to_string();

        // Replace body in source buffer
        let src_buf = &mut self.buffers[source_idx];
        src_buf.begin_undo_group();
        if body_range.0 < body_range.1 {
            src_buf.delete_range(body_range.0, body_range.1);
        }
        src_buf.insert_text_at(body_range.0, &new_body);
        src_buf.end_undo_group();

        // Kill edit buffer and switch back to source
        self.kill_buffer_at(buf_idx);

        // Adjust source_idx if needed (kill might shift indices)
        let target_idx = if buf_idx < source_idx {
            source_idx - 1
        } else {
            source_idx
        };

        let win = self.window_mgr.focused_window_mut();
        if target_idx < self.buffers.len() {
            win.buffer_idx = target_idx;
        }

        self.clamp_all_cursors();
        self.mark_full_redraw();
        self.set_status("Committed edit back to source buffer");
    }

    /// Export current org buffer to HTML.
    pub fn org_export_html(&mut self) -> String {
        self.org_export_to("html")
    }

    /// Export current org buffer to Markdown.
    pub fn org_export_markdown(&mut self) -> String {
        self.org_export_to("markdown")
    }

    /// Export subtree at cursor: the innermost heading holding the cursor's
    /// line, as the whole document's export shows it (`mae-org` decides,
    /// ADR-112 O4). A heading the export hides (COMMENT, `:noexport:`, or one
    /// inside such a subtree) is refused, not exported.
    /// Uses AI-aware buffer/cursor targeting.
    pub fn org_export_subtree(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();
        let rope = self.buffers[buf_idx].rope();
        let source = rope.to_string();
        // Audit #596.2: the cursor's LINE decides the heading, so the offset
        // is that line's first byte (rows past the end clamp to the end).
        let row = self.ai_cursor_row().min(rope.len_lines());
        let offset = if row >= rope.len_lines() {
            rope.len_bytes()
        } else {
            rope.line_to_byte(row)
        };

        let exported = match export::document::export_subtree(&source, offset) {
            Ok(e) => e,
            Err(e) => {
                self.set_status(e.to_string());
                return;
            }
        };
        let output = to_html_page(&exported);

        let output_path = match self.export_output_path(buf_idx, "subtree.html") {
            Ok(p) => p,
            Err(msg) => {
                self.set_status(msg);
                return;
            }
        };

        let msg = match std::fs::write(&output_path, &output) {
            Ok(()) => format!(
                "Exported subtree to {}{}",
                output_path.display(),
                self.export_notes(&exported)
            ),
            Err(e) => format!("Export failed: {}", e),
        };
        self.set_status(msg);
    }

    /// What the status line should add about content the export left out
    /// that the user may have expected to see.
    fn export_notes(&self, exported: &Exported) -> String {
        let mut notes = Vec::new();
        if exported.macro_failed() {
            notes.push(
                "its macros could not be expanded as Org's export expands them, so the body \
                 is empty"
                    .to_string(),
            );
        }
        if exported.raw_html > 0 {
            notes.push(format!(
                "{} raw HTML block(s) omitted: export never emits raw HTML",
                exported.raw_html
            ));
        }
        if notes.is_empty() {
            String::new()
        } else {
            format!(" — {}", notes.join("; "))
        }
    }

    /// Where an org export writes: alongside the buffer's own file, extension
    /// swapped. Returns `Err` with a user-facing message when the buffer has no
    /// path, rather than inventing one.
    ///
    /// @ai-caution: [test-safety] Do NOT restore a fallback here. Both callers
    /// previously defaulted to a BARE RELATIVE path (`export.html` /
    /// `export-subtree.html`), which resolves against the process cwd: for a
    /// user, whatever directory MAE happened to be launched from; under `cargo
    /// test`, the crate root. That is how
    /// `commands::tests::all_builtin_commands_dispatch` wrote
    /// `crates/core/export.html` into the contributor's own checkout on every
    /// single run — the same ambient-path class as `Editor::git_root()`'s
    /// `current_dir()` fallback, and invisible to the effect sandbox because
    /// this is a plain `fs::write`, not an operation that consults it.
    /// An unsaved buffer has no natural output location, so guessing one *is*
    /// the defect; reporting that is the fix (ADR-086: say whether the
    /// postcondition holds).
    ///
    /// Both exports write through here, so it is also where an AI-originated
    /// export is held to the save rule (#969).
    fn export_output_path(&self, buf_idx: usize, ext: &str) -> Result<PathBuf, String> {
        match self.buffers[buf_idx].file_path() {
            Some(path) => {
                let out = PathBuf::from(path).with_extension(ext);
                self.refuse_untrusted_write(&out, super::WriteOrigin::Command)?;
                Ok(out)
            }
            None => Err(
                "Export needs a saved file — this buffer has no path. Save it first, \
                 then export."
                    .to_string(),
            ),
        }
    }

    /// Internal: export to a given format.
    /// Uses AI-aware buffer targeting.
    fn org_export_to(&mut self, format: &str) -> String {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let exported = export::document::export_document(&source);

        let (output, ext) = match format {
            "html" => (to_html_page(&exported), "html"),
            "markdown" | "md" => (to_markdown(&exported), "md"),
            _ => {
                let msg = format!("Unknown export format: {}", format);
                self.set_status(msg.clone());
                return msg;
            }
        };

        let output_path = match self.export_output_path(buf_idx, ext) {
            Ok(p) => p,
            Err(msg) => {
                self.set_status(msg.clone());
                return msg;
            }
        };

        let msg = match std::fs::write(&output_path, &output) {
            Ok(()) => format!(
                "Exported to {}{}",
                output_path.display(),
                self.export_notes(&exported)
            ),
            Err(e) => format!("Export failed: {}", e),
        };
        self.set_status(msg.clone());
        msg
    }

    /// Convert current Markdown buffer to Org format (in-buffer).
    /// Uses AI-aware buffer targeting.
    pub fn markdown_to_org(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let (meta, elements) = export::markdown_parser::parse_markdown_document(&source);
        let writer = export::org_writer::OrgWriter;
        let org_text = export::Exporter::export(&writer, &meta, &elements);
        self.buffers[buf_idx].replace_contents(&org_text);
        self.set_status("Converted Markdown → Org");
    }

    /// Convert the current Org buffer to Markdown, into a NEW buffer named
    /// after it. The Org buffer is never modified: the conversion goes
    /// through the export, which withholds what Org withholds (`:noexport:`
    /// and COMMENT subtrees, drawers, comments), so writing it back over the
    /// source would destroy that content. Refuses when the document's macros
    /// cannot be expanded (the export body would be empty).
    /// Uses AI-aware buffer targeting.
    pub fn org_to_markdown_buffer(&mut self) {
        let buf_idx = self.ai_active_buffer_idx();
        let source = self.buffers[buf_idx].rope().to_string();
        let exported = export::document::export_document(&source);
        if exported.macro_failed() {
            self.set_status(
                "Org → Markdown refused: the document's macros could not be expanded as Org's \
                 export expands them, so the Markdown would be empty",
            );
            return;
        }
        let md_text = to_markdown(&exported);
        let name = format!("*markdown: {}*", self.buffers[buf_idx].name);
        let md_idx = match self.find_buffer_by_name(&name) {
            Some(idx) => idx,
            None => {
                let mut buf = crate::Buffer::new();
                buf.name = name.clone();
                self.buffers.push(buf);
                self.buffers.len() - 1
            }
        };
        self.buffers[md_idx].replace_contents(&md_text);
        self.buffers[md_idx].modified = false;
        self.display_buffer_and_focus(md_idx);
        let notes = self.export_notes(&exported);
        self.set_status(format!(
            "Converted Org → Markdown into {name} (the Org buffer is unchanged){notes}"
        ));
    }

    /// List KB instances — returns structured info for AI tools.
    pub fn kb_instances(&mut self) -> String {
        if self.kb.registry.instances.is_empty() {
            let msg = "KB federation: built-in KB only (no external instances registered)";
            self.set_status(msg);
            return msg.to_string();
        }

        let mut lines = vec![format!(
            "KB federation: {} instance(s)",
            self.kb.registry.instances.len()
        )];
        for inst in &self.kb.registry.instances {
            let count = self
                .kb
                .instances
                .get(&inst.uuid)
                .map(|kb| kb.len())
                .unwrap_or(0);
            lines.push(format!(
                "  {} [{}]: {} nodes, enabled={}, dir={}",
                inst.name,
                &inst.uuid[..8.min(inst.uuid.len())],
                count,
                inst.enabled,
                inst.org_dir.display(),
            ));
        }
        let summary = lines.join("\n");
        self.set_status(&lines[0]);
        summary
    }
}

/// The `#+begin_src` line of `block` in `source`.
fn block_header<'a>(source: &'a str, block: &babel::SrcBlock) -> &'a str {
    source.lines().nth(block.line_range.0).unwrap_or_default()
}

/// Where the body of the block an edit buffer was opened from is in `source`
/// now. `None` when the block's own text changed, or when the source changed
/// and another block cannot be told from it.
fn babel_body_range(
    source: &crate::Buffer,
    ctx: &crate::buffer::BabelEditContext,
) -> Option<(usize, usize)> {
    if source.generation == ctx.source_generation {
        return Some(ctx.body_char_range);
    }
    let text = source.text();
    let mut same = babel::parse_src_blocks(&text)
        .into_iter()
        .filter(|b| block_header(&text, b) == ctx.header && b.body == ctx.body);
    match (ctx.unique, same.next(), same.next()) {
        (true, Some(block), None) => Some(block.body_char_range),
        _ => None,
    }
}

#[cfg(test)]
#[path = "babel_ops_tests.rs"]
mod babel_ops_tests;
