//! Editor-side LSP helpers.
//!
//! These methods translate editor state (current buffer, cursor) into
//! `LspIntent` values and push them onto `pending_lsp_requests`. The
//! binary drains the queue and forwards each intent to `run_lsp_task`.
//!
//! Response handling (hover text, jump-to-definition, references list)
//! is also implemented here so the binary stays thin.

use crate::lsp_intent::{language_id_from_path, path_to_uri, LspIntent};

use super::{Editor, HoverPopup, LspServerStatus};

/// A span in an LSP response. Mirrors `mae_lsp::protocol::Range` but with
/// the core-friendly type so this module has no dep on the LSP crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspRange {
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
}

/// The kind of a document highlight (read vs write vs text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    Text,
    Read,
    Write,
}

/// A highlighted range from `textDocument/documentHighlight`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentHighlightRange {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub kind: HighlightKind,
}

/// A file+range returned by definition/references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspLocation {
    pub uri: String,
    pub range: LspRange,
}

impl Editor {
    /// Compute the LSP context for the focused buffer at the cursor.
    /// Returns (uri, language_id, line, character) — the inputs to every
    /// LSP navigation request. None if the buffer has no file path or
    /// the path has no known language mapping.
    pub fn lsp_context_at_cursor(&self) -> Option<(String, String, u32, u32)> {
        let buf = self.active_buffer();
        let path = buf.file_path()?;
        let language_id = language_id_from_path(path)?;
        let uri = path_to_uri(path);
        let win = self.window_mgr.focused_window();
        // ADR-087 Rule 1: byte col -> LSP `character` is a named conversion,
        // never a bare cast. (Rule 5 — the encoding that conversion should
        // use — is tracked in `lsp_position`'s module docs.)
        let line_text = buf.line_text_no_newline(win.cursor_row);
        let character = crate::lsp_position::byte_col_to_lsp_character(&line_text, win.cursor_col);
        Some((uri, language_id, win.cursor_row as u32, character))
    }

    /// Return a status suffix if the LSP server for `language_id` is still
    /// starting. Requests are no longer blocked — they queue in the LSP
    /// command channel and execute once the server finishes initializing.
    pub(super) fn lsp_starting_suffix(&self, language_id: &str) -> &'static str {
        if let Some(info) = self.lsp.servers.get(language_id) {
            if info.status == LspServerStatus::Starting {
                return " (server starting\u{2026})";
            }
        }
        ""
    }

    /// Queue a `textDocument/definition` request at the cursor.
    /// Sets a status message if no language is detected.
    pub fn lsp_request_definition(&mut self) {
        match self.lsp_context_at_cursor() {
            Some((uri, language_id, line, character)) => {
                let suffix = self.lsp_starting_suffix(&language_id);
                self.lsp.pending_requests.push(LspIntent::GotoDefinition {
                    uri,
                    language_id,
                    line,
                    character,
                });
                self.set_status(format!("[LSP] definition...{}", suffix));
            }
            None => self.set_status("[LSP] no language server for this buffer"),
        }
    }

    /// Queue a `textDocument/references` request at the cursor.
    pub fn lsp_request_references(&mut self) {
        match self.lsp_context_at_cursor() {
            Some((uri, language_id, line, character)) => {
                let suffix = self.lsp_starting_suffix(&language_id);
                self.lsp.pending_requests.push(LspIntent::FindReferences {
                    uri,
                    language_id,
                    line,
                    character,
                    include_declaration: true,
                });
                self.set_status(format!("[LSP] references...{}", suffix));
            }
            None => self.set_status("[LSP] no language server for this buffer"),
        }
    }

    /// Queue a `textDocument/hover` request at the cursor.
    pub fn lsp_request_hover(&mut self) {
        match self.lsp_context_at_cursor() {
            Some((uri, language_id, line, character)) => {
                let suffix = self.lsp_starting_suffix(&language_id);
                self.lsp.pending_requests.push(LspIntent::Hover {
                    uri,
                    language_id,
                    line,
                    character,
                });
                self.set_status(format!("[LSP] hover...{}", suffix));
            }
            None => self.set_status("[LSP] no language server for this buffer"),
        }
    }

    /// Queue a `textDocument/signatureHelp` request at the cursor.
    pub fn lsp_request_signature_help(&mut self) {
        if let Some((uri, language_id, line, character)) = self.lsp_context_at_cursor() {
            self.lsp.pending_requests.push(LspIntent::SignatureHelp {
                uri,
                language_id,
                line,
                character,
            });
        }
    }

    /// Queue a `textDocument/definition` request for peek preview (no jump).
    pub fn lsp_request_peek_definition(&mut self) {
        match self.lsp_context_at_cursor() {
            Some((uri, language_id, line, character)) => {
                let suffix = self.lsp_starting_suffix(&language_id);
                self.lsp.pending_requests.push(LspIntent::GotoDefinition {
                    uri,
                    language_id,
                    line,
                    character,
                });
                // Mark that we want peek, not jump. We reuse GotoDefinition intent
                // and set a flag so the binary dispatches the result to peek_state.
                self.lsp.peek_definition_pending = true;
                self.set_status(format!("[LSP] peek definition...{}", suffix));
            }
            None => self.set_status("[LSP] no language server for this buffer"),
        }
    }

    /// Store a signature help result from the LSP server.
    pub fn apply_signature_help_result(
        &mut self,
        signatures: Vec<super::SignatureHelpInfo>,
        active_signature: usize,
        active_parameter: usize,
    ) {
        if signatures.is_empty() {
            self.lsp.signature_help = None;
            return;
        }
        let win = self.window_mgr.focused_window();
        self.lsp.signature_help = Some(super::SignatureHelpState {
            signatures,
            active_signature,
            active_parameter,
            anchor_line: win.cursor_row,
            anchor_col: win.cursor_col,
        });
    }

    /// Store a peek definition result from the LSP server.
    pub fn apply_peek_definition_result(&mut self, file_path: String, line: usize, col: usize) {
        // Read context lines around the definition from the file.
        let context_before = 5;
        let context_after = 5;
        let start_line = line.saturating_sub(context_before);
        let mut context_lines = Vec::new();
        let highlight_line;

        if let Ok(content) = std::fs::read_to_string(&file_path) {
            let lines: Vec<&str> = content.lines().collect();
            let end_line = (line + context_after + 1).min(lines.len());
            for item in lines.iter().take(end_line).skip(start_line) {
                context_lines.push(item.to_string());
            }
            highlight_line = line - start_line;
        } else {
            context_lines.push(format!("(cannot read {})", file_path));
            highlight_line = 0;
        }

        self.lsp.peek_state = Some(super::PeekState {
            file_path,
            line,
            col,
            context_lines,
            highlight_line,
            scroll_offset: 0,
        });
    }

    /// Check if the just-inserted character should trigger auto-completion.
    /// Returns true if the char matches trigger characters for the active buffer's language,
    /// or universal triggers (`.`).
    pub fn should_auto_complete(&self, ch: char) -> bool {
        if !self.auto_complete || !self.lsp_completion {
            return false;
        }
        let idx = self.active_buffer_idx();
        let buf = &self.buffers[idx];
        let path = match buf.file_path() {
            Some(p) => p,
            None => return false,
        };
        let lang = match language_id_from_path(path) {
            Some(l) => l,
            None => return false,
        };
        // Check if any LSP server is connected for this language
        let connected = self
            .lsp
            .servers
            .get(&lang)
            .map(|info| info.status == LspServerStatus::Connected)
            .unwrap_or(false);
        if !connected {
            return false;
        }
        let ch_str = ch.to_string();
        // Check server-provided trigger characters first
        if let Some(triggers) = self.lsp.trigger_characters.get(&lang) {
            if triggers.iter().any(|t| t == &ch_str) {
                return true;
            }
        }
        // Universal fallback: `.` always triggers (all languages)
        ch == '.'
    }

    /// Queue a `textDocument/didOpen` notification for the active buffer
    /// (if it has a file path with a known language).
    pub fn lsp_notify_did_open(&mut self) {
        let buf = self.active_buffer();
        let Some(path) = buf.file_path() else {
            return;
        };
        let Some(language_id) = language_id_from_path(path) else {
            return;
        };
        let uri = path_to_uri(path);
        let text = buf.text();
        self.lsp.pending_requests.push(LspIntent::DidOpen {
            uri,
            language_id,
            text,
        });
    }

    /// Queue a `textDocument/didSave` notification for the active buffer.
    pub fn lsp_notify_did_save(&mut self) {
        let buf = self.active_buffer();
        let Some(path) = buf.file_path() else {
            return;
        };
        let Some(language_id) = language_id_from_path(path) else {
            return;
        };
        let uri = path_to_uri(path);
        let text = Some(buf.text());
        self.lsp.pending_requests.push(LspIntent::DidSave {
            uri,
            language_id,
            text,
        });
    }

    /// Queue a `textDocument/didClose` notification for the buffer at `idx`.
    /// Called before a buffer is removed via `kill-buffer` so the language
    /// server drops its per-file state.
    pub fn lsp_notify_did_close_for_buffer(&mut self, idx: usize) {
        if idx >= self.buffers.len() {
            return;
        }
        let buf = &self.buffers[idx];
        let Some(path) = buf.file_path() else {
            return;
        };
        let Some(language_id) = language_id_from_path(path) else {
            return;
        };
        let uri = path_to_uri(path);
        self.lsp
            .pending_requests
            .push(LspIntent::DidClose { uri, language_id });
    }

    /// Queue a `textDocument/didChange` notification for the active buffer.
    /// Full-text sync (matches the client's current sync kind handling).
    pub fn lsp_notify_did_change(&mut self) {
        self.lsp_notify_did_change_for_buffer(self.active_buffer_idx());
    }

    pub(crate) fn lsp_notify_did_change_for_buffer(&mut self, idx: usize) {
        let buf = &self.buffers[idx];
        let Some(path) = buf.file_path() else {
            return;
        };
        let Some(language_id) = language_id_from_path(path) else {
            return;
        };
        let uri = path_to_uri(path);
        let text = buf.text();
        self.lsp.pending_requests.push(LspIntent::DidChange {
            uri,
            language_id,
            text,
        });
    }

    /// Handle a hover response — show in popup or status bar depending on option.
    pub fn apply_hover_result(&mut self, contents: String) {
        if contents.is_empty() {
            self.set_status("[LSP] no hover info");
            return;
        }
        if self.lsp_hover_popup {
            let win = self.window_mgr.focused_window();
            self.lsp.hover_popup = Some(HoverPopup {
                contents,
                buffer_idx: win.buffer_idx,
                anchor_row: win.cursor_row,
                anchor_col: win.cursor_col,
                scroll_offset: 0,
            });
            self.set_status("[LSP] K to scroll, any key to dismiss");
        } else {
            // Collapse newlines and trim for single-line status display.
            let single = contents
                .lines()
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string();
            let truncated = if single.chars().count() > 200 {
                let s: String = single.chars().take(197).collect();
                format!("{}...", s)
            } else {
                single
            };
            self.set_status(truncated);
        }
    }

    /// Dismiss the hover popup.
    pub fn dismiss_hover_popup(&mut self) {
        self.lsp.hover_popup = None;
    }

    /// Scroll the hover popup down.
    pub fn hover_scroll_down(&mut self) {
        if let Some(ref mut popup) = self.lsp.hover_popup {
            popup.scroll_offset += 1;
        }
    }

    /// Scroll the hover popup up.
    pub fn hover_scroll_up(&mut self) {
        if let Some(ref mut popup) = self.lsp.hover_popup {
            popup.scroll_offset = popup.scroll_offset.saturating_sub(1);
        }
    }

    /// Handle a definition response.
    /// - Empty list → status "not found".
    /// - Single location, same file → jump cursor to location.
    /// - Single location, other file → note in status (binary does the open).
    /// - Multiple → display count, leave binary to present a picker later.
    ///
    /// Returns the location to open in a new buffer, if any.
    pub fn apply_definition_result(&mut self, locations: Vec<LspLocation>) -> Option<LspLocation> {
        if locations.is_empty() {
            self.set_status("[LSP] definition not found");
            return None;
        }
        if locations.len() > 1 {
            self.set_status(format!("[LSP] {} definition candidates", locations.len()));
            // For now, navigate to the first.
        }
        let loc = locations.into_iter().next().unwrap();
        let current_uri = self.active_buffer().file_path().map(path_to_uri);

        if current_uri.as_deref() == Some(loc.uri.as_str()) {
            // Same file — jump in place.
            let idx = self.active_buffer_idx();
            let line_count = self.buffers[idx].display_line_count();
            let target_row = (loc.range.start_line as usize).min(line_count.saturating_sub(1));
            let target_col = loc.range.start_character as usize;
            let vh = self.focused_viewport_height();
            let win = self.window_mgr.focused_window_mut();
            win.cursor_row = target_row;
            win.cursor_col = target_col;
            win.clamp_cursor(&self.buffers[idx]);
            win.scroll_center(vh);
            self.set_status(format!(
                "[LSP] definition at {}:{}",
                target_row + 1,
                target_col + 1
            ));
            None
        } else {
            // Different file — return location so binary can open it.
            self.set_status(format!("[LSP] definition in {}", loc.uri));
            Some(loc)
        }
    }

    /// Handle a references response — display count in status line.
    /// Future: render in a dedicated *LSP References* buffer.
    pub fn apply_references_result(&mut self, locations: Vec<LspLocation>) {
        if locations.is_empty() {
            self.set_status("[LSP] no references found");
        } else {
            self.set_status(format!("[LSP] {} reference(s)", locations.len()));
        }
    }

    /// Queue a `textDocument/documentHighlight` request for the symbol under cursor.
    /// Called on idle timer (~300ms after last cursor move).
    pub fn lsp_request_document_highlight(&mut self) {
        let pos = {
            let win = self.window_mgr.focused_window();
            (win.cursor_row, win.cursor_col)
        };
        // Don't re-request if cursor hasn't moved since last request.
        if self.highlight_last_pos == Some(pos) {
            return;
        }
        self.highlight_last_pos = Some(pos);

        if let Some((uri, language_id, line, character)) = self.lsp_context_at_cursor() {
            // Only request if server is connected.
            if self
                .lsp
                .servers
                .get(&language_id)
                .map(|s| s.status == LspServerStatus::Connected)
                .unwrap_or(false)
            {
                self.lsp
                    .pending_requests
                    .push(LspIntent::DocumentHighlight {
                        uri,
                        language_id,
                        line,
                        character,
                        generation: self.lsp.highlight_generation,
                    });
            }
        }
    }

    /// Store document highlight ranges from the LSP response.
    pub fn apply_document_highlight_result(
        &mut self,
        highlights: Vec<DocumentHighlightRange>,
        generation: u64,
    ) {
        // Only apply if the generation matches (cursor hasn't moved since request).
        if generation == self.lsp.highlight_generation {
            self.lsp.highlight_ranges = highlights;
        }
    }

    /// Clear highlights and bump generation (called on cursor move).
    pub fn clear_highlights(&mut self) {
        self.lsp.highlight_ranges.clear();
        self.lsp.highlight_generation = self.lsp.highlight_generation.wrapping_add(1);
        self.highlight_last_pos = None;
    }

    /// Show a `*LSP Status*` buffer listing all configured language servers,
    /// their commands, binary discovery status, and connection state.
    pub fn show_lsp_status_buffer(&mut self) {
        let mut body = String::new();
        body.push_str("*LSP Status*\n\n");
        body.push_str(&format!(
            "{:<14} {:<30} {:<12} {}\n",
            "Language", "Command", "Status", "Binary"
        ));
        body.push_str(&format!("{}\n", "─".repeat(72)));

        if self.lsp.servers.is_empty() {
            body.push_str("No LSP servers configured.\n");
        } else {
            let mut langs: Vec<_> = self.lsp.servers.keys().cloned().collect();
            langs.sort();
            for lang in &langs {
                let info = &self.lsp.servers[lang];
                let status_str = match info.status {
                    LspServerStatus::Starting => "Starting",
                    LspServerStatus::Connected => "Connected",
                    LspServerStatus::Failed => "Failed",
                    LspServerStatus::Exited => "Exited",
                };
                let binary_str = if info.binary_found {
                    &info.command
                } else {
                    "not found"
                };
                body.push_str(&format!(
                    "{:<14} {:<30} {:<12} {}\n",
                    lang, info.command, status_str, binary_str
                ));
            }
        }

        // Reuse or create the buffer.
        let existing = self.buffers.iter().position(|b| b.name == "*LSP Status*");
        let idx = if let Some(i) = existing {
            self.buffers[i].replace_contents(&body);
            i
        } else {
            let mut buf = crate::buffer::Buffer::new();
            buf.replace_contents(&body);
            buf.name = "*LSP Status*".into();
            self.buffers.push(buf);
            self.buffers.len() - 1
        };
        self.display_buffer(idx);
        let count = self.lsp.servers.len();
        self.set_status(format!("LSP: {} server(s) configured", count));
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

    #[test]
    fn lsp_context_returns_none_when_no_file_path() {
        let editor = Editor::new();
        assert!(editor.lsp_context_at_cursor().is_none());
    }

    #[test]
    fn lsp_context_rust_file() {
        let editor = editor_with_file("/tmp/test.rs", "fn main() {}\n");
        let ctx = editor.lsp_context_at_cursor();
        assert!(ctx.is_some());
        let (uri, lang, line, ch) = ctx.unwrap();
        assert_eq!(uri, "file:///tmp/test.rs");
        assert_eq!(lang, "rust");
        assert_eq!(line, 0);
        assert_eq!(ch, 0);
    }

    #[test]
    fn lsp_context_unknown_language() {
        let editor = editor_with_file("/tmp/test.xyz", "");
        assert!(editor.lsp_context_at_cursor().is_none());
    }

    #[test]
    fn lsp_request_definition_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.lsp_request_definition();
        assert_eq!(editor.lsp.pending_requests.len(), 1);
        match &editor.lsp.pending_requests[0] {
            LspIntent::GotoDefinition {
                uri, language_id, ..
            } => {
                assert_eq!(uri, "file:///tmp/a.rs");
                assert_eq!(language_id, "rust");
            }
            other => panic!("expected GotoDefinition, got {:?}", other),
        }
    }

    #[test]
    fn lsp_request_references_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.lsp_request_references();
        assert!(matches!(
            editor.lsp.pending_requests[0],
            LspIntent::FindReferences { .. }
        ));
    }

    #[test]
    fn lsp_request_hover_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.lsp_request_hover();
        assert!(matches!(
            editor.lsp.pending_requests[0],
            LspIntent::Hover { .. }
        ));
    }

    #[test]
    fn lsp_request_without_file_sets_status() {
        let mut editor = Editor::new();
        editor.lsp_request_definition();
        assert!(editor.lsp.pending_requests.is_empty());
        assert!(editor.status_msg.contains("no language server"));
    }

    #[test]
    fn lsp_notify_did_open_queues_intent_with_text() {
        let mut editor = editor_with_file("/tmp/a.rs", "hello\nworld\n");
        editor.lsp_notify_did_open();
        assert_eq!(editor.lsp.pending_requests.len(), 1);
        match &editor.lsp.pending_requests[0] {
            LspIntent::DidOpen {
                uri,
                language_id,
                text,
            } => {
                assert_eq!(uri, "file:///tmp/a.rs");
                assert_eq!(language_id, "rust");
                assert!(text.contains("hello"));
                assert!(text.contains("world"));
            }
            other => panic!("expected DidOpen, got {:?}", other),
        }
    }

    #[test]
    fn lsp_notify_did_save_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "x\n");
        editor.lsp_notify_did_save();
        assert!(matches!(
            editor.lsp.pending_requests[0],
            LspIntent::DidSave { .. }
        ));
    }

    #[test]
    fn lsp_notify_did_change_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "x\n");
        editor.lsp_notify_did_change();
        assert!(matches!(
            editor.lsp.pending_requests[0],
            LspIntent::DidChange { .. }
        ));
    }

    #[test]
    fn lsp_notify_did_close_queues_intent() {
        let mut editor = editor_with_file("/tmp/a.rs", "x\n");
        editor.lsp_notify_did_close_for_buffer(0);
        assert_eq!(editor.lsp.pending_requests.len(), 1);
        match &editor.lsp.pending_requests[0] {
            LspIntent::DidClose { uri, language_id } => {
                assert_eq!(uri, "file:///tmp/a.rs");
                assert_eq!(language_id, "rust");
            }
            other => panic!("expected DidClose, got {:?}", other),
        }
    }

    #[test]
    fn lsp_notify_did_close_out_of_bounds_is_noop() {
        let mut editor = Editor::new();
        editor.lsp_notify_did_close_for_buffer(42);
        assert!(editor.lsp.pending_requests.is_empty());
    }

    #[test]
    fn lsp_notify_skipped_for_unknown_language() {
        let mut editor = editor_with_file("/tmp/a.xyz", "x\n");
        editor.lsp_notify_did_open();
        assert!(editor.lsp.pending_requests.is_empty());
    }

    #[test]
    fn lsp_notify_skipped_for_unsaved_buffer() {
        let mut editor = Editor::new();
        editor.lsp_notify_did_open();
        assert!(editor.lsp.pending_requests.is_empty());
    }

    #[test]
    fn apply_hover_result_empty_shows_no_info() {
        let mut editor = Editor::new();
        editor.apply_hover_result(String::new());
        assert!(editor.status_msg.contains("no hover"));
    }

    #[test]
    fn apply_hover_result_creates_popup() {
        let mut editor = Editor::new();
        editor.apply_hover_result("fn main()".into());
        assert!(editor.lsp.hover_popup.is_some());
        assert_eq!(
            editor.lsp.hover_popup.as_ref().unwrap().contents,
            "fn main()"
        );
    }

    #[test]
    fn apply_hover_result_collapses_newlines() {
        let mut editor = Editor::new();
        editor.lsp_hover_popup = false; // test status-bar path
        editor.apply_hover_result("fn main()\n  does stuff".into());
        assert_eq!(editor.status_msg, "fn main()   does stuff");
    }

    #[test]
    fn apply_hover_result_truncates_long_text() {
        let mut editor = Editor::new();
        editor.lsp_hover_popup = false; // test status-bar path
        let long: String = "a".repeat(500);
        editor.apply_hover_result(long);
        assert!(editor.status_msg.ends_with("..."));
        assert!(editor.status_msg.chars().count() <= 200);
    }

    #[test]
    fn hover_popup_dismiss() {
        let mut editor = Editor::new();
        editor.apply_hover_result("hello".into());
        assert!(editor.lsp.hover_popup.is_some());
        editor.dismiss_hover_popup();
        assert!(editor.lsp.hover_popup.is_none());
    }

    #[test]
    fn hover_popup_scroll() {
        let mut editor = Editor::new();
        editor.apply_hover_result("hello\nworld\nfoo\nbar".into());
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 0);
        editor.hover_scroll_down();
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 1);
        editor.hover_scroll_up();
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 0);
        editor.hover_scroll_up(); // doesn't underflow
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 0);
    }

    #[test]
    fn apply_definition_empty_shows_not_found() {
        let mut editor = editor_with_file("/tmp/a.rs", "x\n");
        let result = editor.apply_definition_result(vec![]);
        assert!(result.is_none());
        assert!(editor.status_msg.contains("not found"));
    }

    #[test]
    fn apply_definition_same_file_jumps_cursor() {
        let mut editor = editor_with_file("/tmp/a.rs", "line0\nline1\nline2\n");
        let loc = LspLocation {
            uri: "file:///tmp/a.rs".into(),
            range: LspRange {
                start_line: 2,
                start_character: 1,
                end_line: 2,
                end_character: 4,
            },
        };
        let result = editor.apply_definition_result(vec![loc]);
        assert!(result.is_none());
        assert_eq!(editor.window_mgr.focused_window().cursor_row, 2);
        assert_eq!(editor.window_mgr.focused_window().cursor_col, 1);
    }

    #[test]
    fn apply_definition_other_file_returns_location() {
        let mut editor = editor_with_file("/tmp/a.rs", "x\n");
        let loc = LspLocation {
            uri: "file:///tmp/other.rs".into(),
            range: LspRange {
                start_line: 0,
                start_character: 0,
                end_line: 0,
                end_character: 0,
            },
        };
        let result = editor.apply_definition_result(vec![loc.clone()]);
        assert_eq!(result, Some(loc));
    }

    #[test]
    fn apply_references_empty() {
        let mut editor = Editor::new();
        editor.apply_references_result(vec![]);
        assert!(editor.status_msg.contains("no references"));
    }

    #[test]
    fn apply_references_count() {
        let mut editor = Editor::new();
        let locs = vec![
            LspLocation {
                uri: "file:///a.rs".into(),
                range: LspRange {
                    start_line: 0,
                    start_character: 0,
                    end_line: 0,
                    end_character: 0,
                },
            };
            3
        ];
        editor.apply_references_result(locs);
        assert!(editor.status_msg.contains("3 reference"));
    }

    #[test]
    fn lsp_status_buffer_empty() {
        let mut editor = Editor::new();
        editor.show_lsp_status_buffer();
        let buf = &editor.buffers[editor.window_mgr.focused_window().buffer_idx];
        assert_eq!(buf.name, "*LSP Status*");
        assert!(buf.text().contains("No LSP servers configured"));
    }

    #[test]
    fn lsp_status_buffer_shows_servers() {
        use crate::editor::{LspServerInfo, LspServerStatus};
        let mut editor = Editor::new();
        editor.lsp.servers.insert(
            "rust".to_string(),
            LspServerInfo {
                status: LspServerStatus::Connected,
                command: "rust-analyzer".into(),
                binary_found: true,
            },
        );
        editor.lsp.servers.insert(
            "python".to_string(),
            LspServerInfo {
                status: LspServerStatus::Failed,
                command: "pylsp".into(),
                binary_found: false,
            },
        );
        editor.show_lsp_status_buffer();
        let buf = &editor.buffers[editor.window_mgr.focused_window().buffer_idx];
        let text = buf.text();
        assert!(text.contains("rust"));
        assert!(text.contains("rust-analyzer"));
        assert!(text.contains("Connected"));
        assert!(text.contains("python"));
        assert!(text.contains("pylsp"));
        assert!(text.contains("Failed"));
        assert!(text.contains("not found"));
    }

    #[test]
    fn lsp_status_buffer_reuses_existing() {
        use crate::editor::{LspServerInfo, LspServerStatus};
        let mut editor = Editor::new();
        editor.show_lsp_status_buffer();
        let initial_count = editor.buffers.len();
        editor.lsp.servers.insert(
            "go".to_string(),
            LspServerInfo {
                status: LspServerStatus::Starting,
                command: "gopls".into(),
                binary_found: true,
            },
        );
        editor.show_lsp_status_buffer();
        assert_eq!(editor.buffers.len(), initial_count); // no new buffer created
        let buf = &editor.buffers[editor.window_mgr.focused_window().buffer_idx];
        assert!(buf.text().contains("gopls"));
    }

    // -----------------------------------------------------------------------
    // E2E dispatch-level tests
    // -----------------------------------------------------------------------

    #[test]
    fn hover_auto_dismiss_on_motion() {
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.apply_hover_result("some hover docs".into());
        assert!(editor.lsp.hover_popup.is_some());
        // Moving cursor should dismiss via dispatch_builtin auto-dismiss.
        editor.dispatch_builtin("move-down");
        assert!(editor.lsp.hover_popup.is_none());
    }

    #[test]
    fn hover_k_again_scrolls_down() {
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.apply_hover_result("line1\nline2\nline3".into());
        assert!(editor.lsp.hover_popup.is_some());
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 0);
        // Pressing K again (lsp-hover) when popup visible scrolls.
        editor.dispatch_builtin("lsp-hover");
        assert!(editor.lsp.hover_popup.is_some()); // not dismissed
        assert_eq!(editor.lsp.hover_popup.as_ref().unwrap().scroll_offset, 1);
    }

    #[test]
    fn toggle_diagnostics_inline_via_dispatch() {
        let mut editor = Editor::new();
        assert!(editor.lsp_diagnostics_inline); // default on
        editor.dispatch_builtin("toggle-lsp-diagnostics-inline");
        assert!(!editor.lsp_diagnostics_inline);
        editor.dispatch_builtin("toggle-lsp-diagnostics-inline");
        assert!(editor.lsp_diagnostics_inline);
    }

    #[test]
    fn lsp_status_via_dispatch() {
        let mut editor = Editor::new();
        let initial = editor.buffers.len();
        editor.dispatch_builtin("lsp-status");
        assert!(editor.buffers.len() > initial);
        let buf = &editor.buffers[editor.window_mgr.focused_window().buffer_idx];
        assert!(buf.name.contains("LSP Status"));
    }

    // -----------------------------------------------------------------------
    // LSP UX: starting-server early return + popup hints
    // -----------------------------------------------------------------------

    #[test]
    fn lsp_request_queued_even_when_server_starting() {
        use crate::editor::{LspServerInfo, LspServerStatus};
        let mut editor = editor_with_file("/tmp/a.rs", "fn main() {}\n");
        editor.lsp.servers.insert(
            "rust".to_string(),
            LspServerInfo {
                status: LspServerStatus::Starting,
                command: "rust-analyzer".into(),
                binary_found: true,
            },
        );
        editor.lsp_request_definition();
        assert_eq!(
            editor.lsp.pending_requests.len(),
            1,
            "should queue even when starting"
        );
        assert!(
            editor.status_msg.contains("server starting"),
            "status should mention server starting"
        );

        editor.lsp_request_hover();
        assert_eq!(editor.lsp.pending_requests.len(), 2);

        editor.lsp_request_references();
        assert_eq!(editor.lsp.pending_requests.len(), 3);
    }

    #[test]
    fn hover_popup_sets_hint_status() {
        let mut editor = Editor::new();
        editor.apply_hover_result("fn main()".into());
        assert!(editor.lsp.hover_popup.is_some());
        assert!(editor.status_msg.contains("K to scroll"));
    }

    // --- Center-on-jump tests ---

    #[test]
    fn apply_definition_same_file_centers_viewport() {
        // Buffer with 100 lines, viewport height 20.
        let text: String = (0..100).map(|i| format!("line{}\n", i)).collect();
        let mut editor = editor_with_file("/tmp/a.rs", &text);
        editor.viewport_height = 20;
        // Match layout area so focused_viewport_height() uses fallback.
        editor.last_layout_area = crate::window::Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
        let loc = LspLocation {
            uri: "file:///tmp/a.rs".into(),
            range: LspRange {
                start_line: 50,
                start_character: 0,
                end_line: 50,
                end_character: 4,
            },
        };
        editor.apply_definition_result(vec![loc]);
        // Cursor should be on row 50 and scroll_offset should center it.
        assert_eq!(editor.window_mgr.focused_window().cursor_row, 50);
        assert_eq!(editor.window_mgr.focused_window().scroll_offset, 40);
    }

    // --- Document highlight tests ---

    #[test]
    fn clear_highlights_increments_generation() {
        let mut editor = Editor::new();
        let gen0 = editor.lsp.highlight_generation;
        editor.clear_highlights();
        assert_eq!(editor.lsp.highlight_generation, gen0 + 1);
    }

    #[test]
    fn clear_highlights_empties_ranges() {
        let mut editor = Editor::new();
        editor.lsp.highlight_ranges.push(DocumentHighlightRange {
            start_line: 0,
            start_col: 0,
            end_line: 0,
            end_col: 5,
            kind: HighlightKind::Read,
        });
        editor.clear_highlights();
        assert!(editor.lsp.highlight_ranges.is_empty());
    }

    #[test]
    fn apply_document_highlight_stores_ranges() {
        let mut editor = Editor::new();
        let gen = editor.lsp.highlight_generation;
        let highlights = vec![DocumentHighlightRange {
            start_line: 5,
            start_col: 2,
            end_line: 5,
            end_col: 7,
            kind: HighlightKind::Write,
        }];
        editor.apply_document_highlight_result(highlights, gen);
        assert_eq!(editor.lsp.highlight_ranges.len(), 1);
        assert_eq!(editor.lsp.highlight_ranges[0].kind, HighlightKind::Write);
    }

    #[test]
    fn apply_document_highlight_stale_generation_ignored() {
        let mut editor = Editor::new();
        let highlights = vec![DocumentHighlightRange {
            start_line: 0,
            start_col: 0,
            end_line: 0,
            end_col: 3,
            kind: HighlightKind::Text,
        }];
        // Apply with a stale generation (gen + 1 != current).
        editor.apply_document_highlight_result(highlights, editor.lsp.highlight_generation + 1);
        assert!(editor.lsp.highlight_ranges.is_empty());
    }
}
