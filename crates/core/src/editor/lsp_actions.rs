//! LSP code actions, formatting, and rename operations.

use super::Editor;

/// Deserialization helper for workspace edit text edits.
#[derive(serde::Deserialize)]
struct TextEditJson {
    start_line: u32,
    start_character: u32,
    end_line: u32,
    end_character: u32,
    new_text: String,
}

impl Editor {
    /// The open buffer a workspace-edit URI targets. Apply and the rename
    /// preview both resolve through this, so they agree on what is skipped.
    fn workspace_edit_target(&self, uri: &str) -> Option<usize> {
        let path = uri.strip_prefix("file://").unwrap_or(uri);
        self.buffers
            .iter()
            .position(|b| b.file_path().map(|p| p.to_string_lossy()) == Some(path.into()))
    }

    /// Queue a `textDocument/codeAction` request at the cursor.
    pub fn lsp_request_code_action(&mut self) {
        let (uri, lang_id) = {
            let idx = self.active_buffer_idx();
            let buf = &self.buffers[idx];
            let Some(path) = buf.file_path() else {
                self.set_status("LSP code-action: buffer has no file path");
                return;
            };
            let Some(lang_id) = crate::lsp_intent::language_id_from_path(path) else {
                self.set_status("LSP code-action: unsupported language");
                return;
            };
            (crate::lsp_intent::path_to_uri(path), lang_id)
        };
        let suffix = self.lsp_starting_suffix(&lang_id);
        let win = self.window_mgr.focused_window();
        // ADR-087 Rule 1: byte col -> LSP `character` via the named conversion.
        let character = crate::lsp_position::byte_col_to_lsp_character(
            &self.active_buffer().line_text_no_newline(win.cursor_row),
            win.cursor_col,
        );
        self.lsp
            .pending_requests
            .push(crate::LspIntent::CodeAction {
                uri,
                language_id: lang_id,
                line: win.cursor_row as u32,
                character,
            });
        self.set_status(format!(
            "LSP code-action: awaiting server response{}",
            suffix
        ));
    }

    /// Apply code action results from LSP — populate the code action menu.
    pub fn apply_code_action_result_items(&mut self, items: Vec<super::CodeActionItem>) {
        if items.is_empty() {
            self.set_status("[LSP] no code actions available");
            return;
        }
        let count = items.len();
        self.lsp.code_action_menu = Some(super::CodeActionMenu { items, selected: 0 });
        self.set_status(format!(
            "[LSP] {} code action(s) — j/k navigate, Enter apply, Esc dismiss",
            count
        ));
    }

    /// Navigate code action menu down.
    pub fn code_action_next(&mut self) {
        if let Some(ref mut menu) = self.lsp.code_action_menu {
            let len = menu.items.len();
            menu.selected = (menu.selected + 1) % len;
        }
    }

    /// Navigate code action menu up.
    pub fn code_action_prev(&mut self) {
        if let Some(ref mut menu) = self.lsp.code_action_menu {
            let len = menu.items.len();
            menu.selected = menu.selected.checked_sub(1).unwrap_or(len - 1);
        }
    }

    /// Dismiss the code action menu without applying.
    pub fn code_action_dismiss(&mut self) {
        self.lsp.code_action_menu = None;
    }

    /// Apply the selected code action's workspace edit.
    pub fn code_action_select(&mut self) {
        let menu = match self.lsp.code_action_menu.take() {
            Some(m) => m,
            None => return,
        };
        let item = &menu.items[menu.selected];
        let (applied, skipped) = match item.edit_json {
            Some(ref edit_json) => self.apply_workspace_edit_json(edit_json),
            None => (0, 0),
        };
        // ADR-086 (this is the "LSP workspace edit silently drops edits for
        // files that are not open" case named in the ADR's own Context):
        // report what actually happened rather than an unconditional
        // "applied" — a code action touching files not open in any buffer
        // previously reported success while doing nothing to those files.
        self.set_status(if skipped == 0 {
            format!("[LSP] applied: {}", item.title)
        } else if applied == 0 {
            format!(
                "[LSP] '{}' affects {} file(s) not open in a buffer — no edits applied. \
                 Open the file(s) first.",
                item.title, skipped
            )
        } else {
            format!(
                "[LSP] applied: {} ({} file(s) skipped — not open)",
                item.title, skipped
            )
        });
    }

    /// Apply a workspace edit from JSON (TextEdits per URI). Returns
    /// `(files_edited, files_skipped_not_open)` so callers can report an
    /// honest outcome instead of an unconditional success (ADR-086) — a
    /// URI with no matching open buffer is silently skipped here (MAE does
    /// not write to disk behind the user's back for an LSP-originated
    /// edit), but the caller must not describe that as "applied".
    pub(super) fn apply_workspace_edit_json(&mut self, json: &str) -> (usize, usize) {
        let Ok(edits) = serde_json::from_str::<Vec<(String, Vec<TextEditJson>)>>(json) else {
            self.set_status("[LSP] failed to parse workspace edit");
            return (0, 0);
        };
        let mut files_edited = 0usize;
        let mut files_skipped = 0usize;
        for (uri, text_edits) in edits {
            let Some(idx) = self.workspace_edit_target(&uri) else {
                files_skipped += 1;
                continue; // buffer not open — skip
            };
            // Apply edits in reverse order to preserve offsets.
            let mut sorted_edits = text_edits;
            sorted_edits.sort_by(|a, b| {
                b.start_line
                    .cmp(&a.start_line)
                    .then(b.start_character.cmp(&a.start_character))
            });
            for edit in sorted_edits {
                // ADR-087 Rule 1: an INBOUND LSP `character` is not a byte
                // column — convert (and clamp; the server is untrusted).
                let start_row = edit.start_line as usize;
                let end_row = edit.end_line as usize;
                let start_col = crate::lsp_position::lsp_character_to_byte_col(
                    &self.buffers[idx].line_text_no_newline(start_row),
                    edit.start_character,
                );
                let end_col = crate::lsp_position::lsp_character_to_byte_col(
                    &self.buffers[idx].line_text_no_newline(end_row),
                    edit.end_character,
                );
                let start = self.buffers[idx].char_offset_at(start_row, start_col);
                let end = self.buffers[idx].char_offset_at(end_row, end_col);
                if start < end {
                    self.buffers[idx].delete_range(start, end);
                }
                if !edit.new_text.is_empty() {
                    self.buffers[idx].insert_text_at(start, &edit.new_text);
                }
            }
            files_edited += 1;
        }
        (files_edited, files_skipped)
    }

    /// Queue a `textDocument/formatting` request for the active buffer.
    pub fn lsp_request_format(&mut self) {
        let idx = self.active_buffer_idx();
        let buf = &self.buffers[idx];
        let Some(path) = buf.file_path() else {
            self.set_status("LSP format: buffer has no file path");
            return;
        };
        let Some(lang_id) = crate::lsp_intent::language_id_from_path(path) else {
            self.set_status("LSP format: unsupported language");
            return;
        };
        let uri = crate::lsp_intent::path_to_uri(path);
        self.lsp.pending_requests.push(crate::LspIntent::Format {
            uri,
            language_id: lang_id,
        });
        self.set_status("LSP format: awaiting server response");
    }

    /// Queue a `textDocument/rangeFormatting` request for the visual selection
    /// or fall back to full-file formatting if not in visual mode.
    pub fn lsp_request_range_format(&mut self) {
        let idx = self.active_buffer_idx();
        let buf = &self.buffers[idx];
        let Some(path) = buf.file_path() else {
            self.set_status("LSP format: buffer has no file path");
            return;
        };
        let Some(lang_id) = crate::lsp_intent::language_id_from_path(path) else {
            self.set_status("LSP format: unsupported language");
            return;
        };
        let uri = crate::lsp_intent::path_to_uri(path);

        if let crate::Mode::Visual(_) = self.mode {
            let win = self.window_mgr.focused_window();
            let start_row = self.vi.visual_anchor_row.min(win.cursor_row);
            let end_row = self.vi.visual_anchor_row.max(win.cursor_row);
            let start_col = if start_row == self.vi.visual_anchor_row {
                self.vi.visual_anchor_col
            } else {
                win.cursor_col
            };
            let end_col = if end_row == win.cursor_row {
                win.cursor_col
            } else {
                self.vi.visual_anchor_col
            };
            self.lsp
                .pending_requests
                .push(crate::LspIntent::RangeFormat {
                    uri,
                    language_id: lang_id,
                    start_line: start_row as u32,
                    start_char: crate::lsp_position::byte_col_to_lsp_character(
                        &self.buffers[idx].line_text_no_newline(start_row),
                        start_col,
                    ),
                    end_line: end_row as u32,
                    end_char: crate::lsp_position::byte_col_to_lsp_character(
                        &self.buffers[idx].line_text_no_newline(end_row),
                        end_col,
                    ),
                });
            self.set_status("LSP range format: awaiting server response");
        } else {
            // Fall back to full-file format
            self.lsp.pending_requests.push(crate::LspIntent::Format {
                uri,
                language_id: lang_id,
            });
            self.set_status("LSP format: awaiting server response");
        }
    }

    /// Apply format edits from the LSP server. The `edits_json` is a
    /// JSON-serialized `Vec<(uri, Vec<TextEditJson>)>` — same format as
    /// `apply_workspace_edit_json` uses internally.
    pub fn apply_format_edits_json(&mut self, edits_json: &str, count: usize) {
        let (applied, skipped) = self.apply_workspace_edit_json(edits_json);
        // ADR-086: format targets the buffer that requested it, so `skipped`
        // should be impossible in practice — but if the buffer somehow closed
        // out from under an in-flight LSP formatting response, say so rather
        // than reporting edits that were never applied.
        if applied == 0 && skipped > 0 {
            self.set_status("[LSP] format: target buffer is no longer open — no edits applied");
        } else {
            self.set_status(format!("[LSP] formatted: {} edit(s) applied", count));
        }
    }

    /// Open a *Rename Preview* buffer showing the unified diff of all
    /// affected locations. Called by the binary when a rename workspace edit
    /// arrives and preview mode is active.
    pub fn show_rename_preview(&mut self, edits_json: &str) {
        let Ok(edits) = serde_json::from_str::<Vec<(String, Vec<TextEditJson>)>>(edits_json) else {
            self.set_status("[LSP] failed to parse rename preview");
            return;
        };

        let mut diff_text = String::from("Rename Preview\n\n");
        // Counted as apply will treat them: per open or unopened file.
        let (mut applied_changes, mut applied_files) = (0usize, 0usize);
        let (mut skipped_changes, mut skipped_files) = (0usize, 0usize);

        for (uri, text_edits) in &edits {
            let path = uri.strip_prefix("file://").unwrap_or(uri);
            diff_text.push_str(&format!("--- {}\n+++ {}\n", path, path));

            // Read buffer content for context
            if let Some(idx) = self.workspace_edit_target(uri) {
                let buf = &self.buffers[idx];
                applied_files += 1;
                applied_changes += text_edits.len();
                for edit in text_edits {
                    let line = edit.start_line as usize;
                    if line < buf.rope().len_lines() {
                        let line_text: String = buf.rope().line(line).chars().collect();
                        let trimmed = line_text.trim_end_matches('\n');
                        diff_text.push_str(&format!(
                            "@@ -{},{} +{},{} @@\n",
                            line + 1,
                            1,
                            line + 1,
                            1
                        ));
                        diff_text.push_str(&format!("-{}\n", trimmed));
                        // Show the line with the edit applied
                        let start_c = edit.start_character as usize;
                        let end_c = edit.end_character as usize;
                        let mut new_line = String::new();
                        for (i, ch) in trimmed.char_indices() {
                            let char_idx = trimmed[..i].chars().count();
                            if char_idx == start_c {
                                new_line.push_str(&edit.new_text);
                            }
                            if char_idx < start_c || char_idx >= end_c {
                                new_line.push(ch);
                            }
                        }
                        // Handle case where edit is at end of line
                        if start_c >= trimmed.chars().count() {
                            new_line.push_str(&edit.new_text);
                        }
                        diff_text.push_str(&format!("+{}\n", new_line));
                    } else {
                        // Apply clamps the position and still inserts.
                        diff_text.push_str(&format!(
                            "@@ line {} is past the end of the buffer @@\n+{}\n",
                            line + 1,
                            edit.new_text
                        ));
                    }
                }
            } else {
                diff_text.push_str(&format!(
                    "  (file not open: {}, {} change(s) will be skipped)\n",
                    path,
                    text_edits.len()
                ));
                skipped_files += 1;
                skipped_changes += text_edits.len();
            }
        }

        let mut summary = format!(
            "{} change(s) in {} file(s) will be applied",
            applied_changes, applied_files
        );
        if skipped_files > 0 {
            summary.push_str(&format!(
                "; {} change(s) in {} file(s) will be skipped (not open in a buffer)",
                skipped_changes, skipped_files
            ));
        }
        diff_text.push_str(&format!("\n{}", summary));
        diff_text.push_str("\nPress Enter to apply, Esc to abort");

        // Create or reuse the rename preview buffer
        let preview_name = "*Rename Preview*";
        let preview_idx = self.buffers.iter().position(|b| b.name == preview_name);
        let idx = if let Some(idx) = preview_idx {
            self.buffers[idx].replace_contents(&diff_text);
            idx
        } else {
            let mut buf = crate::buffer::Buffer::new();
            buf.name = preview_name.to_string();
            buf.replace_contents(&diff_text);
            buf.modified = false;
            self.buffers.push(buf);
            self.buffers.len() - 1
        };

        // Store the edits JSON for later application
        self.pending_rename_edit = Some(edits_json.to_string());

        // Display the preview buffer
        self.display_buffer_and_focus(idx);
        self.window_mgr.focused_window_mut().scroll_offset = 0;

        self.set_status(format!(
            "[LSP] Rename preview: {} — Enter to apply, Esc to abort",
            summary
        ));
    }

    /// Apply the pending rename edit and close the preview buffer.
    pub fn apply_pending_rename(&mut self) {
        let edits_json = match self.pending_rename_edit.take() {
            Some(j) => j,
            None => return,
        };
        let (applied, skipped) = self.apply_workspace_edit_json(&edits_json);
        // Remove the preview buffer
        if let Some(idx) = self
            .buffers
            .iter()
            .position(|b| b.name == "*Rename Preview*")
        {
            self.kill_buffer_at(idx);
        }
        // ADR-086: a rename's whole point is that it touches references across
        // many files, most of which are typically NOT already open — this was
        // the case most likely to trip the "reports success, silently dropped
        // an unopened file's edits" bug the ADR names explicitly.
        self.set_status(if skipped == 0 {
            "[LSP] Rename applied".to_string()
        } else if applied == 0 {
            format!(
                "[LSP] Rename NOT applied — all {} affected file(s) are not open in a buffer. \
                 Open them first, then retry.",
                skipped
            )
        } else {
            format!(
                "[LSP] Rename applied to {} file(s); {} affected file(s) were not open and \
                 were skipped — open them and retry to complete the rename.",
                applied, skipped
            )
        });
    }

    /// Abort a pending rename and close the preview buffer.
    pub fn abort_pending_rename(&mut self) {
        self.pending_rename_edit = None;
        if let Some(idx) = self
            .buffers
            .iter()
            .position(|b| b.name == "*Rename Preview*")
        {
            self.kill_buffer_at(idx);
        }
        self.set_status("[LSP] Rename aborted");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use std::path::PathBuf;

    fn editor_with_file(path: &str, text: &str) -> Editor {
        let mut buf = Buffer::new();
        buf.set_file_path(PathBuf::from(path));
        if !text.is_empty() {
            buf.insert_text_at(0, text);
        }
        Editor::with_buffer(buf)
    }

    // -----------------------------------------------------------------------
    // Code action menu tests
    // -----------------------------------------------------------------------

    #[test]
    fn code_action_menu_navigation() {
        use crate::editor::CodeActionItem;
        let mut editor = Editor::new();
        editor.apply_code_action_result_items(vec![
            CodeActionItem {
                title: "Import foo".into(),
                kind: Some("quickfix".into()),
                edit_json: None,
            },
            CodeActionItem {
                title: "Extract function".into(),
                kind: Some("refactor".into()),
                edit_json: None,
            },
            CodeActionItem {
                title: "Remove unused import".into(),
                kind: Some("source".into()),
                edit_json: None,
            },
        ]);
        assert!(editor.lsp.code_action_menu.is_some());
        let menu = editor.lsp.code_action_menu.as_ref().unwrap();
        assert_eq!(menu.selected, 0);
        assert_eq!(menu.items.len(), 3);

        editor.code_action_next();
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 1);

        editor.code_action_next();
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 2);

        editor.code_action_next(); // wraps
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 0);

        editor.code_action_prev(); // wraps back
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 2);

        editor.code_action_dismiss();
        assert!(editor.lsp.code_action_menu.is_none());
    }

    #[test]
    fn code_action_select_applies_workspace_edit() {
        use crate::editor::CodeActionItem;
        let mut editor = editor_with_file("/tmp/a.rs", "hello world\n");
        // Format: Vec<(uri, Vec<TextEdit>)>
        let edit_json = serde_json::json!([
            ["file:///tmp/a.rs", [{
                "start_line": 0,
                "start_character": 0,
                "end_line": 0,
                "end_character": 5,
                "new_text": "goodbye"
            }]]
        ])
        .to_string();
        editor.apply_code_action_result_items(vec![CodeActionItem {
            title: "Replace hello".into(),
            kind: Some("quickfix".into()),
            edit_json: Some(edit_json),
        }]);
        editor.code_action_select();
        let text = editor.active_buffer().text();
        assert!(text.starts_with("goodbye world"));
        assert!(editor.lsp.code_action_menu.is_none());
    }

    /// ADR-086 (the LSP workspace-edit case named in the ADR's own Context
    /// section): a code action targeting a file that is NOT open in any
    /// buffer must not report success. Before this fix, `apply_workspace_edit_json`
    /// silently `continue`d past the unmatched URI and `code_action_select`
    /// unconditionally reported `"[LSP] applied: <title>"` regardless.
    #[test]
    fn code_action_select_on_unopened_file_reports_it_was_not_applied() {
        use crate::editor::CodeActionItem;
        // The active buffer has NO file path at all, so it can never match
        // the edit's target URI — every edit target is "not open".
        let mut editor = Editor::new();
        let edit_json = serde_json::json!([
            ["file:///tmp/never-opened.rs", [{
                "start_line": 0,
                "start_character": 0,
                "end_line": 0,
                "end_character": 0,
                "new_text": "should not silently vanish"
            }]]
        ])
        .to_string();
        editor.apply_code_action_result_items(vec![CodeActionItem {
            title: "Fix never-opened.rs".into(),
            kind: Some("quickfix".into()),
            edit_json: Some(edit_json),
        }]);
        editor.code_action_select();
        assert!(
            !editor
                .status_msg
                .contains("[LSP] applied: Fix never-opened.rs"),
            "an edit that touched zero open buffers must not be reported as applied: {}",
            editor.status_msg
        );
        assert!(
            editor.status_msg.contains("not open"),
            "the status must say WHY nothing happened: {}",
            editor.status_msg
        );
    }

    #[test]
    fn code_action_menu_auto_dismiss_on_motion() {
        use crate::editor::CodeActionItem;
        let mut editor = Editor::new();
        editor.apply_code_action_result_items(vec![CodeActionItem {
            title: "Fix".into(),
            kind: None,
            edit_json: None,
        }]);
        assert!(editor.lsp.code_action_menu.is_some());
        editor.dispatch_builtin("move-down");
        assert!(editor.lsp.code_action_menu.is_none());
    }

    #[test]
    fn code_action_dispatch_navigation() {
        use crate::editor::CodeActionItem;
        let mut editor = Editor::new();
        editor.apply_code_action_result_items(vec![
            CodeActionItem {
                title: "A".into(),
                kind: None,
                edit_json: None,
            },
            CodeActionItem {
                title: "B".into(),
                kind: None,
                edit_json: None,
            },
        ]);
        editor.dispatch_builtin("lsp-code-action-next");
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 1);
        editor.dispatch_builtin("lsp-code-action-prev");
        assert_eq!(editor.lsp.code_action_menu.as_ref().unwrap().selected, 0);
        editor.dispatch_builtin("lsp-code-action-dismiss");
        assert!(editor.lsp.code_action_menu.is_none());
    }

    #[test]
    fn code_action_menu_shows_hint() {
        use crate::editor::CodeActionItem;
        let mut editor = Editor::new();
        editor.apply_code_action_result_items(vec![CodeActionItem {
            title: "Fix".into(),
            kind: None,
            edit_json: None,
        }]);
        assert!(editor.status_msg.contains("j/k navigate"));
        assert!(editor.status_msg.contains("Esc dismiss"));
    }

    // -----------------------------------------------------------------------
    // Rename (workspace edit) tests
    // -----------------------------------------------------------------------

    /// ADR-086: a rename's whole point is touching references across many
    /// files, most of which are typically not already open — exactly the
    /// scenario where the old unconditional `"[LSP] Rename applied"` lied.
    /// This asserts the SELECTIVE oracle (CLAUDE.md #14): the open file's
    /// edit really does land, AND the unopened file's is skipped AND
    /// reported, on the SAME call — not just an absence check that a dead
    /// no-op path would also pass.
    #[test]
    fn apply_pending_rename_applies_to_open_files_and_reports_unopened_ones_skipped() {
        let mut editor = editor_with_file("/tmp/rename_open.rs", "old_name\n");
        let edit_json = serde_json::json!([
            ["file:///tmp/rename_open.rs", [{
                "start_line": 0, "start_character": 0,
                "end_line": 0, "end_character": 8,
                "new_text": "new_name"
            }]],
            ["file:///tmp/rename_not_open.rs", [{
                "start_line": 0, "start_character": 0,
                "end_line": 0, "end_character": 8,
                "new_text": "new_name"
            }]]
        ])
        .to_string();
        editor.pending_rename_edit = Some(edit_json);

        editor.apply_pending_rename();

        // The open file's edit really landed.
        assert!(
            editor.buffers[0].text().starts_with("new_name"),
            "the open file's edit must be applied: {:?}",
            editor.buffers[0].text()
        );
        // The unopened file's skip is disclosed, not silently dropped.
        assert!(
            editor.status_msg.contains('1') && editor.status_msg.contains("not open"),
            "a partial rename must name how many files were skipped and why: {}",
            editor.status_msg
        );
    }

    /// The "all skipped" edge of the same fix: if NOTHING was open, the
    /// status must say the rename was NOT applied, not a bare "applied".
    #[test]
    fn apply_pending_rename_with_no_files_open_reports_nothing_applied() {
        let mut editor = Editor::new();
        let edit_json = serde_json::json!([
            ["file:///tmp/rename_not_open.rs", [{
                "start_line": 0, "start_character": 0,
                "end_line": 0, "end_character": 8,
                "new_text": "new_name"
            }]]
        ])
        .to_string();
        editor.pending_rename_edit = Some(edit_json);

        editor.apply_pending_rename();

        assert!(
            editor.status_msg.contains("NOT applied"),
            "a rename that touched zero open buffers must say so plainly: {}",
            editor.status_msg
        );
    }

    /// One-line replacement of the three characters at the start of `line`.
    fn edit_at(line: u32, new_text: &str) -> serde_json::Value {
        serde_json::json!({
            "start_line": line, "start_character": 0,
            "end_line": line, "end_character": 3,
            "new_text": new_text
        })
    }

    fn preview_text(editor: &Editor) -> String {
        let preview = editor.buffers.iter().find(|b| b.name == "*Rename Preview*");
        preview.expect("preview buffer").text()
    }

    /// #569: the preview must count what apply will do. Two edits in the open
    /// file and three in the unopened one, so no total can pass for another.
    #[test]
    fn rename_preview_counts_match_what_apply_does() {
        let mut editor = editor_with_file("/tmp/preview_open.rs", "abc one\nabc two\n");
        let edit_json = serde_json::json!([
            [
                "file:///tmp/preview_open.rs",
                [edit_at(0, "xyzzy"), edit_at(1, "plugh")]
            ],
            [
                "file:///tmp/preview_closed.rs",
                [edit_at(0, "q"), edit_at(4, "r"), edit_at(9, "s")]
            ]
        ])
        .to_string();

        editor.show_rename_preview(&edit_json);

        let summary = "2 change(s) in 1 file(s) will be applied; \
                       3 change(s) in 1 file(s) will be skipped (not open in a buffer)";
        let preview = preview_text(&editor);
        assert!(preview.contains(summary), "preview: {preview}");
        assert!(
            preview
                .contains("(file not open: /tmp/preview_closed.rs, 3 change(s) will be skipped)"),
            "preview: {preview}"
        );
        assert!(editor.status_msg.contains(summary), "{}", editor.status_msg);

        editor.apply_pending_rename();

        let buf = editor.buffers.iter().find(|b| b.file_path().is_some());
        assert_eq!(buf.unwrap().text(), "xyzzy one\nplugh two\n");
        assert!(
            editor
                .status_msg
                .contains("applied to 1 file(s); 1 affected file(s)"),
            "{}",
            editor.status_msg
        );
    }

    /// Apply clamps a line past the end of an open buffer and still inserts
    /// the text, so the preview must count that edit too.
    #[test]
    fn rename_preview_counts_an_edit_past_the_end_of_an_open_buffer() {
        let mut editor = editor_with_file("/tmp/preview_short.rs", "abc\n");
        let edit_json = serde_json::json!([[
            "file:///tmp/preview_short.rs",
            [edit_at(0, "xyz"), edit_at(7, "tail")]
        ]])
        .to_string();

        editor.show_rename_preview(&edit_json);

        let preview = preview_text(&editor);
        assert!(
            preview.contains("2 change(s) in 1 file(s) will be applied"),
            "preview: {preview}"
        );
        assert!(!preview.contains("skipped"), "preview: {preview}");

        editor.apply_pending_rename();

        let text = editor.buffers[0].text();
        assert!(text.contains("xyz") && text.contains("tail"), "{text:?}");
    }
}
