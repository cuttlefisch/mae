use std::path::Path;

use crate::theme::bundled_theme_names;

use super::ex_parse::{self, ExWriteQuit, SetAction};
use super::Editor;

impl Editor {
    /// Parse and execute a command-line string (the text after ':').
    pub fn execute_command(&mut self, cmd: &str) -> bool {
        let cmd = cmd.trim();
        let (command, args) = match cmd.split_once(' ') {
            Some((c, a)) => (c, Some(a.trim())),
            None => (cmd, None),
        };

        // Write/quit compound commands: w, q, wq, wq!, qa, qa!, wqa, wqa!, x, xa, xa!
        // The `:w <path>` variant needs special handling (args = path).
        if command == "w" && args.is_some() {
            // `:w <filename>` — save-as
            if let Some(path) = args {
                let idx = self.active_buffer_idx();
                self.buffers[idx].set_file_path(std::path::PathBuf::from(path));
                self.redetect_language_for(idx);
            }
            self.save_current_buffer();
            return true;
        }
        if let Some(actions) = ex_parse::parse_write_quit(command) {
            return self.execute_write_quit(&actions);
        }

        self.dispatch_ex(command, args, Some(cmd))
    }

    /// The ex-command table, addressed by command NAME plus its argument.
    ///
    /// Split out of [`Editor::execute_command`] so a caller that has a name
    /// and an argument -- an MCP tool, not a human typing a line -- can reach
    /// the same commands without going through line parsing. `raw_line` is
    /// `Some` only for the human path; see the `_` arm.
    pub fn dispatch_ex(
        &mut self,
        command: &str,
        args: Option<&str>,
        raw_line: Option<&str>,
    ) -> bool {
        match command {
            "e" => {
                if let Some(path) = args {
                    self.open_file(path);
                } else {
                    // No args = revert current buffer (like vim :e)
                    self.dispatch_builtin("revert-buffer");
                }
                true
            }
            "vsplit" => {
                self.dispatch_builtin("split-vertical");
                true
            }
            "split" => {
                self.dispatch_builtin("split-horizontal");
                true
            }
            "close" => {
                self.dispatch_builtin("close-window");
                true
            }
            "messages" => {
                self.dispatch_builtin("view-messages");
                true
            }
            "agenda" => {
                self.dispatch_builtin("open-agenda");
                true
            }
            "agenda-add" => {
                if let Some(path) = args {
                    self.agenda_add_path(path);
                } else {
                    self.set_status("Usage: :agenda-add <path>");
                }
                true
            }
            "agenda-remove" => {
                if let Some(path) = args {
                    self.agenda_remove_path(path);
                } else {
                    self.set_status("Usage: :agenda-remove <path>");
                }
                true
            }
            "agenda-list" => {
                self.agenda_list_paths();
                true
            }
            "agenda-ingest" => {
                self.ingest_agenda_files();
                self.set_status("Agenda files re-ingested");
                true
            }
            "help-edit" => {
                self.ex_help_edit(args);
                true
            }
            "help" => {
                // `:help`  → index; `:help <topic>` → open KB node `topic`
                // with the same namespace-fallback the AI uses: first try
                // the literal id, then `cmd:<topic>`, then `concept:<topic>`.
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.open_help_at("index"),
                    Some(topic) => {
                        let candidates = [
                            topic.to_string(),
                            format!("cmd:{}", topic),
                            format!("concept:{}", topic),
                            format!("scheme:{}", topic),
                            format!("option:{}", topic),
                            format!("lesson:{}", topic),
                            format!("tutorial:{}", topic),
                            format!("category:{}", topic),
                        ];
                        let found = candidates.iter().find(|id| {
                            if let Some(q) = self.kb.query_layer() {
                                q.contains(id)
                            } else {
                                self.kb.primary.contains(id)
                            }
                        });
                        match found {
                            Some(id) => self.open_help_at(id),
                            None => self.set_status(format!("No help for: {}", topic)),
                        }
                    }
                }
                true
            }
            "describe-command" => {
                let Some(name) = args.map(str::trim).filter(|s| !s.is_empty()) else {
                    self.set_status("Usage: :describe-command <name>");
                    return true;
                };
                let id = format!("cmd:{}", name);
                let id_exists = if let Some(q) = self.kb.query_layer() {
                    q.contains(&id)
                } else {
                    self.kb.primary.contains(&id)
                };
                if id_exists {
                    self.open_help_at(&id);
                } else {
                    self.set_status(format!("Unknown command: {}", name));
                }
                true
            }
            "describe-module" => {
                let module_name = args.map(str::trim).filter(|s| !s.is_empty());
                self.show_module_report(module_name);
                true
            }
            "diagnostics" | "diag" => {
                self.dispatch_builtin("lsp-show-diagnostics");
                true
            }
            "changes" => {
                self.dispatch_builtin("show-changes-buffer");
                true
            }
            "reg" | "registers" | "display-registers" => {
                self.dispatch_builtin("show-registers");
                true
            }
            "kb-ingest" | "kb-ingest-dir" => {
                self.dispatch_kb_ingest(args);
                true
            }
            "kb-create" => {
                self.ex_kb_create(args.unwrap_or(""));
                true
            }
            "kb-update" => {
                // `:kb-update [--kb=NAME] <id> <body…>` — replace a node's BODY (everything
                // after the id). A scriptable content edit (parity with the AI `kb_update`
                // tool); on a shared E2e KB the resulting kb/node_update SEALS
                // (ADR-037). Title/tags unchanged. Used by the encrypted-lifecycle e2e
                // to plant a canary in sealed content.
                self.ex_kb_update(args.unwrap_or(""));
                true
            }
            "kb-delete" => {
                self.ex_kb_delete(args.unwrap_or(""));
                true
            }
            "kb-register" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-register <name> <directory>"),
                    Some(input) => {
                        let parts: Vec<&str> = input.splitn(2, ' ').collect();
                        if parts.len() < 2 {
                            self.set_status("Usage: :kb-register <name> <directory>");
                        } else {
                            let name = parts[0];
                            let dir = crate::file_picker::expand_tilde(parts[1].trim());
                            self.kb_register(name, std::path::Path::new(&dir));
                        }
                    }
                }
                true
            }
            "kb-unregister" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-unregister <name>"),
                    Some(name) => self.kb_unregister(name),
                }
                true
            }
            "kb-register-hub" => {
                let parts: Vec<&str> = args.unwrap_or("").split_whitespace().collect();
                match parts.as_slice() {
                    [name, url, kb_id, key] => match self.kb_register_hub(name, url, kb_id, key) {
                        Ok(msg) | Err(msg) => self.set_status(msg),
                    },
                    _ => self.set_status(
                        "Usage: :kb-register-hub <name> <https-url> <hub-kb-id> <keystore-key>",
                    ),
                }
                true
            }
            // KB cutover, Phase 1: flip which side of a KB is authoritative.
            "kb-detach" | "kb-attach" => {
                self.dispatch_kb_ingest_policy(command, args);
                true
            }
            // Dry run unless the caller says `confirm`. Moving files is the one
            // irreversible-looking step in the cutover, so the default is to
            // show exactly what would move and what blocks it.
            "kb-new" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-new <name>"),
                    Some(name) => match self.kb_new(name) {
                        Ok(msg) | Err(msg) => self.set_status(msg),
                    },
                }
                true
            }
            "kb-retire-archive" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-retire-archive <name> [confirm]"),
                    Some(rest) => {
                        let (name, tail) = rest.split_once(' ').unwrap_or((rest, ""));
                        let confirmed = tail.trim() == "confirm";
                        let outcome = if confirmed {
                            self.kb_retire_archive(name)
                        } else {
                            self.kb_retire_plan(name).map(|p| {
                                format!(
                                    "{}\nRun `:kb-retire-archive {name} confirm` to proceed.",
                                    p.describe()
                                )
                            })
                        };
                        match outcome {
                            Ok(msg) | Err(msg) => self.set_status(msg),
                        }
                    }
                }
                true
            }
            "kb-relink" => {
                self.dispatch_kb_relink(args);
                true
            }
            // `:daily-goto-date 2026-08-26` — honour an inline date. This arm did
            // not exist, so an argument was silently discarded and the command
            // fell through to the no-arg date PROMPT: the caller believed it had
            // navigated while the editor sat in Command mode behind an open
            // mini-dialog. Returning `false` with no argument preserves that
            // prompt, which is the correct interactive behaviour.
            "daily-goto-date" => match args.map(str::trim).filter(|s| !s.is_empty()) {
                None => false,
                Some(date) => {
                    if let Err(e) = self.kb_goto_daily_date(date) {
                        self.set_status(format!("Daily: {}", e));
                    }
                    true
                }
            },
            "kb-import-plan" | "kb-import-verify" => {
                self.dispatch_kb_import_audit(command, args);
                true
            }
            "kb-reimport" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-reimport <name> [full|sync|incremental]"),
                    Some(args_str) => {
                        let parts: Vec<&str> = args_str.splitn(2, ' ').collect();
                        let name = parts[0];
                        // An unknown mode is refused before anything is read or
                        // written, never run as `Full` (#1281).
                        match parts
                            .get(1)
                            .map(|m| mae_kb::IngestMode::parse(m))
                            .transpose()
                        {
                            Ok(mode) => {
                                self.kb_reimport(name, mode);
                            }
                            Err(e) => self.set_status(format!("kb-reimport: {e}")),
                        }
                    }
                }
                true
            }
            "kb-agenda" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status(
                        "Usage: :kb-agenda todo [STATE] | priority <A-C> | tag <TAG> | orphan | stale <DAYS> | dead-end | custom <DATALOG>"
                    ),
                    Some(input) => {
                        self.dispatch_kb_agenda(input);
                    }
                }
                true
            }
            "kb-history" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-history <node-id>"),
                    Some(id) => {
                        self.dispatch_kb_history(id);
                    }
                }
                true
            }
            "kb-restore" => {
                self.ex_kb_restore(args.unwrap_or(""));
                true
            }
            "kb-raw-query" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => self.set_status("Usage: :kb-raw-query <datalog-query>"),
                    Some(query) => {
                        self.dispatch_kb_raw_query(query);
                    }
                }
                true
            }
            "kb-save" | "kb-load" => {
                self.set_status("KB persistence is now automatic via CozoDB. Use :kb-register / :kb-reimport for external KBs, or :kb-set-scope (SPC n S) to switch which already-registered KB you're working in.");
                true
            }
            "theme" | "set-theme" => {
                if let Some(name) = args {
                    self.set_theme_by_name(name);
                } else if command == "set-theme" {
                    // No arg: open the interactive picker via dispatch.
                    self.dispatch_builtin("set-theme");
                } else {
                    let names = bundled_theme_names().join(", ");
                    self.set_status(format!("Usage: :theme <name>  Available: {}", names));
                }
                true
            }
            "set-splash-art" => {
                if let Some(name) = args {
                    self.splash_art = Some(name.to_string());
                    self.set_status(format!("Splash art set to: {}", name));
                } else {
                    // No arg: open the interactive picker via dispatch.
                    self.dispatch_builtin("set-splash-art");
                }
                true
            }
            "rename" => {
                self.ex_rename(args);
                true
            }
            "copy" => {
                self.ex_copy(args);
                true
            }
            "saveas" => {
                if let Some(path) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    let idx = self.active_buffer_idx();
                    self.buffers[idx].set_file_path(std::path::PathBuf::from(path));
                    self.redetect_language_for(idx);
                    self.save_current_buffer();
                } else {
                    self.set_status("Usage: :saveas <path>");
                }
                true
            }
            "recover" => {
                let idx = self.active_buffer_idx();
                // The swap file is this client's disk copy.
                if let Err(refusal) = self.buffers[idx].refuse_disk_text() {
                    self.set_status(refusal);
                    return true;
                }
                let swap_directory = self.swap_directory.clone();
                let custom_dir =
                    (!swap_directory.is_empty()).then(|| std::path::Path::new(&swap_directory));
                if let Some(fp) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) {
                    let swap_path = crate::swap::swap_path_for(&fp, custom_dir);
                    match crate::swap::read_swap(&swap_path) {
                        Ok((_header, rope)) => {
                            self.replace_buffer_rope(idx, rope);
                            let _ = crate::swap::delete_swap(&fp, custom_dir);
                            self.buffers[idx].swap = crate::swap::SwapState::default();
                            self.set_status(
                                "Recovered from swap file. Review and :w to save.".to_string(),
                            );
                        }
                        Err(e) => {
                            self.set_status(format!("No swap file to recover: {}", e));
                        }
                    }
                } else {
                    self.set_status("Buffer has no file path");
                }
                true
            }
            "recover-session" => {
                let custom_dir = if self.swap_directory.is_empty() {
                    None
                } else {
                    Some(std::path::Path::new(&self.swap_directory))
                };
                let orphans = crate::swap::find_orphaned_swaps(custom_dir);
                if orphans.is_empty() {
                    self.set_status("No orphaned swap files found");
                } else {
                    let list: Vec<String> = orphans
                        .iter()
                        .map(|(_, h)| format!("{}", h.original_path.display()))
                        .collect();
                    self.set_status(format!(
                        "Recoverable files ({}): {}",
                        orphans.len(),
                        list.join(", ")
                    ));
                }
                true
            }
            "delete-swap" => {
                let idx = self.active_buffer_idx();
                let custom_dir = if self.swap_directory.is_empty() {
                    None
                } else {
                    Some(std::path::Path::new(&self.swap_directory))
                };
                if let Some(fp) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) {
                    match crate::swap::delete_swap(&fp, custom_dir) {
                        Ok(()) => {
                            self.buffers[idx].swap = crate::swap::SwapState::default();
                            self.set_status("Swap file deleted");
                        }
                        Err(e) => {
                            self.set_status(format!("Failed to delete swap: {}", e));
                        }
                    }
                } else {
                    self.set_status("Buffer has no file path");
                }
                true
            }
            "lsp-rename" => {
                if let Some(new_name) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    let idx = self.active_buffer_idx();
                    let win = self.window_mgr.focused_window();
                    let path_buf = self.buffers[idx].file_path().map(|p| p.to_path_buf());
                    if let Some(ref p) = path_buf {
                        let uri = crate::lsp_intent::path_to_uri(p);
                        let language_id = crate::lsp_intent::language_id_from_path(p)
                            .unwrap_or_else(|| "plaintext".to_string());
                        self.lsp
                            .pending_requests
                            .push(crate::lsp_intent::LspIntent::Rename {
                                uri,
                                language_id,
                                line: win.cursor_row as u32,
                                // ADR-087 Rule 1: named conversion, not a cast.
                                character: crate::lsp_position::byte_col_to_lsp_character(
                                    &self.buffers[idx].line_text_no_newline(win.cursor_row),
                                    win.cursor_col,
                                ),
                                new_name: new_name.to_string(),
                            });
                        self.set_status(format!("LSP rename → '{}'", new_name));
                    } else {
                        self.set_status("LSP rename: buffer has no file path");
                    }
                } else {
                    self.set_status("Usage: :lsp-rename <new-name>");
                }
                true
            }
            "agent-setup" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    Some(name) => {
                        self.ai.pending_agent_setup = Some(name.to_string());
                    }
                    None => {
                        self.set_status(
                            "Usage: :agent-setup <name>  — use :agent-list to see available agents",
                        );
                    }
                }
                true
            }
            "agent-list" => {
                self.ai.pending_agent_setup = Some("__list__".to_string());
                true
            }
            "read" | "r" => {
                match args.map(str::trim).filter(|s| !s.is_empty()) {
                    None => {
                        self.set_status("Usage: :read <file> or :read !<command>");
                    }
                    Some(arg) => {
                        if let Some(cmd_str) = arg.strip_prefix('!') {
                            let cmd_str = cmd_str.trim();
                            if cmd_str.is_empty() {
                                self.set_status("Usage: :read !<command>");
                            } else {
                                match std::process::Command::new("sh")
                                    .arg("-c")
                                    .arg(cmd_str)
                                    .output()
                                {
                                    Ok(output) => {
                                        if output.status.success() {
                                            let text = String::from_utf8_lossy(&output.stdout);
                                            self.insert_lines_after_cursor(&text);
                                        } else {
                                            let stderr = String::from_utf8_lossy(&output.stderr);
                                            self.set_status(format!(
                                                "Command failed: {}",
                                                stderr.trim()
                                            ));
                                        }
                                    }
                                    Err(e) => {
                                        self.set_status(format!("Shell error: {}", e));
                                    }
                                }
                            }
                        } else {
                            // Read file
                            match std::fs::read_to_string(arg) {
                                Ok(content) => {
                                    self.insert_lines_after_cursor(&content);
                                }
                                Err(e) => {
                                    self.set_status(format!("Cannot read {}: {}", arg, e));
                                }
                            }
                        }
                    }
                }
                true
            }
            "noh" | "nohlsearch" => {
                self.search_state.highlight_active = false;
                true
            }
            "set" => {
                if let Some(kv) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    match ex_parse::parse_set_args(kv) {
                        SetAction::Query(name) => match self.get_option(&name) {
                            Some((val, def)) => {
                                self.set_status(format!("{} = {}", def.name, val));
                            }
                            None => self.set_status(format!("Unknown option: {}", name)),
                        },
                        SetAction::Assign(name, value) => match self.set_option(&name, &value) {
                            Ok(msg) => self.set_status(msg),
                            Err(e) => self.set_status(e),
                        },
                        SetAction::Toggle(name) => match self.get_option(&name) {
                            Some((val, def)) if def.kind == crate::options::OptionKind::Bool => {
                                let toggled = if val == "true" { "false" } else { "true" };
                                match self.set_option(&name, toggled) {
                                    Ok(msg) => self.set_status(msg),
                                    Err(e) => self.set_status(e),
                                }
                            }
                            Some((_, def)) => {
                                self.set_status(format!("{} is not a boolean option", def.name));
                            }
                            None => self.set_status(format!("Unknown option: {}", name)),
                        },
                        SetAction::Enable(name) => match self.get_option(&name) {
                            Some((val, def)) if def.kind == crate::options::OptionKind::Bool => {
                                if val == "true" {
                                    self.set_status(format!("{} = true", def.name));
                                } else {
                                    match self.set_option(&name, "true") {
                                        Ok(msg) => self.set_status(msg),
                                        Err(e) => self.set_status(e),
                                    }
                                }
                            }
                            Some((val, def)) => {
                                self.set_status(format!("{} = {}", def.name, val));
                            }
                            None => self.set_status(format!("Unknown option: {}", name)),
                        },
                        SetAction::Disable(name) => match self.get_option(&name) {
                            Some((_, def)) if def.kind == crate::options::OptionKind::Bool => {
                                match self.set_option(&name, "false") {
                                    Ok(msg) => self.set_status(msg),
                                    Err(e) => self.set_status(e),
                                }
                            }
                            Some((_, def)) => {
                                self.set_status(format!("{} is not a boolean option", def.name));
                            }
                            None => self.set_status(format!("Unknown option: {}", name)),
                        },
                    }
                } else {
                    // No args: list all options
                    self.show_all_options();
                }
                true
            }
            "setlocal" => {
                if let Some(kv) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    match ex_parse::parse_set_args(kv) {
                        SetAction::Assign(name, value) => {
                            match self.set_local_option(&name, &value) {
                                Ok(msg) => self.set_status(msg),
                                Err(e) => self.set_status(e),
                            }
                        }
                        SetAction::Toggle(name) => {
                            // Toggle: read effective, flip, set local
                            let def_name = self.option_registry.find(&name).map(|d| d.name.clone());
                            if let Some(dn) = def_name {
                                let current = match dn.as_ref() {
                                    "word_wrap" => self.effective_word_wrap(),
                                    "line_numbers" => {
                                        self.line_numbers_for(self.active_buffer_idx())
                                    }
                                    "relative_line_numbers" => {
                                        self.relative_line_numbers_for(self.active_buffer_idx())
                                    }
                                    "break_indent" => {
                                        self.break_indent_for(self.active_buffer_idx())
                                    }
                                    "heading_scale" => {
                                        self.heading_scale_for(self.active_buffer_idx())
                                    }
                                    _ => {
                                        self.set_status(format!(
                                            "Option '{}' does not support buffer-local toggle",
                                            dn
                                        ));
                                        return true;
                                    }
                                };
                                let new_val = if current { "false" } else { "true" };
                                match self.set_local_option(&dn, new_val) {
                                    Ok(msg) => self.set_status(msg),
                                    Err(e) => self.set_status(e),
                                }
                            } else {
                                self.set_status(format!("Unknown option: {}", name));
                            }
                        }
                        SetAction::Enable(name) => match self.set_local_option(&name, "true") {
                            Ok(msg) => self.set_status(msg),
                            Err(e) => self.set_status(e),
                        },
                        SetAction::Disable(name) => match self.set_local_option(&name, "false") {
                            Ok(msg) => self.set_status(msg),
                            Err(e) => self.set_status(e),
                        },
                        SetAction::Query(name) => {
                            let def_name = self.option_registry.find(&name).map(|d| d.name.clone());
                            if let Some(dn) = def_name {
                                let idx = self.active_buffer_idx();
                                let local_val = match dn.as_ref() {
                                    "word_wrap" => self.buffers[idx]
                                        .local_options
                                        .word_wrap
                                        .map(|v| v.to_string()),
                                    "line_numbers" => self.buffers[idx]
                                        .local_options
                                        .line_numbers
                                        .map(|v| v.to_string()),
                                    "relative_line_numbers" => self.buffers[idx]
                                        .local_options
                                        .relative_line_numbers
                                        .map(|v| v.to_string()),
                                    "break_indent" => self.buffers[idx]
                                        .local_options
                                        .break_indent
                                        .map(|v| v.to_string()),
                                    "show_break" => {
                                        self.buffers[idx].local_options.show_break.clone()
                                    }
                                    "heading_scale" => self.buffers[idx]
                                        .local_options
                                        .heading_scale
                                        .map(|v| v.to_string()),
                                    _ => None,
                                };
                                match local_val {
                                    Some(v) => {
                                        self.set_status(format!("{} = {} (buffer-local)", dn, v))
                                    }
                                    None => {
                                        self.set_status(format!("{}: no buffer-local override", dn))
                                    }
                                }
                            } else {
                                self.set_status(format!("Unknown option: {}", name));
                            }
                        }
                    }
                } else {
                    self.set_status("Usage: :setlocal <option> [value]");
                }
                true
            }
            "set-save" => {
                if let Some(kv) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    let parts: Vec<&str> = kv.splitn(2, ' ').collect();
                    let key = parts[0];
                    // If value given, apply it first
                    if parts.len() == 2 {
                        if let Err(e) = self.set_option(key, parts[1]) {
                            self.set_status(e);
                            return true;
                        }
                    }
                    // Save current value to init.scm
                    match self.save_option_to_init(key) {
                        Ok(msg) => self.set_status(msg),
                        Err(e) => self.set_status(e),
                    }
                } else {
                    self.set_status("Usage: :set-save <option> [value]");
                }
                true
            }
            "describe-option" => {
                let name = args.map(str::trim).filter(|s| !s.is_empty());
                match name {
                    Some(n) => {
                        // Try to find the option and open its KB node
                        if let Some((_, def)) = self.get_option(n) {
                            let id = format!("option:{}", def.name);
                            let id_exists = if let Some(q) = self.kb.query_layer() {
                                q.contains(&id)
                            } else {
                                self.kb.primary.contains(&id)
                            };
                            if id_exists {
                                self.open_help_at(&id);
                            } else {
                                // Fallback: show inline
                                let (val, _) = self.get_option(n).unwrap();
                                self.set_status(format!(
                                    "{}: {} (current: {}, default: {})",
                                    def.name, def.doc, val, def.default_value
                                ));
                            }
                        } else {
                            self.set_status(format!("Unknown option: {}", n));
                        }
                    }
                    None => {
                        // Open palette filtered to options
                        self.show_all_options();
                    }
                }
                true
            }
            "set-project-root" => {
                if let Some(path) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    let path = std::path::PathBuf::from(path);
                    if path.is_dir() {
                        let idx = self.active_buffer_idx();
                        self.buffers[idx].project_root = Some(path.clone());
                        self.set_status(format!("Project root set: {}", path.display()));
                    } else {
                        self.set_status(format!("Not a directory: {}", path.display()));
                    }
                } else {
                    self.set_status("Usage: :set-project-root <path>");
                }
                true
            }
            "add-project" => {
                if let Some(path) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    self.add_project(path);
                } else {
                    self.set_status("Usage: :add-project <path>");
                }
                true
            }
            "remove-project" => {
                if let Some(path) = args.map(str::trim).filter(|s| !s.is_empty()) {
                    self.remove_project(path);
                } else {
                    self.set_status("Usage: :remove-project <path>");
                }
                true
            }
            "ai-save" => {
                self.dispatch_path_op(
                    args,
                    "ai-save",
                    |editor, p| editor.ai_save(p),
                    "Saved",
                    "to",
                );
                true
            }
            "ai-load" => {
                self.dispatch_path_op(
                    args,
                    "ai-load",
                    |editor, p| editor.ai_load(p),
                    "Loaded",
                    "from",
                );
                true
            }
            "ai-set-mode" => {
                if let Some(mode) = args {
                    match self.set_option("ai-mode", mode) {
                        Ok(msg) => self.set_status(msg),
                        Err(e) => self.set_status(e),
                    }
                } else {
                    self.dispatch_builtin("ai-set-mode");
                }
                true
            }
            "ai-set-profile" => {
                if let Some(profile) = args {
                    match self.set_option("ai-profile", profile) {
                        Ok(msg) => self.set_status(msg),
                        Err(e) => self.set_status(e),
                    }
                } else {
                    self.dispatch_builtin("ai-set-profile");
                }
                true
            }
            "ai-reset" => {
                self.reset_ai_session();
                self.set_status("AI session reset");
                true
            }
            "debug-start" => {
                let arg_str = args.unwrap_or("");
                let mut parts = arg_str.split_whitespace();
                let adapter = parts.next();
                let program = parts.next();
                let extra_args: Vec<String> = parts.map(|s| s.to_string()).collect();
                match (adapter, program) {
                    (Some(adapter), Some(program)) => {
                        if let Err(msg) = self.dap_start_with_adapter(adapter, program, &extra_args)
                        {
                            self.set_status(msg);
                        }
                    }
                    _ => {
                        self.set_status(
                            "Usage: :debug-start <adapter> <program> [args...]  — adapters: lldb, debugpy, codelldb, scheme",
                        );
                    }
                }
                true
            }
            "debug-attach" => {
                let arg_str = args.unwrap_or("");
                let mut parts = arg_str.split_whitespace();
                let adapter = parts.next();
                let pid_str = parts.next();
                match (adapter, pid_str) {
                    (Some(adapter), Some(pid_str)) => match pid_str.parse::<u32>() {
                        Ok(pid) => {
                            if let Err(msg) = self.dap_attach_with_adapter(adapter, pid) {
                                self.set_status(msg);
                            }
                        }
                        Err(_) => {
                            self.set_status("Usage: :debug-attach <adapter> <pid>");
                        }
                    },
                    _ => {
                        self.set_status(
                            "Usage: :debug-attach <adapter> <pid>  — adapters: lldb, debugpy, codelldb",
                        );
                    }
                }
                true
            }
            "debug-eval" => {
                let expression = args.unwrap_or("").trim();
                if expression.is_empty() {
                    self.set_status("Usage: :debug-eval <expression>");
                } else if self.dap.state.is_none() {
                    self.set_status("No active debug session");
                } else {
                    self.dap_evaluate(expression, None, Some("repl"));
                    self.set_status(format!("Evaluating: {}", expression));
                }
                true
            }
            "debug-exceptions" => {
                let arg = args.unwrap_or("").trim();
                let filters = match arg {
                    "caught" => vec!["caught".to_string()],
                    "uncaught" => vec!["uncaught".to_string()],
                    "all" | "" => vec!["caught".to_string(), "uncaught".to_string()],
                    "none" | "clear" => vec![],
                    other => other.split(',').map(|s| s.trim().to_string()).collect(),
                };
                self.dap_set_exception_breakpoints(filters);
                true
            }
            "debug-add-watch" => {
                let expression = args.unwrap_or("").trim();
                if expression.is_empty() {
                    self.set_status("Usage: :debug-add-watch <expression>");
                } else {
                    self.debug_add_watch(expression.to_string());
                    self.debug_panel_refresh_if_open();
                }
                true
            }
            "debug-remove-watch" => {
                let idx_str = args.unwrap_or("").trim();
                match idx_str.parse::<usize>() {
                    Ok(idx) => {
                        self.debug_remove_watch(idx);
                        self.debug_panel_refresh_if_open();
                    }
                    Err(_) => self.set_status("Usage: :debug-remove-watch <index>"),
                }
                true
            }
            "session-save" => {
                let root = self
                    .active_project_root()
                    .map(|p| p.to_path_buf())
                    .or_else(|| self.project.as_ref().map(|p| p.root.clone()));
                match root {
                    Some(root) => {
                        let session = crate::session::Session::from_editor(self);
                        match session.save(&root) {
                            Ok(()) => self.set_status(format!(
                                "Session saved ({} buffers)",
                                session.buffers.len()
                            )),
                            Err(e) => self.set_status(e),
                        }
                    }
                    None => self.set_status("No project root — cannot save session"),
                }
                true
            }
            "session-load" => {
                let root = self
                    .active_project_root()
                    .map(|p| p.to_path_buf())
                    .or_else(|| self.project.as_ref().map(|p| p.root.clone()));
                match root {
                    Some(root) => match crate::session::Session::load(&root) {
                        Ok(session) => {
                            let count = session.buffers.len();
                            for sb in &session.buffers {
                                if !self
                                    .buffers
                                    .iter()
                                    .any(|b| b.file_path() == Some(&sb.file_path))
                                {
                                    self.open_file(&sb.file_path);
                                }
                            }
                            // Restore the focused buffer's cursor. ADR-087
                            // Rule 4: `sb.cursor_col` is in whatever domain the
                            // *file* declares (char for pre-migration
                            // sessions), so it goes through
                            // `cursor_col_as_byte_col` against the reopened
                            // buffer — never assigned raw.
                            if let Some(sb) = session.buffers.get(session.focused_idx) {
                                if let Some(idx) = self
                                    .buffers
                                    .iter()
                                    .position(|b| b.file_path() == Some(&sb.file_path))
                                {
                                    let row = sb
                                        .cursor_row
                                        .min(self.buffers[idx].line_count().saturating_sub(1));
                                    let col = sb.cursor_col_as_byte_col(&self.buffers[idx]);
                                    let scroll = sb.scroll_offset;
                                    self.display_buffer_and_focus(idx);
                                    let win = self.window_mgr.focused_window_mut();
                                    win.cursor_row = row;
                                    win.cursor_col = col;
                                    win.scroll_offset = scroll;
                                    win.sync_primary();
                                }
                            }
                            self.set_status(format!("Session loaded ({} buffers)", count));
                        }
                        Err(e) => self.set_status(e),
                    },
                    None => self.set_status("No project root — cannot load session"),
                }
                true
            }
            "tutor" => {
                self.dispatch_builtin("tutor");
                true
            }
            "record-start" => {
                self.dispatch_builtin("record-start");
                true
            }
            "record-stop" => {
                self.dispatch_builtin("record-stop");
                true
            }
            "record-save" => {
                self.dispatch_path_op(
                    args,
                    "record-save",
                    |editor, p| editor.record_save(p),
                    "Saved",
                    "to",
                );
                true
            }
            // H1-H5 Doom parity commands
            "format-buffer" | "format" => {
                self.dispatch_builtin("format-buffer");
                true
            }
            "spell-check" | "spell-toggle" => {
                self.dispatch_builtin("spell-check-buffer");
                true
            }
            "spell-next" => {
                self.dispatch_builtin("spell-next");
                true
            }
            "spell-prev" => {
                self.dispatch_builtin("spell-prev");
                true
            }
            "spell-suggest" => {
                self.dispatch_builtin("spell-suggest");
                true
            }
            "run-build" | "make" => {
                self.dispatch_builtin("run-build");
                true
            }
            "run-test" => {
                self.dispatch_builtin("run-test");
                true
            }
            "next-error" => {
                self.dispatch_builtin("next-error");
                true
            }
            "prev-error" => {
                self.dispatch_builtin("prev-error");
                true
            }
            "lookup-online" => {
                self.dispatch_builtin("lookup-online");
                true
            }
            _ => {
                // The RAW-LINE forms -- `:!cmd`, `:g/`, `:v/`, `:s/` and a
                // range-prefixed substitute. They are the only branches that
                // ever looked at the whole typed line rather than at the
                // command name, and one of them shells out.
                //
                // @ai-caution: [permission] `raw_line` is `None` on every
                // non-human caller (see `dispatch_ex_command`). That makes
                // `sh -c` *unreachable* from a tool rather than reachable and
                // then denied -- ADR-085's "not offered beats offered and
                // denied". A tool path that reconstructs a line and re-enters
                // the parser puts the shell escape straight back: with a
                // reconstructed line, `args` of `s/a/b/` satisfies the
                // `contains("s/")` range check below. Do not do that.
                if let Some(raw) = raw_line {
                    if self.try_ex_line_form(raw) {
                        return true;
                    }
                }
                // collab-join with a doc name argument: join directly.
                if command == "collab-join" {
                    if let Some(doc_name) = args.map(str::trim).filter(|s| !s.is_empty()) {
                        self.collab.pending_intent = Some(super::CollabIntent::JoinDoc {
                            doc_id: doc_name.to_string(),
                        });
                        self.set_status(format!("Joining: {}...", doc_name));
                        return true;
                    }
                    // No arg: open palette picker (falls through to dispatch_builtin)
                }
                // kb-share with an explicit KB name: share THAT instance, not just
                // the first-registered one. Without this a user with several KBs
                // (e.g. personal notes + a project KB) cannot choose which to share
                // and could replicate the wrong one to peers. No-arg `:kb-share`
                // (and `SPC C S`) falls through to dispatch and shares the active
                // instance as before. The intent processor validates the name.
                if command == "kb-share" {
                    if let Some(name) = args.map(str::trim).filter(|s| !s.is_empty()) {
                        self.collab.pending_intent = Some(super::CollabIntent::ShareKb {
                            kb_name: name.to_string(),
                            node_ids: vec![],
                        });
                        self.set_status(format!("Sharing KB '{}'...", name));
                        return true;
                    }
                    // No arg: fall through to dispatch (shares the active instance).
                }
                // kb-join / kb-leave with an explicit KB id: act on THAT KB. Without
                // this the dispatch fallback ignores the arg and uses the active
                // instance, so `:kb-join <other-kb>` silently joined the wrong KB.
                // No-arg falls through to dispatch (active instance / picker).
                if command == "kb-join" {
                    if let Some(arg) = args.map(str::trim).filter(|s| !s.is_empty()) {
                        // ADR-105 D4: the user may type this KB's display NAME or a
                        // peer's collab id. Resolve a name we know; pass an
                        // unrecognised value through, since joining a stranger's KB
                        // means using an id this editor has never seen.
                        let kb_id = self.kb_collab_id_arg(arg);
                        let node_svs = self.kb_join_node_svs(&kb_id);
                        self.collab.pending_intent = Some(super::CollabIntent::JoinKb {
                            kb_id: kb_id.clone(),
                            node_svs,
                        });
                        self.set_status(format!("Joining KB '{}'...", kb_id));
                        return true;
                    }
                }
                if command == "kb-leave" {
                    if let Some(arg) = args.map(str::trim).filter(|s| !s.is_empty()) {
                        // ADR-105 D4: as `kb-join` above.
                        let kb_id = self.kb_collab_id_arg(arg);
                        self.collab.pending_intent = Some(super::CollabIntent::LeaveKb {
                            kb_id: kb_id.clone(),
                        });
                        self.set_status(format!("Leaving KB '{}'...", kb_id));
                        return true;
                    }
                }
                // ADR-040 §Recovery-key: `:collab-recover-identity <recovery-key-path> <old-fp>`
                // recovers a lost primary. Both args are required (the recovery key path the
                // backup was restored to, and the lost key's fingerprint).
                if command == "collab-recover-identity" {
                    let raw = args.map(str::trim).unwrap_or("");
                    let parts: Vec<&str> = raw.split_whitespace().collect();
                    if parts.len() == 2 {
                        self.collab.pending_intent = Some(super::CollabIntent::RecoverIdentity {
                            recovery_path: parts[0].to_string(),
                            old_fp: parts[1].to_string(),
                        });
                        self.set_status(
                            "Recovering identity — the new key inherits the lost key's KB seats",
                        );
                        return true;
                    }
                    self.set_status(
                        "Usage: :collab-recover-identity <recovery-key-path> <old-fingerprint>",
                    );
                    return true;
                }
                // Final fallback: dispatch any registered builtin command by
                // name. This lets `:debug-stop`, `:debug-continue`, etc. work
                // without explicit `:`-arms, and is the foundation for making
                // every command also invokable from `:`. Propagate the argument
                // into `command_line` so arg-reading commands (e.g.
                // `:keymap-set-flavor nonmodal`, `:module-reload <name>`) see it.
                if let Some(a) = args {
                    self.vi.command_line = a.to_string();
                }
                if self.dispatch_builtin(command) {
                    return true;
                }
                self.set_status(format!("Unknown command: {}", command));
                false
            }
        }
    }

    /// The raw-line ex forms, reachable only from a human-typed line.
    ///
    /// @ai-caution: [permission] This contains a `sh -c`. Its single caller
    /// guards it behind `raw_line`, which no tool path supplies.
    fn try_ex_line_form(&mut self, cmd: &str) -> bool {
        // Shell escape: :!cmd
        if let Some(shell_cmd) = cmd.strip_prefix('!') {
            let shell_cmd = shell_cmd.trim();
            if shell_cmd.is_empty() {
                self.set_status("Usage: :!<command>");
                return true;
            }
            match std::process::Command::new("sh")
                .arg("-c")
                .arg(shell_cmd)
                .output()
            {
                Ok(output) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    let result = if !stdout.is_empty() {
                        stdout.trim().to_string()
                    } else if !stderr.is_empty() {
                        stderr.trim().to_string()
                    } else {
                        format!("(exit {})", output.status.code().unwrap_or(-1))
                    };
                    self.set_status(result);
                }
                Err(e) => {
                    self.set_status(format!("Shell error: {}", e));
                }
            }
            return true;
        }
        // Global commands: :g/pattern/cmd and :v/pattern/cmd
        if cmd.starts_with("g/") || cmd.starts_with("v/") {
            self.execute_global_command(cmd);
            return true;
        }
        // Check for substitute commands: s/.../.../  or %s/.../.../ or range s/
        if cmd.starts_with("s/") || cmd.starts_with("%s/") {
            self.execute_substitute_command(cmd);
            return true;
        }
        // Range-prefixed substitute: .,+5s/...  1,10s/...  $s/...
        if cmd.contains("s/") {
            if let Some((start, end, sub_cmd)) = self.parse_ex_range(cmd) {
                self.execute_substitute_with_range(sub_cmd, Some((start, end)));
                return true;
            }
        }
        false
    }

    /// Run a registered ex command by NAME with an optional argument, with
    /// the raw-line forms structurally out of reach.
    ///
    /// This is the entry point for MCP tool dispatch. It is deliberately not
    /// `execute_command`: that one parses a line, and a line can be `!rm -rf`.
    pub fn dispatch_ex_command(&mut self, command: &str, args: Option<&str>) -> bool {
        self.dispatch_ex(command, args, None)
    }

    /// Execute a parsed write/quit compound command.
    fn execute_write_quit(&mut self, actions: &[ExWriteQuit]) -> bool {
        for action in actions {
            match action {
                ExWriteQuit::Write { all: false } => {
                    self.save_current_buffer();
                    if !self.running {
                        return true;
                    }
                }
                ExWriteQuit::Write { all: true } => {
                    let (saved, errors) = self.save_all_modified_buffers();
                    if !errors.is_empty() {
                        self.set_status(format!("Saved {}, errors: {}", saved, errors.join(", ")));
                        return true;
                    }
                    // If this is a standalone :wa (no quit follows), show status.
                    if !actions
                        .iter()
                        .any(|a| matches!(a, ExWriteQuit::Quit { .. }))
                    {
                        self.set_status(format!("Saved {} buffer(s)", saved));
                    }
                }
                ExWriteQuit::WriteIfModified { all: false } => {
                    if self.active_buffer().modified {
                        self.save_current_buffer();
                    }
                }
                ExWriteQuit::WriteIfModified { all: true } => {
                    let (_saved, errors) = self.save_all_modified_buffers();
                    if !errors.is_empty() {
                        self.set_status(format!("Save errors: {}", errors.join(", ")));
                        return true;
                    }
                }
                ExWriteQuit::Quit { all, force } => {
                    if *all {
                        if !force && self.any_buffer_modified() {
                            self.set_status("No write since last change (add ! to override)");
                            return true;
                        }
                        self.on_quit();
                        self.running = false;
                    } else {
                        // :q without ! — close current window if multiple exist
                        if !force && self.active_buffer().modified {
                            self.set_status("No write since last change (add ! to override)");
                            return true;
                        }
                        if self.window_mgr.window_count() > 1 {
                            // Close focused window, don't exit the editor
                            self.dispatch_builtin("close-window");
                        } else {
                            self.on_quit();
                            self.running = false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Shared handler for `:<cmd> <path>` style commands backed by a
    /// `Result<usize, String>`-returning operation. Extracts the path
    /// argument, surfaces usage on empty input, and formats a uniform
    /// success/error status message (e.g. "Saved 42 entries to foo.json").
    fn dispatch_path_op(
        &mut self,
        args: Option<&str>,
        cmd: &str,
        op: impl FnOnce(&mut Editor, &Path) -> Result<usize, String>,
        verb: &str,
        preposition: &str,
    ) {
        let path_str = args.unwrap_or("").trim();
        if path_str.is_empty() {
            self.set_status(format!("Usage: :{} <path>", cmd));
            return;
        }
        let path = Path::new(path_str);
        match op(self, path) {
            Ok(n) => self.set_status(format!(
                "{} {} entries {} {}",
                verb,
                n,
                preposition,
                path.display()
            )),
            Err(e) => self.set_status(e),
        }
    }
}

/// Whether `topic` is one plain file name, safe to join to the help directory.
pub(super) fn is_topic_name(topic: &str) -> bool {
    is_topic_name_on(topic, cfg!(windows))
}

/// [`is_topic_name`] under Windows' file name rules or the others'.
///
/// A `:` is an ordinary character, as in the KB id `concept:x`, except where a
/// file name cannot hold one (Windows, where it names an NTFS stream). A
/// leading drive spec is refused everywhere: on Windows `join` with `C:x`
/// discards the base.
pub(super) fn is_topic_name_on(topic: &str, windows: bool) -> bool {
    let drive = matches!(topic.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
    let mut parts = std::path::Path::new(topic).components();
    let one_name = matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(name)), None) if name == topic
    );
    one_name
        && !drive
        && !(windows && topic.contains(':'))
        && !topic.contains(['/', '\\', '\0'])
        && !topic.contains("..")
        && !topic.starts_with('.')
}

/// The ex `:rename` and `:copy` effects, split out of `execute_command`
/// (#969 added their write refusals, which the per-function ratchet counts).
impl Editor {
    /// `:rename <new-path>`: move the active buffer's file. An AI-originated
    /// rename is a write at both ends, so both are refused like a save (#969).
    fn ex_rename(&mut self, args: Option<&str>) {
        let Some(new_path) = args.map(str::trim).filter(|s| !s.is_empty()) else {
            self.set_status("Usage: :rename <new-path>");
            return;
        };
        let idx = self.active_buffer_idx();
        let Some(old_path) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) else {
            self.set_status("Buffer has no file path");
            return;
        };
        let new = std::path::PathBuf::from(new_path);
        if let Err(e) = self
            .refuse_untrusted_write(&old_path, super::WriteOrigin::Command)
            .and_then(|()| self.refuse_untrusted_write(&new, super::WriteOrigin::Command))
        {
            self.set_status(e);
            return;
        }
        match std::fs::rename(&old_path, &new) {
            Ok(()) => {
                self.buffers[idx].set_file_path(new.clone());
                self.buffers[idx].name = new
                    .file_name()
                    .map_or(new_path.to_string(), |n| n.to_string_lossy().to_string());
                self.redetect_language_for(idx);
                self.set_status(format!(
                    "Renamed: {} → {}",
                    old_path.display(),
                    new.display()
                ));
            }
            Err(e) => self.set_status(format!("Rename failed: {}", e)),
        }
    }

    /// `:help-edit <topic>`: open `~/.config/mae/help/<topic>.org`, creating
    /// it first. That creation is a config write, refused to an agent.
    fn ex_help_edit(&mut self, args: Option<&str>) {
        let topic = args
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("scratch");
        // Refused: a topic that could reach a file outside the help directory,
        // one this command must not create or replace.
        if !is_topic_name(topic) {
            self.set_status(format!("help-edit: '{topic}' is not a topic name"));
            return;
        }
        let help_dir = crate::workspace_trust::user_config_dir()
            .unwrap_or_else(|| std::path::PathBuf::from(".config/mae"))
            .join("help");
        let file_path = help_dir.join(format!("{}.org", topic));
        if !file_path.exists() {
            if let Err(e) = self.refuse_untrusted_write(&file_path, super::WriteOrigin::Command) {
                self.set_status(e);
                return;
            }
            let _ = std::fs::create_dir_all(&help_dir);
            let template =
                format!(":ID: {topic}\n:END:\n#+title: {topic}\n\nWrite your help content here.\n");
            // create_new: never replace a file that appeared since the check.
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file_path)
            {
                use std::io::Write as _;
                let _ = f.write_all(template.as_bytes());
            }
        }
        self.open_file(file_path.display().to_string());
    }

    /// `:copy <new-path>`: copy the active buffer's file and open the copy.
    /// Only the target is written, so only it is refused (#969).
    fn ex_copy(&mut self, args: Option<&str>) {
        let Some(new_path) = args.map(str::trim).filter(|s| !s.is_empty()) else {
            self.set_status("Usage: :copy <new-path>");
            return;
        };
        let idx = self.active_buffer_idx();
        let Some(old_path) = self.buffers[idx].file_path().map(|p| p.to_path_buf()) else {
            self.set_status("Buffer has no file path");
            return;
        };
        let new = std::path::PathBuf::from(new_path);
        if let Err(e) = self.refuse_untrusted_write(&new, super::WriteOrigin::Command) {
            self.set_status(e);
            return;
        }
        match std::fs::copy(&old_path, &new) {
            Ok(_) => {
                self.open_file(new.display().to_string());
                self.set_status(format!(
                    "Copied: {} → {}",
                    old_path.display(),
                    new.display()
                ));
            }
            Err(e) => self.set_status(format!("Copy failed: {}", e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- ADVERSARIAL: the tool path must not reach the raw-line forms --------
    //
    // Each of these pairs the ATTACK with the same input on the human path, so
    // a passing test cannot mean "the feature is simply broken everywhere".

    /// `:!cmd` shells out. `dispatch_ex_command` is what MCP tool dispatch
    /// calls, and it must not be able to get there -- not "must be denied",
    /// must not be able to REACH it.
    #[test]
    fn tool_dispatch_cannot_reach_the_shell_escape() {
        let mut editor = Editor::new();
        // Per-test filename: the suite runs in parallel and a shared path
        // would make this test's oracle depend on another test's timing.
        let marker = std::env::temp_dir().join(format!(
            "mae-shell-escape-must-not-run-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&marker);
        let line = format!("!touch {}", marker.display());

        // The guard itself holds on every platform: a `!` line is not a
        // command name, so tool dispatch must not accept it at all.
        assert!(
            !editor.dispatch_ex_command(&line, None),
            "a `!` line is not a command name and must not dispatch"
        );
        assert!(
            !marker.exists(),
            "the tool path SHELLED OUT -- this is the bypass, not a nicety"
        );

        // The falsification half is Unix-only: `:!` runs `sh -c`, and Windows
        // has neither `sh` nor `touch`, so on Windows the marker cannot appear
        // for either path and asserting it would fail for a reason that has
        // nothing to do with the guard (principle #13 -- a check that can only
        // pass on one developer's platform is not a check).
        #[cfg(unix)]
        {
            editor.execute_command(&line);
            assert!(
                marker.exists(),
                "the typed `:!` line must still work; otherwise the guard above is vacuous"
            );
        }
        let _ = std::fs::remove_file(&marker);
    }

    /// The other raw-line form, and the one an agent most plainly controls:
    /// the `command` field is a free string, so it can be handed a substitute
    /// instead of a command name.
    ///
    /// This is the test that fails if anyone "simplifies" the tool path by
    /// reconstructing a line and re-entering `execute_command` -- the shape
    /// that looks harmless and reopens every line form at once.
    #[test]
    fn tool_dispatch_cannot_reach_a_substitute() {
        let mut editor = Editor::new();
        let idx = editor.active_buffer_idx();
        editor.buffers[idx].replace_contents("keep-me");

        assert!(
            !editor.dispatch_ex_command("%s/keep-me/clobbered/", None),
            "a substitute is not a command name and must not dispatch"
        );
        assert_eq!(
            editor.buffers[idx].text().trim(),
            "keep-me",
            "the tool path ran a SUBSTITUTE -- the raw-line forms are reachable"
        );

        // Falsification half: the typed form still substitutes, so a pass
        // above cannot mean the feature is simply broken.
        editor.execute_command("%s/keep-me/clobbered/");
        assert!(
            editor.buffers[idx].text().contains("clobbered"),
            "the typed substitute must still work; otherwise the guard is vacuous"
        );
    }

    /// The point of the whole change: a command that takes an argument gets
    /// it, instead of the argument being dropped and the no-arg form running.
    #[test]
    fn tool_dispatch_delivers_an_argument_to_the_command() {
        let mut editor = Editor::new();

        assert!(
            editor.dispatch_ex_command("kb-detach", Some("no-such-kb-anywhere")),
            "an arg-carrying command must be handled"
        );
        assert!(
            editor.mini_dialog.is_none() && editor.mode != crate::Mode::Command,
            "it must ACT on the argument, not fall back to prompting for one"
        );
        assert!(
            !editor.status_msg.is_empty(),
            "and it must say what happened"
        );
    }

    #[test]
    fn debug_start_command_without_args_shows_usage() {
        let mut editor = Editor::new();
        editor.execute_command("debug-start");
        assert!(editor.status_msg.to_lowercase().contains("usage"));
        assert!(editor.dap.pending_intents.is_empty());
    }

    #[test]
    fn debug_start_command_queues_intent() {
        let mut editor = Editor::new();
        editor.execute_command("debug-start lldb /bin/ls");
        assert_eq!(editor.dap.pending_intents.len(), 1);
    }

    #[test]
    fn debug_start_command_unknown_adapter_sets_status() {
        let mut editor = Editor::new();
        editor.execute_command("debug-start bogus /bin/ls");
        assert!(editor.status_msg.contains("Unknown adapter"));
        assert!(editor.dap.pending_intents.is_empty());
    }

    #[test]
    fn ai_save_without_args_shows_usage() {
        let mut editor = Editor::new();
        editor.execute_command("ai-save");
        assert!(editor.status_msg.to_lowercase().contains("usage"));
    }

    #[test]
    fn ai_save_without_conversation_sets_error() {
        let mut editor = Editor::new();
        let tmp = tempfile::NamedTempFile::new().unwrap();
        editor.execute_command(&format!("ai-save {}", tmp.path().display()));
        assert!(editor.status_msg.contains("No conversation"));
    }

    #[test]
    fn ai_load_without_args_shows_usage() {
        let mut editor = Editor::new();
        editor.execute_command("ai-load");
        assert!(editor.status_msg.to_lowercase().contains("usage"));
    }

    #[test]
    fn ai_save_and_load_round_trip_via_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("conv.json");

        let mut editor = Editor::new();
        editor.open_conversation_buffer();
        editor.conversation_mut().unwrap().push_user("round-trip");

        editor.execute_command(&format!("ai-save {}", path.display()));
        assert!(editor.status_msg.contains("Saved 1 entries"));
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("round-trip"));

        // Mutate, then reload: load must replace, not merge.
        editor
            .conversation_mut()
            .unwrap()
            .push_user("to-be-replaced");
        assert_eq!(editor.conversation().unwrap().entries.len(), 2);

        editor.execute_command(&format!("ai-load {}", path.display()));
        assert!(editor.status_msg.contains("Loaded 1 entries"));
        assert_eq!(editor.conversation().unwrap().entries.len(), 1);
    }

    #[test]
    fn kb_ingest_expands_tilde_in_directory_arg() {
        // Regression: `:kb-ingest ~/Notes` must expand `~` to $HOME before
        // reading the directory. Before the fix the handler passed the raw
        // "~/Notes" string straight to ingest_org_dir, which then read a
        // *literal* `~/Notes` directory (never exists) and silently reported
        // "indexed 0" — exactly what bit the RoamNotes dogfood re-ingest.
        let home = tempfile::tempdir().unwrap();
        let notes = home.path().join("RoamNotesFixture");
        std::fs::create_dir_all(&notes).unwrap();
        // Org-roam header shape: an :ID: inside a top-level PROPERTIES drawer.
        std::fs::write(
            notes.join("note.org"),
            ":PROPERTIES:\n:ID: 11111111-2222-3333-4444-555555555555\n:END:\n#+title: Tilde Fixture\n* Heading\nbody\n",
        )
        .unwrap();

        let orig_home = std::env::var_os("HOME");
        // Was unlocked: this rewrites process-global HOME while every other
        // test in the binary runs, several of which resolve config/data dirs
        // from it. See `mae_effect_sandbox::lock_env`.
        let _env = mae_effect_sandbox::lock_env();
        std::env::set_var("HOME", home.path());

        let mut editor = Editor::new();
        editor.execute_command("kb-ingest ~/RoamNotesFixture");
        let tilde_status = editor.status_msg.clone();

        // Restore env before asserting so a panicking assert can't leak HOME
        // into sibling tests (env is process-global).
        match orig_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }

        assert!(
            tilde_status.contains("indexed 1"),
            "tilde path must resolve to $HOME and index the fixture note, got: {tilde_status}"
        );
    }

    #[test]
    fn kb_ingest_persists_to_durable_store() {
        // Regression: `:kb-ingest` must write nodes THROUGH to the durable store,
        // not just the in-memory mirror. Before the fix the ingested nodes lived
        // only in `kb.primary`; on a daemon-less primary nothing snapshots that to
        // disk, so the import silently vanished on the next launch (`load_all`
        // reads the durable store, which never saw them). The oracle here is the
        // DURABLE store read — an in-memory-only assert would pass on the bug.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("note.org"),
            ":PROPERTIES:\n:ID: aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee\n:END:\n#+title: Durable Note\n* H\nbody\n",
        )
        .unwrap();

        let mut editor = Editor::new();
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store.seed_type_system().unwrap();
        editor.kb.store = Some(std::sync::Arc::new(store));
        assert!(
            !editor.kb.daemon_hosts_primary(),
            "test assumes daemon-less primary"
        );

        editor.execute_command(&format!("kb-ingest {}", dir.path().display()));

        // In-memory mirror has it (immediate queryability)...
        assert!(
            editor
                .kb
                .primary
                .get("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
                .is_some(),
            "ingested node must be in the in-memory mirror"
        );
        // ...AND the durable store has it — the real regression oracle.
        let durable = editor
            .kb
            .store
            .as_ref()
            .unwrap()
            .get_node("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
            .unwrap();
        assert!(
            durable.is_some(),
            "ingested node must be written THROUGH to the durable store (survives restart)"
        );
        assert_eq!(durable.unwrap().title, "Durable Note");
        assert!(
            editor.status_msg.contains("persisted 1"),
            "status must report the durable write, got: {}",
            editor.status_msg
        );
    }

    #[test]
    fn read_command_shell_inserts_output() {
        let mut editor = Editor::new();
        // Put some content in the buffer so cursor is on a real line
        editor.active_buffer_mut().insert_text_at(0, "first line\n");
        editor.execute_command("read !echo hello");
        let content = editor.active_buffer().rope().to_string();
        assert!(content.contains("hello"), "content was: {}", content);
        assert!(editor.status_msg.contains("1 lines inserted"));
    }

    #[test]
    fn read_command_file_inserts_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.txt");
        std::fs::write(&path, "file content\n").unwrap();
        let mut editor = Editor::new();
        editor.execute_command(&format!("read {}", path.display()));
        let content = editor.active_buffer().rope().to_string();
        assert!(content.contains("file content"), "content was: {}", content);
    }

    #[test]
    fn read_command_no_args_shows_usage() {
        let mut editor = Editor::new();
        editor.execute_command("read");
        assert!(
            editor.status_msg.to_lowercase().contains("usage"),
            "status was: {}",
            editor.status_msg
        );
    }

    #[test]
    fn r_alias_works() {
        let mut editor = Editor::new();
        editor.execute_command("r !echo test");
        let content = editor.active_buffer().rope().to_string();
        assert!(content.contains("test"), "content was: {}", content);
    }
}
