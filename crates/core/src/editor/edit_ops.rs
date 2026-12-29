use crate::Mode;

use super::{EditRecord, Editor};
use crate::buffer::Buffer;

impl Editor {
    /// Insert text after the current cursor line. Used by `:read` and `:r`.
    /// Sets a status message with the number of lines inserted.
    pub fn insert_lines_after_cursor(&mut self, text: &str) {
        let idx = self.active_buffer_idx();
        let win = self.window_mgr.focused_window();
        let row = win.cursor_row;
        let buf = &self.buffers[idx];

        let line_count = buf.rope().len_lines();
        let insert_pos = if row + 1 >= line_count {
            // At or past the last line — append at end
            buf.rope().len_chars()
        } else {
            buf.rope().line_to_char(row + 1)
        };

        // Ensure we start on a new line if needed
        let needs_newline = if insert_pos > 0 {
            buf.rope().char(insert_pos - 1) != '\n'
        } else {
            false
        };

        let trimmed = text.trim_end_matches('\n');
        let to_insert = if needs_newline {
            format!("\n{}\n", trimmed)
        } else {
            format!("{}\n", trimmed)
        };

        self.buffers[idx].insert_text_at(insert_pos, &to_insert);

        let inserted_lines = text.lines().count();
        self.set_status(format!("{} lines inserted", inserted_lines));
    }
}

impl Editor {
    /// Join current line with the next: remove newline, collapse leading whitespace to one space.
    pub(crate) fn join_line(&mut self) {
        let idx = self.active_buffer_idx();
        let row = self.window_mgr.focused_window().cursor_row;
        let line_count = self.buffers[idx].line_count();
        if row + 1 >= line_count {
            return; // last line, nothing to join
        }
        // Find the newline at end of current line
        let line_start = self.buffers[idx].rope().line_to_char(row);
        let line_chars = self.buffers[idx].rope().line(row).len_chars();
        let newline_pos = line_start + line_chars - 1; // position of '\n'

        // Count leading whitespace on next line
        let next_line_text = self.buffers[idx].line_text(row + 1);
        let leading_ws: usize = next_line_text
            .chars()
            .take_while(|c| c.is_whitespace() && *c != '\n')
            .count();

        // Delete from newline through leading whitespace of next line
        let delete_end = newline_pos + 1 + leading_ws;

        // Insert a single space (unless current line was empty or next line was empty after stripping)
        let next_remaining = &next_line_text[next_line_text
            .char_indices()
            .nth(leading_ws)
            .map(|(i, _)| i)
            .unwrap_or(next_line_text.len())..];
        let next_has_content = !next_remaining.is_empty() && next_remaining != "\n";

        self.buffers[idx].begin_undo_group();
        self.buffers[idx].delete_range(newline_pos, delete_end);
        if next_has_content {
            self.buffers[idx].insert_text_at(newline_pos, " ");
        }
        self.buffers[idx].end_undo_group();
    }

    /// Fill (hard-wrap) the current paragraph at `fill_column`.
    /// Joins paragraph lines, then re-wraps at the fill column, preserving
    /// list-item hanging indent (Emacs `fill-paragraph` / `M-q`).
    pub(crate) fn fill_paragraph(&mut self) {
        let idx = self.active_buffer_idx();
        let row = self.window_mgr.focused_window().cursor_row;
        let line_count = self.buffers[idx].line_count();
        let fill_col = self.fill_column;

        // Find paragraph boundaries: contiguous non-blank lines sharing the
        // same leading indent pattern. A blank line or heading/directive breaks.
        let is_blank = |r: usize| -> bool {
            let t = self.buffers[idx].line_text(r);
            t.trim().is_empty()
        };
        let is_boundary = |r: usize| -> bool {
            let t = self.buffers[idx].line_text(r);
            let trimmed = t.trim();
            trimmed.is_empty()
                || trimmed.starts_with("#+")
                || trimmed.starts_with("* ")
                || trimmed.starts_with("** ")
        };

        if is_blank(row) {
            return;
        }

        // Scan backward.
        let mut para_start = row;
        while para_start > 0 && !is_boundary(para_start - 1) {
            para_start -= 1;
        }
        // Scan forward.
        let mut para_end = row; // inclusive
        while para_end + 1 < line_count && !is_boundary(para_end + 1) {
            para_end += 1;
        }

        // Determine indent from first line (detect list markers).
        let first_line = self.buffers[idx].line_text(para_start);
        let first_chars: Vec<char> = first_line
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .collect();
        let content_indent = crate::wrap::content_indent_len(&first_chars, self.width_policy());
        let leading_ws: usize = first_chars
            .iter()
            .take_while(|c| **c == ' ' || **c == '\t')
            .count();

        // Collect paragraph text: first line keeps its full prefix, continuation
        // lines are stripped of leading whitespace.
        let mut words = String::new();
        for r in para_start..=para_end {
            let text = self.buffers[idx].line_text(r);
            let trimmed = text.trim_end_matches('\n').trim_end_matches('\r');
            if r == para_start {
                words.push_str(trimmed);
            } else {
                let stripped = trimmed.trim_start();
                if !words.is_empty() && !stripped.is_empty() {
                    words.push(' ');
                }
                words.push_str(stripped);
            }
        }

        // Re-wrap at fill_column with hanging indent.
        let _prefix_first = &" ".repeat(leading_ws);
        let prefix_cont = &" ".repeat(content_indent);
        let first_line_width = fill_col.saturating_sub(leading_ws);
        let cont_line_width = fill_col.saturating_sub(content_indent);

        // Split into words and reflow.
        let content_start = if content_indent > leading_ws {
            // First line has a list marker — keep it
            content_indent.min(words.len())
        } else {
            leading_ws.min(words.len())
        };

        let first_prefix_text = &words[..content_start];
        let body = &words[content_start..];
        let body_words: Vec<&str> = body.split_whitespace().collect();

        let mut result = String::new();
        let mut current_line = String::from(first_prefix_text);
        let mut is_first_line = true;

        for word in &body_words {
            let avail = if is_first_line {
                first_line_width
            } else {
                cont_line_width
            };
            let line_content_len = if is_first_line {
                current_line.len() - leading_ws
            } else {
                current_line.len() - content_indent
            };

            if line_content_len > 0 && line_content_len + 1 + word.len() > avail {
                result.push_str(&current_line);
                result.push('\n');
                current_line = format!("{}{}", prefix_cont, word);
                is_first_line = false;
            } else {
                if line_content_len > 0 {
                    current_line.push(' ');
                }
                current_line.push_str(word);
            }
        }
        if !current_line.is_empty() || body_words.is_empty() {
            result.push_str(&current_line);
        }
        // Don't add trailing newline — the buffer already has one after the paragraph.

        // Replace the paragraph range in the buffer.
        let start_char = self.buffers[idx].rope().line_to_char(para_start);
        let end_char = if para_end + 1 < line_count {
            self.buffers[idx].rope().line_to_char(para_end + 1)
        } else {
            self.buffers[idx].rope().len_chars()
        };
        // Include the newline after the last paragraph line if it exists.
        let replacement = if para_end + 1 < line_count {
            format!("{}\n", result)
        } else {
            result
        };

        self.buffers[idx].begin_undo_group();
        self.buffers[idx].delete_range(start_char, end_char);
        self.buffers[idx].insert_text_at(start_char, &replacement);
        self.buffers[idx].end_undo_group();

        // Move cursor to start of paragraph.
        let win = self.window_mgr.focused_window_mut();
        win.cursor_row = para_start;
        win.cursor_col = 0;
        win.clamp_cursor(&self.buffers[idx]);
    }

    /// Toggle the case of the character under the cursor and advance.
    pub(crate) fn toggle_case_at_cursor(&mut self) {
        let idx = self.active_buffer_idx();
        let win = self.window_mgr.focused_window();
        let row = win.cursor_row;
        let col = win.cursor_col;
        let line_len = self.buffers[idx].line_byte_len(row);
        if col >= line_len {
            return;
        }
        let offset = self.buffers[idx].char_offset_at(row, col);
        let ch = self.buffers[idx].rope().char(offset);
        let toggled: String = if ch.is_uppercase() {
            ch.to_lowercase().collect()
        } else {
            ch.to_uppercase().collect()
        };
        self.buffers[idx].begin_undo_group();
        self.buffers[idx].delete_range(offset, offset + 1);
        self.buffers[idx].insert_text_at(offset, &toggled);
        self.buffers[idx].end_undo_group();
        // Advance cursor
        let win = self.window_mgr.focused_window_mut();
        let new_line_len = self.buffers[idx].line_byte_len(row);
        if col + 1 < new_line_len {
            win.cursor_col = col + 1;
        }
    }

    /// Open the undo group of a change command. Called before its first
    /// mutation, so the removed text and the typed text are one undo entry;
    /// `enter_insert_for_change` must follow.
    pub(crate) fn begin_change(&mut self) {
        let idx = self.active_buffer_idx();
        self.buffers[idx].begin_undo_group();
    }

    /// Enter insert mode from a change command, recording state for dot-repeat.
    /// If the current buffer is a Shell buffer, enters ShellInsert instead.
    pub(crate) fn enter_insert_for_change(&mut self, command: &str) {
        let idx = self.active_buffer_idx();
        if self.buffers[idx].kind == crate::BufferKind::Shell {
            self.set_mode(Mode::ShellInsert);
            self.buffers[idx].end_undo_group();
            return;
        }
        let win = self.window_mgr.focused_window();
        let offset = self.buffers[idx].char_offset_at(win.cursor_row, win.cursor_col);
        self.begin_recorded_session(command, offset);
        // Ends `begin_change`'s level; the session's stays open.
        self.buffers[idx].end_undo_group();
        self.set_mode(Mode::Insert);
        if self.mode != Mode::Insert {
            // Refused by the buffer: no insert exit will close the group.
            self.buffers[idx].end_insert_group();
        }
    }

    /// Start the insert session `.` will record: where typing begins, in
    /// which window, and the undo group it types into.
    pub(crate) fn begin_recorded_session(&mut self, command: &str, offset: usize) {
        let idx = self.active_buffer_idx();
        self.vi.insert_start_offset = Some(offset);
        self.vi.insert_start_len = self.buffers[idx].rope().len_chars();
        self.vi.insert_window = Some(self.window_mgr.focused_id());
        self.vi.insert_initiated_by = Some(command.to_string());
        self.buffers[idx].begin_insert_group();
    }

    /// Keep each insert group with the focused insert session. Focus can leave
    /// a session without ending it (mouse, window or buffer switch, an agent's
    /// action); a group left behind would absorb later edits of that buffer.
    pub fn reconcile_insert_groups(&mut self) {
        // An agent dispatch moves focus for its own duration only.
        if self.is_ai_originated_dispatch() {
            return;
        }
        let active = self.active_buffer_idx();
        // `C-o` leaves Insert mode for one command inside the session.
        let live = self.mode == Mode::Insert || self.vi.insert_mode_oneshot_normal;
        let mut departed = None;
        for (i, buf) in self.buffers.iter_mut().enumerate() {
            if buf.has_insert_group() && !(i == active && live) {
                buf.end_insert_group();
                buf.insert_suspended = true;
                if i != active {
                    departed = Some(i);
                }
            }
        }
        let moved = departed.is_some();
        if let Some(i) = departed {
            self.finalize_departed_insert(i);
            // Offsets and block rows of that session do not apply elsewhere.
            self.vi.insert_start_offset = None;
            self.vi.pending_block_insert = None;
        }
        let orphaned = std::mem::take(&mut self.vi.insert_session_orphaned);
        if self.mode == Mode::Insert && (moved || orphaned || self.buffers[active].insert_suspended)
        {
            self.buffers[active].begin_insert_group();
        }
    }

    /// Return to the insert session `C-o` stepped out of, on whatever buffer
    /// its one command left focused.
    pub fn resume_insert_after_oneshot(&mut self) {
        self.vi.insert_mode_oneshot_normal = false;
        self.set_mode(Mode::Insert);
        if self.mode == Mode::Insert {
            let idx = self.active_buffer_idx();
            self.buffers[idx].begin_insert_group();
        }
    }

    /// Remove a buffer from the list. Every removal goes through here, so the
    /// index-keyed state is rekeyed and an insert session it held is dropped.
    /// The caller retargets windows, then `reconcile_insert_groups` moves the
    /// session on.
    pub fn remove_buffer(&mut self, idx: usize) -> Buffer {
        let gone = self.buffers.remove(idx);
        self.notify_buffer_removed(idx);
        self.release_session_of(&gone);
        gone
    }

    /// Put a new buffer in an existing slot (revert, a regenerated view).
    pub fn replace_buffer(&mut self, idx: usize, buffer: Buffer) {
        let gone = std::mem::replace(&mut self.buffers[idx], buffer);
        self.release_session_of(&gone);
    }

    /// The change in progress is gone with its buffer: its offsets and block
    /// rows apply nowhere else, and `.` must not replay an older change.
    fn release_session_of(&mut self, gone: &Buffer) {
        if gone.has_insert_group() {
            self.forget_change_in_progress();
            self.vi.insert_session_orphaned = true;
        }
    }

    fn forget_change_in_progress(&mut self) {
        self.vi.insert_start_offset = None;
        self.vi.insert_initiated_by = None;
        self.vi.pending_block_insert = None;
        self.vi.last_edit = None;
    }

    /// Reload a buffer from its file, in place.
    pub fn reload_buffer(&mut self, idx: usize) -> std::io::Result<()> {
        self.buffers[idx].reload_from_disk()?;
        self.text_replaced(idx);
        Ok(())
    }

    /// Put `rope` in place of a buffer's text (recover, format). The result is
    /// not what was loaded or saved, so the buffer is modified.
    pub(crate) fn replace_buffer_rope(&mut self, idx: usize, rope: ropey::Rope) {
        self.buffers[idx].replace_rope(rope);
        self.buffers[idx].modified = true;
        self.text_replaced(idx);
    }

    /// Whether the insert session under way is on buffer `idx`. The buffer's
    /// own group does not say: loading a document state drops it.
    fn insert_session_on(&self, idx: usize) -> bool {
        let live = self.mode == Mode::Insert || self.vi.insert_mode_oneshot_normal;
        let in_session_window = self
            .vi
            .insert_window
            .and_then(|id| self.window_mgr.window(id))
            .is_some_and(|w| w.buffer_idx == idx);
        self.buffers[idx].has_insert_group()
            || (live && (idx == self.active_buffer_idx() || in_session_window))
    }

    /// The text of buffer `idx` was replaced as a whole. Every such replacement
    /// of a buffer a user edits ends here. An insert session on it goes on, but
    /// what it recorded of the old text is dropped: its offsets and block rows,
    /// and the change `.` would repeat. So are the expanded selections; cursors
    /// and selections are clamped, search matches recomputed, and a language
    /// server is sent the new text. A babel edit buffer opened from it can no
    /// longer commit (see [`Buffer::text_epoch`]).
    pub fn text_replaced(&mut self, idx: usize) {
        if self.insert_session_on(idx) {
            self.forget_change_in_progress();
        }
        self.vi.syntax_selection_stack.clear();
        self.clamp_all_cursors();
        // Matches belong to the buffer on screen, which `idx` may not be.
        self.recompute_search_matches();
        self.lsp_notify_did_change_for_buffer(idx);
    }

    /// The dot-repeat record a normal insert exit would leave, for a session
    /// focus has already left. Its end is known from how much the buffer grew,
    /// and trusted only if the session's own window has its cursor for that
    /// buffer there; failing that, `.` repeats nothing rather than an older
    /// change.
    fn finalize_departed_insert(&mut self, idx: usize) {
        let Some(command) = self.vi.insert_initiated_by.take() else {
            return;
        };
        let buf = &self.buffers[idx];
        let start = self
            .vi
            .insert_start_offset
            .filter(|_| self.vi.pending_block_insert.is_none());
        let end = start.and_then(|start| {
            let typed = buf
                .rope()
                .len_chars()
                .checked_sub(self.vi.insert_start_len)?;
            Some(start + typed)
        });
        let session = self.vi.insert_window;
        let cursor = self
            .window_mgr
            .iter_windows()
            .find(|w| Some(w.id) == session)
            .and_then(|w| {
                if w.buffer_idx == idx {
                    Some((w.cursor_row, w.cursor_col))
                } else {
                    let saved = w.saved_view_states.get(&idx);
                    saved.map(|s| (s.cursor_row, s.cursor_col))
                }
            })
            .filter(|&(row, col)| {
                row < buf.line_count() && Some(buf.char_offset_at(row, col)) == end
            });
        let (Some(start), Some(end), Some((row, col))) = (start, end, cursor) else {
            self.vi.last_edit = None;
            self.lsp_notify_did_change_for_buffer(idx);
            return;
        };
        self.vi.last_edit = Some(EditRecord {
            command,
            inserted_text: (end > start).then(|| buf.text_range(start, end)),
            char_arg: None,
            count: None,
        });
        self.lsp_notify_did_change_for_buffer(idx);
        self.record_change_at(idx, row, col);
    }

    /// Everything leaving an insert session does short of switching mode:
    /// the one path for `enter-normal-mode` and dot-repeat.
    pub(crate) fn finish_insert_session(&mut self) {
        self.finalize_insert_for_repeat();

        let idx = self.active_buffer_idx();
        if let Some((min_row, max_row, col)) = self.vi.pending_block_insert.take() {
            if let Some(ref edit) = self.vi.last_edit {
                if let Some(ref text) = edit.inserted_text {
                    if !text.is_empty() {
                        for row in (min_row + 1..=max_row).rev() {
                            if row < self.buffers[idx].line_count() {
                                let line_start = self.buffers[idx].rope().line_to_char(row);
                                let line_len = self.buffers[idx]
                                    .line_text(row)
                                    .trim_end_matches('\n')
                                    .chars()
                                    .count();
                                let ins_col = col.min(line_len);
                                self.buffers[idx].insert_text_at(line_start + ins_col, text);
                            }
                        }
                    }
                }
            }
        }
        for buf in &mut self.buffers {
            buf.end_insert_group();
        }
        self.buffers[idx].insert_suspended = false;

        let win = self.window_mgr.focused_window_mut();
        if win.cursor_col > 0 {
            win.cursor_col -= 1;
        }
        let w = self.window_mgr.focused_window();
        self.vi.last_insert_pos = Some((idx, w.cursor_row, w.cursor_col));
    }

    /// Called when exiting insert mode to finalize the dot-repeat record.
    /// Captures any text that was typed during the insert session.
    pub fn finalize_insert_for_repeat(&mut self) {
        if let (Some(cmd), Some(start_offset)) = (
            self.vi.insert_initiated_by.take(),
            self.vi.insert_start_offset.take(),
        ) {
            let idx = self.active_buffer_idx();
            let win = self.window_mgr.focused_window();
            let current_offset = self.buffers[idx].char_offset_at(win.cursor_row, win.cursor_col);
            // The cursor is at the end of what was inserted (or beyond).
            // In insert mode the cursor is *after* the last inserted char,
            // so the inserted text is start_offset..current_offset.
            let inserted = if current_offset > start_offset {
                Some(self.buffers[idx].text_range(start_offset, current_offset))
            } else {
                None
            };
            self.vi.last_edit = Some(EditRecord {
                command: cmd,
                inserted_text: inserted,
                char_arg: None,
                count: None,
            });
            // Notify LSP of the full insert-session content so queries during
            // the next idle tick reflect typed text.
            self.lsp_notify_did_change();
            // Capture the edit position for `g;` / `g,` navigation.
            self.record_change();
        }
    }

    /// Record a non-insert edit for dot-repeat (delete, paste, etc.).
    /// Also invalidates cached search matches since buffer content changed,
    /// and queues an LSP didChange so language servers stay in sync with
    /// the dirty buffer.
    pub fn record_edit(&mut self, command: &str) {
        self.search_state.matches.clear();
        self.vi.last_edit = Some(EditRecord {
            command: command.to_string(),
            inserted_text: None,
            char_arg: None,
            count: None,
        });
        self.lsp_notify_did_change();
        self.record_change();
    }

    /// Record a non-insert edit with count for dot-repeat.
    /// Also invalidates cached search matches since buffer content changed,
    /// and queues an LSP didChange so language servers stay in sync.
    pub(crate) fn record_edit_with_count(&mut self, command: &str, count: Option<usize>) {
        self.search_state.matches.clear();
        self.vi.last_edit = Some(EditRecord {
            command: command.to_string(),
            inserted_text: None,
            char_arg: None,
            count,
        });
        self.lsp_notify_did_change();
        self.record_change();
    }

    /// Replay the last recorded edit (dot-repeat).
    pub(crate) fn replay_last_edit(&mut self) {
        let record = match self.vi.last_edit.clone() {
            Some(r) => r,
            None => return,
        };

        // Restore count prefix from the recorded edit so the repeated
        // dispatch uses the same count as the original.
        self.vi.count_prefix = record.count;

        // The whole repeat is one undo entry, whatever it replays.
        let idx = self.active_buffer_idx();
        self.buffers[idx].begin_undo_group();
        let session = self.buffers[idx].take_insert_group();
        self.replay_record(record);
        self.buffers[idx].restore_insert_group(session);
        self.buffers[idx].end_undo_group();
    }

    fn replay_record(&mut self, record: EditRecord) {
        match record.command.as_str() {
            "replace-char" => {
                if let Some(ch) = record.char_arg {
                    self.dispatch_char_motion("replace-char", ch);
                }
            }
            _ => self.replay_command(record),
        }
    }

    /// Re-dispatch a recorded command. Whatever entered an insert mode is
    /// finished here, so no session or group stays open.
    fn replay_command(&mut self, record: EditRecord) {
        // A block insert still pending (`C-o .`) is not this repeat's.
        let block = self.vi.pending_block_insert.take();
        let mode_before = self.mode;
        self.dispatch_builtin(&record.command);
        let entered = matches!(self.mode, Mode::Insert | Mode::ShellInsert)
            && (self.mode != mode_before || record.inserted_text.is_some());
        if entered {
            self.finish_replayed_session(record);
        }
        self.vi.pending_block_insert = block;
    }

    /// Type the recorded text into the session just entered and leave it.
    fn finish_replayed_session(&mut self, record: EditRecord) {
        if self.mode == Mode::Insert {
            if let Some(ref text) = record.inserted_text {
                self.insert_replayed_text(text);
            }
            self.finish_insert_session();
        }
        self.set_mode(Mode::Normal);
        // The session just finished recorded itself; keep the original record.
        self.vi.last_edit = Some(record);
    }

    /// Type a repeated session's text at the cursor and move past it.
    fn insert_replayed_text(&mut self, text: &str) {
        let idx = self.active_buffer_idx();
        let win = self.window_mgr.focused_window();
        let offset = self.buffers[idx].char_offset_at(win.cursor_row, win.cursor_col);
        self.buffers[idx].insert_text_at(offset, text);
        let new_offset = offset + text.chars().count();
        let rope = self.buffers[idx].rope();
        let new_row = rope.char_to_line(new_offset.min(rope.len_chars().saturating_sub(1)));
        let new_col = self.buffers[idx].byte_col_of_char_offset(new_row, new_offset);
        let win = self.window_mgr.focused_window_mut();
        win.cursor_row = new_row;
        win.cursor_col = new_col;
    }

    /// Apply a pending operator after a motion has moved the cursor.
    /// Called from the key handling layer after a motion completes while
    /// `pending_operator` is set. Computes the range between the saved
    /// start position and the current cursor, then applies d/c/y.
    pub fn apply_pending_operator(&mut self) {
        self.apply_pending_operator_for_motion("");
    }

    /// Apply the pending operator with knowledge of which motion triggered it.
    pub fn apply_pending_operator_for_motion(&mut self, motion_cmd: &str) {
        let Some(op) = self.vi.pending_operator.take() else {
            return;
        };
        let Some((start_row, start_col)) = self.vi.operator_start.take() else {
            return;
        };
        self.vi.operator_count = None; // consumed — clean up
        let linewise = self.vi.last_motion_linewise;
        let exclusive = Self::is_exclusive_motion(motion_cmd);
        let idx = self.active_buffer_idx();
        let win = self.window_mgr.focused_window();
        let (end_row, end_col) = (win.cursor_row, win.cursor_col);

        let rope = self.buffers[idx].rope();
        let rope_len = rope.len_chars();
        if rope_len == 0 {
            return;
        }

        let (from, to) = if linewise {
            // Linewise: expand to full lines
            let min_row = start_row.min(end_row);
            let max_row = start_row.max(end_row);
            let from = self.buffers[idx].rope().line_to_char(min_row);
            let to = if max_row + 1 < self.buffers[idx].line_count() {
                self.buffers[idx].rope().line_to_char(max_row + 1)
            } else {
                rope_len
            };
            (from, to)
        } else {
            // Characterwise: use char offsets
            let start_off = self.buffers[idx].char_offset_at(start_row, start_col);
            let end_off = self.buffers[idx].char_offset_at(end_row, end_col);
            if start_off <= end_off {
                if exclusive {
                    // Exclusive: end position not included (w, b, 0, ^)
                    (start_off, end_off)
                } else {
                    // Inclusive: end position included (e, $, %, G, gg, f, t)
                    (start_off, (end_off + 1).min(rope_len))
                }
            } else {
                if exclusive {
                    (end_off, start_off)
                } else {
                    (end_off, (start_off + 1).min(rope_len))
                }
            }
        };

        if from >= to {
            return;
        }

        let text = self.buffers[idx].text_range(from, to);

        match op.as_str() {
            "d" => {
                self.buffers[idx].delete_range(from, to);
                self.save_delete(text);
                // Position cursor at start of deleted range
                let rope = self.buffers[idx].rope();
                let clamped = from.min(rope.len_chars().saturating_sub(1));
                let new_row = rope.char_to_line(clamped);
                let new_col = self.buffers[idx].byte_col_of_char_offset(new_row, clamped);
                let win = self.window_mgr.focused_window_mut();
                win.cursor_row = new_row;
                win.cursor_col = new_col;
                win.clamp_cursor(&self.buffers[idx]);
                self.record_edit("operator-delete");
            }
            "c" => {
                self.begin_change();
                self.buffers[idx].delete_range(from, to);
                self.save_delete(text);
                // Position cursor at start of deleted range
                let rope = self.buffers[idx].rope();
                let clamped = from.min(rope.len_chars());
                let new_row = if rope.len_chars() == 0 {
                    0
                } else {
                    rope.char_to_line(clamped.min(rope.len_chars().saturating_sub(1)))
                };
                let new_col = self.buffers[idx].byte_col_of_char_offset(new_row, clamped);
                let win = self.window_mgr.focused_window_mut();
                win.cursor_row = new_row;
                win.cursor_col = new_col;
                self.enter_insert_for_change("operator-change");
            }
            "y" => {
                self.save_yank(text);
                // Restore cursor to start position
                let win = self.window_mgr.focused_window_mut();
                win.cursor_row = start_row.min(end_row);
                win.cursor_col =
                    if start_row < end_row || (start_row == end_row && start_col <= end_col) {
                        start_col
                    } else {
                        end_col
                    };
                self.set_status("yanked");
            }
            "s" => {
                // ys{motion}: stash the range for the upcoming char-await
                // that wraps it with a delimiter pair (surround.rs).
                self.vi.pending_surround_range = Some((from, to));
                self.vi.pending_char_command = Some("surround-motion".to_string());
            }
            _ => {}
        }
    }

    /// Returns true if the given command is a motion that can follow an operator.
    pub fn is_motion_command(cmd: &str) -> bool {
        matches!(
            cmd,
            "move-up"
                | "move-down"
                | "move-left"
                | "move-right"
                | "move-to-line-start"
                | "move-to-line-end"
                | "move-to-first-line"
                | "move-to-last-line"
                | "move-word-forward"
                | "move-word-backward"
                | "move-word-end"
                | "move-big-word-forward"
                | "move-big-word-backward"
                | "move-big-word-end"
                | "move-word-end-backward"
                | "move-big-word-end-backward"
                | "move-to-first-non-blank"
                | "move-line-next-non-blank"
                | "move-line-prev-non-blank"
                | "move-matching-bracket"
                | "move-paragraph-forward"
                | "move-paragraph-backward"
                | "move-screen-top"
                | "move-screen-middle"
                | "move-screen-bottom"
                | "scroll-half-up"
                | "scroll-half-down"
                | "scroll-page-up"
                | "scroll-page-down"
                | "search-next"
                | "search-prev"
        )
    }

    /// Returns true if the given motion command operates on full lines.
    pub fn is_linewise_motion(cmd: &str) -> bool {
        matches!(
            cmd,
            "move-up"
                | "move-down"
                | "move-to-first-line"
                | "move-to-last-line"
                | "move-paragraph-forward"
                | "move-paragraph-backward"
                | "move-line-next-non-blank"
                | "move-line-prev-non-blank"
                | "move-screen-top"
                | "move-screen-middle"
                | "move-screen-bottom"
                | "scroll-half-up"
                | "scroll-half-down"
                | "scroll-page-up"
                | "scroll-page-down"
        )
    }

    /// Returns true if the motion is exclusive (end position is NOT included).
    /// Exclusive motions: w, W, b, B, 0, ^, $, search-next, search-prev.
    /// Note: `$` (`move-to-line-end`) is exclusive in our implementation because
    /// `move_to_line_end` sets cursor to `line_len` (one past the last character),
    /// so excluding end_off correctly stops at the last char (matching vim's `d$`).
    /// Inclusive motions: e, E, %, f, t, G, gg, ge, gE, etc.
    pub fn is_exclusive_motion(cmd: &str) -> bool {
        matches!(
            cmd,
            "move-word-forward"
                | "move-word-backward"
                | "move-big-word-forward"
                | "move-big-word-backward"
                | "move-to-line-start"
                | "move-to-line-end"
                | "move-to-first-non-blank"
                | "search-next"
                | "search-prev"
        )
    }
}
