use std::path::{Path, PathBuf};

use tracing::{debug, warn};

use crate::buffer::Buffer;
use crate::debug::{DebugState, DebugTarget, Scope, StackFrame, Variable};
use crate::file_lock;
use crate::theme::{bundled_theme_names, BundledResolver, Theme};

use super::Editor;

/// What started a write, for [`Editor::refuse_untrusted_write`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOrigin {
    /// A command (`:w`, `:wa`, `:rename`, `save-all-buffers`): untrusted when
    /// it runs inside an AI dispatch, the user's own otherwise.
    Command,
    /// An AI tool's own effect (`create_file`, `rename_file`, an export):
    /// untrusted whether or not a dispatch scope is open around it.
    Agent,
    /// The autosave timer: nobody's decision, and it cannot tell whose edit it
    /// writes, so it is untrusted too.
    Timer,
}

impl Editor {
    /// Re-run language detection for `idx` against its (possibly just
    /// changed) file path and invalidate the syntax cache accordingly.
    ///
    /// `Buffer::set_file_path` alone doesn't bump `generation` or touch
    /// `editor.syntax`, so a bare rename/save-as leaves the syntax cache
    /// "fresh" under the *old* language -- the next edit reparses with the
    /// wrong grammar (#355). Callers that change a live buffer's file path
    /// (`:rename`, `:saveas`, `:w <path>`, the `rename_file` AI tool, the
    /// rename/save-as command-palette dialogs) must call this afterward.
    /// Mirrors the detection `open_file_hidden` already runs for newly
    /// opened files.
    pub fn redetect_language_for(&mut self, idx: usize) {
        let Some(buf) = self.buffers.get(idx) else {
            return;
        };
        let detected = buf
            .file_path()
            .and_then(|p| crate::syntax::language_for_buffer(p, &buf.text()));
        match detected {
            Some(lang) => {
                self.syntax.set_language(idx, lang);
                self.buffers[idx]
                    .local_options
                    .apply_defaults(&lang.default_local_options());
            }
            None => self.syntax.remove(idx),
        }
        self.mark_full_redraw();
    }

    /// Clean up swap files on clean exit: delete all swap files for open
    /// buffers and remove the session index.
    pub fn cleanup_swap_files(&mut self) {
        let custom_dir = if self.swap_directory.is_empty() {
            None
        } else {
            Some(std::path::Path::new(&self.swap_directory))
        };
        for buf in &mut self.buffers {
            if buf.swap.written {
                if let Some(fp) = buf.file_path().map(|p| p.to_path_buf()) {
                    let _ = crate::swap::delete_swap(&fp, custom_dir);
                    buf.swap = crate::swap::SwapState::default();
                }
            }
        }
        crate::swap::delete_session_index(custom_dir);
    }

    /// Save all modified file-backed buffers (`:wa`, `save-all-buffers`).
    /// Returns the count saved. Errors are collected and returned as a Vec of
    /// "(name: error)" strings.
    pub fn save_all_modified_buffers(&mut self) -> (usize, Vec<String>) {
        self.save_all_modified_buffers_on(WriteOrigin::Command)
    }

    fn save_all_modified_buffers_on(&mut self, origin: WriteOrigin) -> (usize, Vec<String>) {
        let mut saved = 0;
        let mut errors = Vec::new();
        for i in 0..self.buffers.len() {
            if self.buffers[i].modified && self.buffers[i].file_path().is_some() {
                // Save-all and autosave must refuse exactly what `:w` refuses.
                // Without this they silently do, for every buffer at once, the
                // thing an explicit save is stopped from doing (#969: an AI's
                // `save-all-buffers` wrote `.mae/init.scm`, which `:w` refused).
                if let Err(e) = self.refuse_save(i, origin) {
                    errors.push(format!("{}: {}", self.buffers[i].name, e));
                    continue;
                }
                match self.buffers[i].save() {
                    Ok(()) => saved += 1,
                    Err(e) => errors.push(format!("{}: {}", self.buffers[i].name, e)),
                }
            }
        }
        (saved, errors)
    }

    /// Every refusal a save of buffer `idx` is subject to, in one place, so no
    /// save entry point can skip one (#969 found `:wa` skipping the config
    /// refusal). `save_current_buffer` calls the two halves separately only to
    /// fit the KB-node save between them.
    fn refuse_save(&self, idx: usize, origin: WriteOrigin) -> Result<(), String> {
        self.refuse_untrusted_save(idx, origin)?;
        self.refuse_save_into_stale_archive(idx)
    }

    fn refuse_untrusted_save(&self, idx: usize, origin: WriteOrigin) -> Result<(), String> {
        let Some(path) = self.buffers[idx].file_path() else {
            return Ok(());
        };
        self.refuse_untrusted_write(path, origin)
    }

    /// Refuse a write to `path` that the user did not ask for: an AI tool's
    /// effect, a command run inside an AI dispatch, or the autosave timer
    /// (see [`WriteOrigin`]). Two rules apply to such a write:
    ///
    /// - MAE's own configuration is refused (ADR-089 D4). This is what makes
    ///   `open_file` + `buffer_write` + `save` not a way around the
    ///   `create_file` guard: the same escalation, assembled from three
    ///   individually permitted steps.
    /// - While a self-test or model exam sandbox is active, a path outside it is
    ///   refused (#969), judged where the write really lands
    ///   (`crate::path_confine`). Checked at the effect, so a tool added later
    ///   is confined without a guard entry naming it.
    ///
    /// @ai-caution: [security] The condition is deliberately origin, not tier:
    /// a human editing their own `init.scm` in MAE, and `:set-save` writing it,
    /// must keep working, and so must a human's saves while an MCP client runs
    /// the self-test against the same editor. Gating on tier alone would break
    /// all three; gating on nothing leaves the config self-writable by an agent.
    ///
    /// @ai-caution: [security] An autosave is held to the AI rule because it
    /// cannot tell whose edit it writes: an agent's `buffer_write` into an open
    /// `init.scm` was otherwise persisted by the timer. The residual is the
    /// human's own explicit `:w`/`:wa` of a buffer an agent edited: a save is
    /// their approval, but nothing yet shows them which text an agent wrote
    /// (#984). With that record, autosave can skip only agent-edited buffers.
    ///
    /// Do not restate which entry points reach this; assert it with a test on
    /// each live path (`no_ai_or_unattended_save_reaches_project_config_on_any_path`,
    /// `an_ai_save_outside_the_test_sandbox_is_refused_on_every_path`). A
    /// comment here once claimed a reachability that a test then disproved.
    pub fn refuse_untrusted_write(&self, path: &Path, origin: WriteOrigin) -> Result<(), String> {
        if origin == WriteOrigin::Command && !self.is_ai_originated_dispatch() {
            return Ok(());
        }
        if crate::workspace_trust::is_protected_config_path(path) {
            return Err(format!(
                "Refused: '{}' is MAE configuration, which governs what tools are \
                 permitted. Only the user's own save writes it, and an AI session or an \
                 autosave may not — ask the user to make this change.",
                path.display()
            ));
        }
        self.refuse_write_outside_test_sandbox(path)
    }

    /// While a test sandbox is active, refuse a write that lands outside it.
    /// A relative `path` is judged where the write resolves it: against the
    /// process's working directory, not the sandbox. Public for the agent's
    /// own writes into `.mae/` (plans, memory), which the config rule above
    /// deliberately does not apply to.
    pub fn refuse_write_outside_test_sandbox(&self, path: &Path) -> Result<(), String> {
        let Some(root) = self.test_sandbox_dir.as_deref() else {
            return Ok(());
        };
        let outside = |why: String| {
            Err(format!(
                "Refused: '{}' is outside the test sandbox ({}): {why}",
                path.display(),
                root.display()
            ))
        };
        let absolute = match std::path::absolute(path) {
            Ok(p) => p,
            Err(e) => return outside(format!("cannot resolve it: {e}")),
        };
        match crate::path_confine::confined_write(root, &absolute) {
            Ok(_) => Ok(()),
            Err(why) => outside(why),
        }
    }

    /// Save a single buffer with content-hash verification.
    ///
    /// If the file on disk has been externally modified (hash mismatch) AND
    /// the buffer has unsaved changes, returns an error telling the user to
    /// use `:w!` to force. Otherwise proceeds with `buffer.save()`.
    pub fn save_buffer_with_hash_check(&mut self, idx: usize) -> Result<(), String> {
        self.refuse_save(idx, WriteOrigin::Command)?;
        if let Some(path) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) {
            if self.buffers[idx].check_disk_changed_by_hash() && self.buffers[idx].modified {
                warn!(
                    path = %path.display(),
                    "content-hash mismatch: file changed on disk while buffer was modified"
                );
                return Err("File changed on disk. Use :w! to force save.".to_string());
            }
        }
        self.buffers[idx].save().map_err(|e| e.to_string())?;
        if let Some(path) = self.buffers[idx].file_path() {
            debug!(path = %path.display(), "buffer saved (hash verified)");
        }
        Ok(())
    }

    /// Force-save a buffer, skipping the content-hash check.
    /// Used by `:w!` when the user explicitly wants to overwrite.
    pub fn save_buffer_force(&mut self, idx: usize) -> Result<(), String> {
        self.refuse_save(idx, WriteOrigin::Command)?;
        self.buffers[idx].save().map_err(|e| e.to_string())?;
        if let Some(path) = self.buffers[idx].file_path() {
            debug!(path = %path.display(), "buffer force-saved (hash check skipped)");
        }
        Ok(())
    }

    /// Acquire an advisory file lock for the given path.
    ///
    /// If the lock is successfully acquired, the path is tracked in
    /// `locked_files`. If another MAE instance holds the lock, a warning
    /// is logged and the status message is set — but the open is NOT blocked.
    pub fn acquire_file_lock(&mut self, path: &Path) {
        // A save writes through a link, so lock the file it lands in.
        let target = lock_target(path);
        match file_lock::acquire_lock(&target) {
            Ok(()) => {
                debug!(path = %path.display(), "advisory file lock acquired");
                self.locked_files.insert(path.to_path_buf(), target);
            }
            Err(info) => {
                warn!(
                    path = %path.display(),
                    holder_pid = info.pid,
                    holder_host = %info.hostname,
                    "file locked by another MAE instance"
                );
                self.status_msg = format!(
                    "Warning: {} is locked by MAE pid {} on {}",
                    path.display(),
                    info.pid,
                    info.hostname,
                );
            }
        }
    }

    /// Release the advisory file lock taken for `path`: where it was taken,
    /// even if a link at `path` has been retargeted since.
    pub fn release_file_lock(&mut self, path: &Path) {
        let Some(target) = self.locked_files.remove(path) else {
            return;
        };
        file_lock::release_lock(&target);
        debug!(path = %path.display(), "advisory file lock released");
    }

    /// Release all advisory file locks held by this editor instance.
    /// Called on editor exit to clean up lock files.
    pub fn release_all_file_locks(&mut self) {
        let paths: Vec<PathBuf> = self
            .locked_files
            .drain()
            .map(|(_, target)| target)
            .collect();
        for path in &paths {
            file_lock::release_lock(path);
            debug!(path = %path.display(), "advisory file lock released (exit cleanup)");
        }
    }

    /// Check whether any buffer has unsaved modifications.
    pub fn any_buffer_modified(&self) -> bool {
        self.buffers.iter().any(|b| b.modified)
    }

    /// Try to autosave all modified file-backed buffers if the configured
    /// interval has elapsed. Called from event loop idle ticks.
    /// Returns the number of buffers saved (0 if nothing to do or disabled).
    pub fn try_autosave(&mut self) -> usize {
        if self.autosave_interval == 0 && !self.swap_file {
            return 0;
        }
        let elapsed = self.last_autosave.elapsed().as_secs();
        let interval = if self.autosave_interval > 0 {
            self.autosave_interval
        } else {
            30 // Default swap interval when autosave disabled but swap enabled.
        };
        if elapsed < interval {
            return 0;
        }
        // Don't save mid-typing: require 5s idle since last edit.
        if self.last_edit_time.elapsed().as_secs() < 5 {
            return 0;
        }

        // In-place autosave (destructive, only if autosave_interval > 0).
        let mut saved = 0;
        if self.autosave_interval > 0 {
            let (s, errors) = self.save_all_modified_buffers_on(WriteOrigin::Timer);
            saved = s;
            if saved > 0 {
                if errors.is_empty() {
                    self.set_status(format!("Autosaved {} buffer(s)", saved));
                } else {
                    self.set_status(format!(
                        "Autosaved {}, errors: {}",
                        saved,
                        errors.join(", ")
                    ));
                }
            }
        }

        // Swap file writing (non-destructive crash recovery).
        if self.swap_file {
            self.write_swap_files();
        }

        self.last_autosave = std::time::Instant::now();
        saved
    }

    /// Write swap files for all modified file-backed buffers.
    fn write_swap_files(&mut self) {
        let custom_dir = if self.swap_directory.is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(&self.swap_directory))
        };

        for buf in &mut self.buffers {
            // Only file-visiting text buffers get swap files (Emacs lesson #9).
            if buf.kind != crate::BufferKind::Text {
                continue;
            }
            let Some(file_path) = buf.file_path().map(|p| p.to_path_buf()) else {
                continue;
            };
            if !buf.modified {
                continue;
            }

            // Check modiff (Emacs lesson #1).
            if !buf.swap.should_write(buf.generation) {
                continue;
            }

            // Bulk-delete protection (Emacs lesson #3).
            let rope_len = buf.rope().len_bytes();
            if !buf.swap.bulk_delete_safe(rope_len) {
                tracing::warn!(
                    file = %file_path.display(),
                    "swap: bulk delete detected ({}B → {}B), skipping",
                    buf.swap.swap_last_len,
                    rope_len
                );
                continue;
            }

            match crate::swap::write_swap(&file_path, buf.rope(), custom_dir.as_deref()) {
                Ok(swap_path) => {
                    buf.swap.record_success(buf.generation, rope_len);
                    let _ = crate::swap::append_session_index(
                        &file_path,
                        &swap_path,
                        custom_dir.as_deref(),
                    );
                }
                Err(e) => {
                    tracing::warn!(file = %file_path.display(), error = %e, "swap write failed");
                    buf.swap.record_failure();
                }
            }
        }
    }

    pub(crate) fn save_current_buffer(&mut self) {
        let idx = self.active_buffer_idx();
        if self.buffers[idx].kind == crate::BufferKind::Demo {
            self.set_status("Demo buffer — changes are not saved");
            return;
        }
        // Refuse BEFORE `before-save` fires: a refused save must have no side
        // effects at all, and before-save advice (format-on-save and friends)
        // mutates the buffer.
        if let Err(e) = self.refuse_untrusted_save(idx, WriteOrigin::Command) {
            self.notify(
                crate::notifications::Notification::error("security", "Save refused")
                    .body(e.clone())
                    .key(format!("ai-config-save-refused:{idx}")),
            );
            self.set_status(e);
            return;
        }
        // ADR-092 D3: a `*kb-node:ID*` buffer has no file. Its content IS the
        // node's org source text, and saving it routes through the sole node
        // mutator rather than the filesystem. Checked after the config refusal
        // above so a refused save still has no side effects, and before
        // `before-save` fires for the same reason.
        if self.kb_save_node_buffer(idx) {
            return;
        }
        // A save into a DETACHED KB's stale archive writes bytes nothing will
        // ever read, and reports `"written"`. Refused here, before
        // `before-save` fires, for the same no-side-effects reason as the
        // config refusal above.
        if let Err(e) = self.refuse_save_into_stale_archive(idx) {
            self.set_status(e);
            return;
        }
        self.fire_hook("before-save");
        match self.buffers[idx].save() {
            Ok(()) => {
                let name = self.buffers[idx].name.clone();
                self.set_status(format!("\"{}\" written", name));
                // Delete swap file on successful save.
                if self.buffers[idx].swap.written {
                    if let Some(path) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) {
                        let custom_dir = if self.swap_directory.is_empty() {
                            None
                        } else {
                            Some(std::path::Path::new(&self.swap_directory))
                        };
                        let _ = crate::swap::delete_swap(&path, custom_dir);
                        self.buffers[idx].swap = crate::swap::SwapState::default();
                    }
                }
                // Notify any running LSP server that the file was saved.
                self.lsp_notify_did_save();
                self.request_git_diff(idx);
                // If saved file is inside a KB instance dir, reimport it
                // so the in-memory graph stays in sync (watcher may be disabled).
                if let Some(path) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) {
                    if self.kb_path_in_instance(&path) {
                        // Guard the path so the watcher doesn't re-ingest
                        // what we just saved (deduplicate sync+async reimport).
                        self.kb.write_guard.insert(path.clone());
                        self.kb_reimport_file(&path);
                        self.kb.watcher_stats.reimports_total += 1;
                        // Record modification for activity tracking.
                        self.kb_record_modification(&path);
                        // Refresh KB buffer if it's showing a node from this file
                        self.refresh_help_if_stale();
                    }
                }
                // If buffer is synced via collab AND this client is the sharer,
                // trigger the save protocol. Joiners save locally only — they are
                // not the authoritative saver (Bug 2 fix).
                if self.buffers[idx].collab_is_sharer {
                    if let Some(ref doc_id) = self.buffers[idx].collab_doc_id {
                        let content = self.buffers[idx].text();
                        use sha2::{Digest, Sha256};
                        let mut hasher = Sha256::new();
                        hasher.update(content.as_bytes());
                        let content_hash = hex::encode(hasher.finalize());
                        self.collab.pending_intent = Some(super::CollabIntent::SaveCollab {
                            doc_id: doc_id.clone(),
                            content_hash,
                        });
                    }
                }
                self.fire_hook("after-save");
            }
            Err(e) => {
                // Collab buffers with no file_path: guide user to :saveas
                if self.buffers[idx].collab_doc_id.is_some()
                    && self.buffers[idx].file_path().is_none()
                {
                    self.set_status("No local path set — use :saveas <path> to save".to_string());
                } else {
                    let name = self.buffers[idx].name.clone();
                    // #79: a save failure is a data-loss risk — a clobberable
                    // status-line message is easy to miss entirely, the exact
                    // failure mode ADR-024 exists to close. Direct sibling of
                    // the already-migrated external-file-change warning.
                    self.notify(
                        crate::notifications::Notification::error(
                            "file",
                            format!("Failed to save \"{name}\""),
                        )
                        .body(format!("{e}"))
                        .key(format!("file-save-failed:{name}")),
                    );
                }
            }
        }
    }

    /// Set the editor theme by name. Looks up bundled themes.
    pub fn set_theme_by_name(&mut self, name: &str) {
        match Theme::load(name, &BundledResolver) {
            Ok(theme) => {
                self.set_status(format!("Theme: {}", theme.name));
                self.theme = theme;
            }
            Err(e) => {
                self.set_status(format!("Failed to load theme '{}': {}", name, e));
            }
        }
    }

    /// Cycle to the next bundled theme.
    pub fn cycle_theme(&mut self) {
        let names = bundled_theme_names();
        if names.is_empty() {
            return;
        }
        let current_idx = names
            .iter()
            .position(|n| n == &self.theme.name)
            .unwrap_or(0);
        let next_idx = (current_idx + 1) % names.len();
        self.set_theme_by_name(&names[next_idx]);
    }

    /// Open the *Messages* buffer showing the in-editor log.
    /// Uses `BufferKind::Messages` — the renderer reads live from `editor.message_log`.
    /// The rope is also synced so standard vim operations (yank, visual, search) work.
    pub fn open_messages_buffer(&mut self) {
        let existing_idx = self
            .buffers
            .iter()
            .position(|b| b.kind == crate::buffer::BufferKind::Messages);

        let msg_idx = if let Some(idx) = existing_idx {
            idx
        } else {
            self.buffers.push(Buffer::new_messages());
            self.buffers.len() - 1
        };
        self.display_buffer(msg_idx);
        self.sync_messages_rope();
        // Scroll to bottom so newest entries are visible.
        let total = self.message_log.len();
        let vh = self.focused_viewport_height();
        // Find the window now showing messages and position it.
        if let Some(win_id) = self.find_window_with_kind(crate::buffer::BufferKind::Messages) {
            if let Some(win) = self.window_mgr.window_mut(win_id) {
                win.scroll_offset = total.saturating_sub(vh);
                let last_line = self.buffers[msg_idx].display_line_count().saturating_sub(1);
                win.cursor_row = last_line;
                win.cursor_col = 0;
            }
        }
        self.set_status(format!("{} log entries", total));
    }

    /// Sync message_log entries into the *Messages* buffer's rope.
    /// This enables standard vim operations (yank, visual select, search)
    /// on the messages content while the renderer still uses message_log
    /// directly for styled output.
    pub fn sync_messages_rope(&mut self) {
        let buf_idx = match self
            .buffers
            .iter()
            .position(|b| b.kind == crate::buffer::BufferKind::Messages)
        {
            Some(idx) => idx,
            None => return,
        };

        let entries = self.message_log.entries();
        let text: String = entries
            .iter()
            .map(|e| format!("[{}] [{}] {}", e.level, e.target, e.message))
            .collect::<Vec<_>>()
            .join("\n");

        // Temporarily clear read_only to allow rope replacement.
        self.buffers[buf_idx].read_only = false;
        self.buffers[buf_idx].replace_contents(&text);
        self.buffers[buf_idx].read_only = true;
        self.messages_synced_seq = self.message_log.latest_seq();
    }

    /// Self-healing resync: if a `*Messages*` buffer is open and new log
    /// entries have arrived since the rope was last synced, refresh it.
    /// Mirrors `Editor::sync_open_graph_viewports`'s pattern (called every
    /// GUI event-loop iteration from `about_to_wait`) — without this, the
    /// renderer (which always reads `message_log` live) and the rope
    /// (which yank/visual-select/search actually operate on, synced only
    /// once at `open_messages_buffer` time) silently drift apart the
    /// moment a single new log line arrives after the buffer was opened —
    /// this editor logs constantly (watchdog stalls alone fire every few
    /// seconds), so in practice that drift starts almost immediately.
    /// Returns whether a resync actually happened, so callers can set
    /// their own dirty/redraw flag accordingly.
    pub fn sync_open_messages_buffer(&mut self) -> bool {
        let latest = self.message_log.latest_seq();
        if latest == self.messages_synced_seq {
            return false;
        }
        let has_buffer = self
            .buffers
            .iter()
            .any(|b| b.kind == crate::buffer::BufferKind::Messages);
        if !has_buffer {
            return false;
        }
        self.sync_messages_rope();
        true
    }

    /// Save the message log to an XDG-compliant path.
    /// Called on editor exit when messages exist.
    /// Path: `$XDG_DATA_HOME/mae/messages/` (default: `~/.local/share/mae/messages/`)
    pub fn save_message_log(&self) -> Result<std::path::PathBuf, String> {
        let entries = self.message_log.entries();
        if entries.is_empty() {
            return Err("No messages to save".into());
        }

        let base = std::env::var("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|_| {
                std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
            })
            .map_err(|_| "Cannot determine data directory")?;

        let dir = base.join("mae").join("messages");
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create {}: {}", dir.display(), e))?;

        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let path = dir.join(format!("messages-{}.log", epoch));

        let mut content = String::new();
        for e in &entries {
            content.push_str(&format!(
                "[{}] [{}] {}: {}\n",
                e.seq, e.level, e.target, e.message
            ));
        }

        std::fs::write(&path, &content)
            .map_err(|e| format!("Failed to write {}: {}", path.display(), e))?;

        Ok(path)
    }

    /// Open (or focus) the *AI* conversation split view and enter ConversationInput mode.
    ///
    /// Creates a horizontal split: output `*AI*` buffer (top, ~85%) +
    /// input `*ai-input*` buffer (bottom, ~15%). If the pair already exists
    /// and both windows are valid, just focuses the input window.
    pub fn open_conversation_buffer(&mut self) {
        // If pair exists and both windows/buffers are still valid, just focus input.
        if let Some(ref pair) = self.ai.conversation_pair {
            let out_ok = pair.output_buffer_idx < self.buffers.len()
                && self.window_mgr.window(pair.output_window_id).is_some();
            let in_ok = pair.input_buffer_idx < self.buffers.len()
                && self.window_mgr.window(pair.input_window_id).is_some();
            if out_ok && in_ok {
                // Restore buffer assignments in case they were changed.
                if let Some(win) = self.window_mgr.window_mut(pair.input_window_id) {
                    win.buffer_idx = pair.input_buffer_idx;
                }
                if let Some(win) = self.window_mgr.window_mut(pair.output_window_id) {
                    win.buffer_idx = pair.output_buffer_idx;
                }
                self.window_mgr.set_focused(pair.input_window_id);
                self.set_mode(crate::Mode::ConversationInput);
                return;
            }
            // Stale pair — will recreate below.
        }

        // 1. Find or create the output conversation buffer.
        let output_idx = self.ensure_conversation_buffer_idx();

        // 2. Create the input buffer (normal Text, not file-backed).
        let input_buf = {
            let mut b = Buffer::new();
            b.name = "*ai-input*".to_string();
            b.read_only = false;
            b
        };
        self.buffers.push(input_buf);
        let input_idx = self.buffers.len() - 1;

        // 3. Set focused window to the output buffer.
        self.window_mgr.focused_window_mut().buffer_idx = output_idx;
        let output_window_id = self.window_mgr.focused_id();

        // 4. Horizontal split: output (top) + input (bottom).
        let area = self.default_area();
        let input_window_id = match self.window_mgr.split_with_ratio(
            crate::window::SplitDirection::Horizontal,
            input_idx,
            area,
            self.ai_conversation_split_ratio,
        ) {
            Ok(id) => id,
            Err(_) => {
                // Fallback: if split fails (tiny terminal), just use the output window.
                self.window_mgr.focused_window_mut().buffer_idx = output_idx;
                self.set_mode(crate::Mode::ConversationInput);
                return;
            }
        };

        // 5. Focus the input (bottom) window.
        self.window_mgr.set_focused(input_window_id);

        // 6. Enter ConversationInput mode.
        self.set_mode(crate::Mode::ConversationInput);

        // 7. Sync the output buffer's rope from conversation entries.
        self.sync_conversation_buffer_rope();

        // 8. Wrap the conversation windows as a group so splits respect the pair.
        self.window_mgr.wrap_subtree_as_group(
            &[output_window_id, input_window_id],
            "conversation".to_string(),
        );

        // 9. Record the pair.
        self.ai.conversation_pair = Some(super::ConversationPair {
            output_buffer_idx: output_idx,
            input_buffer_idx: input_idx,
            output_window_id,
            input_window_id,
        });
    }

    /// Persist the AI conversation to a JSON file (`:ai-save <path>`).
    /// Errors if no conversation buffer exists yet — the user hasn't
    /// started an AI session, so there's nothing to save.
    pub fn ai_save(&self, path: &Path) -> Result<usize, String> {
        let conv = self
            .conversation()
            .ok_or_else(|| "No conversation buffer to save".to_string())?;
        let json = conv.to_json()?;
        // `:ai-save` is a command an agent can dispatch with any path.
        self.refuse_untrusted_write(path, WriteOrigin::Command)?;
        crate::atomic_file::write_atomic(path, |out| out.write_all(json.as_bytes()))
            .map_err(|e| format!("Failed to write {}: {}", path.display(), e))?;
        Ok(conv.entries.len())
    }

    /// Save the event recording (`:record-save <path>`), held to the same
    /// refusal as [`Self::ai_save`].
    pub fn record_save(&self, path: &Path) -> Result<usize, String> {
        self.refuse_untrusted_write(path, WriteOrigin::Command)?;
        self.event_recorder.save(path)
    }

    /// Load a JSON conversation transcript (`:ai-load <path>`). Creates
    /// the conversation buffer if it doesn't exist yet; replaces the
    /// existing entries otherwise. Unlike `open_conversation_buffer`,
    /// loading is an I/O operation, not a UX one — we don't switch focus
    /// or change mode.
    pub fn ai_load(&mut self, path: &Path) -> Result<usize, String> {
        let contents = std::fs::read_to_string(path)
            .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
        let idx = self.ensure_conversation_buffer_idx();
        // Conversation buffers always carry a Conversation (invariant of
        // `Buffer::new_conversation`), so unwrap here is sound.
        let conv = self.buffers[idx]
            .conversation_mut()
            .expect("conversation buffer missing its Conversation");
        conv.load_json(&contents)?;
        Ok(conv.entries.len())
    }

    /// Start a self-debug session, populating DebugState with the editor's
    /// current Rust state. Scheme state is populated separately when the
    /// binary calls `populate_scheme_debug_state()` (since core doesn't own SchemeRuntime).
    pub fn start_self_debug(&mut self) {
        let mut state = DebugState::new_self_debug();

        // Synthetic stack frame for the Rust core event loop
        state.stack_frames.push(StackFrame {
            id: 1,
            name: format!("event_loop [mode={:?}]", self.mode),
            source: Some("crates/mae/src/main.rs".into()),
            line: 0,
            column: 0,
        });

        // Scopes for Rust Core thread
        state.scopes.push(Scope {
            name: "Editor State".into(),
            variables_reference: 1,
            expensive: false,
        });
        state.scopes.push(Scope {
            name: "Active Buffer".into(),
            variables_reference: 2,
            expensive: false,
        });
        state.scopes.push(Scope {
            name: "Active Window".into(),
            variables_reference: 3,
            expensive: false,
        });
        state.scopes.push(Scope {
            name: "All Buffers".into(),
            variables_reference: 4,
            expensive: false,
        });
        state.scopes.push(Scope {
            name: "Performance".into(),
            variables_reference: 5,
            expensive: false,
        });
        state.scopes.push(Scope {
            name: "Lock State".into(),
            variables_reference: 6,
            expensive: false,
        });

        // Editor State variables
        let buf = self.active_buffer();
        let win = self.window_mgr.focused_window();
        state.variables.insert(
            "Editor State".into(),
            vec![
                Variable {
                    name: "mode".into(),
                    value: format!("{:?}", self.mode),
                    var_type: Some("Mode".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "running".into(),
                    value: format!("{}", self.running),
                    var_type: Some("bool".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "status_msg".into(),
                    value: self.status_msg.clone(),
                    var_type: Some("String".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "command_line".into(),
                    value: self.vi.command_line.clone(),
                    var_type: Some("String".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "buffer_count".into(),
                    value: format!("{}", self.buffers.len()),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "window_count".into(),
                    value: format!("{}", self.window_mgr.window_count()),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "theme".into(),
                    value: self.theme.name.clone(),
                    var_type: Some("Theme".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "command_count".into(),
                    value: format!("{}", self.commands.len()),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "message_log_entries".into(),
                    value: format!("{}", self.message_log.len()),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
            ],
        );

        // Active Buffer variables
        state.variables.insert(
            "Active Buffer".into(),
            vec![
                Variable {
                    name: "name".into(),
                    value: buf.name.clone(),
                    var_type: Some("String".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "kind".into(),
                    value: format!("{:?}", buf.kind),
                    var_type: Some("BufferKind".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "modified".into(),
                    value: format!("{}", buf.modified),
                    var_type: Some("bool".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "line_count".into(),
                    value: format!("{}", buf.line_count()),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "file_path".into(),
                    value: buf
                        .file_path()
                        .map_or("None".to_string(), |p| p.display().to_string()),
                    var_type: Some("Option<PathBuf>".into()),
                    variables_reference: 0,
                },
            ],
        );

        // Active Window variables
        state.variables.insert(
            "Active Window".into(),
            vec![
                Variable {
                    name: "cursor_row".into(),
                    value: format!("{}", win.cursor_row),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "cursor_col".into(),
                    value: format!("{}", win.cursor_col),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "scroll_offset".into(),
                    value: format!("{}", win.scroll_offset),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "buffer_idx".into(),
                    value: format!("{}", win.buffer_idx),
                    var_type: Some("usize".into()),
                    variables_reference: 0,
                },
            ],
        );

        // All Buffers (expandable summary)
        let all_bufs: Vec<Variable> = self
            .buffers
            .iter()
            .enumerate()
            .map(|(i, b)| Variable {
                name: format!("[{}]", i),
                value: format!(
                    "{} ({:?}{})",
                    b.name,
                    b.kind,
                    if b.modified { ", modified" } else { "" }
                ),
                var_type: Some("Buffer".into()),
                variables_reference: 0,
            })
            .collect();
        state.variables.insert("All Buffers".into(), all_bufs);

        // Performance variables
        state.variables.insert(
            "Performance".into(),
            vec![
                Variable {
                    name: "frame_time_us".into(),
                    value: format!("{}", self.perf_stats.frame_time_us),
                    var_type: Some("u64".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "avg_frame_time_us".into(),
                    value: format!("{}", self.perf_stats.avg_frame_time_us),
                    var_type: Some("u64".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "fps".into(),
                    value: format!("{:.1}", self.perf_stats.fps()),
                    var_type: Some("f64".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "rss_bytes".into(),
                    value: format!("{}", self.perf_stats.rss_bytes),
                    var_type: Some("u64".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "cpu_percent".into(),
                    value: format!("{:.1}", self.perf_stats.cpu_percent),
                    var_type: Some("f32".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "stall_count".into(),
                    value: format!("{}", self.perf_stats.stall_count),
                    var_type: Some("u64".into()),
                    variables_reference: 0,
                },
                Variable {
                    name: "jank_count".into(),
                    value: format!("{}", self.perf_stats.jank_count),
                    var_type: Some("u64".into()),
                    variables_reference: 0,
                },
            ],
        );

        // Lock State variables from global contention tracker
        let lock_snapshot = crate::lock_stats::snapshot();
        let lock_vars: Vec<Variable> = lock_snapshot
            .iter()
            .map(|(name, entry)| Variable {
                name: name.clone(),
                value: format!(
                    "acq={} total_wait={}us max_wait={}us held={}",
                    entry.acquisitions,
                    entry.total_wait_us,
                    entry.max_wait_us,
                    entry.currently_held,
                ),
                var_type: Some("LockEntry".into()),
                variables_reference: 0,
            })
            .collect();
        state.variables.insert(
            "Lock State".into(),
            if lock_vars.is_empty() {
                vec![Variable {
                    name: "(none)".into(),
                    value: "No lock sites instrumented yet".into(),
                    var_type: Some("info".into()),
                    variables_reference: 0,
                }]
            } else {
                lock_vars
            },
        );

        // Mark as stopped (self-debug is always "stopped" — it's a snapshot)
        state.stopped_location = Some(("crates/mae/src/main.rs".into(), 0));

        self.dap.state = Some(state);
        self.set_status("Self-debug: Rust state captured. Use SPC d v to inspect.");
    }

    /// Refresh the Rust portion of the self-debug state (call on each debug render).
    pub fn refresh_self_debug(&mut self) {
        if let Some(ref state) = self.dap.state {
            if state.target == DebugTarget::SelfDebug {
                // Re-capture by starting fresh
                self.start_self_debug();
            }
        }
    }

    /// Push a command to the command history (skipping consecutive duplicates).
    pub fn push_command_history(&mut self, cmd: &str) {
        if cmd.is_empty() {
            return;
        }
        if self.vi.command_history.last().map(|s| s.as_str()) == Some(cmd) {
            return; // skip consecutive duplicate
        }
        self.vi.command_history.push(cmd.to_string());
        // Bound history to 500 entries
        if self.vi.command_history.len() > 500 {
            self.vi
                .command_history
                .drain(..self.vi.command_history.len() - 500);
        }
        self.vi.command_history_idx = None;
    }

    /// Recall previous command from history (Up arrow / C-p in command mode).
    pub fn command_history_prev(&mut self) {
        if self.vi.command_history.is_empty() {
            return;
        }
        let idx = match self.vi.command_history_idx {
            Some(0) => return, // already at oldest
            Some(i) => i - 1,
            None => self.vi.command_history.len() - 1,
        };
        self.vi.command_history_idx = Some(idx);
        self.vi.command_line = self.vi.command_history[idx].clone();
        self.vi.command_cursor = self.vi.command_line.len(); // end of recalled line
    }

    /// Recall next command from history (Down arrow / C-n in command mode).
    pub fn command_history_next(&mut self) {
        let idx = match self.vi.command_history_idx {
            Some(i) => i + 1,
            None => return,
        };
        if idx >= self.vi.command_history.len() {
            self.vi.command_history_idx = None;
            self.vi.command_line.clear();
            self.vi.command_cursor = 0;
        } else {
            self.vi.command_history_idx = Some(idx);
            self.vi.command_line = self.vi.command_history[idx].clone();
            self.vi.command_cursor = self.vi.command_line.len();
        }
    }

    // --- Readline-style command-line editing ---
    //
    // `command_cursor` is a *byte offset* into `command_line`. All mutating
    // helpers keep it on a valid UTF-8 char boundary.

    /// Insert `ch` at the current cursor position and advance the cursor.
    pub fn cmdline_insert_char(&mut self, ch: char) {
        let pos = self.vi.command_cursor.min(self.vi.command_line.len());
        self.vi.command_line.insert(pos, ch);
        self.vi.command_cursor = pos + ch.len_utf8();
        self.vi.command_history_idx = None;
        self.vi.tab_completions.clear();
    }

    /// Delete the char immediately before the cursor (Backspace / C-h).
    pub fn cmdline_backspace(&mut self) {
        if self.vi.command_cursor == 0 {
            return;
        }
        // Walk back to the previous char boundary.
        let mut pos = self.vi.command_cursor;
        loop {
            pos -= 1;
            if self.vi.command_line.is_char_boundary(pos) {
                break;
            }
        }
        self.vi.command_line.remove(pos);
        self.vi.command_cursor = pos;
        self.vi.command_history_idx = None;
        self.vi.tab_completions.clear();
    }

    /// Delete the char at the cursor (C-d / DEL).
    pub fn cmdline_delete_forward(&mut self) {
        if self.vi.command_cursor >= self.vi.command_line.len() {
            return;
        }
        self.vi.command_line.remove(self.vi.command_cursor);
        self.vi.tab_completions.clear();
    }

    /// Move cursor to beginning of line (C-a / Home).
    pub fn cmdline_move_home(&mut self) {
        self.vi.command_cursor = 0;
    }

    /// Move cursor to end of line (C-e / End).
    pub fn cmdline_move_end(&mut self) {
        self.vi.command_cursor = self.vi.command_line.len();
    }

    /// Move cursor one character backward (C-b / Left).
    pub fn cmdline_move_backward(&mut self) {
        if self.vi.command_cursor == 0 {
            return;
        }
        let mut pos = self.vi.command_cursor;
        loop {
            pos -= 1;
            if self.vi.command_line.is_char_boundary(pos) {
                break;
            }
        }
        self.vi.command_cursor = pos;
    }

    /// Move cursor one character forward (C-f / Right).
    pub fn cmdline_move_forward(&mut self) {
        if self.vi.command_cursor >= self.vi.command_line.len() {
            return;
        }
        let ch = self.vi.command_line[self.vi.command_cursor..]
            .chars()
            .next()
            .unwrap();
        self.vi.command_cursor += ch.len_utf8();
    }

    /// Delete backward to the previous whitespace token boundary (C-w).
    pub fn cmdline_delete_word_backward(&mut self) {
        if self.vi.command_cursor == 0 {
            return;
        }
        let s = &self.vi.command_line[..self.vi.command_cursor];
        // Strip trailing whitespace, then strip the word.
        let trimmed = s.trim_end_matches(|c: char| c.is_whitespace());
        let word_start = trimmed
            .rfind(|c: char| c.is_whitespace())
            .map(|i| i + 1) // byte after the space
            .unwrap_or(0);
        self.vi
            .command_line
            .drain(word_start..self.vi.command_cursor);
        self.vi.command_cursor = word_start;
        self.vi.tab_completions.clear();
    }

    /// Delete from cursor to beginning of line (C-u).
    pub fn cmdline_kill_to_start(&mut self) {
        self.vi.command_line.drain(..self.vi.command_cursor);
        self.vi.command_cursor = 0;
        self.vi.tab_completions.clear();
    }

    /// Delete from cursor to end of line (C-k).
    pub fn cmdline_kill_to_end(&mut self) {
        self.vi.command_line.truncate(self.vi.command_cursor);
        self.vi.tab_completions.clear();
    }

    /// Compute tab completions for the current command line content.
    /// Returns candidates for command names (no space yet) or arguments.
    pub fn cmdline_completions(&self) -> Vec<String> {
        let line = &self.vi.command_line;
        if let Some(space_pos) = line.find(' ') {
            // After a space: complete arguments for known commands.
            let cmd = &line[..space_pos];
            let arg_prefix = &line[space_pos + 1..];
            self.complete_command_arg(cmd, arg_prefix)
        } else {
            // No space: complete command names.
            self.complete_command_name(line)
        }
    }

    fn complete_command_name(&self, prefix: &str) -> Vec<String> {
        use std::collections::HashSet;
        // Built-in ex commands
        let ex_cmds = [
            "w",
            "q",
            "q!",
            "wq",
            "x",
            "e",
            "vsplit",
            "split",
            "close",
            "messages",
            "help",
            "diagnostics",
            "changes",
            "registers",
            "eval",
            "ai",
            "ai-status",
        ];
        let mut seen = HashSet::new();
        let mut matches: Vec<String> = ex_cmds
            .iter()
            .filter(|c| c.starts_with(prefix))
            .map(|c| {
                seen.insert(c.to_string());
                c.to_string()
            })
            .collect();
        // Registered commands
        for name in self.commands.list_names() {
            let name_s = name.to_string();
            if name.starts_with(prefix) && seen.insert(name_s.clone()) {
                matches.push(name_s);
            }
        }
        matches.sort();
        matches
    }

    fn complete_command_arg(&self, cmd: &str, prefix: &str) -> Vec<String> {
        match cmd {
            "e" => crate::file_picker::complete_path(prefix),
            "describe-command" => {
                let mut matches: Vec<String> = self
                    .commands
                    .list_names()
                    .into_iter()
                    .filter(|n| n.starts_with(prefix))
                    .map(|n| n.to_string())
                    .collect();
                matches.sort();
                matches
            }
            "help" => {
                // Complete from all KB node IDs + bare names (without namespace prefix)
                let all_ids: Vec<String> = if let Some(q) = self.kb.query_layer() {
                    q.list_ids(None).unwrap_or_else(|e| {
                        tracing::warn!(error = %e, "kb list_ids failed during :help completion");
                        Vec::new()
                    })
                } else {
                    self.kb.primary.list_ids(None)
                };
                let mut matches: Vec<String> = all_ids
                    .iter()
                    .filter(|id| id.starts_with(prefix))
                    .cloned()
                    .collect();
                // Also match bare names (e.g. "buffer-insert" matches "scheme:buffer-insert")
                if !prefix.contains(':') {
                    for id in &all_ids {
                        if let Some(name) = id.split(':').nth(1) {
                            if name.starts_with(prefix) && !matches.contains(&name.to_string()) {
                                matches.push(name.to_string());
                            }
                        }
                    }
                }
                matches.sort();
                matches.dedup();
                matches
            }
            "set-theme" | "theme" => bundled_theme_names()
                .into_iter()
                .filter(|n| n.starts_with(prefix))
                .collect(),
            "set-splash-art" => ["bat"]
                .iter()
                .filter(|n| n.starts_with(prefix))
                .map(|n| n.to_string())
                .collect(),
            "set" => {
                // Two-part completion: `:set optname val<Tab>` completes values.
                if let Some(space_pos) = prefix.find(' ') {
                    let opt_name = &prefix[..space_pos];
                    let val_prefix = &prefix[space_pos + 1..];
                    self.complete_set_value(opt_name, val_prefix)
                } else {
                    let mut matches: Vec<String> = self
                        .option_registry
                        .all_names()
                        .into_iter()
                        .filter(|n| n.starts_with(prefix))
                        .collect();
                    matches.sort();
                    matches
                }
            }
            _ => Vec::new(),
        }
    }

    /// Complete values for a `:set optname val<Tab>` command.
    fn complete_set_value(&self, opt_name: &str, val_prefix: &str) -> Vec<String> {
        let Some(def) = self.option_registry.find(opt_name) else {
            return Vec::new();
        };
        if def.kind == crate::options::OptionKind::Bool {
            return ["true", "false"]
                .iter()
                .filter(|v| v.starts_with(val_prefix))
                .map(|v| format!("{} {}", opt_name, v))
                .collect();
        }
        if def.kind == crate::options::OptionKind::Theme {
            return bundled_theme_names()
                .into_iter()
                .filter(|n| n.starts_with(val_prefix))
                .map(|v| format!("{} {}", opt_name, v))
                .collect();
        }
        if !def.valid_values.is_empty() {
            return def
                .valid_values
                .iter()
                .filter(|v| v.starts_with(val_prefix))
                .map(|v| format!("{} {}", opt_name, v))
                .collect();
        }
        Vec::new()
    }

    #[cfg(test)]
    pub fn cmdline_text(&self) -> &str {
        &self.vi.command_line
    }

    /// Check if a buffer's backing file changed on disk and prompt the user
    /// to reload (clean buffers) or warn (dirty buffers).
    pub fn check_and_reload_buffer(&mut self, idx: usize) {
        if idx >= self.buffers.len() {
            return;
        }
        if !self.buffers[idx].check_disk_changed() {
            return;
        }
        let name = self.buffers[idx].name.clone();
        let shared = self.buffers[idx].refuse_disk_text().is_err();
        if shared || self.buffers[idx].modified {
            let why = if shared {
                "This buffer is shared"
            } else {
                "This buffer has unsaved changes"
            };
            // ADR-024's own motivating example (issue #79): a plain
            // set_status here is a clobberable, easy-to-miss single line —
            // exactly the failure mode the notification bus exists to
            // close. Routed onto it instead, mirroring the existing
            // dispatch/collab.rs precedent.
            self.notify(
                crate::notifications::Notification::warning(
                    "file",
                    format!("{name} changed on disk"),
                )
                .body(format!("{why} — the external edit was NOT applied."))
                .key(format!("file-changed-on-disk:{name}")),
            );
            self.fire_hook("file-changed-on-disk");
        } else {
            // Prompt user instead of silently reloading
            let question = format!("{} changed on disk. Reload? (y/n)", name);
            self.mini_dialog = Some(crate::command_palette::MiniDialogState::confirm(
                question,
                crate::command_palette::MiniDialogContext::RevertBuffer { buf_idx: idx },
            ));
        }
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) {
        if let Ok(new_idx) = self.open_file_hidden(path) {
            let prev_idx = self.active_buffer_idx();
            self.vi.alternate_buffer_idx = Some(prev_idx);
            self.display_buffer(new_idx);
        }
    }

    /// The buffer visiting `path`, compared as resolved paths: two files with
    /// one name in different directories are different buffers, and a buffer
    /// still visits its path when the file or its directory has left the disk.
    pub fn buffer_visiting(&self, path: &Path) -> Option<usize> {
        self.buffers_visiting(path).next()
    }

    /// Every buffer visiting `path` (see [`Editor::buffer_visiting`]): more than
    /// one can, e.g. after a save-as onto a file that is already open.
    pub fn buffers_visiting<'a>(&'a self, path: &Path) -> impl Iterator<Item = usize> + 'a {
        let resolved = crate::workspace_trust::resolve(path);
        self.buffers
            .iter()
            .enumerate()
            .filter(move |(_, b)| {
                b.file_path()
                    .is_some_and(|p| crate::workspace_trust::resolve(p) == resolved)
            })
            .map(|(i, _)| i)
    }

    /// Opens a file and returns its buffer index without modifying the window manager focus.
    /// If the file is already open, it just returns that buffer's index.
    ///
    /// Returns `Err` with the real failure reason (from [`Buffer::from_file`]) when the
    /// file cannot be opened, rather than swallowing the failure into `status_msg` for a
    /// caller to sniff later (ADR-086) — `status_msg` is still set for the UI, but it is
    /// no longer the only signal a caller has to decide success.
    pub fn open_file_hidden(&mut self, path: impl AsRef<Path>) -> Result<usize, String> {
        let path = path.as_ref();

        // Check if file is already open
        if let Some(idx) = self.buffer_visiting(path) {
            return Ok(idx);
        }

        match Buffer::from_file(path) {
            Ok(mut buf) => {
                let name = buf.name.clone();
                let detected_lang = buf
                    .file_path()
                    .and_then(|p| crate::syntax::language_for_buffer(p, &buf.text()));

                // Track recent files
                if let Some(canonical) = buf.file_path().and_then(|p| p.canonicalize().ok()) {
                    self.recent_files.push(canonical.clone());
                    // Auto-detect project root from the opened file's location
                    if let Some(root) = crate::project::detect_project_root(&canonical) {
                        // Only auto-set global project when none is set yet (first file open).
                        // Subsequent files get per-buffer project_root via Buffer::from_file().
                        // Explicit project switching (SPC p p, :add-project) still sets Editor.project.
                        if self.project.is_none() {
                            self.project = Some(crate::project::Project::from_root(root.clone()));
                            self.refresh_git_branch();
                            let root_path = root.display().to_string();
                            self.lsp.pending_root_change = Some(format!("file://{}", root_path));
                        }

                        // Always persist to project list for the recent-projects palette.
                        let proj = crate::project::Project::from_root(root.clone());
                        self.record_project(root.clone(), proj.name.clone());

                        // Ingest project as KB node (use detected root, not global project).
                        let config_body = proj
                            .config
                            .as_ref()
                            .map(|c| {
                                format!(
                                    "Workspaces: {:?}\nResources: {:?}",
                                    c.workspaces, c.required_resources
                                )
                            })
                            .unwrap_or_default();
                        self.kb
                            .primary
                            .ingest_project(&proj.name, &root, &config_body);
                    }
                }

                // A DETACHED KB's source file is a stale archive: nothing
                // reads it, and nothing keeps it current. It stays READABLE —
                // it is still the only copy of things the store lost at ingest
                // (external link markup) — but read-only, so an edit cannot be
                // silently stranded somewhere the KB will never see. The
                // notification is durable rather than a status line that
                // scrolls away, which is how this class of thing hides.
                let archive_kb = self.kb_stale_archive_instance(path);
                if archive_kb.is_some() {
                    buf.read_only = true;
                }

                self.buffers.push(buf);
                let new_idx = self.buffers.len() - 1;

                if let Some(kb) = &archive_kb {
                    self.notify(
                        crate::notifications::Notification::warning("kb", "Not the KB")
                            .body(Self::kb_archive_banner(kb))
                            .key(format!("kb-archive-open:{kb}")),
                    );
                }

                if let Some(lang) = detected_lang {
                    self.syntax.set_language(new_idx, lang);
                    self.buffers[new_idx]
                        .local_options
                        .apply_defaults(&lang.default_local_options());
                }
                // Check for existing swap file (Emacs lesson #7: no auto-recovery).
                if let Some(ref fp) = self.buffers[new_idx].file_path().map(|p| p.to_path_buf()) {
                    let custom_dir = if self.swap_directory.is_empty() {
                        None
                    } else {
                        Some(std::path::Path::new(&self.swap_directory))
                    };
                    if crate::swap::swap_exists(fp, custom_dir) {
                        let swap_path = crate::swap::swap_path_for(fp, custom_dir);
                        if let Ok((header, _)) = crate::swap::read_swap(&swap_path) {
                            if mae_mcp::file_lock::is_process_alive(header.pid) {
                                self.set_status(format!(
                                    "Warning: {} is being edited by PID {}",
                                    name, header.pid
                                ));
                            } else {
                                self.set_status(format!(
                                    "Swap file found for {}. Use :recover to restore or :delete-swap to discard",
                                    name
                                ));
                            }
                        }
                    } else {
                        self.set_status(format!("\"{}\" opened", name));
                    }
                } else {
                    self.set_status(format!("\"{}\" opened", name));
                }
                // Cache degradation status on open (avoids re-scanning every frame).
                self.cache_degraded(new_idx);
                if self.should_degrade_features(new_idx) {
                    self.set_status(format!(
                        "\"{}\" opened — large file mode (some features disabled)",
                        name
                    ));
                }
                // Notify any running LSP server that this buffer is open.
                self.lsp_notify_did_open();
                self.request_git_diff(new_idx);
                self.fire_hook("buffer-open");
                if let Some(lang) = detected_lang {
                    self.fire_hook(&format!("buffer-open:{}", lang.id()));
                }
                // Last, so the ordinary `"x" opened` status cannot overwrite
                // it. Which it did, on the first attempt.
                if let Some(kb) = &archive_kb {
                    self.set_status(Self::kb_archive_banner(kb));
                }
                Ok(new_idx)
            }
            Err(e) => {
                let msg = format!("Error opening: {}", e);
                self.set_status(msg.clone());
                Err(msg)
            }
        }
    }

    /// `gf` — open the filename under the cursor.
    ///
    /// Extracts a filename-like run via [`filename_at_offset`] and tries
    /// to open it.  `~/...` is expanded via `$HOME`. Resolution order:
    ///   1. As-is (absolute path, or relative to cwd).
    ///   2. Relative to the active buffer's parent directory.
    ///
    /// Pushes a jump before opening so `Ctrl-o` returns to the reference.
    pub fn goto_file_under_cursor(&mut self) {
        let idx = self.active_buffer_idx();
        let win = self.window_mgr.focused_window();
        let offset = self.buffers[idx].char_offset_at(win.cursor_row, win.cursor_col);
        let rope = self.buffers[idx].rope();
        let Some(raw) = filename_at_offset(rope, offset) else {
            self.set_status("gf: no filename under cursor");
            return;
        };

        // Expand ~ to $HOME.
        let expanded = if let Some(rest) = raw.strip_prefix("~/") {
            match std::env::var("HOME") {
                Ok(home) => Path::new(&home).join(rest),
                Err(_) => Path::new(&raw).to_path_buf(),
            }
        } else if raw == "~" {
            std::env::var("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| Path::new(&raw).to_path_buf())
        } else {
            Path::new(&raw).to_path_buf()
        };

        // Try the literal path first, then relative to the buffer's dir.
        let candidate = if expanded.exists() {
            Some(expanded)
        } else if !expanded.is_absolute() {
            self.buffers[idx]
                .file_path()
                .and_then(|p| p.parent())
                .map(|dir| dir.join(&expanded))
                .filter(|p| p.exists())
        } else {
            None
        };

        match candidate {
            Some(path) => {
                self.record_jump();
                self.open_file(&path);
            }
            None => self.set_status(format!("gf: file not found: {}", raw)),
        }
    }
}

/// Parse a file path link that may include `:line:col` suffix.
/// Returns `(path, optional_line, optional_col)`.
pub fn parse_file_link(target: &str) -> (&str, Option<usize>, Option<usize>) {
    // Try to split on : to extract line:col
    let parts: Vec<&str> = target.rsplitn(3, ':').collect();
    match parts.len() {
        3 => {
            if let (Ok(col), Ok(line)) = (parts[0].parse::<usize>(), parts[1].parse::<usize>()) {
                return (parts[2], Some(line), Some(col));
            }
        }
        2 => {
            if let Ok(line) = parts[0].parse::<usize>() {
                return (parts[1], Some(line), None);
            }
        }
        _ => {}
    }
    (target, None, None)
}

/// Extract the filename/path-like run containing `pos`. Used by `gf`
/// (go-to-file-under-cursor).
///
/// "Filename chars" here are a superset of vi's `isfname`: alphanumerics,
/// `_`, `-`, `.`, `/`, `~`, `+`, `:`, `@`. Wide enough to catch absolute
/// paths, URL-ish strings, and `mod::path` references, but narrow enough
/// to terminate at whitespace, quotes, and most punctuation so we don't
/// swallow trailing commas or parentheses.
///
/// Uses streaming char iteration (`chars_at`) rather than indexed
/// `rope.char(i)` access to avoid O(log N) per-char cost on long
/// buffers — same tradeoff `word::first_non_blank_col` documents.
///
/// Returns `None` if `pos` is past-EOF or not on a filename char.
pub fn filename_at_offset(rope: &ropey::Rope, pos: usize) -> Option<String> {
    let len = rope.len_chars();
    if len == 0 || pos >= len {
        return None;
    }
    let is_filename_char =
        |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~' | '+' | ':' | '@');
    if !is_filename_char(rope.char(pos)) {
        return None;
    }
    // Backward scan: step the cursor back through chars_at, stopping at
    // the first non-filename char or buffer start.
    let mut start = pos;
    let mut back_iter = rope.chars_at(pos);
    while start > 0 {
        match back_iter.prev() {
            Some(c) if is_filename_char(c) => start -= 1,
            _ => break,
        }
    }
    // Forward scan: step through chars_at(pos + 1) until a non-filename
    // char is found.
    let mut end = pos + 1;
    let mut fwd_iter = rope.chars_at(end);
    while end < len {
        match fwd_iter.next() {
            Some(c) if is_filename_char(c) => end += 1,
            _ => break,
        }
    }
    Some(rope.slice(start..end).to_string())
}

/// The file an advisory lock for `path` covers: the one a save writes.
fn lock_target(path: &Path) -> PathBuf {
    crate::atomic_file::follow_links(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
#[path = "file_ops_refusal_tests.rs"]
mod refusal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn ed() -> Editor {
        let mut e = Editor::new();
        // prime command line
        e.vi.command_line = "hello world".to_string();
        e.vi.command_cursor = e.vi.command_line.len();
        e
    }

    #[test]
    fn cmdline_insert_char_at_end() {
        let mut e = Editor::new();
        e.cmdline_insert_char('a');
        e.cmdline_insert_char('b');
        assert_eq!(e.vi.command_line, "ab");
        assert_eq!(e.vi.command_cursor, 2);
    }

    #[test]
    fn cmdline_insert_char_in_middle() {
        let mut e = ed();
        e.vi.command_cursor = 5; // after "hello"
        e.cmdline_insert_char('!');
        assert_eq!(e.vi.command_line, "hello! world");
        assert_eq!(e.vi.command_cursor, 6);
    }

    #[test]
    fn cmdline_backspace_removes_char() {
        let mut e = ed();
        e.cmdline_backspace(); // removes 'd'
        assert_eq!(e.vi.command_line, "hello worl");
        assert_eq!(e.vi.command_cursor, 10);
    }

    #[test]
    fn cmdline_backspace_at_start_is_noop() {
        let mut e = ed();
        e.vi.command_cursor = 0;
        e.cmdline_backspace();
        assert_eq!(e.vi.command_line, "hello world");
    }

    #[test]
    fn cmdline_delete_forward_removes_char_at_cursor() {
        let mut e = ed();
        e.vi.command_cursor = 0;
        e.cmdline_delete_forward(); // removes 'h'
        assert_eq!(e.vi.command_line, "ello world");
    }

    #[test]
    fn cmdline_move_home_end() {
        let mut e = ed();
        e.cmdline_move_home();
        assert_eq!(e.vi.command_cursor, 0);
        e.cmdline_move_end();
        assert_eq!(e.vi.command_cursor, 11);
    }

    #[test]
    fn cmdline_move_backward_forward() {
        let mut e = ed();
        e.vi.command_cursor = 5;
        e.cmdline_move_backward();
        assert_eq!(e.vi.command_cursor, 4);
        e.cmdline_move_forward();
        assert_eq!(e.vi.command_cursor, 5);
    }

    #[test]
    fn cmdline_delete_word_backward() {
        let mut e = ed();
        e.cmdline_delete_word_backward(); // deletes "world"
        assert_eq!(e.vi.command_line, "hello ");
        assert_eq!(e.vi.command_cursor, 6);
    }

    #[test]
    fn cmdline_kill_to_start() {
        let mut e = ed();
        e.vi.command_cursor = 5; // after "hello"
        e.cmdline_kill_to_start();
        assert_eq!(e.vi.command_line, " world");
        assert_eq!(e.vi.command_cursor, 0);
    }

    #[test]
    fn cmdline_kill_to_end() {
        let mut e = ed();
        e.vi.command_cursor = 5; // after "hello"
        e.cmdline_kill_to_end();
        assert_eq!(e.vi.command_line, "hello");
        assert_eq!(e.vi.command_cursor, 5);
    }

    #[test]
    fn cmdline_kill_to_end_at_end_is_noop() {
        let mut e = ed();
        e.cmdline_kill_to_end();
        assert_eq!(e.vi.command_line, "hello world");
    }

    #[test]
    fn command_history_prev_sets_cursor_to_end() {
        let mut e = Editor::new();
        e.push_command_history("first");
        e.command_history_prev();
        assert_eq!(e.vi.command_line, "first");
        assert_eq!(e.vi.command_cursor, 5);
    }

    #[test]
    fn command_history_next_clears_cursor() {
        let mut e = Editor::new();
        e.push_command_history("first");
        e.command_history_prev();
        e.command_history_next();
        assert_eq!(e.vi.command_line, "");
        assert_eq!(e.vi.command_cursor, 0);
    }

    #[test]
    fn filename_at_offset_extracts_simple_word() {
        let rope = ropey::Rope::from_str("see main.rs for details");
        assert_eq!(filename_at_offset(&rope, 4).as_deref(), Some("main.rs"));
    }

    #[test]
    fn filename_at_offset_extracts_absolute_path() {
        let rope = ropey::Rope::from_str("open /usr/local/bin/foo now");
        assert_eq!(
            filename_at_offset(&rope, 8).as_deref(),
            Some("/usr/local/bin/foo")
        );
    }

    #[test]
    fn filename_at_offset_returns_none_on_whitespace() {
        let rope = ropey::Rope::from_str("a b");
        assert_eq!(filename_at_offset(&rope, 1), None);
    }

    #[test]
    fn filename_at_offset_returns_none_past_eof() {
        let rope = ropey::Rope::from_str("abc");
        assert_eq!(filename_at_offset(&rope, 3), None);
        assert_eq!(filename_at_offset(&rope, 100), None);
    }

    #[test]
    fn filename_at_offset_stops_at_quotes_and_parens() {
        let rope = ropey::Rope::from_str("include(\"foo/bar.h\")");
        // Offset inside "foo/bar.h" — should not include the quote.
        let offset = "include(\"".len() + 2; // inside "foo"
        assert_eq!(
            filename_at_offset(&rope, offset).as_deref(),
            Some("foo/bar.h")
        );
    }

    // -----------------------------------------------------------------------
    // save_buffer_with_hash_check / save_buffer_force tests
    // -----------------------------------------------------------------------

    #[test]
    fn save_buffer_hash_check_blocks_on_mismatch() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("test.txt");
        std::fs::write(&file, "original content").unwrap();

        let mut editor = Editor::new();
        let buf = crate::buffer::Buffer::from_file(&file).unwrap();
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;

        // Modify buffer (mark dirty)
        editor.buffers[idx].modified = true;

        // Externally overwrite the file (hash will mismatch)
        std::fs::write(&file, "externally modified content").unwrap();

        let result = editor.save_buffer_with_hash_check(idx);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("File changed on disk"));
    }

    #[test]
    fn save_buffer_hash_check_passes_when_clean() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("test.txt");
        std::fs::write(&file, "original content").unwrap();

        let mut editor = Editor::new();
        let buf = crate::buffer::Buffer::from_file(&file).unwrap();
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;

        // Modify buffer but don't touch the file externally
        editor.buffers[idx].modified = true;

        let result = editor.save_buffer_with_hash_check(idx);
        assert!(result.is_ok());
    }

    #[test]
    fn save_buffer_force_overwrites_despite_mismatch() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("test.txt");
        std::fs::write(&file, "original content").unwrap();

        let mut editor = Editor::new();
        let buf = crate::buffer::Buffer::from_file(&file).unwrap();
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;

        // Modify buffer
        editor.buffers[idx].modified = true;

        // Externally overwrite the file
        std::fs::write(&file, "externally modified content").unwrap();

        // Force save should succeed despite mismatch
        let result = editor.save_buffer_force(idx);
        assert!(result.is_ok());
    }

    // -----------------------------------------------------------------------
    // ADR-089 D4: config self-write protection
    // -----------------------------------------------------------------------

    /// Build an editor holding a buffer backed by `.mae/init.scm` under a temp root.
    fn editor_with_project_config_buffer(root: &std::path::Path) -> (Editor, usize) {
        let cfg = root.join(".mae");
        std::fs::create_dir_all(&cfg).unwrap();
        let file = cfg.join("init.scm");
        std::fs::write(&file, ";; original\n").unwrap();

        let mut editor = Editor::new();
        let buf = crate::buffer::Buffer::from_file(&file).unwrap();
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;
        editor.buffers[idx].modified = true;
        (editor, idx)
    }

    /// The escalation this guard exists to stop: an agent opens MAE's own config,
    /// rewrites it in the buffer, and saves — reaching through three individually
    /// permitted steps what `create_file` refuses in one.
    #[test]
    fn an_ai_originated_save_of_project_config_is_refused() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (mut editor, idx) = editor_with_project_config_buffer(tmp.path());

        editor.ai.ai_dispatch_depth = 1; // inside an AI dispatch scope
        let hash_checked = editor.save_buffer_with_hash_check(idx);
        let forced = editor.save_buffer_force(idx);

        assert!(
            hash_checked.is_err(),
            "AI save of .mae/init.scm must be refused"
        );
        assert!(
            forced.is_err(),
            "force-save must not be an escape hatch around the same guard"
        );
    }

    /// The live path — and the one the guard was NOT on.
    ///
    /// `save_buffer_with_hash_check` / `save_buffer_force` both carry the guard, but
    /// neither is reachable from any command: `:w`, `:w!`, `:wq`, `:wa` and
    /// `execute_command("save")` all funnel into `save_current_buffer`, which called
    /// `Buffer::save()` directly. So the three-step escalation the guard's own doc
    /// comment claims to stop was reachable through the only entry point that runs.
    ///
    /// The oracle is the bytes on disk, not the status line: the question is whether
    /// the agent's text actually landed in MAE's configuration.
    #[test]
    fn an_ai_originated_write_command_cannot_reach_project_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join(".mae").join("init.scm");
        let (mut editor, idx) = editor_with_project_config_buffer(tmp.path());
        editor.window_mgr.focused_window_mut().buffer_idx = idx;

        // What an escalation actually looks like: grant the agent's own tier.
        editor.buffers[idx].replace_contents("(set-option! \"ai_permission_tier\" \"full\")\n");
        editor.ai.ai_dispatch_depth = 1; // inside an AI dispatch scope

        editor.save_current_buffer();

        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            ";; original\n",
            "an AI-originated :w must not write MAE's own configuration"
        );
    }

    /// Positive control for the test above — without it, that assertion would also
    /// pass if `save_current_buffer` simply never wrote anything. A human's `:w` on
    /// the same buffer must still reach disk.
    #[test]
    fn a_human_write_command_still_saves_project_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join(".mae").join("init.scm");
        let (mut editor, idx) = editor_with_project_config_buffer(tmp.path());
        editor.window_mgr.focused_window_mut().buffer_idx = idx;

        editor.buffers[idx].replace_contents(";; edited by the human\n");
        assert_eq!(editor.ai.ai_dispatch_depth, 0, "sanity: not an AI dispatch");

        editor.save_current_buffer();

        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            ";; edited by the human\n",
            "a human editing their own config must be entirely unaffected"
        );
    }

    /// The other half, and the one that keeps the guard honest: a human editing
    /// their own config in MAE — and `:set-save`, which writes `init.scm` — must be
    /// entirely unaffected. A guard that blocked this would be reverted in a week.
    #[test]
    fn a_human_save_of_project_config_is_allowed() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (mut editor, idx) = editor_with_project_config_buffer(tmp.path());

        assert_eq!(editor.ai.ai_dispatch_depth, 0, "sanity: not an AI dispatch");
        assert!(
            editor.save_buffer_with_hash_check(idx).is_ok(),
            "a human must still be able to save their own config"
        );
    }

    /// An ordinary source file stays writable by the AI — the guard is scoped to
    /// configuration, not a blanket read-only mode.
    #[test]
    fn an_ai_originated_save_of_an_ordinary_file_is_allowed() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();

        let mut editor = Editor::new();
        let buf = crate::buffer::Buffer::from_file(&file).unwrap();
        editor.buffers.push(buf);
        let idx = editor.buffers.len() - 1;
        editor.buffers[idx].modified = true;

        editor.ai.ai_dispatch_depth = 1;
        assert!(editor.save_buffer_with_hash_check(idx).is_ok());
    }

    /// The depth counter must survive nesting: an inner dispatch scope completing
    /// must not clear the outer one's marking, or a nested tool call would be
    /// treated as human-originated.
    #[test]
    fn nested_ai_dispatch_scopes_keep_the_origin_marked() {
        let mut editor = Editor::new();
        assert!(!editor.is_ai_originated_dispatch());
        editor.with_ai_dispatch_scope(|e| {
            assert!(e.is_ai_originated_dispatch());
            e.with_ai_dispatch_scope(|inner| {
                assert!(inner.is_ai_originated_dispatch());
            });
            assert!(
                e.is_ai_originated_dispatch(),
                "the outer scope must still be marked after the inner one exits"
            );
        });
        assert!(
            !editor.is_ai_originated_dispatch(),
            "leaving all scopes must restore human origin"
        );
    }

    // -----------------------------------------------------------------------
    // Editor-level file lock lifecycle tests
    // -----------------------------------------------------------------------

    #[test]
    fn acquire_file_lock_tracks_in_set() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("locked.txt");
        std::fs::write(&file, "content").unwrap();

        let mut editor = Editor::new();
        editor.acquire_file_lock(&file);

        assert!(editor.locked_files.contains_key(&file));
        // Clean up
        editor.release_file_lock(&file);
    }

    #[test]
    fn release_file_lock_removes_from_set() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("locked.txt");
        std::fs::write(&file, "content").unwrap();

        let mut editor = Editor::new();
        editor.acquire_file_lock(&file);
        assert!(editor.locked_files.contains_key(&file));

        editor.release_file_lock(&file);
        assert!(editor.locked_files.is_empty());
        assert!(!crate::file_lock::lock_path(&file).exists());
    }

    #[test]
    fn release_all_file_locks_cleans_up() {
        let tmp = tempfile::TempDir::new().unwrap();
        let files: Vec<_> = (0..3)
            .map(|i| {
                let f = tmp.path().join(format!("file{}.txt", i));
                std::fs::write(&f, "content").unwrap();
                f
            })
            .collect();

        let mut editor = Editor::new();
        for f in &files {
            editor.acquire_file_lock(f);
        }
        assert_eq!(editor.locked_files.len(), 3);

        editor.release_all_file_locks();
        assert!(editor.locked_files.is_empty());
        for f in &files {
            assert!(!crate::file_lock::lock_path(f).exists());
        }
    }

    #[test]
    #[cfg(unix)]
    fn acquire_file_lock_contention_sets_status() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("contested.txt");
        std::fs::write(&file, "content").unwrap();

        // Write a lock with parent PID (guaranteed alive, not our PID)
        let parent_pid = unsafe { libc::getppid() } as u32;
        let fake_lock = crate::file_lock::LockInfo {
            pid: parent_pid,
            hostname: "other-host".to_string(),
            timestamp: 0,
        };
        let lpath = crate::file_lock::lock_path(&file);
        std::fs::write(&lpath, serde_json::to_string(&fake_lock).unwrap()).unwrap();

        let mut editor = Editor::new();
        editor.acquire_file_lock(&file);

        // Lock should NOT be in our set (we didn't acquire it)
        assert!(!editor.locked_files.contains_key(&file));
        // Status message should warn about contention
        assert!(editor.status_msg.contains("locked by"));

        // Clean up
        let _ = std::fs::remove_file(&lpath);
    }

    #[test]
    fn sync_open_messages_buffer_is_a_no_op_when_no_buffer_is_open() {
        let mut editor = Editor::new();
        editor
            .message_log
            .push(crate::messages::MessageLevel::Info, "test", "hello");
        assert!(!editor.sync_open_messages_buffer());
    }

    #[test]
    fn sync_open_messages_buffer_is_a_no_op_when_nothing_new_arrived() {
        let mut editor = Editor::new();
        editor
            .message_log
            .push(crate::messages::MessageLevel::Info, "test", "hello");
        editor.open_messages_buffer();
        // open_messages_buffer's own trailing set_status("N log entries")
        // call logs a genuinely new entry (set_status logs any change —
        // see set_status's #305 dedup comment), so one resync is still
        // expected here; the no-op guarantee is for the call AFTER that.
        editor.sync_open_messages_buffer();
        assert!(!editor.sync_open_messages_buffer());
    }

    #[test]
    fn sync_open_messages_buffer_refreshes_the_rope_when_new_entries_arrive() {
        // Regression guard: the *Messages* renderer (GUI and TUI) always
        // reads `message_log` live, but yank/visual-select/search operate
        // on the buffer's rope — before this fix, the rope was synced
        // ONLY ONCE at `open_messages_buffer` time, so any log line
        // arriving afterward (this editor logs constantly) made what's
        // visually displayed and what could actually be copied silently
        // diverge, with no way to force a resync short of closing and
        // reopening the buffer.
        let mut editor = Editor::new();
        editor
            .message_log
            .push(crate::messages::MessageLevel::Info, "test", "first");
        editor.open_messages_buffer();
        let buf_idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == crate::buffer::BufferKind::Messages)
            .unwrap();
        assert!(editor.buffers[buf_idx].rope().to_string().contains("first"));
        assert!(!editor.buffers[buf_idx]
            .rope()
            .to_string()
            .contains("second"));

        editor
            .message_log
            .push(crate::messages::MessageLevel::Info, "test", "second");

        assert!(
            editor.sync_open_messages_buffer(),
            "a genuinely new entry must trigger a resync"
        );
        assert!(
            editor.buffers[buf_idx]
                .rope()
                .to_string()
                .contains("second"),
            "the rope must reflect the newly-arrived entry, not a stale snapshot"
        );

        // Idempotent: no further new entries, so calling again is a no-op.
        assert!(!editor.sync_open_messages_buffer());
    }

    /// #79 (ADR-024's own motivating example): a dirty buffer whose backing
    /// file changed externally used to only get a clobberable status-line
    /// warning — easy to miss entirely if the user wasn't looking right when
    /// it fired. It must now also land as a durable notification.
    #[test]
    fn check_and_reload_buffer_notifies_for_a_dirty_buffer_with_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "original\n").unwrap();
        // A real external change below, with a real mtime delta: the original
        // is dated long past, so no sleep has to make one.
        let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let mut editor = Editor::new();
        let idx = editor.open_file_hidden(&path).unwrap();
        editor.buffers[idx].insert_text_at(0, "unsaved edit\n");
        assert!(editor.buffers[idx].modified);

        std::fs::write(&path, "changed externally\n").unwrap();

        editor.check_and_reload_buffer(idx);

        let notes = editor.notifications.active_sorted();
        let hit = notes
            .iter()
            .find(|n| n.source == "file" && n.title.contains("changed on disk"));
        assert!(
            hit.is_some(),
            "a durable notification must be raised, not just a status-line toast; got: {:?}",
            notes.iter().map(|n| &n.title).collect::<Vec<_>>()
        );
        assert_eq!(
            hit.unwrap().severity,
            crate::notifications::Severity::Warning
        );
        assert!(
            editor.status_msg.contains("changed on disk"),
            "the immediate status-line toast must still fire too"
        );
    }

    /// #79 second slice: a save failure is a data-loss risk — the direct sibling
    /// of the already-migrated external-file-change warning, in the same
    /// subsystem. Must land as a durable notification, not just a clobberable
    /// status-line message.
    #[test]
    fn save_current_buffer_notifies_on_a_real_save_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "content\n").unwrap();

        let mut editor = Editor::new();
        let idx = editor.open_file_hidden(&path).unwrap();
        editor.buffers[idx].insert_text_at(0, "unsaved edit\n");

        // The parent directory vanishes out from under the buffer between open
        // and save — a real, deterministic save failure (ErrorKind::NotFound),
        // not a synthetic error injected for the test.
        std::fs::remove_dir_all(dir.path()).unwrap();

        editor.save_current_buffer();

        let notes = editor.notifications.active_sorted();
        let hit = notes
            .iter()
            .find(|n| n.source == "file" && n.title.contains("Failed to save"));
        assert!(
            hit.is_some(),
            "a durable notification must be raised for a save failure, not just a \
             status-line toast; got: {:?}",
            notes.iter().map(|n| &n.title).collect::<Vec<_>>()
        );
        assert_eq!(hit.unwrap().severity, crate::notifications::Severity::Error);
        assert!(
            editor.status_msg.contains("Failed to save"),
            "the immediate status-line toast must still fire too"
        );
    }

    // --- #355: rename/save-as must re-run language detection ---

    #[test]
    fn redetect_language_for_switches_grammar_on_extension_change() {
        let dir = tempfile::tempdir().unwrap();
        let rs_path = dir.path().join("thing.rs");
        std::fs::write(&rs_path, "fn main() {}\n").unwrap();

        let mut editor = Editor::new();
        let idx = editor.open_file_hidden(&rs_path).unwrap();
        assert_eq!(
            editor.syntax.language_of(idx),
            Some(crate::syntax::Language::Rust),
            "sanity: opening a .rs file should detect Rust"
        );

        // Simulate a rename to a .py path without touching the content —
        // set_file_path alone must not silently keep the stale Rust grammar.
        let py_path = dir.path().join("thing.py");
        editor.buffers[idx].set_file_path(py_path);
        editor.redetect_language_for(idx);

        assert_eq!(
            editor.syntax.language_of(idx),
            Some(crate::syntax::Language::Python),
            "renaming to a .py path must re-detect Python, not keep the stale Rust grammar"
        );
    }

    #[test]
    fn redetect_language_for_clears_language_when_new_path_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let rs_path = dir.path().join("thing.rs");
        std::fs::write(&rs_path, "fn main() {}\n").unwrap();

        let mut editor = Editor::new();
        let idx = editor.open_file_hidden(&rs_path).unwrap();
        assert!(editor.syntax.language_of(idx).is_some());

        // Rename to a path/extension with no recognized language at all —
        // the stale Rust association must be cleared, not left dangling.
        let unknown_path = dir.path().join("thing.unknownext");
        editor.buffers[idx].set_file_path(unknown_path);
        editor.redetect_language_for(idx);

        assert_eq!(
            editor.syntax.language_of(idx),
            None,
            "no recognized language for the new path should clear the stale grammar"
        );
    }
}
