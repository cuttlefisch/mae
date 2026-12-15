use std::collections::HashMap;

/// Metadata for an editor command.
///
/// Commands are the shared API between human keybindings, Scheme extensions,
/// and the AI agent. Every command registered here is automatically
/// discoverable by all three.
///
/// Emacs lesson: don't hardcode 26 interactive codes in C (callint.c).
/// Use a registry so packages can define custom commands.
#[derive(Clone, Debug)]
pub struct Command {
    pub name: String,
    pub doc: String,
    pub source: CommandSource,
}

impl Command {
    /// Compact label for which-key popups. Strips the trailing `(...)`
    /// key hint since the key is already displayed in the popup entry itself.
    /// Full `doc` is preserved for KB buffers and `describe-command`.
    pub fn which_key_label(&self) -> &str {
        if self.doc.ends_with(')') {
            if let Some(i) = self.doc.rfind(" (") {
                return &self.doc[..i];
            }
        }
        &self.doc
    }
}

/// Where a command's implementation lives.
#[derive(Clone, Debug, PartialEq)]
pub enum CommandSource {
    /// Implemented in Rust — the binary dispatches these directly.
    Builtin,
    /// Implemented in Scheme — the runtime calls the named Scheme function.
    Scheme(String),
    /// Lazily loaded from a Scheme feature — `require` is called on first use.
    Autoload { feature: String },
}

/// Registry of all known commands.
///
/// This is metadata only — it tracks what commands exist, their docs, and
/// whether they're built-in or Scheme-defined. Actual dispatch happens in
/// the binary, which has access to both the Editor and SchemeRuntime.
pub struct CommandRegistry {
    commands: HashMap<String, Command>,
}

impl Default for CommandRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRegistry {
    pub fn new() -> Self {
        CommandRegistry {
            commands: HashMap::new(),
        }
    }

    /// Register a built-in (Rust) command.
    pub fn register_builtin(&mut self, name: impl Into<String>, doc: impl Into<String>) {
        let name = name.into();
        self.commands.insert(
            name.clone(),
            Command {
                name,
                doc: doc.into(),
                source: CommandSource::Builtin,
            },
        );
    }

    /// Register a Scheme-defined command.
    /// Logs a warning if overwriting an existing command.
    /// Returns true if it overwrote a builtin (for the caller to surface).
    pub fn register_scheme(
        &mut self,
        name: impl Into<String>,
        doc: impl Into<String>,
        scheme_fn: impl Into<String>,
    ) -> bool {
        let name = name.into();
        let overwrote_builtin = if let Some(existing) = self.commands.get(&name) {
            match &existing.source {
                CommandSource::Builtin => {
                    tracing::debug!(command = %name, "module overrides builtin command with Scheme function");
                    true
                }
                _ => {
                    tracing::info!(command = %name, "command overwritten by Scheme");
                    false
                }
            }
        } else {
            false
        };
        self.commands.insert(
            name.clone(),
            Command {
                name,
                doc: doc.into(),
                source: CommandSource::Scheme(scheme_fn.into()),
            },
        );

        overwrote_builtin
    }

    /// Register a command that will `(require FEATURE)` on first invocation.
    /// Logs a warning if overwriting an existing command.
    pub fn register_autoload(
        &mut self,
        name: impl Into<String>,
        doc: impl Into<String>,
        feature: impl Into<String>,
    ) {
        let name = name.into();
        if let Some(existing) = self.commands.get(&name) {
            if existing.source != CommandSource::Builtin {
                eprintln!("[warn] Command '{}' already registered (overwriting)", name);
            }
        }
        self.commands.insert(
            name.clone(),
            Command {
                name,
                doc: doc.into(),
                source: CommandSource::Autoload {
                    feature: feature.into(),
                },
            },
        );
    }

    /// Unregister a command by name (for module unload). Returns true if found.
    pub fn unregister(&mut self, name: &str) -> bool {
        self.commands.remove(name).is_some()
    }

    /// Look up a command by name.
    pub fn get(&self, name: &str) -> Option<&Command> {
        self.commands.get(name)
    }

    /// Check if a command exists.
    pub fn contains(&self, name: &str) -> bool {
        self.commands.contains_key(name)
    }

    /// List all command names (sorted, for display/completion).
    pub fn list_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.commands.keys().map(|s| s.as_str()).collect();
        names.sort();
        names
    }

    /// Return all commands (sorted by name), for tool schema generation.
    pub fn list_commands(&self) -> Vec<&Command> {
        let mut cmds: Vec<&Command> = self.commands.values().collect();
        cmds.sort_by_key(|c| &c.name);
        cmds
    }

    /// Number of registered commands.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Create a registry pre-populated with all built-in commands.
    pub fn with_builtins() -> Self {
        let mut reg = Self::new();

        // Movement
        reg.register_builtin("move-up", "Move cursor up one line");
        reg.register_builtin("move-down", "Move cursor down one line");
        reg.register_builtin("move-left", "Move cursor left one character");
        reg.register_builtin("move-right", "Move cursor right one character");
        reg.register_builtin("move-to-line-start", "Move cursor to start of line");
        reg.register_builtin("move-to-line-end", "Move cursor to end of line");
        reg.register_builtin(
            "move-display-down",
            "Move cursor down one display line (gj)",
        );
        reg.register_builtin("move-display-up", "Move cursor up one display line (gk)");
        reg.register_builtin(
            "move-display-line-start",
            "Move to start of display line (g0)",
        );
        reg.register_builtin("move-display-line-end", "Move to end of display line (g$)");
        reg.register_builtin("move-to-first-line", "Move cursor to first line");
        reg.register_builtin("move-to-last-line", "Move cursor to last line");
        reg.register_builtin(
            "goto-line",
            "Move cursor to line N, 1-based (:goto-line N; past the end goes to the last line)",
        );
        reg.register_builtin("move-word-forward", "Move to start of next word (w)");
        reg.register_builtin("move-word-backward", "Move to start of previous word (b)");
        reg.register_builtin("move-word-end", "Move to end of word (e)");
        reg.register_builtin("move-big-word-forward", "Move to start of next WORD (W)");
        reg.register_builtin(
            "move-big-word-backward",
            "Move to start of previous WORD (B)",
        );
        reg.register_builtin("move-big-word-end", "Move to end of WORD (E)");
        reg.register_builtin(
            "move-word-end-backward",
            "Move to end of previous word (ge)",
        );
        reg.register_builtin(
            "move-big-word-end-backward",
            "Move to end of previous WORD (gE)",
        );
        reg.register_builtin(
            "move-to-first-non-blank",
            "Move to first non-blank char of line (^)",
        );
        reg.register_builtin(
            "move-line-next-non-blank",
            "Move to first non-blank of next line (+)",
        );
        reg.register_builtin(
            "move-line-prev-non-blank",
            "Move to first non-blank of previous line (-)",
        );
        reg.register_builtin("move-matching-bracket", "Jump to matching bracket (%)");
        reg.register_builtin("move-paragraph-forward", "Move to next paragraph (})");
        reg.register_builtin("move-paragraph-backward", "Move to previous paragraph ({)");
        reg.register_builtin("find-char-forward-await", "Find char forward on line (f)");
        reg.register_builtin("find-char-backward-await", "Find char backward on line (F)");
        reg.register_builtin("till-char-forward-await", "Till char forward on line (t)");
        reg.register_builtin("till-char-backward-await", "Till char backward on line (T)");

        // Scroll commands
        reg.register_builtin("scroll-half-up", "Scroll half page up (C-u)");
        reg.register_builtin("scroll-half-down", "Scroll half page down (C-d)");
        reg.register_builtin("scroll-page-up", "Scroll full page up (C-b)");
        reg.register_builtin("scroll-page-down", "Scroll full page down (C-f)");
        reg.register_builtin("scroll-center", "Center cursor line on screen (zz)");
        reg.register_builtin("scroll-top", "Scroll cursor line to top (zt)");
        reg.register_builtin("scroll-bottom", "Scroll cursor line to bottom (zb)");
        reg.register_builtin("scroll-down-line", "Scroll one line down (C-e)");
        reg.register_builtin("scroll-up-line", "Scroll one line up (C-y)");

        // Screen-relative cursor
        reg.register_builtin("move-screen-top", "Move cursor to top visible line (H)");
        reg.register_builtin(
            "move-screen-middle",
            "Move cursor to middle visible line (M)",
        );
        reg.register_builtin(
            "move-screen-bottom",
            "Move cursor to bottom visible line (L)",
        );

        // Editing
        reg.register_builtin("delete-char-forward", "Delete character under cursor");
        reg.register_builtin("delete-char-backward", "Delete character before cursor");
        reg.register_builtin("delete-line", "Delete current line");
        reg.register_builtin("delete-word-forward", "Delete to next word start (dw)");
        reg.register_builtin("delete-to-line-end", "Delete to end of line (d$)");
        reg.register_builtin("delete-to-line-start", "Delete to start of line (d0)");
        reg.register_builtin(
            "open-line-below",
            "Open new line below and enter insert mode",
        );
        reg.register_builtin(
            "open-line-above",
            "Open new line above and enter insert mode",
        );
        // Change operators
        reg.register_builtin("change-line", "Change entire line (cc)");
        reg.register_builtin("change-word-forward", "Change to next word (cw)");
        reg.register_builtin("change-to-line-end", "Change to end of line (C/c$)");
        reg.register_builtin("change-to-line-start", "Change to start of line (c0)");
        // Replace
        reg.register_builtin("replace-char-await", "Replace char under cursor (r)");
        // Substitute
        reg.register_builtin("substitute-char", "Substitute char under cursor (s)");
        reg.register_builtin("substitute-line", "Substitute entire line (S)");
        // Re-enter insert at last position
        reg.register_builtin("reinsert-at-last-position", "Insert at last edit position");
        // Jump list (Practical Vim ch. 9)
        reg.register_builtin(
            "jump-backward",
            "Navigate backward through the jump list (Ctrl-o)",
        );
        reg.register_builtin(
            "jump-forward",
            "Navigate forward through the jump list (Ctrl-i)",
        );
        // Change list (Practical Vim ch. 9)
        reg.register_builtin(
            "change-backward",
            "Navigate backward through the change list (g;)",
        );
        reg.register_builtin(
            "change-forward",
            "Navigate forward through the change list (g,)",
        );
        reg.register_builtin("show-changes-buffer", "Show change list");
        reg.register_builtin(
            "goto-file-under-cursor",
            "Open the filename under the cursor (gf)",
        );
        // Marks
        reg.register_builtin("set-mark-await", "Set mark at next-typed letter (m)");
        reg.register_builtin("jump-mark-await", "Jump to mark at next-typed letter (')");
        // Macros
        reg.register_builtin(
            "start-recording-await",
            "Start recording macro to next-typed register (q)",
        );
        reg.register_builtin(
            "replay-macro-await",
            "Replay macro from next-typed register (@)",
        );
        reg.register_builtin("replay-last-macro", "Replay the last-used macro (@@)");
        // Join, indent, dedent
        reg.register_builtin("join-lines", "Join current line with next line (J)");
        reg.register_builtin("indent-line", "Indent current line by 4 spaces (>>)");
        reg.register_builtin("dedent-line", "Dedent current line by up to 4 spaces (<<)");
        reg.register_builtin(
            "fill-paragraph",
            "Hard-wrap current paragraph at fill-column (M-q)",
        );
        // Case change
        reg.register_builtin("toggle-case", "Toggle case of char under cursor (~)");
        reg.register_builtin("uppercase-line", "Uppercase current line (gUU)");
        reg.register_builtin("lowercase-line", "Lowercase current line (guu)");
        // Alternate file
        reg.register_builtin(
            "alternate-file",
            "Switch to alternate (previous) buffer (C-^)",
        );
        // Shell escape
        reg.register_builtin("shell-command", "Run a shell command (:!cmd)");
        // Dot repeat
        reg.register_builtin("dot-repeat", "Repeat last edit (.)");
        // Yank/Paste
        reg.register_builtin("yank-line", "Yank current line (yy)");
        reg.register_builtin("yank-word-forward", "Yank to next word start (yw)");
        reg.register_builtin("yank-to-line-end", "Yank to end of line (y$)");
        reg.register_builtin("yank-to-line-start", "Yank to start of line (y0)");
        reg.register_builtin("paste-after", "Paste after cursor (p)");
        reg.register_builtin("paste-before", "Paste before cursor (P)");

        // Operator-pending mode
        reg.register_builtin(
            "operator-delete",
            "Enter operator-pending mode for delete (d + motion)",
        );
        reg.register_builtin(
            "operator-change",
            "Enter operator-pending mode for change (c + motion)",
        );
        reg.register_builtin(
            "operator-yank",
            "Enter operator-pending mode for yank (y + motion)",
        );
        reg.register_builtin(
            "operator-surround",
            "Surround motion range with delimiter (ys + motion + char)",
        );

        // Undo/Redo
        reg.register_builtin("undo", "Undo last edit");
        reg.register_builtin("redo", "Redo last undone edit");

        // Mode changes
        reg.register_builtin("enter-insert-mode", "Enter insert mode");
        reg.register_builtin("enter-insert-mode-after", "Enter insert mode after cursor");
        reg.register_builtin("enter-insert-mode-eol", "Enter insert mode at end of line");
        reg.register_builtin(
            "enter-insert-mode-bol",
            "Enter insert mode at first non-blank (I)",
        );
        reg.register_builtin("enter-normal-mode", "Return to normal mode");
        reg.register_builtin("enter-command-mode", "Enter command-line mode");

        // File operations
        reg.register_builtin("save", "Save current buffer");
        reg.register_builtin("quit", "Quit editor");
        reg.register_builtin("force-quit", "Quit without saving");
        reg.register_builtin("save-and-quit", "Save and quit");
        reg.register_builtin("save-all-and-quit", "Save all buffers and quit (SPC q S)");
        reg.register_builtin("copy-this-file", "Copy current file to new path (SPC f C)");
        reg.register_builtin("file-info", "Show file info in status bar (Ctrl-G)");

        // Window management
        reg.register_builtin("split-vertical", "Split window vertically (left/right)");
        reg.register_builtin("split-horizontal", "Split window horizontally (top/bottom)");
        reg.register_builtin("close-window", "Close current window");
        reg.register_builtin("focus-left", "Focus window to the left");
        reg.register_builtin("focus-right", "Focus window to the right");
        reg.register_builtin("focus-up", "Focus window above");
        reg.register_builtin("focus-down", "Focus window below");
        reg.register_builtin("window-grow", "Increase window size (SPC w +)");
        reg.register_builtin("window-shrink", "Decrease window size (SPC w -)");
        reg.register_builtin("window-grow-width", "Increase window width (SPC w >)");
        reg.register_builtin("window-shrink-width", "Decrease window width (SPC w <)");
        reg.register_builtin("window-grow-height", "Increase window height (SPC w +)");
        reg.register_builtin("window-shrink-height", "Decrease window height (SPC w -)");
        reg.register_builtin("window-balance", "Balance all window sizes (SPC w =)");
        reg.register_builtin("window-maximize", "Maximize current window (SPC w m)");
        reg.register_builtin("window-move-left", "Move window left (SPC w H)");
        reg.register_builtin("window-move-right", "Move window right (SPC w L)");
        reg.register_builtin("window-move-up", "Move window up (SPC w K)");
        reg.register_builtin("window-move-down", "Move window down (SPC w J)");
        reg.register_builtin("focus-next-window", "Cycle focus to next window (SPC w w)");

        // Diagnostics
        reg.register_builtin("view-messages", "Show *Messages* log buffer");
        // ADR-024 notification / attention bus.
        reg.register_builtin(
            "notifications-open",
            "Open the *Notifications* attention buffer",
        );
        reg.register_builtin(
            "notify-run-action",
            "Run the action under the cursor in *Notifications* (Enter)",
        );
        reg.register_builtin(
            "notify-dismiss",
            "Dismiss the notification under the cursor (d)",
        );
        reg.register_builtin(
            "notify-toggle-fold",
            "Fold/unfold the notification category under the cursor (Tab)",
        );

        // Dashboard / scratch
        reg.register_builtin("dashboard", "Show the startup dashboard");
        reg.register_builtin("toggle-scratch-buffer", "Toggle the scratch buffer (SPC x)");

        // Leader key placeholder commands
        reg.register_builtin("command-palette", "Search and run any command");
        reg.register_builtin("kill-buffer", "Close current buffer");
        reg.register_builtin("next-buffer", "Cycle to next buffer");
        reg.register_builtin("prev-buffer", "Cycle to previous buffer");
        reg.register_builtin("find-file", "Open a file");
        reg.register_builtin("file-browser", "Open directory browser");
        reg.register_builtin("file-tree-toggle", "Toggle file tree sidebar (SPC f t)");
        reg.register_builtin("file-tree-up", "Move file tree selection up");
        reg.register_builtin("file-tree-down", "Move file tree selection down");
        reg.register_builtin("file-tree-open", "Open selected file from tree");
        reg.register_builtin("file-tree-expand", "Expand/collapse directory in tree");
        reg.register_builtin("file-tree-refresh", "Refresh file tree");
        reg.register_builtin("file-tree-first", "Move to first entry in file tree (gg)");
        reg.register_builtin("file-tree-last", "Move to last entry in file tree (G)");
        reg.register_builtin(
            "file-tree-close-parent",
            "Collapse parent directory in file tree (x)",
        );
        reg.register_builtin(
            "file-tree-cd",
            "Change file tree root to selected directory (C)",
        );
        reg.register_builtin(
            "file-tree-parent",
            "Move file tree root up one directory (u)",
        );
        reg.register_builtin(
            "file-tree-delete",
            "Delete selected file/dir in tree (d, confirm y/n)",
        );
        reg.register_builtin("file-tree-rename", "Rename selected file/dir in tree (r)");
        reg.register_builtin(
            "file-tree-create",
            "Create new file/dir in tree (a, trailing / = dir)",
        );
        reg.register_builtin(
            "file-tree-open-vsplit",
            "Open file from tree in vertical split (s)",
        );
        reg.register_builtin(
            "file-tree-open-hsplit",
            "Open file from tree in horizontal split (i)",
        );
        reg.register_builtin(
            "file-tree-scroll-down",
            "Scroll file tree down one line (C-e)",
        );
        reg.register_builtin("file-tree-scroll-up", "Scroll file tree up one line (C-y)");
        reg.register_builtin(
            "file-tree-half-page-down",
            "Scroll file tree half page down (C-d)",
        );
        reg.register_builtin(
            "file-tree-half-page-up",
            "Scroll file tree half page up (C-u)",
        );
        reg.register_builtin(
            "file-tree-global-cycle",
            "Cycle file tree fold state: close all / expand all / default (S-Tab)",
        );
        reg.register_builtin(
            "delete-this-file",
            "Delete current buffer's file (SPC f D, confirm y/n)",
        );
        reg.register_builtin("recent-files", "Open recent file");
        reg.register_builtin("switch-buffer", "Switch to another buffer");
        reg.register_builtin("new-buffer", "Create a new empty scratch buffer");
        reg.register_builtin("force-kill-buffer", "Close current buffer without saving");
        reg.register_builtin(
            "ai-prompt",
            "AI Agent (SPC a p) — mae-agent shell by default; built-in chat if ai_chat_enabled",
        );
        reg.register_builtin(
            "ai-chat",
            "AI Agent (SPC a p) — mae-agent shell by default; built-in chat if ai_chat_enabled",
        );
        reg.register_builtin("ai-cancel", "Cancel current AI operation");
        reg.register_builtin("ai-accept", "Accept proposed AI changes");
        reg.register_builtin("ai-reject", "Reject proposed AI changes");
        reg.register_builtin("ai-ping", "Test AI API connectivity (SPC a n)");
        reg.register_builtin("verify", "Spawn verifier sub-agent to run tests (SPC a v)");
        reg.register_builtin(
            "ai-set-mode",
            "Switch the AI operating mode (standard, plan, auto-accept)",
        );
        reg.register_builtin(
            "ai-set-profile",
            "Switch the active AI prompt profile (pair-programmer, explorer, planner, reviewer)",
        );
        reg.register_builtin("describe-key", "Show what a key does");
        reg.register_builtin("describe-command", "Show command documentation");
        reg.register_builtin("show-registers", "Show named registers");
        reg.register_builtin("prompt-register", "Select a register");
        reg.register_builtin("paste-from-yank", "Paste from yank register (\"0p)");

        // Surrounds (vim-surround ports)
        reg.register_builtin(
            "delete-surround-await",
            "Delete surrounding delimiter (ds<char>)",
        );
        reg.register_builtin(
            "change-surround-await",
            "Change surrounding delimiter (cs<from><to>)",
        );
        reg.register_builtin(
            "surround-line-await",
            "Surround current line with char (yss<char>)",
        );
        reg.register_builtin(
            "surround-visual-await",
            "Surround visual selection with char (S<char>)",
        );
        reg.register_builtin("set-theme", "Set editor color theme");
        reg.register_builtin("cycle-theme", "Cycle to next color theme");
        reg.register_builtin("set-splash-art", "Choose splash screen art style");

        // Scheme REPL (lisp machine primitives)
        reg.register_builtin("eval-line", "Evaluate current line as Scheme (SPC e l)");
        reg.register_builtin(
            "eval-region",
            "Evaluate visual selection as Scheme (SPC e r)",
        );
        reg.register_builtin("eval-buffer", "Evaluate entire buffer as Scheme (SPC e b)");
        reg.register_builtin("open-scheme-repl", "Open *Scheme* REPL buffer (SPC e o)");

        // Repeat find (;/,)
        reg.register_builtin("repeat-find", "Repeat last f/F/t/T in same direction (;)");
        reg.register_builtin(
            "repeat-find-reverse",
            "Repeat last f/F/t/T in opposite direction (,)",
        );

        // Visual mode
        reg.register_builtin("enter-visual-char", "Enter charwise visual mode (v)");
        reg.register_builtin("enter-visual-line", "Enter linewise visual mode (V)");
        reg.register_builtin("visual-delete", "Delete visual selection (d)");
        reg.register_builtin("visual-yank", "Yank visual selection (y)");
        reg.register_builtin("visual-change", "Change visual selection (c)");
        reg.register_builtin("visual-indent", "Indent visual selection by 4 spaces (>)");
        reg.register_builtin(
            "visual-dedent",
            "Dedent visual selection by up to 4 spaces (<)",
        );
        reg.register_builtin("visual-join", "Join lines in visual selection (J)");
        reg.register_builtin(
            "visual-paste",
            "Replace visual selection with register contents (p/P)",
        );
        reg.register_builtin(
            "visual-swap-ends",
            "Swap cursor and anchor in visual mode (o)",
        );
        reg.register_builtin("visual-uppercase", "Uppercase visual selection (U)");
        reg.register_builtin("visual-lowercase", "Lowercase visual selection (u)");
        reg.register_builtin("reselect-visual", "Reselect last visual selection (gv)");
        reg.register_builtin("enter-visual-block", "Enter blockwise visual mode (C-v)");
        reg.register_builtin(
            "block-visual-insert",
            "Insert at start of each line in block selection (I)",
        );
        reg.register_builtin(
            "block-visual-append",
            "Append at end of each line in block selection (A)",
        );

        // Search
        reg.register_builtin("search-forward-start", "Search forward (/)");
        reg.register_builtin("search-backward-start", "Search backward (?)");
        reg.register_builtin("search-next", "Jump to next match (n)");
        reg.register_builtin("search-prev", "Jump to previous match (N)");
        reg.register_builtin("search-word-under-cursor", "Search word under cursor (*)");
        reg.register_builtin(
            "search-word-under-cursor-backward",
            "Search word under cursor backward (#)",
        );
        reg.register_builtin("clear-search-highlight", "Clear search highlights (:noh)");
        reg.register_builtin(
            "visual-select-next-match",
            "Visually select next search match (gn)",
        );
        reg.register_builtin(
            "visual-select-prev-match",
            "Visually select previous search match (gN)",
        );
        reg.register_builtin("delete-next-match", "Delete next search match (dgn)");
        reg.register_builtin("delete-prev-match", "Delete previous search match (dgN)");
        reg.register_builtin("change-next-match", "Change next search match (cgn)");
        reg.register_builtin("change-prev-match", "Change previous search match (cgN)");
        reg.register_builtin("yank-next-match", "Yank next search match (ygn)");
        reg.register_builtin("yank-prev-match", "Yank previous search match (ygN)");

        // Text objects
        reg.register_builtin(
            "delete-inner-object",
            "Delete inner text object (di + char)",
        );
        reg.register_builtin(
            "delete-around-object",
            "Delete around text object (da + char)",
        );
        reg.register_builtin(
            "change-inner-object",
            "Change inner text object (ci + char)",
        );
        reg.register_builtin(
            "change-around-object",
            "Change around text object (ca + char)",
        );
        reg.register_builtin("yank-inner-object", "Yank inner text object (yi + char)");
        reg.register_builtin("yank-around-object", "Yank around text object (ya + char)");
        reg.register_builtin(
            "visual-inner-object",
            "Select inner text object in visual mode (i + char)",
        );
        reg.register_builtin(
            "visual-around-object",
            "Select around text object in visual mode (a + char)",
        );

        // Debugging
        reg.register_builtin("debug-self", "Open self-debug view (Rust + Scheme state)");
        reg.register_builtin("debug-start", "Start DAP debug session");
        reg.register_builtin("debug-stop", "Stop current debug session");
        reg.register_builtin("debug-continue", "Continue execution");
        reg.register_builtin("debug-step-over", "Step over (next line)");
        reg.register_builtin("debug-step-into", "Step into function");
        reg.register_builtin("debug-step-out", "Step out of function");
        reg.register_builtin(
            "debug-toggle-breakpoint",
            "Toggle breakpoint on current line",
        );
        reg.register_builtin("debug-inspect", "Inspect variable or evaluate expression");
        reg.register_builtin(
            "debug-panel",
            "Toggle debug panel showing threads, stack, and variables (SPC d p)",
        );
        reg.register_builtin("debug-panel-select", "Select/expand item in debug panel");
        reg.register_builtin("close-debug-panel", "Close the debug panel");
        reg.register_builtin("debug-toggle-output", "Toggle debug output pane");
        reg.register_builtin("debug-move-down", "Move cursor down in debug panel");
        reg.register_builtin("debug-move-up", "Move cursor up in debug panel");
        reg.register_builtin("dap-refresh", "Refresh DAP state and debug panel");
        reg.register_builtin(
            "debug-attach",
            "Attach debugger to a running process (:debug-attach <adapter> <pid>)",
        );
        reg.register_builtin(
            "debug-eval",
            "Evaluate expression in debug context (:debug-eval <expression>)",
        );

        reg.register_builtin(
            "debug-exceptions",
            "Toggle exception breakpoints (:debug-exceptions [caught|uncaught|all|none])",
        );
        reg.register_builtin(
            "debug-add-watch",
            "Add a watch expression (:debug-add-watch <expr>)",
        );
        reg.register_builtin(
            "debug-remove-watch",
            "Remove a watch expression by index (:debug-remove-watch <index>)",
        );

        // LSP (Phase 4a)
        reg.register_builtin(
            "lsp-goto-definition",
            "Jump to definition of symbol under cursor (gd)",
        );
        reg.register_builtin(
            "lsp-find-references",
            "Find references to symbol under cursor (gr)",
        );
        reg.register_builtin(
            "lsp-hover",
            "Show hover information for symbol under cursor (K)",
        );
        reg.register_builtin("dismiss-hover-popup", "Dismiss the LSP hover popup");
        reg.register_builtin("hover-scroll-down", "Scroll the LSP hover popup down");
        reg.register_builtin("hover-scroll-up", "Scroll the LSP hover popup up");
        reg.register_builtin(
            "lsp-next-diagnostic",
            "Jump to next diagnostic in buffer (]d)",
        );
        reg.register_builtin(
            "lsp-prev-diagnostic",
            "Jump to previous diagnostic in buffer ([d)",
        );
        reg.register_builtin(
            "lsp-show-diagnostics",
            "Show all diagnostics in a list buffer",
        );
        reg.register_builtin(
            "lsp-complete",
            "Trigger LSP completion at cursor (insert mode)",
        );
        reg.register_builtin(
            "lsp-accept-completion",
            "Accept the selected completion item (Tab)",
        );
        reg.register_builtin("lsp-dismiss-completion", "Dismiss completion popup");
        reg.register_builtin("lsp-complete-next", "Select next completion item (Ctrl-n)");
        reg.register_builtin(
            "lsp-complete-prev",
            "Select previous completion item (Ctrl-p)",
        );

        // LSP code actions
        reg.register_builtin("lsp-code-action", "Run LSP code action at cursor (SPC c a)");
        reg.register_builtin("lsp-code-action-next", "Select next code action");
        reg.register_builtin("lsp-code-action-prev", "Select previous code action");
        reg.register_builtin("lsp-code-action-select", "Apply selected code action");
        reg.register_builtin("lsp-code-action-dismiss", "Dismiss code action menu");
        reg.register_builtin("lsp-rename", "Rename symbol under cursor via LSP (SPC c R)");
        reg.register_builtin("lsp-format", "Format buffer via LSP (SPC c f)");
        reg.register_builtin(
            "lsp-range-format",
            "Format visual selection via LSP (SPC c F)",
        );
        reg.register_builtin("lsp-rename-apply", "Apply pending rename preview");
        reg.register_builtin("lsp-rename-abort", "Abort pending rename preview");
        reg.register_builtin("lsp-status", "Show LSP server status buffer (SPC c s)");
        reg.register_builtin("lsp-signature-help", "Show function signature help");
        reg.register_builtin(
            "lsp-peek-definition",
            "Peek definition in floating preview (SPC l p)",
        );
        reg.register_builtin(
            "toggle-lsp-diagnostics-inline",
            "Toggle inline diagnostic underlines (SPC t d)",
        );
        reg.register_builtin("lsp-symbol-outline", "Show symbol outline popup (SPC c o)");
        reg.register_builtin("lsp-symbol-outline-next", "Select next outline symbol");
        reg.register_builtin("lsp-symbol-outline-prev", "Select previous outline symbol");
        reg.register_builtin("lsp-symbol-outline-select", "Jump to selected symbol");
        reg.register_builtin("lsp-symbol-outline-dismiss", "Dismiss symbol outline");
        reg.register_builtin(
            "lsp-peek-references",
            "Peek references in floating preview (SPC l r)",
        );
        reg.register_builtin("lsp-peek-references-next", "Next peek reference");
        reg.register_builtin("lsp-peek-references-prev", "Previous peek reference");

        // Folding
        reg.register_builtin("toggle-fold", "Toggle fold at cursor (za)");
        reg.register_builtin("close-all-folds", "Close all folds (zM)");
        reg.register_builtin("open-all-folds", "Open all folds (zR)");

        // Multi-cursor
        reg.register_builtin("mc-add-cursor-below", "Add cursor below (SPC m j)");
        reg.register_builtin("mc-add-cursor-above", "Add cursor above (SPC m k)");
        reg.register_builtin(
            "mc-add-at-next-word",
            "Add cursor at next word match (SPC m d)",
        );
        reg.register_builtin(
            "mc-add-all-word",
            "Add cursors at all word matches (SPC m a)",
        );
        reg.register_builtin("mc-skip-next", "Skip current match, find next (SPC m s)");
        reg.register_builtin("mc-clear", "Remove all secondary cursors (SPC m c)");
        reg.register_builtin("mc-align", "Align all cursors to primary column (SPC m l)");

        // Org-mode
        reg.register_builtin("org-cycle", "Cycle org heading visibility (Tab)");
        reg.register_builtin("org-global-cycle", "Cycle all org headings (S-Tab)");
        reg.register_builtin("org-todo-next", "Cycle org TODO state forward");
        reg.register_builtin("org-todo-prev", "Cycle org TODO state backward");
        reg.register_builtin("org-open-link", "Open org link under cursor");
        reg.register_builtin(
            "smart-enter",
            "Context-aware Enter: toggle checkbox, cycle TODO, or follow link",
        );
        reg.register_builtin(
            "open-link-at-cursor",
            "Open URL or file path under cursor (gx)",
        );
        reg.register_builtin(
            "edit-link",
            "Edit link at cursor — enter insert mode in link region (gl)",
        );
        reg.register_builtin("org-promote", "Promote org heading (M-Left)");
        reg.register_builtin("org-demote", "Demote org heading (M-Right)");
        reg.register_builtin("org-move-subtree-up", "Move org subtree up (M-Up)");
        reg.register_builtin("org-move-subtree-down", "Move org subtree down (M-Down)");
        reg.register_builtin(
            "org-insert-heading",
            "Insert org heading after subtree (M-Enter)",
        );
        reg.register_builtin("org-narrow-subtree", "Narrow to org subtree");
        reg.register_builtin("org-widen", "Widen from org narrow");
        reg.register_builtin("org-priority-up", "Cycle org priority up (S-Up)");
        reg.register_builtin("org-priority-down", "Cycle org priority down (S-Down)");
        reg.register_builtin("org-set-tags", "Set org heading tags (SPC m t)");
        // Babel
        reg.register_builtin(
            "babel-execute",
            "Execute source block at cursor (C-c C-c / SPC m x)",
        );
        reg.register_builtin(
            "babel-execute-all",
            "Execute all source blocks in buffer (SPC m X)",
        );
        reg.register_builtin("babel-tangle", "Tangle source blocks to files (SPC m T)");
        reg.register_builtin("babel-kill-sessions", "Kill all babel session processes");
        // Export
        reg.register_builtin("org-export-html", "Export org buffer to HTML (SPC m e h)");
        reg.register_builtin(
            "org-export-markdown",
            "Export org buffer to Markdown (SPC m e m)",
        );
        reg.register_builtin("org-export-subtree", "Export subtree at cursor (SPC m e s)");
        reg.register_builtin(
            "markdown-to-org",
            "Convert current Markdown buffer to Org format",
        );
        reg.register_builtin(
            "org-to-markdown",
            "Convert current Org buffer to Markdown (in-buffer)",
        );
        register_kb_federation_commands(&mut reg);
        reg.register_builtin(
            "insert-newline-smart",
            "Insert newline with list continuation",
        );

        // Table commands
        reg.register_builtin("table-next-cell", "Move to next table cell (Tab)");
        reg.register_builtin("table-prev-cell", "Move to previous table cell (S-Tab)");
        reg.register_builtin("table-align", "Align table columns (SPC m b a)");
        reg.register_builtin("table-insert-row", "Insert table row below");
        reg.register_builtin("table-delete-row", "Delete current table row");
        reg.register_builtin("table-insert-column", "Insert table column after cursor");
        reg.register_builtin("table-delete-column", "Delete table column at cursor");
        reg.register_builtin("table-move-row-up", "Move table row up");
        reg.register_builtin("table-move-row-down", "Move table row down");

        // Markdown
        reg.register_builtin("md-cycle", "Cycle markdown heading visibility (Tab)");
        reg.register_builtin("md-global-cycle", "Cycle all markdown headings (S-Tab)");
        reg.register_builtin("md-promote", "Promote markdown heading (M-Left)");
        reg.register_builtin("md-demote", "Demote markdown heading (M-Right)");
        reg.register_builtin("md-move-subtree-up", "Move markdown subtree up (M-Up)");
        reg.register_builtin(
            "md-move-subtree-down",
            "Move markdown subtree down (M-Down)",
        );
        reg.register_builtin(
            "md-insert-heading",
            "Insert markdown heading after subtree (M-Enter)",
        );
        reg.register_builtin("md-narrow-subtree", "Narrow to markdown subtree");
        reg.register_builtin("md-widen", "Widen from markdown narrow");

        // Agenda
        reg.register_builtin("open-agenda", "Open agenda view (:agenda, SPC o a)");
        reg.register_builtin("agenda-goto", "Jump to source node from agenda (Enter)");
        reg.register_builtin("agenda-refresh", "Refresh agenda view (r)");
        reg.register_builtin("agenda-filter-todo", "Cycle TODO state filter (t)");
        reg.register_builtin("agenda-filter-priority", "Cycle priority filter (p)");
        reg.register_builtin(
            "agenda-add",
            "Add path to agenda files (:agenda-add <path>)",
        );
        reg.register_builtin(
            "agenda-remove",
            "Remove path from agenda files (:agenda-remove <path>)",
        );
        reg.register_builtin("agenda-list", "Show configured agenda file paths");
        reg.register_builtin("agenda-ingest", "Re-ingest all agenda file paths");

        // Demo buffers
        reg.register_builtin("open-demo-tables", "Open interactive tables demo");
        reg.register_builtin("open-demo-markup", "Open interactive markup demo");
        reg.register_builtin("open-demo-agenda", "Open interactive agenda demo");

        // Narrow/widen (generic)
        reg.register_builtin("narrow-to-subtree", "Narrow buffer to current subtree");
        reg.register_builtin("widen", "Widen buffer from narrowed view");

        // Tree-sitter structural editing (Phase 4b M3)
        reg.register_builtin(
            "syntax-select-node",
            "Select the tree-sitter node at the cursor (SPC s s)",
        );
        reg.register_builtin(
            "syntax-expand-selection",
            "Expand Visual selection to the parent syntax node (SPC s e)",
        );
        reg.register_builtin(
            "syntax-contract-selection",
            "Contract Visual selection to the previous syntax node (SPC s c)",
        );

        // Project commands (SPC p)
        reg.register_builtin("project-find-file", "Find file in project (SPC p f)");
        reg.register_builtin("project-search", "Search in project (SPC p s)");
        reg.register_builtin("project-browse", "Browse project directory (SPC p d)");
        reg.register_builtin("project-recent-files", "Recent files in project (SPC p r)");
        reg.register_builtin("project-switch", "Switch to a recent project (SPC p p)");
        reg.register_builtin("project-clean", "Prune stale/sub-project entries (SPC p c)");
        reg.register_builtin(
            "project-forget",
            "Remove a project from the known list (SPC p D)",
        );

        // Search aliases
        reg.register_builtin("search-buffer", "Search in current buffer (SPC s s)");

        // File operations (expanded)
        reg.register_builtin(
            "yank-file-path",
            "Copy buffer file path to clipboard (SPC f y)",
        );
        reg.register_builtin("rename-file", "Rename current file (SPC f R)");
        reg.register_builtin("save-as", "Save buffer to new path (SPC f S)");
        reg.register_builtin("edit-config", "Open init.scm config for editing (SPC f c)");
        reg.register_builtin("edit-settings", "Open config.toml settings (SPC f P)");
        reg.register_builtin("setup-wizard", "Interactive configuration hub");
        reg.register_builtin("setup-ai", "Configure AI provider, model, and API key");
        reg.register_builtin(
            "setup-collab",
            "Configure collaboration mode and authentication",
        );
        reg.register_builtin("setup-kb", "Set knowledge base notes directory");
        reg.register_builtin(
            "setup-daemon",
            "Toggle background daemon config (see :collab-start to actually launch it)",
        );
        reg.register_builtin("setup-all", "Run all unconfigured setup sections");
        reg.register_builtin("toggle-fps", "Toggle FPS overlay in status bar (SPC t F)");
        reg.register_builtin(
            "debug-mode",
            "Toggle debug mode: RSS/CPU/frame time in status bar (SPC t D)",
        );
        reg.register_builtin(
            "reload-config",
            "Reload config.toml and re-evaluate init.scm",
        );
        reg.register_builtin(
            "describe-option",
            "Show documentation for an editor option (SPC h o)",
        );
        reg.register_builtin(
            "describe-configuration",
            "Show a configuration health report (AI, LSP, DAP status)",
        );
        reg.register_builtin(
            "kb-health",
            "Show KB health report (orphans, broken links, namespace counts)",
        );
        reg.register_builtin(
            "kb-cleanup-orphans",
            "Remove orphan user notes with no links (SPC n C)",
        );
        reg.register_builtin(
            "kb-migrate-stranded",
            "Remove primary-KB nodes stranded by a pre-ADR-019 join, now superseded by a joined instance",
        );
        reg.register_builtin(
            "kb-agenda",
            "Query KB graph: :kb-agenda todo|priority|tag|orphan|stale|custom [args]",
        );
        reg.register_builtin(
            "kb-history",
            "Show version history for a KB node: :kb-history <node-id>",
        );
        reg.register_builtin(
            "kb-restore",
            "Restore a KB node to a previous version: :kb-restore <node-id> <version>",
        );
        reg.register_builtin(
            "kb-raw-query",
            "Execute raw CozoDB Datalog query: :kb-raw-query <query>",
        );
        reg.register_builtin(
            "describe-display-policy",
            "Show the active display policy rules (how buffers are placed in windows)",
        );
        reg.register_builtin(
            "describe-bindings",
            "Show all keybindings for the current mode",
        );
        reg.register_builtin(
            "describe-module",
            "Show module summary or detail (:describe-module [name])",
        );
        reg.register_builtin(
            "describe-module-at-cursor",
            "Open detail view for module name under cursor",
        );
        reg.register_builtin(
            "describe-mode",
            "Show current buffer's mode, keymap, and active options",
        );
        reg.register_builtin(
            "module-reload",
            "Reload a module's autoloads (:module-reload <name>)",
        );
        reg.register_builtin(
            "reload-modules",
            "Re-discover and reload ALL modules' autoloads (live reload, no restart)",
        );
        reg.register_builtin(
            "mae-reload",
            "Alias for reload-modules — live-reload all modules without a restart",
        );
        reg.register_builtin(
            "leader-dispatch",
            "Open the transient leader keypad (which-key dispatch); resolves one command then returns",
        );
        reg.register_builtin(
            "keymap-set-flavor",
            "Switch keymap flavor live (:keymap-set-flavor <name>; no arg toggles doom/nonmodal)",
        );
        reg.register_builtin(
            "choose-keymap-flavor",
            "Open the guided keybindings picker (modal vs non-modal, with descriptions)",
        );
        reg.register_builtin(
            "kb-set-scope",
            "Choose the default KB scope (all / local / remote / instance) — governs \
             search and the graph view's center resolution",
        );
        reg.register_builtin(
            "kb-set-search-scope",
            "Deprecated alias for kb-set-scope (kept for existing init.scm bindings)",
        );
        reg.register_builtin(
            "set-save",
            "Set an option and persist to init.scm (:set-save <key> [value])",
        );

        // Buffer operations (expanded)
        reg.register_builtin(
            "kill-other-buffers",
            "Close all buffers except current (SPC b o)",
        );
        reg.register_builtin("save-all-buffers", "Save all modified buffers (SPC b S)");
        reg.register_builtin("revert-buffer", "Reload buffer from disk (SPC b r)");

        // Toggle commands
        reg.register_builtin(
            "toggle-line-numbers",
            "Toggle line number display (SPC t l)",
        );
        reg.register_builtin(
            "toggle-relative-line-numbers",
            "Toggle relative line numbers (SPC t r)",
        );
        reg.register_builtin("toggle-word-wrap", "Toggle word wrap (SPC t w)");
        reg.register_builtin(
            "toggle-inline-images",
            "Toggle inline image display in current buffer (SPC t i)",
        );
        reg.register_builtin(
            "toggle-image-at-point",
            "Collapse/expand the image at the cursor line",
        );
        reg.register_builtin(
            "image-info-at-point",
            "Show image metadata for the image at cursor (SPC m i)",
        );
        reg.register_builtin("toggle-scrollbar", "Toggle scrollbar visibility (SPC t s)");

        // Git commands (shell-out stubs)
        reg.register_builtin("git-status", "Show git status in scratch buffer (SPC g s)");
        reg.register_builtin("git-blame", "Show git blame for current file (SPC g b)");
        reg.register_builtin("git-diff", "Show git diff in scratch buffer (SPC g d)");
        reg.register_builtin("git-log", "Show git log in scratch buffer (SPC g l)");
        reg.register_builtin("git-stage", "Stage file under cursor in git status");
        reg.register_builtin("git-unstage", "Unstage file under cursor in git status");
        reg.register_builtin("git-stage-all", "Stage all changed files");
        reg.register_builtin("git-unstage-all", "Unstage all staged files");
        reg.register_builtin("git-commit", "Commit staged changes (SPC g c)");
        reg.register_builtin("git-amend", "Amend previous commit (c a in git status)");
        reg.register_builtin(
            "git-toggle-section",
            "Toggle inline diff for file at cursor (Tab in git status)",
        );
        reg.register_builtin(
            "git-toggle-fold",
            "Multi-level fold/unfold: section, file diff, or hunk (Tab in git status)",
        );
        reg.register_builtin(
            "git-discard",
            "Discard changes at cursor — hunk-aware (x in git status)",
        );
        reg.register_builtin("git-status-toggle", "Toggle git status detail for file");
        reg.register_builtin("git-status-open", "Open file from git status buffer");
        reg.register_builtin("git-next-hunk", "Jump to next diff hunk (n in git status)");
        reg.register_builtin(
            "git-prev-hunk",
            "Jump to previous diff hunk (p in git status)",
        );
        reg.register_builtin("git-push", "Push to remote (P p in git status)");
        reg.register_builtin("git-pull", "Pull from remote (F p in git status)");
        reg.register_builtin("git-fetch", "Fetch from all remotes (f f in git status)");
        reg.register_builtin(
            "git-branch-switch",
            "Switch branch via palette (b b in git status)",
        );
        reg.register_builtin("git-branch-create", "Create new branch (b n in git status)");
        reg.register_builtin("git-branch-delete", "Delete a branch (b d in git status)");
        reg.register_builtin("git-stash-push", "Stash working tree (z z in git status)");
        reg.register_builtin("git-stash-pop", "Pop stash at cursor (z p in git status)");
        reg.register_builtin(
            "git-stash-apply",
            "Apply stash at cursor (z a in git status)",
        );
        reg.register_builtin("git-stash-drop", "Drop stash at cursor (z d in git status)");

        // Buffer-local key discoverability
        reg.register_builtin(
            "show-buffer-keys",
            "Show all keybindings for the current buffer (?)",
        );

        // Notes/KB commands
        reg.register_builtin("kb-find", "Search KB nodes (SPC n f)");
        reg.register_builtin(
            "kb-edit-source",
            "Jump to source .org file for current help node (SPC n e)",
        );
        reg.register_builtin(
            "kb-create",
            "Find or create a note — type title, auto-generates ID (SPC n c)",
        );
        reg.register_builtin(
            "kb-update",
            "Replace a KB node's body: :kb-update <id> <body> (scriptable content edit)",
        );
        reg.register_builtin("kb-delete", "Delete a KB node by ID (SPC n D)");
        reg.register_builtin(
            "daily-goto-today",
            "Open today's daily note with chain-fill (SPC n d t)",
        );
        reg.register_builtin(
            "daily-goto-yesterday",
            "Open yesterday's daily note (SPC n d y)",
        );
        reg.register_builtin("daily-goto-date", "Open daily note for a date (SPC n d d)");
        reg.register_builtin("daily-prev", "Navigate to previous daily note (SPC n d p)");
        reg.register_builtin("daily-next", "Navigate to next daily note (SPC n d n)");
        reg.register_builtin("kb-audit", "Run KB audit report (SPC n H a)");
        reg.register_builtin(
            "kb-export-guidance",
            "Export guidance-KB context to AGENTS.md or another file in the project (ADR-050 Phase H)",
        );
        reg.register_builtin(
            "kb-export-html",
            "Export a KB subgraph (seed node + neighborhood) to one self-contained HTML file",
        );
        reg.register_builtin("kb-narrow", "Narrow to a meta-node component for editing");
        reg.register_builtin(
            "kb-widen",
            "Save edits and widen back from narrowed meta-node component",
        );
        reg.register_builtin(
            "capture-finalize",
            "Save note and return from capture (C-c C-c)",
        );
        reg.register_builtin("capture-abort", "Abort capture, delete note (C-c C-k)");
        reg.register_builtin(
            "kb-insert-link",
            "Insert org-style link to a KB node at cursor (SPC n i)",
        );
        reg.register_builtin(
            "kb-instances",
            "Show all registered KB federation instances (SPC n I)",
        );

        // Help / KB navigation
        reg.register_builtin("help", "Open the *Help* buffer at the knowledge-base index");
        reg.register_builtin(
            "help-follow-link",
            "Follow the focused link in the *Help* buffer",
        );
        reg.register_builtin("help-back", "Navigate back in help history (C-o)");
        reg.register_builtin("help-forward", "Navigate forward in help history (C-i)");
        reg.register_builtin(
            "help-next-link",
            "Focus the next link in the current help page",
        );
        reg.register_builtin(
            "help-prev-link",
            "Focus the previous link in the current help page",
        );
        reg.register_builtin("help-close", "Close KB viewer");
        reg.register_builtin("help-search", "Search help topics");
        reg.register_builtin("help-reopen", "Reopen the last-closed KB viewer");
        reg.register_builtin(
            "kb-preview",
            "Show a hover preview of the KB link under cursor, or scroll it if already showing (K in a KB buffer)",
        );
        reg.register_builtin(
            "dismiss-kb-preview-popup",
            "Dismiss the KB-link hover preview popup",
        );
        reg.register_builtin(
            "kb-preview-scroll-down",
            "Scroll the KB-link hover preview popup down",
        );
        reg.register_builtin(
            "kb-preview-scroll-up",
            "Scroll the KB-link hover preview popup up",
        );
        reg.register_builtin(
            "kb-view",
            "Return to rendered KB view from source editing (SPC n v)",
        );
        reg.register_builtin(
            "help-cycle",
            "Fold/unfold heading at cursor, or next link if not on heading (Tab)",
        );
        reg.register_builtin(
            "help-global-cycle",
            "Cycle global visibility: OVERVIEW → CONTENTS → SHOW ALL (S-Tab)",
        );
        reg.register_builtin(
            "help-close-all-folds",
            "Fold all headings in KB viewer (zM)",
        );
        reg.register_builtin(
            "help-open-all-folds",
            "Unfold all headings in KB viewer (zR)",
        );
        reg.register_builtin(
            "help-edit",
            "Edit a user help topic in ~/.config/mae/help/ (:help-edit <topic>)",
        );

        // Shell / terminal emulator
        reg.register_builtin("terminal", "Open a terminal emulator buffer (:terminal)");
        reg.register_builtin(
            "terminal-here",
            "Open terminal in current buffer's file directory (SPC o T)",
        );
        reg.register_builtin(
            "terminal-reset",
            "Reset/clear the current terminal emulator",
        );
        reg.register_builtin(
            "terminal-close",
            "Close the current terminal and its shell process",
        );
        reg.register_builtin(
            "shell-normal-mode",
            "Exit ShellInsert mode and return to Normal mode",
        );
        reg.register_builtin(
            "send-to-shell",
            "Send current line to a terminal buffer (SPC e s)",
        );
        reg.register_builtin(
            "send-region-to-shell",
            "Send visual selection to a terminal buffer (SPC e S)",
        );

        // Shell scrollback navigation
        reg.register_builtin("shell-scroll-page-up", "Scroll shell terminal up one page");
        reg.register_builtin(
            "shell-scroll-page-down",
            "Scroll shell terminal down one page",
        );
        reg.register_builtin(
            "shell-scroll-to-bottom",
            "Scroll shell terminal to latest output",
        );
        reg.register_builtin(
            "shell-select-mode",
            "Copy mode — snapshot shell output for selection (SPC y)",
        );
        reg.register_builtin(
            "close-shell-select",
            "Close the shell-select buffer and return to the shell",
        );

        // Ex-command parity: commands that were only inline in execute_command()
        // are now registered so the AI can invoke them via command_* tools.
        reg.register_builtin(
            "nohlsearch",
            "Clear search highlights (alias for clear-search-highlight)",
        );
        reg.register_builtin(
            "kb-save",
            "Save knowledge base to SQLite file (:kb-save <path>)",
        );
        reg.register_builtin(
            "kb-load",
            "Load knowledge base from SQLite file (:kb-load <path>)",
        );
        reg.register_builtin(
            "kb-ingest",
            "Ingest org files from directory into knowledge base (:kb-ingest <dir>)",
        );
        reg.register_builtin(
            "kb-rebuild",
            "Rebuild the knowledge base with current keybindings and hooks",
        );
        reg.register_builtin(
            "ai-save",
            "Save AI conversation to JSON file (:ai-save <path>)",
        );
        reg.register_builtin(
            "ai-load",
            "Load AI conversation from JSON file (:ai-load <path>)",
        );
        reg.register_builtin(
            "ai-status!",
            "Open detailed AI diagnostics buffer (provider, session, config)",
        );

        // Agent bootstrap
        reg.register_builtin(
            "agent-list",
            "List all AI agents MAE can bootstrap for MCP tool discovery",
        );
        reg.register_builtin(
            "agent-setup",
            "Bootstrap an AI agent: write .mcp.json and approval settings (:agent-setup <name>)",
        );

        // Self-test
        reg.register_builtin(
            "self-test",
            "Run AI-driven self-test to validate editor tools and integrations (:self-test [categories])",
        );

        // Font zoom (GUI)
        reg.register_builtin("increase-font-size", "Increase GUI font size by 1pt");
        reg.register_builtin("decrease-font-size", "Decrease GUI font size by 1pt");
        reg.register_builtin(
            "reset-font-size",
            "Reset GUI font size to configured default",
        );
        reg.register_builtin("debug-path", "Show current PATH environment variable");

        // AI agent launcher
        reg.register_builtin("open-ai-agent", "AI Agent — terminal shell (SPC a a)");

        // Tutorial
        reg.register_builtin("tutor", "Open interactive MAE tutorial");

        // Session persistence
        reg.register_builtin(
            "session-save",
            "Save current session (open buffers + cursors) to .mae/session.json",
        );
        reg.register_builtin("session-load", "Restore session from .mae/session.json");

        // Project management
        reg.register_builtin("add-project", "Add a project directory and switch to it");
        reg.register_builtin("remove-project", "Remove a project from the recent list");

        // Event recording
        reg.register_builtin("record-start", "Start event recording for debugging");
        reg.register_builtin("record-stop", "Stop event recording");
        reg.register_builtin(
            "record-save",
            "Save recorded events to JSON file (:record-save <path>)",
        );

        // Collaboration
        reg.register_builtin(
            "collab-start",
            "Actually launch the local daemon process (:setup-daemon only configures it)",
        );
        reg.register_builtin("collab-connect", "Connect to collaborative daemon");
        reg.register_builtin("collab-disconnect", "Disconnect from daemon");
        reg.register_builtin(
            "collab-rotate-identity",
            "Rotate your collab identity key across every KB you own (ADR-040)",
        );
        reg.register_builtin(
            "collab-register-recovery-key",
            "Register an offline recovery key across your KBs — back it up offline (ADR-040)",
        );
        reg.register_builtin(
            "collab-recover-identity",
            "Recover a lost identity via a recovery key (:collab-recover-identity <path> <old-fp>)",
        );
        reg.register_builtin("collab-status", "Show collaborative editing status");
        reg.register_builtin("collab-share", "Share current buffer for collaboration");
        reg.register_builtin("collab-sync", "Force sync current buffer");
        reg.register_builtin("collab-doctor", "Run collaborative editing diagnostics");
        reg.register_builtin(
            "collab-list",
            "List shared documents on the daemon (SPC C l)",
        );
        reg.register_builtin("collab-join", "Join a shared document (SPC C j)");
        reg.register_builtin(
            "collab-discover",
            "Discover MAE peers on the local network via mDNS",
        );

        // KB sharing (ADR-018/037/043) — dispatched in editor/dispatch/collab.rs. Registered here
        // so the whole sharing surface is discoverable in :help + the command palette, at parity
        // with the Scheme primitives + MCP tools (principle #3). Args shown in the doc string.
        reg.register_builtin(
            "kb-share",
            "Share a KB for collaborative editing (:kb-share <kb>)",
        );
        reg.register_builtin("kb-join", "Join a shared KB (:kb-join <kb>)");
        reg.register_builtin("kb-leave", "Leave a shared KB (local copy preserved)");
        reg.register_builtin(
            "kb-share-p2p",
            "Share a KB over the P2P mesh + mint a join ticket (:kb-share-p2p [kb])",
        );
        reg.register_builtin(
            "kb-join-p2p",
            "Join a KB from a P2P ticket (:kb-join-p2p <mae://join/…>)",
        );
        reg.register_builtin(
            "kb-set-encryption",
            "Enable E2E content encryption on an owned KB (:kb-set-encryption <kb> e2e)",
        );
        // Canonical member/policy command names — match the Scheme prims, the MCP
        // tools, and the docs (three-surface parity, #3). The editor dispatch also
        // still accepts the historical `kb-member-*` / `kb-policy` spellings so
        // existing muscle memory / configs keep working (see dispatch/collab.rs).
        reg.register_builtin(
            "kb-add-member",
            "Add a member to a KB by fingerprint (:kb-add-member <kb> <fp> [role])",
        );
        reg.register_builtin(
            "kb-remove-member",
            "Remove a member from a KB (:kb-remove-member <kb> <fp>)",
        );
        reg.register_builtin(
            "kb-block-member",
            "Locally block a principal on a KB — self-protection, ADR-039 (:kb-block-member <kb> <fp>)",
        );
        reg.register_builtin(
            "kb-unblock-member",
            "Unblock a locally-blocked principal (:kb-unblock-member <kb> <fp>)",
        );
        reg.register_builtin(
            "kb-approve",
            "Approve a pending join request as a role (:kb-approve <kb> <fp> [role])",
        );
        reg.register_builtin(
            "kb-pending",
            "List pending join requests for a KB (:kb-pending <kb>)",
        );
        reg.register_builtin(
            "kb-set-policy",
            "Set a KB's join policy: restrictive | invite | permissive (:kb-set-policy <kb> <policy>)",
        );
        reg.register_builtin(
            "kb-list-remote",
            "List KBs shared on the connected daemon (:kb-list-remote)",
        );
        reg.register_builtin(
            "kb-sharing",
            "Open the *KB Sharing* management buffer (members, roles, policy, pending)",
        );
        reg.register_builtin(
            "kb-sharing-status",
            "Show this peer's KB-sharing status in the *KB Sharing* buffer (:kb-sharing-status)",
        );
        reg.register_builtin(
            "kb-set-ai-residency",
            "Set a KB's AI-residency policy (ADR-048): open | local_models_only (:kb-set-ai-residency <kb-id|primary> <policy>)",
        );
        reg.register_builtin(
            "kb-set-role",
            "Set a KB node's molecular-note role: source | atom | molecule | hub (:kb-set-role <node-id> <role>)",
        );

        reg
    }
}

/// KB federation + import-audit registrations.
///
/// Extracted so the builtin-registration function does not grow further — it is
/// already far past the 80-line ceiling the structural gate enforces, and the
/// gate is per-function precisely so the remedy is local (CLAUDE.md's
/// 2026-08-25 amendment).
fn register_kb_federation_commands(reg: &mut CommandRegistry) {
    reg.register_builtin("kb-register", "Register org-roam directory as KB instance");
    reg.register_builtin("kb-unregister", "Remove a registered KB instance");
    reg.register_builtin("kb-reimport", "Re-import KB instance from org files");
    reg.register_builtin(
        "kb-import-plan",
        "Assess an org directory before importing it (pre-flight, reads only)",
    );
    reg.register_builtin(
        "kb-import-verify",
        "Reconcile a KB's org directory against what its store holds (reads only)",
    );
    reg.register_builtin(
        "kb-detach",
        "Make a KB's store the source of truth; its .org dir becomes a stale archive (KB cutover)",
    );
    reg.register_builtin(
        "kb-attach",
        "Make a KB's .org directory authoritative again (:kb-attach <name> [confirm]) — compares it with the store first and refuses if ingest would change anything, unless confirmed",
    );
    reg.register_builtin(
        "kb-register-hub",
        "Query a remote hub's KB live (:kb-register-hub <name> <https-url> <hub-kb-id> <keystore-key>) — never copied locally; the token comes from the named keystore entry",
    );
    reg.register_builtin(
        "kb-new",
        "Create a native KB — a store with no org directory (:kb-new <name>)",
    );
    reg.register_builtin(
        "kb-retire-archive",
        "Move a detached KB's verified .org archive aside, making the KB native (dry run without 'confirm')",
    );
    reg.register_builtin("kb-instances", "List all registered KB instances");
    reg.register_builtin(
        "kb-review-queue",
        "Show broken links found near KB changes and not yet fixed (*KB Review*)",
    );
    reg.register_builtin(
        "kb-init-project",
        "Register a Project-kind KB instance for the current project (ADR-058)",
    );
    reg.register_builtin(
        "kb-relink",
        "Re-mint this project's KB identity after a move or a clone (ADR-058, repair verb)",
    );
    reg.register_builtin(
        "kb-decline-project-provisioning",
        "Don't ask again to register a KB for the current project (ADR-058)",
    );
    reg.register_builtin(
        "kb-promote",
        "Promote the current KB-view node from a federated instance into the primary KB (#303)",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_registry_is_empty() {
        let reg = CommandRegistry::new();
        assert!(reg.is_empty());
        assert_eq!(reg.len(), 0);
    }

    #[test]
    fn register_and_get_builtin() {
        let mut reg = CommandRegistry::new();
        reg.register_builtin("move-down", "Move cursor down");
        let cmd = reg.get("move-down").unwrap();
        assert_eq!(cmd.name, "move-down");
        assert_eq!(cmd.doc, "Move cursor down");
        assert_eq!(cmd.source, CommandSource::Builtin);
    }

    #[test]
    fn register_and_get_scheme() {
        let mut reg = CommandRegistry::new();
        reg.register_scheme("greet", "Say hello", "greet-fn");
        let cmd = reg.get("greet").unwrap();
        assert_eq!(cmd.source, CommandSource::Scheme("greet-fn".into()));
    }

    #[test]
    fn get_missing_returns_none() {
        let reg = CommandRegistry::new();
        assert!(reg.get("nonexistent").is_none());
    }

    #[test]
    fn contains_works() {
        let mut reg = CommandRegistry::new();
        reg.register_builtin("move-down", "Move down");
        assert!(reg.contains("move-down"));
        assert!(!reg.contains("move-up"));
    }

    #[test]
    fn list_names_sorted() {
        let mut reg = CommandRegistry::new();
        reg.register_builtin("zzz", "Last");
        reg.register_builtin("aaa", "First");
        reg.register_builtin("mmm", "Middle");
        let names = reg.list_names();
        assert_eq!(names, vec!["aaa", "mmm", "zzz"]);
    }

    /// Workstream D (#248) parity guard: the KB-sharing command surface must be discoverable in
    /// :help + the palette (registered builtins), at parity with the Scheme prims + MCP tools. A
    /// dispatch-only command (invisible to :help) is the exact gap this closes — regressing any of
    /// these back to dispatch-only fails here.
    #[test]
    fn with_builtins_has_kb_sharing_commands() {
        let reg = CommandRegistry::with_builtins();
        for cmd in [
            "kb-share",
            "kb-join",
            "kb-leave",
            "kb-share-p2p",
            "kb-join-p2p",
            "kb-set-encryption",
            // Canonical member/policy names (match Scheme + MCP + docs).
            "kb-add-member",
            "kb-remove-member",
            "kb-block-member",
            "kb-unblock-member",
            "kb-approve",
            "kb-pending",
            "kb-set-policy",
            "kb-list-remote",
            "kb-set-ai-residency",
            "kb-set-role",
        ] {
            assert!(
                reg.contains(cmd),
                "KB-sharing command not registered: {cmd}"
            );
        }
    }

    #[test]
    fn with_builtins_has_core_commands() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("move-up"));
        assert!(reg.contains("move-down"));
        assert!(reg.contains("delete-line"));
        assert!(reg.contains("undo"));
        assert!(reg.contains("redo"));
        assert!(reg.contains("save"));
        assert!(reg.contains("quit"));
        assert!(reg.contains("enter-insert-mode"));
        assert!(reg.contains("enter-normal-mode"));
        assert!(reg.len() >= 30); // at least 30 built-in commands
    }

    #[test]
    fn with_builtins_has_lsp_commands() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("lsp-goto-definition"));
        assert!(reg.contains("lsp-find-references"));
        assert!(reg.contains("lsp-hover"));
    }

    #[test]
    fn with_builtins_has_agent_commands() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("agent-list"));
        assert!(reg.contains("agent-setup"));
    }

    #[test]
    fn with_builtins_has_self_test() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("self-test"));
    }

    #[test]
    fn with_builtins_has_debug_and_recording() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("debug-attach"));
        assert!(reg.contains("debug-eval"));
        assert!(reg.contains("record-start"));
        assert!(reg.contains("record-stop"));
        assert!(reg.contains("record-save"));
    }

    #[test]
    fn with_builtins_has_window_management() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("window-grow"));
        assert!(reg.contains("window-shrink"));
        assert!(reg.contains("window-balance"));
        assert!(reg.contains("window-maximize"));
        assert!(reg.contains("window-move-left"));
    }

    #[test]
    fn with_builtins_has_folding_org_md() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("toggle-fold"));
        assert!(reg.contains("close-all-folds"));
        assert!(reg.contains("open-all-folds"));
        assert!(reg.contains("org-cycle"));
        assert!(reg.contains("org-promote"));
        assert!(reg.contains("org-insert-heading"));
        assert!(reg.contains("md-cycle"));
        assert!(reg.contains("md-promote"));
        assert!(reg.contains("md-insert-heading"));
        assert!(reg.contains("narrow-to-subtree"));
        assert!(reg.contains("widen"));
    }

    #[test]
    fn with_builtins_has_git_extended() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("git-stage"));
        assert!(reg.contains("git-unstage"));
        assert!(reg.contains("git-commit"));
        assert!(reg.contains("git-status-toggle"));
    }

    #[test]
    fn with_builtins_has_visual_block() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("enter-visual-block"));
        assert!(reg.contains("block-visual-insert"));
        assert!(reg.contains("block-visual-append"));
    }

    #[test]
    fn with_builtins_has_ex_command_parity() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("nohlsearch"));
        assert!(reg.contains("kb-save"));
        assert!(reg.contains("kb-load"));
        assert!(reg.contains("kb-ingest"));
        assert!(reg.contains("ai-save"));
        assert!(reg.contains("ai-load"));
    }

    #[test]
    fn which_key_label_strips_trailing_parens() {
        let cmd = Command {
            name: "git-discard".into(),
            doc: "Discard changes at cursor (x in git status)".into(),
            source: CommandSource::Builtin,
        };
        assert_eq!(cmd.which_key_label(), "Discard changes at cursor");

        let cmd2 = Command {
            name: "git-status".into(),
            doc: "Open git status (SPC g s)".into(),
            source: CommandSource::Builtin,
        };
        assert_eq!(cmd2.which_key_label(), "Open git status");
    }

    #[test]
    fn which_key_label_preserves_without_trailing_parens() {
        let cmd = Command {
            name: "save".into(),
            doc: "Save current buffer".into(),
            source: CommandSource::Builtin,
        };
        assert_eq!(cmd.which_key_label(), "Save current buffer");
    }

    #[test]
    fn which_key_label_no_false_positive_mid_parens() {
        let cmd = Command {
            name: "test".into(),
            doc: "Run tests (unit) and report".into(),
            source: CommandSource::Builtin,
        };
        assert_eq!(cmd.which_key_label(), "Run tests (unit) and report");
    }

    #[test]
    fn describe_configuration_registered() {
        let reg = CommandRegistry::with_builtins();
        assert!(
            reg.contains("describe-configuration"),
            "describe-configuration should be registered"
        );
    }

    #[test]
    fn help_edit_registered() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("help-edit"), "help-edit should be registered");
    }

    #[test]
    fn ai_chat_alias_registered() {
        let reg = CommandRegistry::with_builtins();
        assert!(reg.contains("ai-chat"), "ai-chat should be registered");
    }

    #[test]
    fn debug_init_field_default_false() {
        let editor = crate::Editor::new();
        assert!(!editor.debug_init, "debug_init should default to false");
    }

    /// Ratchet allowlist for builtin commands that are registered in
    /// `CommandRegistry` but not reachable through `Editor::dispatch_builtin`
    /// — every entry here is a confirmed gap found by the #521-era
    /// permission-enforcement audit. This list must only ever shrink — a PR
    /// that adds an entry without a reason is adding a new "registered but
    /// unreachable" defect, exactly the class this test exists to prevent.
    /// See `all_builtin_commands_dispatch` below.
    ///
    /// Everything that WAS on this list and had an obvious cause has been
    /// fixed (either a real dispatch arm, or delegating to
    /// `Editor::execute_command`, which itself falls back to
    /// `dispatch_builtin` for anything it doesn't special-case — see
    /// `crates/core/src/editor/dispatch/mod.rs`'s Group-A delegation block
    /// and the `kb-set-encryption` arm in `dispatch/collab.rs`). What
    /// remains here is architecturally blocked: mae-core (where
    /// `dispatch_builtin` lives) cannot depend on `mae-ai` or the `mae`
    /// binary crate (workspace dependency direction is the other way), so a
    /// command whose only real implementation calls `mae_ai::execute_*` or
    /// needs the binary's `ai_tx`/`PendingInteractiveEvent` state genuinely
    /// has no dispatch arm to add here without inverting that graph.
    const UNDISPATCHABLE_BUILTIN_COMMANDS: &[(&str, &str)] = &[
        (
            "ai-accept",
            "human-interactive-only: resolves a PendingInteractiveEvent held by the mae \
             binary's key_handling state (crates/mae/src/ai_event_handler.rs), not present \
             on mae-core::Editor. The event being approved is the AI's OWN proposal, so \
             there is no AI-facing tool gap here.",
        ),
        (
            "ai-reject",
            "Same as ai-accept — human-interactive-only PendingInteractiveEvent resolution; \
             not present on mae-core::Editor.",
        ),
        (
            "ai-ping",
            "Binary-layer diagnostic: pings the configured AI provider over the ai_tx \
             mpsc channel owned by the mae binary's event loop (crates/mae/src/key_handling/\
             command.rs), which mae-core::Editor has no handle to. No dedicated AI-facing MCP \
             tool exists for this either — a real (if minor) AI-peer-parity gap, tracked here \
             rather than fixed, since closing it means adding a new MCP tool, out of scope \
             for a dispatch-reachability fix.",
        ),
        (
            "ai-status!",
            "Binary-layer diagnostic: build_ai_status_report() (crates/mae/src/key_handling/\
             command.rs) assembles a report from AI provider/session config only the mae \
             binary holds. No dedicated AI-facing MCP tool exists — same tracked gap as \
             ai-ping.",
        ),
        (
            "kb-export-guidance",
            "Its only implementation calls mae_ai::execute_kb_export_guidance — mae-core \
             cannot depend on mae-ai. AI reachability is unaffected: the dedicated \
             kb_export_guidance MCP tool calls the same function directly, just not by this \
             command name.",
        ),
        (
            "kb-export-html",
            "Its only implementation calls mae_ai::execute_kb_export_subgraph_html — same \
             mae-core/mae-ai layering block as kb-export-guidance. AI reachability is via the \
             dedicated kb_export_subgraph_html MCP tool.",
        ),
        (
            "self-test",
            "Binary-layer AI-driven workflow (crates/mae/src/key_handling/command.rs + \
             crates/ai/src/session/workflow.rs's WorkflowTracker). The AI-appropriate \
             replacement is the self_test_suite MCP tool (see CLAUDE.md's Self-test \
             section), which returns a structured JSON test plan instead of a fire-and-forget \
             command — a strictly better AI surface than dispatch_builtin(\"self-test\") would \
             be even if it were reachable.",
        ),
        (
            "verify",
            "Binary-layer: spawns a verifier sub-agent through the mae binary's session/\
             workflow machinery. The AI-facing equivalent is the delegate tool with \
             profile=\"verifier\" (AI_PROFILES includes \"verifier\" for exactly this).",
        ),
    ];

    /// Registry-driven reachability guard (CLAUDE.md principle #14): every
    /// name in `CommandRegistry::with_builtins()` must actually be handled
    /// by `Editor::dispatch_builtin`, or invoking it (from a keybinding,
    /// Scheme, or an AI tool call) silently does nothing. This is the test
    /// that makes the "registered but unreachable command" defect class
    /// unrepeatable — see the audit that found ~57 findings of this shape
    /// (confirmed examples included `git-commit`, `git-branch-create` —
    /// both already fixed upstream of this branch, see this test's
    /// docstring history / report for confirmation they now dispatch).
    ///
    /// Each command gets a fresh `Editor` so no command's side effects (e.g.
    /// `quit` flipping `running`) can influence whether a later command in
    /// the list dispatches.
    #[test]
    fn all_builtin_commands_dispatch() {
        let reg = CommandRegistry::with_builtins();
        let mut undispatchable: Vec<String> = Vec::new();
        for name in reg.list_names() {
            if UNDISPATCHABLE_BUILTIN_COMMANDS
                .iter()
                .any(|(allowed, _reason)| *allowed == name)
            {
                continue;
            }
            let mut editor = crate::Editor::new();
            if !editor.dispatch_builtin(name) {
                undispatchable.push(name.to_string());
            }
        }
        assert!(
            undispatchable.is_empty(),
            "Registered builtin commands with no dispatch arm (add a match arm, or add \
             a documented, shrink-only allowlist entry to UNDISPATCHABLE_BUILTIN_COMMANDS \
             with a reason): {undispatchable:#?}"
        );
    }

    /// Count entries in the *real* repository's stash, bypassing every MAE
    /// abstraction so this cannot be fooled by the guard it is testing.
    ///
    /// Read-only, and `None` when git or a repository is unavailable so the
    /// test degrades to a skip rather than a false pass.
    #[cfg(test)]
    fn real_repository_stash_count() -> Option<usize> {
        let out = std::process::Command::new("git")
            .args(["stash", "list"])
            .current_dir(std::env::current_dir().ok()?)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).lines().count())
    }

    /// The regression guard for the defect that made `all_builtin_commands_dispatch`
    /// destructive: dispatching a builtin in a test must not reach the
    /// contributor's own repository.
    ///
    /// `Editor::git_root()` fell back to `std::env::current_dir()`, so every
    /// git command dispatched here ran inside the MAE checkout the test binary
    /// was executing in. `git-stash-push` silently stashed uncommitted work
    /// mid-session; `git-unstage-all` cleared the index; `git-push` pushed.
    ///
    /// The oracle is the repository's actual stash depth, read through raw
    /// `git` — not `git_stash_push`'s return value, which was discarded, and
    /// not a status message, which said "Changes stashed" whether or not the
    /// sandbox held.
    ///
    /// The sandbox assertion comes *first* on purpose: if the guard is off,
    /// this test must fail before dispatching rather than by stashing the work
    /// it is meant to protect.
    #[test]
    fn dispatching_builtins_cannot_reach_the_real_repository() {
        assert!(
            crate::external_effects_blocked!(),
            "external effects are not blocked in this test build — refusing to dispatch \
             git commands, since doing so would mutate the real repository"
        );

        let Some(before) = real_repository_stash_count() else {
            return; // no git / not a repo — nothing to protect
        };

        let mut editor = crate::Editor::new();
        for cmd in [
            "git-stash-push",
            "git-unstage-all",
            "git-add-all",
            "git-stash-pop",
            "git-stash-drop",
        ] {
            // Not every name is guaranteed to be registered forever; the point
            // is that dispatching whatever *is* registered changes nothing.
            editor.dispatch_builtin(cmd);
        }

        assert_eq!(
            real_repository_stash_count(),
            Some(before),
            "dispatching git builtins in a test changed the real repository's stash — \
             the effect sandbox is not holding, and contributors will lose uncommitted work"
        );
    }

    /// Pins the allowlist itself: every allowlisted name must still be a
    /// real registered command (otherwise the entry is stale — the command
    /// was renamed/removed and the allowlist should shrink), and the
    /// allowlist must not silently grow past this fixed size without a
    /// reviewer noticing (bump this count only alongside a reasoned addition
    /// to `UNDISPATCHABLE_BUILTIN_COMMANDS` above).
    #[test]
    fn undispatchable_allowlist_entries_are_real_commands() {
        let reg = CommandRegistry::with_builtins();
        for (name, reason) in UNDISPATCHABLE_BUILTIN_COMMANDS {
            assert!(
                reg.contains(name),
                "allowlisted command '{name}' is no longer registered — remove it from \
                 UNDISPATCHABLE_BUILTIN_COMMANDS"
            );
            assert!(
                !reason.is_empty(),
                "allowlist entry for '{name}' must have a non-empty reason"
            );
        }
        assert_eq!(
            UNDISPATCHABLE_BUILTIN_COMMANDS.len(),
            8,
            "UNDISPATCHABLE_BUILTIN_COMMANDS changed size — update this count alongside a \
             reviewed, reasoned change to the list (must only shrink; see its doc comment)"
        );
    }
}
