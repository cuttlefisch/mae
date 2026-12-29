//! @ai-caution: [architecture-debt] At 3,648 lines, ~4.6x the 800-line
//! ceiling. A CRDT-offset *drift* bug was root-caused and fixed here in an
//! earlier round (`fix/backlog-review-root-cause-patterns`), but the file's
//! *size* was never addressed — not split (design work, not attempted this
//! pass; round-5 tech-debt pass, 2026-07). Tracked in
//! `docs/AUDIT_BASELINE.json` (machine-checked; `make audit-metrics-check`)
//! and `ROADMAP.md`'s "Architecture Debt" section. The line count is NOT
//! repeated here on purpose — the baseline holds it, and CI fails if it grows.

use ropey::Rope;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Compute a SHA-256 hex digest of the given content.
/// Used for content-hash verification of files on disk.
fn compute_content_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

use crate::buffer_view::BufferView;
use crate::conversation::Conversation;
use crate::debug_view::DebugView;
use crate::file_tree::FileTree;
use crate::git_status::GitStatusView;
use crate::kb_view::KbView;
use crate::visual_buffer::VisualBuffer;
use crate::window::Window;

/// Well-known buffer names used across the codebase.
pub mod buffer_names {
    pub const AGENDA: &str = "*Agenda*";
    pub const GIT_STATUS: &str = "*git-status*";
    pub const HELP: &str = "*Help*";
    pub const KB: &str = "*KB*";
    pub const KB_GRAPH: &str = "*KB Graph*";
    pub const MESSAGES: &str = "*Messages*";
    pub const CHANGES: &str = "*Changes*";
    pub const SCRATCH: &str = "[scratch]";
    pub const AI: &str = "*AI*";
    pub const AI_INPUT: &str = "*ai-input*";
}

/// What kind of content this buffer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BufferKind {
    /// Normal text editing buffer (backed by rope).
    Text,
    /// AI conversation buffer (backed by structured entries, not rope).
    Conversation,
    /// Rendered preview of org/markdown (read-only).
    Preview,
    /// In-editor log viewer (*Messages* buffer). Read-only, live view.
    Messages,
    /// Knowledge-base viewer (`*Help*` / `*KB*`). Body rendered live from the KB.
    Kb,
    /// Terminal emulator buffer. Rendering is driven by an external
    /// `ShellTerminal` (lives in `mae` binary, not in core).
    Shell,
    /// DAP debug panel — read-only dashboard showing threads, stack frames,
    /// scopes, and variables from `DebugState`.
    Debug,
    /// Startup dashboard — read-only buffer that shows the splash screen.
    /// Unlike `Text` scratch, this buffer always renders the splash overlay.
    Dashboard,
    /// Git status "porcelain" UI (Phase 6 M5).
    GitStatus,
    /// Visual scene-graph buffer (Phase 1 Visual Debugger).
    Visual,
    /// File tree sidebar — project-level directory browser.
    FileTree,
    /// AI-generated unified diff view (read-only).
    Diff,
    /// Agenda view — cross-file TODO list (read-only).
    Agenda,
    /// Interactive demo buffer — editable but not saveable.
    Demo,
    /// Shell select buffer — read-only snapshot of shell scrollback for
    /// vim-style selection and yanking.
    ShellSelect,
    /// Module list/detail buffer — `:describe-module` output.
    /// Read-only, Enter navigates to module detail.
    Modules,
    /// `*Notifications*` attention buffer (ADR-024) — magit-style list of
    /// outstanding + recently-resolved notifications with at-point actions.
    Notifications,
    /// `*KB Sharing*` management buffer — magit-style list of shared/joined KBs
    /// with members, roles, policy, and pending requests + at-point actions.
    KbSharing,
    /// Native KB graph view (`*KB Graph*`) — a force-directed local
    /// ego-network around a KB node, rendered via `GraphView`'s flattened
    /// `VisualElement`s (GUI) or a textual neighborhood fallback (TUI). See
    /// the KB-graph-view architecture plan's "Part C".
    Graph,
}

impl BufferKind {
    /// Kinds that belong in dedicated side windows — never valid as a
    /// kill-buffer fallback or AI file-open target for editing windows.
    ///
    /// This is also the set `Editor::is_dedicated_window` consults to keep
    /// `display_buffer_for_agent`'s step-2 "commandeer a non-focused,
    /// non-dedicated window" scan from silently repurposing a human's
    /// manually-opened window of one of these kinds for unrelated
    /// agent-triggered content.
    ///
    /// `Kb` and `Shell` were added alongside the `DrivenWindow` unification
    /// (see `crate::driven_window`): both are windows a human deliberately
    /// keeps open and returns to — a KB reading position navigated several
    /// links deep, or a terminal with a live running process — so an
    /// unrelated agent action (e.g. `open_file`) converting either into a
    /// text-file pane out from under the human is a real, separate bug, not
    /// just a side effect of the missing window-tracking unification.
    /// `Notifications` was deliberately left out: it's a transient
    /// "surface, act, dismiss" attention-bus buffer (ADR-024), not a
    /// long-lived reading/working position a human returns to the way they
    /// do a KB pane or a shell session — it does not carry the same
    /// "silently destroyed human state" risk if reused by another action.
    /// `Graph` (the native KB graph view, Part C) was added for the same
    /// reason as `Kb`/`Shell`: a human deliberately keeps it open as a
    /// persistent navigation panel, so it must not be silently commandeered
    /// by an unrelated agent-triggered `open_file`/etc.
    pub fn is_sidebar(&self) -> bool {
        matches!(
            self,
            BufferKind::FileTree
                | BufferKind::Conversation
                | BufferKind::Debug
                | BufferKind::Messages
                | BufferKind::Dashboard
                | BufferKind::ShellSelect
                | BufferKind::Kb
                | BufferKind::Shell
                | BufferKind::Graph
        )
    }
}

/// A single edit operation, stored for undo/redo.
///
/// Emacs lesson: undo.c uses an unbounded cons-list truncated at GC time.
/// We use explicit action records with bounded stacks and standard undo/redo
/// semantics (redo stack cleared on new edit).
#[derive(Debug, Clone)]
pub enum EditAction {
    InsertChar {
        pos: usize,
        ch: char,
    },
    DeleteChar {
        pos: usize,
        ch: char,
    },
    InsertRange {
        pos: usize,
        text: String,
    },
    DeleteRange {
        pos: usize,
        text: String,
    },
    /// A group of actions that undo/redo as a single unit.
    Group(Vec<EditAction>),
}

/// Per-buffer option overrides (Emacs buffer-local variables / Vim setlocal).
///
/// Each field is `Option<T>`: `None` means "use the global Editor default",
/// `Some(v)` means this buffer overrides the global value. Access via
/// `Editor::effective_word_wrap()` and friends, never read `editor.word_wrap`
/// directly when a per-buffer check is needed.
#[derive(Debug, Clone, Default)]
pub struct BufferLocalOptions {
    pub word_wrap: Option<bool>,
    pub line_numbers: Option<bool>,
    pub relative_line_numbers: Option<bool>,
    pub break_indent: Option<bool>,
    pub show_break: Option<String>,
    pub heading_scale: Option<bool>,
    pub link_descriptive: Option<bool>,
    pub render_markup: Option<bool>,
    pub inline_images: Option<bool>,
}

impl BufferLocalOptions {
    /// The buffer-local override of the option `name` (canonical registry name):
    /// `None` when the option cannot be set per buffer, `Some(None)` when it
    /// can but is not overridden here.
    pub fn get(&self, name: &str) -> Option<Option<String>> {
        // Destructured so a new field cannot be left out.
        let Self {
            word_wrap,
            line_numbers,
            relative_line_numbers,
            break_indent,
            show_break,
            heading_scale,
            link_descriptive,
            render_markup,
            inline_images,
        } = self;
        let flag = |value: &Option<bool>| value.map(|v| v.to_string());
        Some(match name {
            "word_wrap" => flag(word_wrap),
            "line_numbers" => flag(line_numbers),
            "relative_line_numbers" => flag(relative_line_numbers),
            "break_indent" => flag(break_indent),
            "show_break" => show_break.clone(),
            "heading_scale" => flag(heading_scale),
            "link_descriptive" => flag(link_descriptive),
            "render_markup" => flag(render_markup),
            "inline_images" => flag(inline_images),
            _ => return None,
        })
    }

    /// Merge defaults into this set, only filling in fields that are currently None.
    pub fn apply_defaults(&mut self, defaults: &BufferLocalOptions) {
        if self.word_wrap.is_none() {
            self.word_wrap = defaults.word_wrap;
        }
        if self.line_numbers.is_none() {
            self.line_numbers = defaults.line_numbers;
        }
        if self.relative_line_numbers.is_none() {
            self.relative_line_numbers = defaults.relative_line_numbers;
        }
        if self.break_indent.is_none() {
            self.break_indent = defaults.break_indent;
        }
        if self.show_break.is_none() {
            self.show_break = defaults.show_break.clone();
        }
        if self.heading_scale.is_none() {
            self.heading_scale = defaults.heading_scale;
        }
        if self.link_descriptive.is_none() {
            self.link_descriptive = defaults.link_descriptive;
        }
        if self.render_markup.is_none() {
            self.render_markup = defaults.render_markup;
        }
        if self.inline_images.is_none() {
            self.inline_images = defaults.inline_images;
        }
    }
}

/// Rope-backed text buffer with undo history.
///
/// Emacs lesson: point (cursor) is per-window, not per-buffer. Two windows can
/// view the same buffer at different positions. Cursor state lives on `Window`.
///
/// Design: lean struct, pure state mutation, no I/O dependencies beyond std::fs.
/// All operations are designed to be called programmatically by an AI agent.
///
/// Future (ADR-006): Collaborative buffers will gain a `sync_doc: Option<Arc<yrs::Doc>>`
/// field. Local edits generate yrs transactions; remote changes rebuild the rope
/// via the `mae-sync` bridge. The ropey rope remains the rendering source.
pub struct Buffer {
    rope: Rope,
    file_path: Option<PathBuf>,
    pub modified: bool,
    pub name: String,
    pub kind: BufferKind,
    /// Read-only buffers reject all edit operations. Set for Help, Messages.
    pub read_only: bool,
    /// Mode-specific state. Replaces 6 scattered Option<T> fields.
    pub view: BufferView,
    undo_stack: Vec<EditAction>,
    redo_stack: Vec<EditAction>,
    /// When non-None, edits accumulate here instead of the undo stack directly.
    /// `end_undo_group()` flushes them as a single `EditAction::Group`.
    undo_group_acc: Option<Vec<EditAction>>,
    /// How many `begin_undo_group()` calls are not yet ended.
    undo_group_depth: usize,
    /// One of those levels belongs to an insert session.
    insert_group: bool,
    /// An insert session here lost focus, and resumes if Insert mode returns.
    pub(crate) insert_suspended: bool,
    /// Undo stack depth at last save. When undo/redo brings the stack back to
    /// this depth, the buffer is considered unmodified (Vim/Emacs behavior).
    /// `None` means never saved (new buffer) — only explicit save clears modified.
    saved_undo_depth: Option<usize>,
    /// Content hash at last save for CRDT buffers. Used instead of
    /// `saved_undo_depth` because CRDT state vectors are monotonically
    /// increasing (undo creates new operations, advancing the vector).
    /// Content hash comparison is the correct "is file clean?" check.
    saved_content_hash: Option<String>,
    /// Last known modification time of the backing file on disk.
    /// Used by auto-reload to detect external changes.
    pub file_mtime: Option<SystemTime>,
    /// SHA-256 hash of the file content at last load/save.
    /// Used for content-hash verification — catches mtime failures
    /// (sub-second edits, NFS clock skew, containers with wrong time).
    pub content_hash: Option<String>,
    /// Project root associated with this buffer, detected from its file path.
    /// When set, `Editor::active_project_root()` prefers this over the
    /// editor-wide `project` field, enabling per-buffer project context.
    pub project_root: Option<PathBuf>,
    /// Per-buffer git branch, lazily populated on focus change.
    /// Status bar prefers this over the global `Editor.git_branch`.
    pub git_branch: Option<String>,
    /// Whether this is an AI agent shell (spawned by `open-ai-agent`).
    /// Agent shells are auto-closed when the process exits.
    pub agent_shell: bool,
    // @ai-caution: [rendering] Fold boundaries are NOT adjusted on line
    // insert/delete. Code that modifies buffer content near folds must
    // invalidate fold state. After structural edits, refresh with `zx`.
    /// Line indices that are currently folded (hidden).
    /// NOTE: Fold boundaries are NOT adjusted on line insert/delete.
    /// After structural edits, refresh folds with `zx`. A proper fix
    /// (Emacs-style overlays with anchor tracking) is deferred.
    pub folded_ranges: Vec<(usize, usize)>,
    /// Monotonic counter incremented on every rope mutation. Used by
    /// `SyntaxMap` to detect stale cached spans without external
    /// invalidation calls.
    pub generation: u64,
    /// Focus-order sequence number, bumped from `Editor::buffer_focus_seq`
    /// in `sync_mode_to_buffer()` on every focus/buffer change. `0` means
    /// never explicitly focused (a brand-new buffer), which naturally sorts
    /// after ones that have been -- correct MRU semantics. Drives
    /// `switch-buffer`'s empty-query default ordering (usability gap, no
    /// tracked issue).
    pub last_focused: u64,
    /// Per-buffer mode persistence (evil-mode pattern).  When switching away
    /// from a buffer the editor saves its current mode here; switching back
    /// restores it so that e.g. a Shell buffer in Normal mode stays Normal.
    pub saved_mode: Option<crate::Mode>,
    /// Narrowed view: when set, only lines in `[start, end)` are visible.
    /// Rendering and cursor movement are clamped to this range.
    pub narrowed_range: Option<(usize, usize)>,
    /// Line indices modified since the last save. Used by gutter rendering
    /// to show change markers. Cleared on `save()`.
    pub changed_lines: HashSet<usize>,
    /// Per-line git diff status (vs HEAD). Populated on file open/save.
    pub git_diff_lines: HashMap<usize, crate::render_common::gutter::GitLineStatus>,
    /// Detected link spans in the buffer content. Populated lazily by
    /// the renderer for conversation and shell buffers.
    pub link_spans: Vec<crate::link_detect::LinkSpan>,
    /// Global fold cycle state: 0 = SHOW ALL, 1 = OVERVIEW, 2 = CONTENTS.
    /// Cycled by Shift-TAB in org/markdown buffers (Doom Emacs pattern).
    pub global_fold_state: u8,
    /// Per-buffer option overrides (Emacs buffer-local / Vim setlocal).
    pub local_options: BufferLocalOptions,
    /// Display regions: byte ranges with display overrides (link concealment, etc.).
    /// Rebuilt lazily when `display_regions_gen != generation`.
    pub display_regions: Vec<crate::display_region::DisplayRegion>,
    /// Generation at which `display_regions` were last computed.
    pub display_regions_gen: u64,
    /// Set of line indices where images are individually collapsed (Tab toggle).
    pub collapsed_images: HashSet<usize>,
    /// Where to resolve image paths from when this buffer has no `file_path`.
    ///
    /// A KB node buffer deliberately has no file (ADR-092: its content is the
    /// node, not a file), and image resolution keyed on `file_path.parent()` —
    /// so `compute_image_regions` returned nothing and **no image ever
    /// previewed while editing a node**, not even one referenced by absolute
    /// path. This is the fallback, not an override: a real file's own directory
    /// still wins.
    pub image_base_dir: Option<PathBuf>,
    /// Cached degradation status. Set on file open; avoids re-scanning every frame.
    /// `None` = not yet evaluated, `Some(true)` = large file mode.
    pub degraded: Option<bool>,
    /// When set, display regions need recomputation but we're debouncing.
    /// Recomputation happens once 150ms have elapsed since this instant.
    pub display_regions_dirty_since: Option<std::time::Instant>,
    /// Cursor byte offset for org-appear reveal. When the cursor is inside a
    /// display region, that region is suppressed so raw text is visible.
    /// Set per-frame from the focused window's cursor position. `None` = no reveal.
    pub display_reveal_cursor: Option<usize>,
    /// Swap file state for crash recovery (Emacs-style autosave).
    pub swap: crate::swap::SwapState,
    /// Cached visual row counts for scroll computation.
    /// Invalidated automatically by generation/display_regions_gen changes
    /// and explicitly when wrap-affecting options change.
    pub visual_rows_cache: Option<VisualRowsCache>,
    /// When set, this buffer is an edit-special buffer for a babel src block.
    /// `SPC m '` (or `C-c '`) commits changes back to the source buffer.
    pub babel_edit_source: Option<BabelEditContext>,
    /// Collaborative document address. Determines save policy and identity
    /// for cross-session CRDT stability. Set on share or join.
    pub doc_address: Option<mae_sync::DocAddress>,
    /// Collaborative doc_id used for remote update routing. Set during share/join.
    /// Buffer names may differ from doc_ids (e.g. buffer "main.rs" vs doc_id
    /// "file:abc123/src/main.rs"), so we store the doc_id explicitly.
    pub collab_doc_id: Option<String>,
    /// True when the buffer's collab connection was lost but CRDT state is preserved.
    /// Local edits accumulate; on reconnect, resync merges them with server state.
    pub collab_offline: bool,
    /// True when this client is the sharer (authoritative saver) for this collab doc.
    /// Joiners have this set to `false` and save locally only (no `save_intent` broadcast).
    pub collab_is_sharer: bool,
    /// Collaborative sync document. When Some, edits generate yrs updates for broadcast.
    pub sync_doc: Option<mae_sync::text::TextSync>,
    /// Pending sync updates generated by local edits (drained by MCP broadcaster).
    ///
    /// Expected bounds: ~10 entries max between 100ms drain ticks (10 inserts ×
    /// ~50 bytes each ≈ 500 bytes). A warning fires if this exceeds 1000 entries,
    /// which indicates the drain loop is stalled or disconnected.
    pub pending_sync_updates: Vec<Vec<u8>>,
    /// Names this buffer's text as a whole: unique across buffers, and
    /// renewed by every whole-text replacement (not by edits).
    text_epoch: u64,
}

fn next_text_epoch() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Context for a babel edit-special buffer (Emacs `C-c '` / `org-edit-special`).
/// Tracks the source buffer and block location so changes can be written back.
#[derive(Debug, Clone)]
pub struct BabelEditContext {
    /// Buffer index of the source org file; `None` once it has been removed.
    pub source_buffer: Option<usize>,
    /// Line range of the src block in the source buffer (begin_src..end_src, inclusive).
    pub block_line_range: (usize, usize),
    /// Character range (ropey char-index, not byte offset) of the body
    /// within the source buffer.
    pub body_char_range: (usize, usize),
    /// The source's [`Buffer::text_epoch`] when the block was opened: a
    /// different one means the ranges above are stale.
    pub source_epoch: u64,
    /// The source's `generation` then: while it is unchanged,
    /// `body_char_range` is still the block's body.
    pub source_generation: u64,
    /// The block's `#+begin_src` line and body then, by which it is found
    /// again in an edited source.
    pub header: String,
    pub body: String,
    /// Whether no other block had the same line and body then.
    pub unique: bool,
    /// Block name (for status display).
    pub block_name: Option<String>,
    /// Language (for restoring context).
    pub language: String,
}

/// Cached visual-row counts for a contiguous range of buffer lines.
/// Used by scroll pre-computation to avoid recomputing wrap rows every frame.
pub struct VisualRowsCache {
    pub generation: u64,
    pub display_regions_gen: u64,
    pub text_width: usize,
    pub break_indent: bool,
    pub show_break_width: usize,
    pub heading_scale: bool,
    pub line_start: usize,
    /// Visual text rows per line (capped at 255). Does NOT include image rows.
    pub rows: Vec<u8>,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffer {
    pub fn new() -> Self {
        Buffer {
            text_epoch: next_text_epoch(),
            rope: Rope::new(),
            file_path: None,
            modified: false,
            name: String::from("[scratch]"),
            kind: BufferKind::Text,
            read_only: false,
            view: BufferView::None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            undo_group_acc: None,
            undo_group_depth: 0,
            insert_group: false,
            insert_suspended: false,
            saved_undo_depth: None,
            saved_content_hash: None,
            file_mtime: None,
            content_hash: None,
            project_root: None,
            git_branch: None,
            agent_shell: false,
            folded_ranges: Vec::new(),
            generation: 0,
            last_focused: 0,
            saved_mode: None,
            narrowed_range: None,
            changed_lines: HashSet::new(),
            git_diff_lines: HashMap::new(),
            link_spans: Vec::new(),
            global_fold_state: 0,
            local_options: BufferLocalOptions::default(),
            display_regions: Vec::new(),
            display_regions_gen: u64::MAX, // force initial compute
            collapsed_images: HashSet::new(),
            image_base_dir: None,
            degraded: None,
            display_regions_dirty_since: None,
            display_reveal_cursor: None,
            swap: crate::swap::SwapState::default(),
            visual_rows_cache: None,
            babel_edit_source: None,
            doc_address: None,
            collab_doc_id: None,
            collab_offline: false,
            collab_is_sharer: false,
            sync_doc: None,
            pending_sync_updates: Vec::new(),
        }
    }

    /// Recompute display regions for link concealment, inline images, and
    /// tab expansion (#353). Called when buffer generation changes,
    /// `link_descriptive`/`inline_images` toggle, or `tab_width` changes.
    pub fn recompute_display_regions(
        &mut self,
        link_descriptive: bool,
        inline_images: bool,
        tab_width: usize,
    ) {
        self.display_regions.clear();
        self.display_regions_gen = self.generation;

        // Only text buffers have display regions.
        if self.kind != BufferKind::Text {
            return;
        }

        let ext = self
            .file_path
            .as_ref()
            .and_then(|p| p.extension())
            .and_then(|e| e.to_str());

        let source: String = self.rope.chars().collect();

        if link_descriptive {
            self.display_regions = crate::display_region::compute_link_regions(&source, true, ext);
        }

        // Append image regions when inline_images is enabled. Resolved by
        // the caller (`Editor::inline_images_for`, global + buffer-local
        // override) and passed in — mirrors `link_descriptive` above; a
        // `Buffer` has no reference back to `Editor` to resolve its own
        // global fallback, so this must never read
        // `self.local_options.inline_images` directly with a hardcoded
        // default (that silently ignored the `inline_images` global/
        // `:set`/`:setl` entirely).
        if inline_images {
            let base_dir = self
                .file_path
                .as_ref()
                .and_then(|p| p.parent())
                .or(self.image_base_dir.as_deref());
            let image_regions = crate::display_region::compute_image_regions(
                &source,
                ext,
                base_dir,
                &self.collapsed_images,
            );
            self.display_regions.extend(image_regions);
        }

        // Tab expansion (#353) is NOT feature-gated like link_descriptive/
        // inline_images above -- those are opt-in cosmetic conveniences, a
        // literal tab rendering as an invisible, misaligned cell is a
        // baseline correctness bug that must always be fixed regardless of
        // those settings.
        let tab_regions = crate::display_region::compute_tab_regions(&source, tab_width);
        self.display_regions.extend(tab_regions);

        // Re-sort by byte_start so regions from all three sources stay
        // ordered for rendering (`apply_display_regions_to_line` requires
        // sorted input).
        self.display_regions.sort_by_key(|r| r.byte_start);
    }

    /// Resolve `line_idx`'s DISPLAY text (with active display regions —
    /// link concealment, inline images, tab expansion #353 — substituted
    /// in) plus the DISPLAY column corresponding to rope column `rope_col`
    /// on that line. Cursor-positioning code (`crates/renderer/src/cursor.rs`,
    /// the GUI equivalent) MUST measure display width against this, not the
    /// raw rope line text — otherwise cursor placement drifts out of sync
    /// with what `buffer_render.rs` actually draws (#353's own explicit
    /// requirement: "cursor column math needs to agree with the renderer's
    /// expansion"). Mirrors the exact has-regions/apply/rope_col_to_display_col
    /// sequence `buffer_render.rs` already uses for drawing — one place this
    /// logic lives, not reimplemented per call site (CLAUDE.md principle #8).
    ///
    /// Fast path: returns the raw line text + `rope_byte_col` unchanged when
    /// no active region overlaps this line (the common case — most lines have
    /// no tabs, links, or images).
    ///
    /// ADR-087 Rule 4: `rope_byte_col` in and the returned column out are both
    /// **byte** offsets — the first into the rope line, the second into the
    /// returned display string. Take the display width of the prefix
    /// (`display_width_with(&text[..col], policy)`); do **not** feed the
    /// result to `display_width_up_to_grapheme`, which wants a grapheme index.
    pub fn display_text_and_col(&self, line_idx: usize, rope_byte_col: usize) -> (String, usize) {
        let rope = self.rope();
        if line_idx >= rope.len_lines() {
            return (String::new(), rope_byte_col);
        }
        let line_str: String = rope
            .line(line_idx)
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .collect();
        if self.display_regions.is_empty() {
            return (line_str, rope_byte_col);
        }

        let effective_regions = crate::display_region::regions_with_cursor_reveal(
            &self.display_regions,
            self.display_reveal_cursor,
        );
        let line_char_start = rope.line_to_char(line_idx);
        let line_byte_start = rope.char_to_byte(line_char_start);
        let line_byte_end = rope.char_to_byte(line_char_start + line_str.chars().count());
        let start_idx = effective_regions.partition_point(|r| r.byte_end <= line_byte_start);
        let has_regions = effective_regions
            .get(start_idx)
            .is_some_and(|r| r.byte_start < line_byte_end);
        if !has_regions {
            return (line_str, rope_byte_col);
        }

        let chars: Vec<char> = line_str.chars().collect();
        let (display_chars, rope_col_map) = crate::display_region::apply_display_regions_to_line(
            &chars,
            line_byte_start,
            line_byte_end,
            &effective_regions,
        );
        let display_str: String = display_chars.iter().collect();
        // Rule 1: rope byte col -> display CHAR col -> display BYTE col. Two
        // domain crossings, each an explicit named conversion.
        let display_char_col =
            crate::display_region::rope_col_to_display_col(rope_byte_col, &rope_col_map);
        let display_byte_col =
            crate::grapheme::char_idx_to_byte_idx(&display_str, display_char_col);
        (display_str, display_byte_col)
    }

    /// Create a dashboard buffer (startup splash screen).
    pub fn new_dashboard() -> Self {
        Buffer {
            name: String::from("[dashboard]"),
            kind: BufferKind::Dashboard,
            read_only: true,
            ..Self::new()
        }
    }

    /// Create a conversation buffer (AI interaction pane).
    /// Word-wrap is enabled by default — prose reads better wrapped.
    pub fn new_conversation(name: impl Into<String>) -> Self {
        Buffer {
            name: name.into(),
            kind: BufferKind::Conversation,
            view: BufferView::Conversation(Box::default()),
            local_options: BufferLocalOptions {
                word_wrap: Some(true),
                ..Default::default()
            },
            ..Self::new()
        }
    }

    /// Create a messages buffer (live view of the in-editor log).
    /// Word-wrap is enabled by default — log messages are prose.
    pub fn new_messages() -> Self {
        Buffer {
            name: String::from("*Messages*"),
            kind: BufferKind::Messages,
            read_only: true,
            local_options: BufferLocalOptions {
                word_wrap: Some(true),
                ..Default::default()
            },
            ..Self::new()
        }
    }

    /// Create a KB buffer viewing a KB node.
    /// Word-wrap is enabled by default — KB text is prose.
    pub fn new_kb(start_node_id: impl Into<String>) -> Self {
        Buffer {
            name: String::from("*KB*"),
            kind: BufferKind::Kb,
            read_only: true,
            view: BufferView::Kb(Box::new(KbView::new(start_node_id.into()))),
            local_options: BufferLocalOptions {
                word_wrap: Some(true),
                ..Default::default()
            },
            ..Self::new()
        }
    }

    /// Create a shell (terminal emulator) buffer.
    pub fn new_shell(name: impl Into<String>) -> Self {
        Buffer {
            name: name.into(),
            kind: BufferKind::Shell,
            read_only: true,
            ..Self::new()
        }
    }

    /// Create a file tree sidebar buffer.
    pub fn new_file_tree(root: &std::path::Path) -> Self {
        Buffer {
            name: String::from(" File Tree "),
            kind: BufferKind::FileTree,
            read_only: true,
            view: BufferView::FileTree(Box::new(FileTree::open(root))),
            ..Self::new()
        }
    }

    /// Create a debug panel buffer.
    pub fn new_debug() -> Self {
        Buffer {
            name: String::from("*Debug*"),
            kind: BufferKind::Debug,
            read_only: true,
            view: BufferView::Debug(Box::default()),
            ..Self::new()
        }
    }

    /// Create a native KB graph view buffer (Part C Phase 1).
    pub fn new_graph() -> Self {
        Buffer {
            name: String::from(buffer_names::KB_GRAPH),
            kind: BufferKind::Graph,
            read_only: true,
            view: BufferView::Graph(Box::default()),
            ..Self::new()
        }
    }

    pub fn from_file(path: &Path) -> std::io::Result<Self> {
        let content = fs::read_to_string(path)?;
        let hash = compute_content_hash(&content);
        let rope = Rope::from_str(&content);
        let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        let project_root = crate::project::detect_project_root(path);
        Ok(Buffer {
            rope,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            file_path: Some(path.to_path_buf()),
            file_mtime: mtime,
            content_hash: Some(hash),
            project_root,
            saved_undo_depth: Some(0),
            ..Self::new()
        })
    }

    /// `#[must_use]`: silently ignoring a failed save loses the user's
    /// changes without any indication they weren't written to disk.
    #[must_use = "a failed save silently loses the user's changes if ignored"]
    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(ref path) = self.file_path {
            // Atomic, and the file keeps what it is: a link stays a link (the
            // target is rewritten) and the mode and ownership carry over.
            crate::atomic_file::write_atomic(path, |out| {
                for chunk in self.rope.chunks() {
                    out.write_all(chunk.as_bytes())?;
                }
                Ok(())
            })
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => std::io::Error::other(format!(
                    "Cannot save: the directory for '{}' does not exist",
                    path.display()
                )),
                std::io::ErrorKind::PermissionDenied => std::io::Error::other(format!(
                    "Cannot save: permission denied for '{}'",
                    path.display()
                )),
                _ => e,
            })?;
            self.modified = false;
            self.saved_undo_depth = Some(self.undo_stack.len());
            // changed_lines persist across saves — cleared on revert/reload.
            self.file_mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
            // Recompute content hash after successful save.
            let text: String = self.rope.chars().collect();
            self.content_hash = Some(compute_content_hash(&text));
            // For CRDT buffers, save the content hash for modified flag
            // tracking. State vectors can't be used because CRDT undo creates
            // new operations that advance the state vector monotonically.
            if self.sync_doc.is_some() {
                self.saved_content_hash = self.content_hash.clone();
            }
            Ok(())
        } else {
            Err(std::io::Error::other("No file path set"))
        }
    }

    pub fn set_file_path(&mut self, path: PathBuf) {
        self.name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.file_path = Some(path);
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    /// Replace the entire rope content (used by `:recover` from swap file).
    ///
    /// Callers go through [`crate::Editor::replace_buffer_rope`].
    pub(crate) fn replace_rope(&mut self, rope: Rope) {
        self.rope = rope;
        // The result is not what was loaded or saved, at any undo depth.
        self.saved_undo_depth = None;
        // Rebuild sync doc and queue broadcast if enabled.
        self.sync_rebuild_from_rope();
        self.bump_generation();
        self.renew_text_epoch();
        self.drop_line_ranges();
        self.drop_undo_history();
    }

    /// Undo history holds offsets into the text being replaced. An open group
    /// stays open, empty, so that whoever began it can still end it.
    fn drop_undo_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        if let Some(group) = &mut self.undo_group_acc {
            group.clear();
        }
    }

    /// `Err` when a file's text must not replace this buffer's: the buffer is a
    /// shared document, whose content is the CRDT and not this client's copy on
    /// disk (ADR-007).
    ///
    /// The message names no way round it on purpose: closing the buffer and
    /// reopening the file would leave it unshared and lose any update not yet
    /// sent, which is not a step to suggest in passing.
    pub fn refuse_disk_text(&self) -> Result<(), String> {
        if self.sync_doc.is_none() {
            return Ok(());
        }
        Err(format!(
            "'{}' is shared: its text is the shared document, not the file on disk, so it is not \
             loaded from disk. Change it by editing the buffer",
            self.name
        ))
    }

    /// Check whether the backing file has been modified externally since we
    /// last loaded or saved it.
    pub fn check_disk_changed(&self) -> bool {
        let Some(ref path) = self.file_path else {
            return false;
        };
        let Some(stored) = self.file_mtime else {
            return false;
        };
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        let Ok(disk_mtime) = meta.modified() else {
            return false;
        };
        disk_mtime > stored
    }

    /// Check if the file on disk has different content than what we last
    /// loaded/saved, using SHA-256 content hashing. This catches cases
    /// where mtime comparison fails (sub-second edits, NFS clock skew).
    ///
    /// Returns `true` if the file has been externally modified.
    pub fn check_disk_changed_by_hash(&self) -> bool {
        let Some(ref path) = self.file_path else {
            return false;
        };
        let Some(ref stored_hash) = self.content_hash else {
            return false;
        };
        let Ok(content) = fs::read_to_string(path) else {
            return false;
        };
        let disk_hash = compute_content_hash(&content);
        &disk_hash != stored_hash
    }

    /// Record disk state after a WRITE this buffer already knows about and
    /// endorses — a self-inflicted change, not an external one. Updates
    /// `file_mtime` (re-stat the path) and `content_hash` (from `content`,
    /// the string that was actually written — no extra disk read) so
    /// `check_disk_changed`/`check_disk_changed_by_hash` don't independently
    /// re-derive "changed externally" on the next freshness check and fire a
    /// spurious reload prompt (#316: a KB activity-tracking write to this
    /// buffer's own `:PROPERTIES:` drawer was indistinguishable from a real
    /// external edit).
    ///
    /// Deliberately does NOT touch `rope`, `modified`, or undo history — the
    /// buffer's own in-progress edits (if any) are unrelated to a drawer-only
    /// rewrite of whatever was last saved to disk, unlike `reload_from_disk`
    /// which replaces the buffer's visible content wholesale.
    pub fn resync_after_external_write(&mut self, content: &str) {
        self.content_hash = Some(compute_content_hash(content));
        if let Some(ref path) = self.file_path {
            self.file_mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
        }
    }

    /// Reload buffer contents from its backing file. Returns Ok(()) on
    /// success, Err if file_path is None, the read fails, or the buffer is
    /// shared ([`Buffer::refuse_disk_text`]). Clears the modified flag and
    /// undo/redo history.
    ///
    /// Callers go through [`crate::Editor::reload_buffer`], which also drops
    /// the editor state that refers to the old text.
    #[must_use = "ignoring a failed reload silently leaves the buffer's on-screen \
                  content out of sync with what the caller believes is on disk"]
    pub(crate) fn reload_from_disk(&mut self) -> std::io::Result<()> {
        self.refuse_disk_text().map_err(std::io::Error::other)?;
        let path = self
            .file_path
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No file path set"))?
            .clone();
        let content = fs::read_to_string(&path)?;
        self.content_hash = Some(compute_content_hash(&content));
        self.rope = Rope::from_str(&content);
        self.bump_generation();
        self.renew_text_epoch();
        self.drop_line_ranges();
        self.modified = false;
        self.changed_lines.clear();
        self.file_mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
        self.drop_undo_history();
        self.saved_undo_depth = Some(0);
        Ok(())
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// Replace the entire buffer contents. Used for read-only/generated buffers
    /// like *Messages*. Clears undo history.
    pub fn replace_contents(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        // Rebuild sync doc and queue broadcast if enabled.
        self.sync_rebuild_from_rope();
        self.bump_generation();
        self.renew_text_epoch();
        self.drop_undo_history();
    }

    /// See the `text_epoch` field.
    pub fn text_epoch(&self) -> u64 {
        self.text_epoch
    }

    fn renew_text_epoch(&mut self) {
        self.text_epoch = next_text_epoch();
    }

    /// Folds and narrowing name lines of a text that is gone.
    fn drop_line_ranges(&mut self) {
        self.folded_ranges.clear();
        self.narrowed_range = None;
    }

    // --- Text extraction ---

    /// Get the full text of a line, including trailing newline if present.
    pub fn line_text(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        self.rope.line(line).to_string()
    }

    /// Get text in a character range [char_start, char_end).
    pub fn text_range(&self, char_start: usize, char_end: usize) -> String {
        let start = char_start.min(self.rope.len_chars());
        let end = char_end.min(self.rope.len_chars());
        if start >= end {
            return String::new();
        }
        self.rope.slice(start..end).to_string()
    }

    // --- Metrics ---

    /// Total rope line count, including the phantom empty line that ropey
    /// adds after a trailing `\n`.
    ///
    /// Use for: **clamp_cursor** (insert mode needs the phantom line after
    /// pressing Enter at EOF), rope char/byte index lookups, and search
    /// iteration over all rope lines.
    ///
    /// Do NOT use for: navigation bounds (jump-to, marks, jumplist, go-to-line),
    /// scroll bounds, layout iteration, movement limits, gutter width, or
    /// "go to last line" — use `display_line_count()` instead.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Whether the undo stack is non-empty.
    pub fn has_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether the redo stack is non-empty.
    pub fn has_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Line count excluding the phantom empty line that ropey adds after
    /// a trailing `\n`.
    ///
    /// Use for: **cursor clamping and display** — scroll bounds, viewport
    /// limits, layout iteration, gutter width (line numbering), movement
    /// bounds (`move_down`, `G`, `goto-line`), mouse click clamping, cursor
    /// clamping, and any context where the user shouldn't land on or see the
    /// phantom line.
    ///
    /// Do NOT use for: rope char/byte index lookups that need the phantom
    /// line, or search iteration over all rope lines.
    pub fn display_line_count(&self) -> usize {
        let n = self.rope.len_lines();
        if n > 1 && self.rope.len_chars() > 0 && self.rope.char(self.rope.len_chars() - 1) == '\n' {
            n - 1
        } else {
            n
        }
    }

    /// Given a line, find the next visible line going forward (skipping folds).
    /// Returns `line + 1` if the next line is visible, or jumps past fold ends.
    pub fn next_visible_line(&self, line: usize) -> usize {
        let mut next = line + 1;
        // If next lands inside a fold, skip to the fold end.
        for (start, end) in &self.folded_ranges {
            if next > *start && next < *end {
                next = *end;
            }
        }
        next
    }

    /// Given a line, find the previous visible line going backward (skipping folds).
    /// Returns `line - 1` if visible, or jumps before fold starts.
    pub fn prev_visible_line(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        let mut prev = line - 1;
        // If prev lands inside a fold, skip to the fold start.
        for (start, end) in &self.folded_ranges {
            if prev > *start && prev < *end {
                prev = *start;
            }
        }
        prev
    }

    /// Narrow the buffer view to a range of lines `[start, end)`.
    pub fn narrow_to(&mut self, start: usize, end: usize) {
        let clamped_end = end.min(self.line_count());
        if start < clamped_end {
            self.narrowed_range = Some((start, clamped_end));
        }
    }

    /// Remove narrowing, restoring the full buffer view.
    pub fn widen(&mut self) {
        self.narrowed_range = None;
    }

    /// Check if a line is visible (not hidden by narrowing).
    pub fn is_line_visible(&self, line: usize) -> bool {
        match self.narrowed_range {
            Some((start, end)) => line >= start && line < end,
            None => true,
        }
    }

    /// Length of a line in **bytes**, excluding the trailing newline.
    ///
    /// ADR-087 Rule 4: this is the bound for `Window::cursor_col`, which is a
    /// byte offset from the start of its line. Callers that genuinely want a
    /// *character* count (a Scheme/MCP surface that documents chars, a
    /// ropey 1.x char-offset computation) must call [`Buffer::line_char_len`]
    /// instead — the two differ on every non-ASCII line, and picking the wrong
    /// one is exactly the domain-mixing bug class ADR-087 exists to close.
    pub fn line_byte_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let line_slice = self.rope.line(line);
        let len_chars = line_slice.len_chars();
        if len_chars == 0 {
            return 0;
        }
        let bytes = line_slice.len_bytes();
        if line_slice.char(len_chars - 1) == '\n' {
            // '\n' is one byte in UTF-8.
            bytes - 1
        } else {
            bytes
        }
    }

    /// Length of a line in **characters** (Unicode scalar values), excluding
    /// the trailing newline. The ropey-1.x-address-space counterpart to
    /// [`Buffer::line_byte_len`]; not a cursor column (ADR-087 Rule 4).
    pub fn line_char_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let line_slice = self.rope.line(line);
        let len = line_slice.len_chars();
        if len > 0 && line_slice.char(len - 1) == '\n' {
            len - 1
        } else {
            len
        }
    }

    /// The line's text with any trailing `\n`/`\r` stripped — the string whose
    /// byte offsets `Window::cursor_col` indexes into.
    ///
    /// (`line_text` keeps the newline; this one does not. Cursor-column math
    /// must use *this* one, because `cursor_col == line_byte_len(row)` is the
    /// valid one-past-the-end position and the newline must not be part of it.)
    pub fn line_text_no_newline(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        let s: String = self.rope.line(line).into();
        s.trim_end_matches('\n').trim_end_matches('\r').to_string()
    }

    /// Check if a line is inside a folded range (hidden).
    pub fn is_line_folded(&self, line: usize) -> bool {
        self.folded_ranges
            .iter()
            .any(|(start, end)| line > *start && line < *end)
    }

    /// Find the fold end if this line is the start of a folded range.
    pub fn fold_end_at(&self, line: usize) -> Option<usize> {
        self.folded_ranges
            .iter()
            .find(|(s, _)| *s == line)
            .map(|(_, end)| *end)
    }

    /// Toggle fold at a given line. If the line is the start of a fold range,
    /// unfold it. If the line is inside a foldable range, fold it.
    pub fn toggle_fold_at(&mut self, line: usize, fold_ranges: &[(usize, usize)]) {
        // If this line starts an existing fold, remove it.
        if let Some(idx) = self.folded_ranges.iter().position(|(s, _)| *s == line) {
            self.folded_ranges.remove(idx);
            return;
        }
        // Find the innermost foldable range containing this line.
        let mut best: Option<(usize, usize)> = None;
        for &(start, end) in fold_ranges {
            if line >= start && line <= end && best.is_none_or(|(bs, be)| (end - start) < (be - bs))
            {
                best = Some((start, end));
            }
        }
        if let Some((start, end)) = best {
            // If already folded at this start, unfold.
            if let Some(idx) = self.folded_ranges.iter().position(|(s, _)| *s == start) {
                self.folded_ranges.remove(idx);
            } else {
                self.folded_ranges.push((start, end));
            }
        }
    }

    /// Fold all given ranges (zM).
    pub fn fold_all(&mut self, fold_ranges: &[(usize, usize)]) {
        self.folded_ranges.clear();
        self.folded_ranges.extend_from_slice(fold_ranges);
    }

    /// Unfold all ranges (zR).
    pub fn unfold_all(&mut self) {
        self.folded_ranges.clear();
    }

    // -----------------------------------------------------------------
    // ADR-087 Rule 4 — (row, byte_col) <-> rope offset conversions.
    //
    // `byte_col` is always a byte offset from the start of `row`, on a
    // grapheme-cluster boundary (see `snap_col_to_grapheme`). It is the
    // domain of `Window::cursor_col`, `Cursor::col`, `Vi::visual_anchor_col`
    // and every persisted column. Rope offsets come in two flavours because
    // ropey 1.x's editing API is char-addressed while everything MAE stores
    // or slices is byte-addressed; both conversions live here so no call site
    // reimplements `line_to_char(row) + col`, which was the pre-ADR-087 idiom
    // and is wrong the moment the line contains a non-ASCII character.
    // -----------------------------------------------------------------

    /// Absolute **byte** offset in the rope for `(row, byte_col)`.
    pub fn byte_offset_at(&self, row: usize, byte_col: usize) -> usize {
        if self.rope.len_bytes() == 0 {
            return 0;
        }
        let row = row.min(self.line_count().saturating_sub(1));
        let line_start = self.rope.line_to_byte(row);
        let line_end = line_start + self.rope.line(row).len_bytes();
        (line_start + byte_col)
            .min(line_end)
            .min(self.rope.len_bytes())
    }

    /// Absolute **char** offset in the rope for `(row, byte_col)`.
    ///
    /// The bridge from MAE's byte-domain cursor columns into ropey 1.x's
    /// char-addressed API (`Rope::insert`, `Rope::remove`, `Rope::slice`).
    /// Note the asymmetry in the name: the *input* column is bytes, the
    /// *output* offset is chars.
    pub fn char_offset_at(&self, row: usize, byte_col: usize) -> usize {
        if self.rope.len_chars() == 0 {
            return 0;
        }
        let byte_off = self.byte_offset_at(row, byte_col);
        self.rope.byte_to_char(self.floor_rope_byte(byte_off))
    }

    /// Convert an absolute **char** offset back to `(row, byte_col)`.
    pub fn row_col_from_offset(&self, offset: usize) -> (usize, usize) {
        let offset = offset.min(self.rope.len_chars().saturating_sub(1));
        let row = self.rope.char_to_line(offset);
        let line_start_byte = self.rope.line_to_byte(row);
        let byte = self.rope.char_to_byte(offset);
        (row, byte.saturating_sub(line_start_byte))
    }

    /// Byte column, within `row`, of the absolute **char** offset
    /// `char_offset`.
    ///
    /// Replaces the pre-ADR-087 idiom `char_offset - rope.line_to_char(row)`,
    /// which silently produced a *char* column that then got stored in a byte
    /// field. Unlike [`Buffer::row_col_from_offset`] this does not re-derive
    /// the row, so it keeps working at the very end of the buffer where that
    /// one clamps to `len_chars() - 1`.
    pub fn byte_col_of_char_offset(&self, row: usize, char_offset: usize) -> usize {
        let char_offset = char_offset.min(self.rope.len_chars());
        let byte = self.rope.char_to_byte(char_offset);
        let row = row.min(self.rope.len_lines().saturating_sub(1));
        byte.saturating_sub(self.rope.line_to_byte(row))
    }

    /// Convert an absolute **byte** offset back to `(row, byte_col)`.
    pub fn row_col_from_byte_offset(&self, byte_offset: usize) -> (usize, usize) {
        let byte_offset = self.floor_rope_byte(byte_offset.min(self.rope.len_bytes()));
        let row = self.rope.byte_to_line(byte_offset);
        let line_start_byte = self.rope.line_to_byte(row);
        (row, byte_offset.saturating_sub(line_start_byte))
    }

    /// Round an absolute rope byte offset down to the nearest char boundary.
    /// The rope-level counterpart of `grapheme::floor_char_boundary`.
    ///
    /// ropey's `byte_to_char` already rounds a mid-sequence byte down to the
    /// char containing it, so the round trip through the char domain *is* the
    /// floor operation — no byte-by-byte walk needed.
    fn floor_rope_byte(&self, byte: usize) -> usize {
        let b = byte.min(self.rope.len_bytes());
        self.rope.char_to_byte(self.rope.byte_to_char(b))
    }

    /// The next grapheme-cluster boundary at or after `byte_col` on `row`,
    /// clamped to the line's byte length. One "move right".
    pub fn next_grapheme_col(&self, row: usize, byte_col: usize) -> usize {
        let text = self.line_text_no_newline(row);
        let from = crate::grapheme::floor_char_boundary(&text, byte_col);
        crate::grapheme::next_grapheme_boundary(&text, from)
    }

    /// The previous grapheme-cluster boundary strictly before `byte_col` on
    /// `row`, clamped at 0. One "move left".
    pub fn prev_grapheme_col(&self, row: usize, byte_col: usize) -> usize {
        let text = self.line_text_no_newline(row);
        let from = crate::grapheme::floor_char_boundary(&text, byte_col.min(text.len()));
        crate::grapheme::prev_grapheme_boundary(&text, from)
    }

    /// Snap `byte_col` back to the grapheme-cluster boundary at or before it.
    ///
    /// The invariant enforcer for ADR-087 Rule 4: any column that came from
    /// arithmetic, from an external protocol, or from a restored session file
    /// passes through here before it becomes a cursor position, so
    /// `&line[..cursor_col]` can never split a cluster (let alone a UTF-8
    /// sequence).
    pub fn snap_col_to_grapheme(&self, row: usize, byte_col: usize) -> usize {
        let text = self.line_text_no_newline(row);
        crate::grapheme::snap_to_grapheme_boundary(&text, byte_col)
    }

    /// Convert a **char** column on `row` (ropey 1.x address space, an LSP
    /// `Position.character` under `utf-8`-less negotiation, or a legacy
    /// persisted session column) into a byte column.
    pub fn char_col_to_byte_col(&self, row: usize, char_col: usize) -> usize {
        let text = self.line_text_no_newline(row);
        crate::grapheme::char_idx_to_byte_idx(&text, char_col)
    }

    /// Convert a **display column** (terminal cells, e.g. a mouse click's
    /// screen column) on `row` into a byte column, landing on the
    /// grapheme-cluster boundary that *contains* that cell.
    ///
    /// The pre-ADR-087 idiom was `screen_col.min(line_len_in_chars)`, which
    /// silently equated three domains at once; a click on the right half of a
    /// CJK character resolved to the wrong character.
    ///
    /// @ai-caution: [rendering] This measures the RAW line, so a line with an
    /// active display region (tab expansion, link concealment) still resolves
    /// approximately — the same pre-existing gap the char-based version had.
    /// Fixing it needs the inverse of `display_text_and_col`, which is
    /// `display_region::display_col_to_rope_col` plus the region lookup;
    /// deliberately not folded in here with the ADR-087 Rule 4 migration.
    pub fn byte_col_for_display_col(
        &self,
        row: usize,
        display_col: usize,
        policy: crate::grapheme::WidthPolicy,
    ) -> usize {
        let text = self.line_text_no_newline(row);
        crate::grapheme::byte_offset_for_max_width_with(&text, display_col, policy)
    }

    /// Display width (terminal cells) of `row`'s text up to `byte_col`.
    /// The inverse direction of [`Buffer::byte_col_for_display_col`].
    pub fn display_col_for_byte_col(
        &self,
        row: usize,
        byte_col: usize,
        policy: crate::grapheme::WidthPolicy,
    ) -> usize {
        let text = self.line_text_no_newline(row);
        let b = crate::grapheme::floor_char_boundary(&text, byte_col);
        crate::grapheme::display_width_with(&text[..b], policy)
    }

    /// Convert a byte column on `row` into a **char** column.
    pub fn byte_col_to_char_col(&self, row: usize, byte_col: usize) -> usize {
        let text = self.line_text_no_newline(row);
        let b = crate::grapheme::floor_char_boundary(&text, byte_col);
        text[..b].chars().count()
    }

    /// Maximum number of undo entries to retain.
    const MAX_UNDO_ENTRIES: usize = 1000;

    /// Push an edit action onto the undo stack (or into the active group).
    fn push_undo(&mut self, action: EditAction) {
        if let Some(ref mut group) = self.undo_group_acc {
            group.push(action);
            return;
        }
        self.undo_stack.push(action);
        if self.undo_stack.len() > Self::MAX_UNDO_ENTRIES {
            let excess = self.undo_stack.len() - Self::MAX_UNDO_ENTRIES;
            self.undo_stack.drain(..excess);
        }
    }

    /// Begin accumulating edits into a single undo group.
    /// Call `end_undo_group()` to flush as one `EditAction::Group`.
    ///
    /// Groups nest: only the end matching the outermost begin flushes.
    pub fn begin_undo_group(&mut self) {
        if self.undo_group_depth == 0 {
            // An edit made before this group, by anyone, is not part of it.
            self.sync_undo_boundary();
        }
        self.undo_group_depth += 1;
        self.undo_group_acc.get_or_insert_with(Vec::new);
    }

    /// Open the insert session's group level, once however often it is asked.
    pub(crate) fn begin_insert_group(&mut self) {
        self.insert_suspended = false;
        if !self.insert_group {
            self.begin_undo_group();
            self.insert_group = true;
        }
    }

    /// Close the insert session's level, if this buffer holds one.
    pub(crate) fn end_insert_group(&mut self) {
        if std::mem::take(&mut self.insert_group) {
            self.end_undo_group();
        }
    }

    pub fn has_insert_group(&self) -> bool {
        self.insert_group
    }

    /// Set the open session's level aside, so that a nested session (a
    /// dot-repeat inside Insert mode) ends its own level and not this one.
    pub(crate) fn take_insert_group(&mut self) -> bool {
        std::mem::take(&mut self.insert_group)
    }

    pub(crate) fn restore_insert_group(&mut self, held: bool) {
        self.insert_group = held;
    }

    /// Whether we're inside a begin_undo_group/end_undo_group block.
    pub fn in_undo_group(&self) -> bool {
        self.undo_group_acc.is_some()
    }

    /// Mark a CRDT undo boundary on the active sync doc (if any).
    /// Called at normal-mode dispatch boundaries to separate undo items.
    pub fn sync_undo_boundary(&mut self) {
        if let Some(sync) = &mut self.sync_doc {
            sync.undo_reset();
        }
    }

    /// Flush the accumulated edits as a single undo entry.
    pub fn end_undo_group(&mut self) {
        if self.undo_group_depth > 0 {
            self.undo_group_depth -= 1;
            if self.undo_group_depth > 0 {
                return;
            }
        }
        if let Some(actions) = self.undo_group_acc.take() {
            if actions.len() == 1 {
                // Unwrap single-action groups for simplicity.
                self.undo_stack.push(actions.into_iter().next().unwrap());
            } else if !actions.is_empty() {
                self.undo_stack.push(EditAction::Group(actions));
            }
            self.redo_stack.clear();
        }
        // Mark a group boundary in the CRDT undo manager so subsequent
        // edits start a new stack item.
        if let Some(sync) = &mut self.sync_doc {
            sync.undo_reset();
        }
    }

    // --- Collaborative sync helpers ---

    /// Enable collaborative sync for this buffer.
    pub fn enable_sync(&mut self, client_id: u64) {
        let content = self.rope.to_string();
        let mut sync = mae_sync::text::TextSync::with_client_id(&content, client_id);
        sync.enable_undo();
        tracing::info!(
            client_id,
            content_len = content.len(),
            state_bytes = sync.encode_state().len(),
            "enable_sync: created sync doc"
        );
        self.sync_doc = Some(sync);
        self.saved_content_hash = None; // fresh sync, not yet saved
    }

    /// Load sync state from encoded bytes (join/resync path).
    ///
    /// Creates the sync doc directly from the server's full state bytes via
    /// `TextSync::from_state()` — no merge with existing content, preventing
    /// the duplication bug that occurs when `enable_sync()` + `apply_sync_update()`
    /// are used on a buffer that already has content.
    pub fn load_sync_state(
        &mut self,
        state_bytes: &[u8],
        client_id: u64,
    ) -> Result<(), mae_sync::SyncError> {
        let mut sync = mae_sync::text::TextSync::from_state_with_client_id(state_bytes, client_id)?;
        sync.enable_undo();
        self.rope = sync.rope().clone();
        self.sync_doc = Some(sync);
        self.pending_sync_updates.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        // An open group refers to the replaced text. Dropping it here also
        // frees a level a panic left open; a live insert session regroups.
        self.undo_group_acc = None;
        self.undo_group_depth = 0;
        self.insert_suspended |= std::mem::take(&mut self.insert_group);
        self.modified = false;
        self.saved_content_hash = None; // join path, not yet saved locally
        self.bump_generation();
        self.renew_text_epoch();
        self.drop_line_ranges();
        Ok(())
    }

    /// Disable sync, returning the final encoded state for persistence.
    pub fn disable_sync(&mut self) -> Option<Vec<u8>> {
        self.sync_doc.take().map(|s| s.encode_state())
    }

    /// Apply a remote sync update (from another client).
    /// Returns `Err` if sync is not enabled on this buffer.
    pub fn apply_sync_update(&mut self, update: &[u8]) -> Result<(), mae_sync::SyncError> {
        let Some(sync) = &mut self.sync_doc else {
            return Err(mae_sync::SyncError::Schema(
                "sync not enabled on this buffer".to_string(),
            ));
        };
        sync.apply_update(update)?;
        self.rope = sync.rope().clone();
        self.bump_generation();
        Ok(())
    }

    /// Merge a peer's full document state (a join of an already shared
    /// buffer). Unlike an incremental update it stands for a replaced text, so
    /// what refers to lines or to the old text goes with it.
    pub fn merge_full_state(&mut self, state: &[u8]) -> Result<(), mae_sync::SyncError> {
        self.apply_sync_update(state)?;
        self.renew_text_epoch();
        self.drop_line_ranges();
        Ok(())
    }

    /// Apply a remote sync update, ALSO adjusting `cursors` (char offsets) to
    /// account for the edit. The single home for cursor-adjustment-after-
    /// remote-apply — every caller that needs this used to reimplement its
    /// own (each independently buggy: two callers did no adjustment at all,
    /// and the one that did inferred the edit position by diffing ropes,
    /// which silently skipped same-length replacements). Sources the edit's
    /// exact position + char-length delta from `TextSync::apply_update_with_edit`
    /// (yrs's own transaction delta), not a diff.
    ///
    /// Cursors at or before the edit start are unaffected; cursors after shift
    /// by the edit's char delta, clamped to never land before the edit start
    /// (handles a cursor that was inside a deleted range). Returns the
    /// adjusted offsets in the same order as `cursors`. `Err` if sync is not
    /// enabled on this buffer.
    pub fn apply_sync_update_with_cursors(
        &mut self,
        update: &[u8],
        cursors: &[usize],
    ) -> Result<Vec<usize>, mae_sync::SyncError> {
        let Some(sync) = &mut self.sync_doc else {
            return Err(mae_sync::SyncError::Schema(
                "sync not enabled on this buffer".to_string(),
            ));
        };
        let edit = sync.apply_update_with_edit(update)?;
        self.rope = sync.rope().clone();
        self.bump_generation();
        let new_len = self.rope.len_chars();
        let adjusted = cursors
            .iter()
            .map(|&old_offset| match edit {
                None => old_offset.min(new_len),
                Some(e) => {
                    let shifted = if old_offset <= e.edit_start {
                        old_offset
                    } else {
                        // Shift by delta, but never before edit_start (handles
                        // a cursor that was inside a deleted range).
                        let s = (old_offset as isize + e.char_delta).max(0) as usize;
                        s.max(e.edit_start)
                    };
                    shifted.min(new_len.saturating_sub(1))
                }
            })
            .collect();
        Ok(adjusted)
    }

    /// Notify sync_doc of a local insert. Queues update bytes for broadcast.
    fn sync_insert(&mut self, char_offset: usize, text: &str) {
        if let Some(sync) = &mut self.sync_doc {
            sync.set_cursor_offset(char_offset as u32);
            let update = sync.insert(char_offset as u32, text);
            self.pending_sync_updates.push(update);
            if self.pending_sync_updates.len() > 1000 {
                tracing::warn!(
                    buffer = %self.name,
                    pending = self.pending_sync_updates.len(),
                    "pending_sync_updates exceeds 1000 — drain may be stalled"
                );
            }
        }
    }

    /// Notify sync_doc of a local delete. Queues update bytes for broadcast.
    fn sync_delete(&mut self, char_offset: usize, len: usize) {
        if let Some(sync) = &mut self.sync_doc {
            sync.set_cursor_offset(char_offset as u32);
            let update = sync.delete(char_offset as u32, len as u32);
            self.pending_sync_updates.push(update);
            if self.pending_sync_updates.len() > 1000 {
                tracing::warn!(
                    buffer = %self.name,
                    pending = self.pending_sync_updates.len(),
                    "pending_sync_updates exceeds 1000 — drain may be stalled"
                );
            }
        }
    }

    /// Rebuild the buffer rope from the sync doc's current content.
    /// Used after external reconcile operations that modify the sync doc directly.
    pub fn rebuild_rope_from_sync(&mut self) {
        if let Some(sync) = &self.sync_doc {
            self.rope = sync.rope().clone();
            self.bump_generation();
        }
    }

    /// Rebuild sync_doc from current rope state (used after undo/redo,
    /// reload_from_disk, replace_rope, replace_contents).
    ///
    /// Uses `reconcile_to()` to compute minimal insert/delete operations via
    /// character-level diff, preserving CRDT vector clocks and tombstones.
    /// This is safe for multi-client undo — peers receive only the delta,
    /// not a full-state replacement.
    fn sync_rebuild_from_rope(&mut self) {
        if let Some(sync) = &mut self.sync_doc {
            let target = self.rope.to_string();
            let update = sync.reconcile_to(&target);
            if !update.is_empty() {
                self.pending_sync_updates.push(update);
            }
        }
    }

    /// Increment the generation counter. Called on every rope mutation so
    /// that `SyntaxMap` can detect stale caches without explicit invalidation.
    fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    // --- Editing operations ---
    // Each records an EditAction for undo and clears the redo stack.
    // Cursor state is on Window, passed as parameter.

    pub fn insert_char(&mut self, win: &mut Window, ch: char) {
        if self.read_only {
            return;
        }
        let pos = self.char_offset_at(win.cursor_row, win.cursor_col);
        self.rope.insert_char(pos, ch);
        self.sync_insert(pos, &ch.to_string());
        self.push_undo(EditAction::InsertChar { pos, ch });
        self.redo_stack.clear();
        self.changed_lines.insert(win.cursor_row);
        if ch == '\n' {
            win.cursor_row += 1;
            win.cursor_col = 0;
            self.changed_lines.insert(win.cursor_row);
        } else {
            // ADR-087 Rule 4: cursor_col is a byte offset, so advance by the
            // inserted char's UTF-8 length, not by 1. (A single `char` is
            // never a partial grapheme cluster's *start*, so the result is
            // still a cluster boundary except when the user typed a combining
            // mark onto a base — where sitting after it is what an editor
            // does anyway, and clamp_cursor's snap would otherwise walk the
            // cursor backwards over their own keystroke.)
            win.cursor_col += ch.len_utf8();
        }
        self.modified = true;
        self.bump_generation();
    }

    pub fn delete_char_backward(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        if win.cursor_col == 0 && win.cursor_row == 0 {
            return;
        }
        let pos = self.char_offset_at(win.cursor_row, win.cursor_col);
        if pos == 0 {
            return;
        }
        let ch = self.rope.char(pos - 1);
        let prev_line_len = if ch == '\n' {
            self.line_byte_len(win.cursor_row - 1)
        } else {
            0
        };
        // ADR-087 Rule 4: the new byte column is the old one minus the
        // deleted char's UTF-8 length, not minus 1.
        let new_col = win.cursor_col.saturating_sub(ch.len_utf8());
        self.rope.remove(pos - 1..pos);
        self.sync_delete(pos - 1, 1);
        self.push_undo(EditAction::DeleteChar { pos: pos - 1, ch });
        self.redo_stack.clear();
        if ch == '\n' {
            win.cursor_row -= 1;
            win.cursor_col = prev_line_len;
        } else {
            win.cursor_col = new_col;
        }
        self.changed_lines.insert(win.cursor_row);
        self.modified = true;
        self.bump_generation();
    }

    pub fn delete_char_forward(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let pos = self.char_offset_at(win.cursor_row, win.cursor_col);
        if pos >= self.rope.len_chars() {
            return;
        }
        let ch = self.rope.char(pos);
        self.rope.remove(pos..pos + 1);
        self.sync_delete(pos, 1);
        self.push_undo(EditAction::DeleteChar { pos, ch });
        self.redo_stack.clear();
        self.changed_lines.insert(win.cursor_row);
        self.modified = true;
        self.bump_generation();
        win.clamp_cursor(self);
    }

    /// Delete the current line. Returns the deleted text (for yank register).
    pub fn delete_line(&mut self, win: &mut Window) -> String {
        if self.read_only {
            return String::new();
        }
        let line_count = self.line_count();
        if line_count == 0 || self.rope.len_chars() == 0 {
            return String::new();
        }
        let line_start = self.rope.line_to_char(win.cursor_row);
        let line = self.rope.line(win.cursor_row);
        let line_chars = line.len_chars();
        if line_chars == 0 {
            return String::new();
        }
        let text: String = self.rope.slice(line_start..line_start + line_chars).into();
        self.rope.remove(line_start..line_start + line_chars);
        self.sync_delete(line_start, line_chars);
        self.push_undo(EditAction::DeleteRange {
            pos: line_start,
            text: text.clone(),
        });
        self.redo_stack.clear();
        self.changed_lines.insert(win.cursor_row);
        self.modified = true;
        self.bump_generation();
        win.clamp_cursor(self);
        text
    }

    /// Delete backward to the start of the previous whitespace-delimited token
    /// (readline/bash C-w behaviour). Does NOT cross line boundaries.
    pub fn delete_word_backward(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let cursor = self.char_offset_at(win.cursor_row, win.cursor_col);
        let line_start = self.rope.line_to_char(win.cursor_row);
        if cursor <= line_start {
            return;
        }
        // Walk back over trailing whitespace, then over the word.
        let mut pos = cursor;
        while pos > line_start && self.rope.char(pos - 1).is_whitespace() {
            pos -= 1;
        }
        while pos > line_start && !self.rope.char(pos - 1).is_whitespace() {
            pos -= 1;
        }
        if pos == cursor {
            return;
        }
        let deleted: String = self.rope.slice(pos..cursor).into();
        self.rope.remove(pos..cursor);
        self.sync_delete(pos, cursor - pos);
        self.push_undo(EditAction::DeleteRange { pos, text: deleted });
        self.redo_stack.clear();
        self.modified = true;
        self.bump_generation();
        win.cursor_col = self.byte_col_of_char_offset(win.cursor_row, pos);
    }

    /// Delete from the cursor to the beginning of the current line (C-u).
    pub fn delete_to_line_start(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let cursor = self.char_offset_at(win.cursor_row, win.cursor_col);
        let line_start = self.rope.line_to_char(win.cursor_row);
        if cursor <= line_start {
            return;
        }
        let deleted: String = self.rope.slice(line_start..cursor).into();
        self.rope.remove(line_start..cursor);
        self.sync_delete(line_start, cursor - line_start);
        self.push_undo(EditAction::DeleteRange {
            pos: line_start,
            text: deleted,
        });
        self.redo_stack.clear();
        self.modified = true;
        self.bump_generation();
        win.cursor_col = 0;
    }

    /// Delete from the cursor to the end of the current line (C-k / kill-line).
    /// Deletes the newline itself only if the line is otherwise empty.
    pub fn delete_to_line_end(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let cursor = self.char_offset_at(win.cursor_row, win.cursor_col);
        let rope = &self.rope;
        let line_end = {
            let line_start = rope.line_to_char(win.cursor_row);
            let line = rope.line(win.cursor_row);
            let raw_end = line_start + line.len_chars();
            // If the line ends with '\n', stop before it (don't kill the newline
            // unless the cursor is already AT the newline).
            if raw_end > line_start && raw_end <= rope.len_chars() && rope.char(raw_end - 1) == '\n'
            {
                if cursor == raw_end - 1 {
                    // Cursor on the newline itself — kill it.
                    raw_end
                } else {
                    raw_end - 1
                }
            } else {
                raw_end
            }
        };
        if cursor >= line_end {
            return;
        }
        let deleted: String = self.rope.slice(cursor..line_end).into();
        self.rope.remove(cursor..line_end);
        self.sync_delete(cursor, line_end - cursor);
        self.push_undo(EditAction::DeleteRange {
            pos: cursor,
            text: deleted,
        });
        self.redo_stack.clear();
        self.modified = true;
        self.bump_generation();
        win.clamp_cursor(self);
    }

    /// Insert text at an arbitrary character offset. Used by the AI agent.
    pub fn insert_text_at(&mut self, char_offset: usize, text: &str) {
        if self.read_only {
            return;
        }
        let offset = char_offset.min(self.rope.len_chars());
        let start_line = self.rope.char_to_line(offset);
        self.rope.insert(offset, text);
        self.sync_insert(offset, text);
        let end_line = self
            .rope
            .char_to_line((offset + text.chars().count()).min(self.rope.len_chars()));
        for line in start_line..=end_line {
            self.changed_lines.insert(line);
        }
        self.push_undo(EditAction::InsertRange {
            pos: offset,
            text: text.to_string(),
        });
        self.redo_stack.clear();
        self.modified = true;
        self.bump_generation();
    }

    /// Delete a character range [start, end). Used by the AI agent.
    pub fn delete_range(&mut self, start: usize, end: usize) {
        if self.read_only {
            return;
        }
        let start = start.min(self.rope.len_chars());
        let end = end.min(self.rope.len_chars());
        if start >= end {
            return;
        }
        let del_line = self.rope.char_to_line(start);
        let text: String = self.rope.slice(start..end).into();
        self.rope.remove(start..end);
        self.sync_delete(start, end - start);
        self.changed_lines.insert(del_line);
        self.push_undo(EditAction::DeleteRange { pos: start, text });
        self.redo_stack.clear();
        self.modified = true;
        self.bump_generation();
    }

    pub fn open_line_below(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let line_start = self.rope.line_to_char(win.cursor_row);
        let line = self.rope.line(win.cursor_row);
        let line_chars = line.len_chars();

        let insert_pos = line_start + line_chars;
        self.rope.insert_char(insert_pos, '\n');
        self.sync_insert(insert_pos, "\n");
        self.push_undo(EditAction::InsertChar {
            pos: insert_pos,
            ch: '\n',
        });
        self.redo_stack.clear();
        win.cursor_row += 1;
        win.cursor_col = 0;
        self.modified = true;
        self.bump_generation();
    }

    pub fn open_line_above(&mut self, win: &mut Window) {
        if self.read_only {
            return;
        }
        let line_start = self.rope.line_to_char(win.cursor_row);
        self.rope.insert_char(line_start, '\n');
        self.sync_insert(line_start, "\n");
        self.push_undo(EditAction::InsertChar {
            pos: line_start,
            ch: '\n',
        });
        self.redo_stack.clear();
        win.cursor_col = 0;
        self.modified = true;
        self.bump_generation();
    }

    // --- Undo / Redo ---

    /// Apply a single undo action (reverse the edit) without touching the stacks.
    fn apply_undo_action(rope: &mut Rope, win: &mut Window, action: &EditAction) {
        match action {
            EditAction::InsertChar { pos, .. } => {
                rope.remove(*pos..*pos + 1);
                Self::set_cursor_from_char_pos(rope, win, *pos);
            }
            EditAction::DeleteChar { pos, ch } => {
                rope.insert_char(*pos, *ch);
                Self::set_cursor_from_char_pos(rope, win, *pos + 1);
            }
            EditAction::InsertRange { pos, text } => {
                rope.remove(*pos..*pos + text.chars().count());
                Self::set_cursor_from_char_pos(rope, win, *pos);
            }
            EditAction::DeleteRange { pos, text } => {
                rope.insert(*pos, text);
                Self::set_cursor_from_char_pos(rope, win, *pos);
            }
            EditAction::Group(actions) => {
                // Undo in reverse order.
                for a in actions.iter().rev() {
                    Self::apply_undo_action(rope, win, a);
                }
            }
        }
    }

    /// Apply a single redo action (re-apply the edit) without touching the stacks.
    fn apply_redo_action(rope: &mut Rope, win: &mut Window, action: &EditAction) {
        match action {
            EditAction::InsertChar { pos, ch } => {
                rope.insert_char(*pos, *ch);
                Self::set_cursor_from_char_pos(rope, win, *pos + 1);
            }
            EditAction::DeleteChar { pos, .. } => {
                rope.remove(*pos..*pos + 1);
                Self::set_cursor_from_char_pos(rope, win, *pos);
            }
            EditAction::InsertRange { pos, text } => {
                rope.insert(*pos, text);
                Self::set_cursor_from_char_pos(rope, win, *pos + text.chars().count());
            }
            EditAction::DeleteRange { pos, text } => {
                let end = *pos + text.chars().count();
                rope.remove(*pos..end);
                Self::set_cursor_from_char_pos(rope, win, *pos);
            }
            EditAction::Group(actions) => {
                // Redo in forward order.
                for a in actions.iter() {
                    Self::apply_redo_action(rope, win, a);
                }
            }
        }
    }

    pub fn undo(&mut self, win: &mut Window) {
        // When CRDT undo is active, delegate to the yrs UndoManager
        // which generates proper inverse CRDT operations instead of
        // replaying EditAction stacks via reconcile_to().
        if let Some(sync) = &mut self.sync_doc {
            if sync.undo_mgr_active() {
                let result = sync.undo();
                tracing::info!(
                    buffer = %self.name,
                    undo_ok = result.success,
                    update_count = result.updates.len(),
                    update_total_bytes = result.updates.iter().map(|u| u.len()).sum::<usize>(),
                    cursor_offset = ?result.cursor_offset,
                    text_after = %sync.content().chars().take(200).collect::<String>(),
                    pending_before = self.pending_sync_updates.len(),
                    "CRDT undo via UndoManager"
                );
                if !result.success {
                    return;
                }
                self.rope = sync.rope().clone();
                self.pending_sync_updates.extend(result.updates);
                tracing::info!(
                    buffer = %self.name,
                    pending_after = self.pending_sync_updates.len(),
                    "CRDT undo: updates queued in pending_sync_updates"
                );
                // Check if undo brought us back to the saved content.
                // CRDT state vectors can't be used (undo advances them monotonically),
                // so we compare content hashes instead.
                self.modified = match &self.saved_content_hash {
                    Some(saved_hash) => {
                        let current: String = self.rope.chars().collect();
                        compute_content_hash(&current) != *saved_hash
                    }
                    None => true, // never saved — always modified
                };
                self.bump_generation();
                if let Some(offset) = result.cursor_offset {
                    Self::set_cursor_from_char_pos(&self.rope, win, offset as usize);
                }
                win.clamp_cursor(self);
                return;
            }
        }
        let action = match self.undo_stack.pop() {
            Some(a) => a,
            None => return,
        };
        Self::apply_undo_action(&mut self.rope, win, &action);
        self.sync_rebuild_from_rope();
        self.redo_stack.push(action);
        // Check if undo brought us back to the saved state.
        self.modified = self.saved_undo_depth != Some(self.undo_stack.len());
        self.bump_generation();
        win.clamp_cursor(self);
    }

    pub fn redo(&mut self, win: &mut Window) {
        // When CRDT redo is active, delegate to yrs UndoManager.
        if let Some(sync) = &mut self.sync_doc {
            if sync.undo_mgr_active() {
                let result = sync.redo();
                if !result.success {
                    return;
                }
                self.rope = sync.rope().clone();
                self.pending_sync_updates.extend(result.updates);
                self.modified = match &self.saved_content_hash {
                    Some(saved_hash) => {
                        let current: String = self.rope.chars().collect();
                        compute_content_hash(&current) != *saved_hash
                    }
                    None => true,
                };
                self.bump_generation();
                if let Some(offset) = result.cursor_offset {
                    Self::set_cursor_from_char_pos(&self.rope, win, offset as usize);
                }
                win.clamp_cursor(self);
                return;
            }
        }
        let action = match self.redo_stack.pop() {
            Some(a) => a,
            None => return,
        };
        Self::apply_redo_action(&mut self.rope, win, &action);
        self.sync_rebuild_from_rope();
        self.push_undo(action);
        // Check if redo brought us back to the saved state.
        self.modified = self.saved_undo_depth != Some(self.undo_stack.len());
        self.bump_generation();
        win.clamp_cursor(self);
    }

    /// Set cursor row + **byte** col from an absolute char offset in the rope
    /// (ADR-087 Rule 4).
    fn set_cursor_from_char_pos(rope: &Rope, win: &mut Window, pos: usize) {
        let pos = pos.min(rope.len_chars());
        win.cursor_row = rope.char_to_line(pos);
        let line_start_byte = rope.line_to_byte(win.cursor_row);
        win.cursor_col = rope.char_to_byte(pos).saturating_sub(line_start_byte);
    }

    /// Rebuild the buffer's rope from the flattened conversation text.
    /// This allows standard motions and visual mode to work on the AI history.
    /// Returns `true` if the rope content actually changed (length differs),
    /// allowing callers to skip expensive redraw escalation on no-op syncs.
    pub fn sync_conversation_rope(&mut self) -> bool {
        if let Some(conv) = self.view.conversation() {
            let flat = conv.flat_text();
            let old_len = self.rope.len_chars();
            self.rope = Rope::from_str(&flat);
            let changed = self.rope.len_chars() != old_len;
            if changed {
                self.generation += 1;
            }
            changed
        } else {
            false
        }
    }

    // --- BufferView accessor convenience methods ---

    pub fn conversation(&self) -> Option<&Conversation> {
        self.view.conversation()
    }

    pub fn conversation_mut(&mut self) -> Option<&mut Conversation> {
        self.view.conversation_mut()
    }

    pub fn kb_view(&self) -> Option<&KbView> {
        self.view.kb_view()
    }

    pub fn kb_view_mut(&mut self) -> Option<&mut KbView> {
        self.view.kb_view_mut()
    }

    pub fn debug_view(&self) -> Option<&DebugView> {
        self.view.debug_view()
    }

    pub fn debug_view_mut(&mut self) -> Option<&mut DebugView> {
        self.view.debug_view_mut()
    }

    pub fn graph_view(&self) -> Option<&crate::graph_view::GraphView> {
        self.view.graph_view()
    }

    pub fn graph_view_mut(&mut self) -> Option<&mut crate::graph_view::GraphView> {
        self.view.graph_view_mut()
    }

    pub fn git_status_view(&self) -> Option<&GitStatusView> {
        self.view.git_status()
    }

    pub fn git_status_view_mut(&mut self) -> Option<&mut GitStatusView> {
        self.view.git_status_mut()
    }

    pub fn notif_view(&self) -> Option<&crate::notifications_view::NotifView> {
        self.view.notif_view()
    }

    pub fn notif_view_mut(&mut self) -> Option<&mut crate::notifications_view::NotifView> {
        self.view.notif_view_mut()
    }

    pub fn kb_sharing_view(&self) -> Option<&crate::kb_sharing::KbSharingView> {
        self.view.kb_sharing_view()
    }

    pub fn kb_sharing_view_mut(&mut self) -> Option<&mut crate::kb_sharing::KbSharingView> {
        self.view.kb_sharing_view_mut()
    }

    pub fn visual(&self) -> Option<&VisualBuffer> {
        self.view.visual()
    }

    pub fn visual_mut(&mut self) -> Option<&mut VisualBuffer> {
        self.view.visual_mut()
    }

    pub fn file_tree(&self) -> Option<&FileTree> {
        self.view.file_tree()
    }

    pub fn file_tree_mut(&mut self) -> Option<&mut FileTree> {
        self.view.file_tree_mut()
    }
}

#[cfg(test)]
#[path = "buffer_save_tests.rs"]
mod save_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Set `path`'s mtime to a fixed time long past, so the next write to it
    /// is strictly newer. This states the ordering a test needs outright; a
    /// sleep between two writes only hopes the filesystem's timestamp
    /// granularity resolves it.
    fn backdate_mtime(path: &std::path::Path) {
        let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(past)
            .unwrap();
    }

    /// Helper: create a buffer + window pair for testing.
    fn new_buf_win() -> (Buffer, Window) {
        (Buffer::new(), Window::new(0, 0))
    }

    /// Helper: insert a string into buffer char by char.
    fn insert_str(buf: &mut Buffer, win: &mut Window, s: &str) {
        for ch in s.chars() {
            buf.insert_char(win, ch);
        }
    }

    // --- Construction ---

    #[test]
    fn new_buffer_is_empty() {
        let (buf, _win) = new_buf_win();
        assert_eq!(buf.text(), "");
        assert!(!buf.modified);
        assert_eq!(buf.name, "[scratch]");
    }

    #[test]
    fn from_file_and_save_round_trip() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_round_trip");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("test.txt");
        fs::write(&path, "hello\nworld\n").unwrap();

        let mut buf = Buffer::from_file(&path).unwrap();
        let mut win = Window::new(0, 0);
        assert_eq!(buf.text(), "hello\nworld\n");
        assert_eq!(buf.name, "test.txt");
        assert!(!buf.modified);

        buf.insert_char(&mut win, '!');
        assert!(buf.modified);
        buf.save().unwrap();
        assert!(!buf.modified);

        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content, "!hello\nworld\n");

        let _ = fs::remove_dir_all(&dir);
    }

    // --- Insert ---

    #[test]
    fn insert_char_at_start() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        assert_eq!(buf.text(), "a");
        assert_eq!(win.cursor_col, 1);
        assert!(buf.modified);
    }

    #[test]
    fn insert_multiple_chars() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'h');
        buf.insert_char(&mut win, 'i');
        assert_eq!(buf.text(), "hi");
        assert_eq!(win.cursor_col, 2);
    }

    #[test]
    fn insert_newline_splits_line() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.insert_char(&mut win, '\n');
        buf.insert_char(&mut win, 'b');
        assert_eq!(buf.text(), "a\nb");
        assert_eq!(win.cursor_row, 1);
        assert_eq!(win.cursor_col, 1);
    }

    // --- Delete backward ---

    #[test]
    fn delete_backward_at_start_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.delete_char_backward(&mut win);
        assert_eq!(buf.text(), "");
        assert!(!buf.modified);
    }

    #[test]
    fn delete_backward_mid_line() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.insert_char(&mut win, 'b');
        buf.delete_char_backward(&mut win);
        assert_eq!(buf.text(), "a");
        assert_eq!(win.cursor_col, 1);
    }

    #[test]
    fn delete_backward_at_line_start_joins_lines() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "a\nb");
        // move to start of line 1
        win.cursor_col = 0;
        buf.delete_char_backward(&mut win);
        assert_eq!(buf.text(), "ab");
        assert_eq!(win.cursor_row, 0);
        assert_eq!(win.cursor_col, 1);
    }

    // --- Delete forward ---

    #[test]
    fn delete_forward_at_end_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.delete_char_forward(&mut win);
        assert_eq!(buf.text(), "a");
    }

    #[test]
    fn delete_forward_mid_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "ab");
        win.cursor_col = 0;
        buf.delete_char_forward(&mut win);
        assert_eq!(buf.text(), "b");
        assert_eq!(win.cursor_col, 0);
    }

    // --- Change markers for deletions ---

    #[test]
    fn delete_char_forward_marks_line_changed() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "abc");
        buf.changed_lines.clear();
        win.cursor_col = 1;
        buf.delete_char_forward(&mut win);
        assert!(
            buf.changed_lines.contains(&0),
            "delete_char_forward should mark line as changed"
        );
    }

    #[test]
    fn delete_char_backward_marks_line_changed() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "abc");
        buf.changed_lines.clear();
        win.cursor_col = 2;
        buf.delete_char_backward(&mut win);
        assert!(
            buf.changed_lines.contains(&0),
            "delete_char_backward should mark line as changed"
        );
    }

    // --- Delete line ---

    #[test]
    fn delete_line_single_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "ab");
        win.cursor_col = 0;
        buf.delete_line(&mut win);
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn delete_line_middle() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb\nccc\n");
        win.cursor_row = 1;
        win.cursor_col = 0;
        buf.delete_line(&mut win);
        assert_eq!(buf.text(), "aaa\nccc\n");
    }

    #[test]
    fn delete_line_last_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb");
        win.cursor_row = 1;
        win.cursor_col = 0;
        buf.delete_line(&mut win);
        assert_eq!(buf.text(), "aaa\n");
    }

    // --- Movement (now on Window) ---

    #[test]
    fn move_up_at_top_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        win.move_up(&buf);
        assert_eq!(win.cursor_row, 0);
    }

    #[test]
    fn move_down_at_bottom_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        win.cursor_col = 0;
        win.move_down(&buf);
        assert_eq!(win.cursor_row, 0);
    }

    #[test]
    fn move_up_and_down() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb\nccc");
        win.cursor_row = 2;
        win.cursor_col = 0;
        win.move_up(&buf);
        assert_eq!(win.cursor_row, 1);
        win.move_down(&buf);
        assert_eq!(win.cursor_row, 2);
    }

    #[test]
    fn move_down_clamps_col_to_shorter_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "long line\nhi");
        win.cursor_row = 0;
        win.cursor_col = 8;
        win.move_down(&buf);
        assert_eq!(win.cursor_row, 1);
        assert_eq!(win.cursor_col, 2);
    }

    #[test]
    fn move_left_at_start_is_noop() {
        let (_buf, mut win) = new_buf_win();
        win.move_left(&_buf);
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn move_right_at_end_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        win.move_right(&buf);
        assert_eq!(win.cursor_col, 1);
    }

    #[test]
    fn move_left_and_right() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "ab");
        win.move_left(&buf);
        assert_eq!(win.cursor_col, 1);
        win.move_right(&buf);
        assert_eq!(win.cursor_col, 2);
    }

    #[test]
    fn move_to_line_start_and_end() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello");
        win.move_to_line_start();
        assert_eq!(win.cursor_col, 0);
        win.move_to_line_end(&buf);
        assert_eq!(win.cursor_col, 5);
    }

    #[test]
    fn move_to_first_and_last_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb\nccc");
        win.move_to_first_line(&buf);
        assert_eq!(win.cursor_row, 0);
        win.move_to_last_line(&buf);
        assert_eq!(win.cursor_row, 2);
    }

    // --- Clamp cursor ---

    #[test]
    fn clamp_cursor_after_line_shortening() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello\nhi");
        win.cursor_row = 1;
        win.cursor_col = 10;
        win.clamp_cursor(&buf);
        assert_eq!(win.cursor_col, 2);
    }

    #[test]
    fn clamp_cursor_empty_buffer() {
        let (buf, mut win) = new_buf_win();
        win.cursor_row = 5;
        win.cursor_col = 10;
        win.clamp_cursor(&buf);
        assert_eq!(win.cursor_row, 0);
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn clamp_cursor_allows_trailing_newline_position() {
        // Inserting '\n' at end of text should leave cursor on the new empty line.
        // Regression: clamp_cursor used display_line_count() which excluded the
        // trailing phantom line, clamping cursor back to row 0.
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello");
        assert_eq!(win.cursor_row, 0);
        buf.insert_char(&mut win, '\n');
        assert_eq!(win.cursor_row, 1);
        assert_eq!(win.cursor_col, 0);
        win.clamp_cursor(&buf);
        assert_eq!(win.cursor_row, 1); // must NOT clamp back to 0
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn clamp_cursor_still_clamps_past_end() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello");
        win.cursor_row = 5;
        win.clamp_cursor(&buf);
        assert_eq!(win.cursor_row, 0); // only 1 line
    }

    // --- Scrolling ---

    #[test]
    fn ensure_scroll_cursor_above_viewport() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj");
        win.scroll_offset = 5;
        win.cursor_row = 2;
        win.ensure_scroll(5);
        assert_eq!(win.scroll_offset, 2);
    }

    #[test]
    fn ensure_scroll_cursor_below_viewport() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj");
        win.scroll_offset = 0;
        win.cursor_row = 7;
        win.ensure_scroll(5);
        assert_eq!(win.scroll_offset, 3);
    }

    #[test]
    fn ensure_scroll_cursor_within_viewport() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "a\nb\nc\nd\ne");
        win.scroll_offset = 0;
        win.cursor_row = 2;
        win.ensure_scroll(5);
        assert_eq!(win.scroll_offset, 0);
    }

    // --- Open line ---

    #[test]
    fn open_line_below() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb");
        win.cursor_row = 0;
        win.cursor_col = 0;
        buf.open_line_below(&mut win);
        assert_eq!(buf.text(), "aaa\n\nbbb");
        assert_eq!(win.cursor_row, 1);
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn open_line_above() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb");
        win.cursor_row = 1;
        win.cursor_col = 0;
        buf.open_line_above(&mut win);
        assert_eq!(win.cursor_row, 1);
        assert_eq!(win.cursor_col, 0);
        assert!(buf.text().contains("aaa\n\nbbb"));
    }

    // --- Undo / Redo ---

    #[test]
    fn undo_insert_char() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.insert_char(&mut win, 'b');
        assert_eq!(buf.text(), "ab");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "a");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn undo_delete_char() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "ab");
        buf.delete_char_backward(&mut win);
        assert_eq!(buf.text(), "a");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "ab");
    }

    #[test]
    fn undo_delete_line() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "aaa\nbbb\n");
        win.cursor_row = 1;
        win.cursor_col = 0;
        buf.delete_line(&mut win);
        assert_eq!(buf.text(), "aaa\n");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "aaa\nbbb\n");
    }

    #[test]
    fn redo_after_undo() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.undo(&mut win);
        assert_eq!(buf.text(), "");
        buf.redo(&mut win);
        assert_eq!(buf.text(), "a");
    }

    #[test]
    fn redo_cleared_on_new_edit() {
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'a');
        buf.undo(&mut win);
        buf.insert_char(&mut win, 'b');
        buf.redo(&mut win);
        assert_eq!(buf.text(), "b");
    }

    #[test]
    fn undo_empty_stack_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.undo(&mut win);
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn redo_empty_stack_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        buf.redo(&mut win);
        assert_eq!(buf.text(), "");
    }

    // --- Range operations (AI agent) ---

    #[test]
    fn insert_text_at_beginning() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "world");
        buf.insert_text_at(0, "hello ");
        assert_eq!(buf.text(), "hello world");
    }

    #[test]
    fn insert_text_at_end() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello");
        buf.insert_text_at(5, " world");
        assert_eq!(buf.text(), "hello world");
    }

    #[test]
    fn insert_text_at_undo() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "ab");
        buf.insert_text_at(1, "XY");
        assert_eq!(buf.text(), "aXYb");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "ab");
        buf.redo(&mut win);
        assert_eq!(buf.text(), "aXYb");
    }

    #[test]
    fn delete_range_middle() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello world");
        buf.delete_range(5, 11);
        assert_eq!(buf.text(), "hello");
    }

    #[test]
    fn delete_range_undo() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "abcdef");
        buf.delete_range(2, 4);
        assert_eq!(buf.text(), "abef");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "abcdef");
        buf.redo(&mut win);
        assert_eq!(buf.text(), "abef");
    }

    #[test]
    fn delete_range_empty_is_noop() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "abc");
        buf.delete_range(2, 2);
        assert_eq!(buf.text(), "abc");
    }

    // --- Line metrics ---

    #[test]
    fn line_len_excludes_newline() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello\nworld");
        assert_eq!(buf.line_byte_len(0), 5);
        assert_eq!(buf.line_byte_len(1), 5);
    }

    #[test]
    fn line_count_with_trailing_newline() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "a\nb\n");
        assert_eq!(buf.line_count(), 3);
    }

    // --- BufferKind ---

    #[test]
    fn default_kind_is_text() {
        let buf = Buffer::new();
        assert_eq!(buf.kind, BufferKind::Text);
        assert!(buf.conversation().is_none());
    }

    #[test]
    fn conversation_buffer_creation() {
        let buf = Buffer::new_conversation("[conversation]");
        assert_eq!(buf.kind, BufferKind::Conversation);
        assert!(buf.conversation().is_some());
        assert_eq!(buf.name, "[conversation]");
    }

    #[test]
    fn buffer_local_word_wrap_defaults() {
        // Conversation, Help, Messages buffers default to word_wrap=true.
        let conv = Buffer::new_conversation("conv");
        assert_eq!(conv.local_options.word_wrap, Some(true));

        let help = Buffer::new_kb("test");
        assert_eq!(help.local_options.word_wrap, Some(true));

        let msgs = Buffer::new_messages();
        assert_eq!(msgs.local_options.word_wrap, Some(true));

        // Normal text buffers have no override (use global default).
        let text = Buffer::new();
        assert_eq!(text.local_options.word_wrap, None);
    }

    // --- delete_word_backward (C-w) ---

    #[test]
    fn delete_word_backward_basic() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello world");
        let mut win = Window::new(0, 0);
        win.cursor_col = 11; // end of "world"
        buf.delete_word_backward(&mut win);
        assert_eq!(buf.text(), "hello ");
        assert_eq!(win.cursor_col, 6);
    }

    #[test]
    fn delete_word_backward_strips_trailing_whitespace_first() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "foo   ");
        let mut win = Window::new(0, 0);
        win.cursor_col = 6;
        buf.delete_word_backward(&mut win); // removes "foo   "
        assert_eq!(buf.text(), "");
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn delete_word_backward_at_line_start_is_noop() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello\n");
        let mut win = Window::new(0, 0);
        win.cursor_row = 1;
        win.cursor_col = 0;
        buf.delete_word_backward(&mut win);
        assert_eq!(buf.text(), "hello\n"); // newline not crossed
    }

    // --- delete_to_line_start (C-u) ---

    #[test]
    fn delete_to_line_start_basic() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello world");
        let mut win = Window::new(0, 0);
        win.cursor_col = 5;
        buf.delete_to_line_start(&mut win);
        assert_eq!(buf.text(), " world");
        assert_eq!(win.cursor_col, 0);
    }

    #[test]
    fn delete_to_line_start_at_col0_is_noop() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello");
        let mut win = Window::new(0, 0);
        win.cursor_col = 0;
        buf.delete_to_line_start(&mut win);
        assert_eq!(buf.text(), "hello");
    }

    // --- delete_to_line_end (C-k) ---

    #[test]
    fn delete_to_line_end_basic() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello world\n");
        let mut win = Window::new(0, 0);
        win.cursor_col = 5;
        buf.delete_to_line_end(&mut win);
        assert_eq!(buf.text(), "hello\n");
    }

    #[test]
    fn delete_to_line_end_on_newline_kills_it() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello\nworld\n");
        let mut win = Window::new(0, 0);
        win.cursor_col = 5; // cursor on the '\n' of "hello\n"
        buf.delete_to_line_end(&mut win);
        // kills the newline, joining with next line
        assert_eq!(buf.text(), "helloworld\n");
    }

    #[test]
    fn delete_to_line_end_at_end_is_noop() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "hello\n");
        let mut win = Window::new(0, 0);
        win.cursor_col = 5; // already at '\n'
        buf.delete_to_line_end(&mut win);
        // '\n' is killed when cursor is on it
        assert_eq!(buf.text(), "hello");
    }

    // --- File mtime / auto-reload ---

    #[test]
    fn test_buffer_mtime_set_on_load() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_mtime_load");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("mtime.txt");
        fs::write(&path, "hello").unwrap();

        let buf = Buffer::from_file(&path).unwrap();
        assert!(buf.file_mtime.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_buffer_mtime_updated_on_save() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_mtime_save");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("mtime_save.txt");
        fs::write(&path, "hello").unwrap();
        backdate_mtime(&path);

        let mut buf = Buffer::from_file(&path).unwrap();
        let mtime1 = buf.file_mtime;

        buf.insert_text_at(0, "new ");
        buf.save().unwrap();
        let mtime2 = buf.file_mtime;
        assert!(mtime2 > mtime1, "save must record the new mtime");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_check_disk_changed_detects_external_edit() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_disk_changed");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("detect.txt");
        fs::write(&path, "original").unwrap();
        backdate_mtime(&path);

        let buf = Buffer::from_file(&path).unwrap();
        assert!(!buf.check_disk_changed());

        // Simulate external edit
        fs::write(&path, "modified externally").unwrap();
        assert!(buf.check_disk_changed());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_auto_reload_clean_buffer() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_auto_reload");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("reload.txt");
        fs::write(&path, "original").unwrap();
        backdate_mtime(&path);

        let mut buf = Buffer::from_file(&path).unwrap();
        assert!(!buf.modified);

        // External edit
        fs::write(&path, "updated content").unwrap();

        // Reload should succeed on clean buffer
        assert!(buf.check_disk_changed());
        buf.reload_from_disk().unwrap();
        assert_eq!(buf.text(), "updated content");
        assert!(!buf.modified);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_no_reload_dirty_buffer() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_no_reload_dirty");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("dirty.txt");
        fs::write(&path, "original").unwrap();
        backdate_mtime(&path);

        let mut buf = Buffer::from_file(&path).unwrap();
        buf.insert_text_at(0, "local edit ");
        assert!(buf.modified);

        // External edit
        fs::write(&path, "external edit").unwrap();

        // check_disk_changed should detect the change
        assert!(buf.check_disk_changed());
        // But we should NOT reload — buffer has local changes.
        // (The caller decides this, not the buffer itself.)
        assert!(buf.modified);
        assert!(buf.text().contains("local edit"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_buffer_is_text_kind() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_kind");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("test.txt");
        fs::write(&path, "hello").unwrap();

        let buf = Buffer::from_file(&path).unwrap();
        assert_eq!(buf.kind, BufferKind::Text);
        assert!(buf.conversation().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_is_atomic_no_temp_file_left() {
        let dir_guard = tempfile::tempdir().unwrap();
        let dir = dir_guard.path().join("mae_test_atomic_save");
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("atomic.txt");
        fs::write(&path, "original").unwrap();

        let mut buf = Buffer::from_file(&path).unwrap();
        buf.insert_text_at(0, "new ");
        buf.save().unwrap();

        // File should contain the new content.
        let content = fs::read_to_string(&path).unwrap();
        assert_eq!(content, "new original");

        // No temp file should remain.
        let temps: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".mae-save-"))
            .collect();
        assert!(temps.is_empty(), "temp file left behind: {:?}", temps);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn buffer_from_file_detects_project_root() {
        // Create a temp dir with a Cargo.toml marker
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]").unwrap();
        let sub = dir.path().join("src");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("main.rs");
        std::fs::write(&file, "fn main() {}").unwrap();

        let buf = Buffer::from_file(&file).unwrap();
        assert_eq!(buf.project_root, Some(dir.path().to_path_buf()));
    }

    // --- Change markers ---

    #[test]
    fn buffer_tracks_changed_lines_on_insert() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello\n");
        assert!(buf.changed_lines.contains(&0));
    }

    #[test]
    fn buffer_tracks_changed_lines_on_delete() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "hello world");
        buf.changed_lines.clear();
        buf.delete_range(0, 5);
        assert!(buf.changed_lines.contains(&0));
    }

    #[test]
    fn buffer_changed_lines_persist_across_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("change_test.txt");
        std::fs::write(&path, "original").unwrap();
        let mut buf = Buffer::from_file(&path).unwrap();
        let mut win = Window::new(0, 0);
        buf.insert_char(&mut win, '!');
        assert!(!buf.changed_lines.is_empty());
        buf.save().unwrap();
        // changed_lines persist across saves — cleared on revert/reload
        assert!(!buf.changed_lines.is_empty());
    }

    #[test]
    fn buffer_changed_lines_clear_on_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reload_test.txt");
        std::fs::write(&path, "original").unwrap();
        let mut buf = Buffer::from_file(&path).unwrap();
        let mut win = Window::new(0, 0);
        buf.insert_char(&mut win, '!');
        assert!(!buf.changed_lines.is_empty());
        buf.reload_from_disk().unwrap();
        assert!(buf.changed_lines.is_empty());
    }

    #[test]
    fn is_line_folded_basic() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "line0\nline1\nline2\nline3\nline4\n");
        buf.folded_ranges.push((1, 4));
        assert!(!buf.is_line_folded(0));
        assert!(!buf.is_line_folded(1)); // fold start is visible
        assert!(buf.is_line_folded(2));
        assert!(buf.is_line_folded(3));
        assert!(!buf.is_line_folded(4)); // fold end is visible
    }

    #[test]
    fn toggle_fold_at_creates_and_removes() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "fn main() {\n    x\n    y\n}\n");
        let ranges = vec![(0, 3)];
        buf.toggle_fold_at(0, &ranges);
        assert_eq!(buf.folded_ranges, vec![(0, 3)]);
        buf.toggle_fold_at(0, &ranges);
        assert!(buf.folded_ranges.is_empty());
    }

    #[test]
    fn fold_all_and_unfold_all() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "fn a() {\n}\nfn b() {\n}\n");
        let ranges = vec![(0, 1), (2, 3)];
        buf.fold_all(&ranges);
        assert_eq!(buf.folded_ranges.len(), 2);
        buf.unfold_all();
        assert!(buf.folded_ranges.is_empty());
    }

    #[test]
    fn toggle_fold_innermost_range() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, "fn a() {\n  if x {\n    y\n  }\n}\n");
        // Outer: (0, 4), inner: (1, 3)
        let ranges = vec![(0, 4), (1, 3)];
        buf.toggle_fold_at(2, &ranges);
        // Should fold innermost range (1, 3) since cursor line 2 is in both
        assert_eq!(buf.folded_ranges, vec![(1, 3)]);
    }

    #[test]
    fn apply_defaults_fills_none_preserves_some() {
        let mut opts = BufferLocalOptions {
            heading_scale: Some(false),
            ..Default::default()
        };
        let defaults = BufferLocalOptions {
            heading_scale: Some(true),
            render_markup: Some(true),
            link_descriptive: Some(true),
            ..Default::default()
        };
        opts.apply_defaults(&defaults);
        // Existing Some(false) is preserved, not overwritten
        assert_eq!(opts.heading_scale, Some(false));
        // None fields filled from defaults
        assert_eq!(opts.render_markup, Some(true));
        assert_eq!(opts.link_descriptive, Some(true));
        // Fields None in both stay None
        assert_eq!(opts.word_wrap, None);
    }

    #[test]
    fn recompute_display_regions_includes_image_regions() {
        let mut buf = Buffer::new();
        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("assets");
        buf.file_path = Some(assets.join("test.md"));
        buf.rope = ropey::Rope::from_str("![Test](test-image.png)\n");
        buf.generation = 1;
        buf.recompute_display_regions(true, true, 8);
        let has_image = buf.display_regions.iter().any(|r| r.image.is_some());
        assert!(has_image, "display_regions should include image regions");
    }

    #[test]
    fn recompute_display_regions_no_images_when_disabled() {
        let mut buf = Buffer::new();
        let assets = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("assets");
        buf.file_path = Some(assets.join("test.md"));
        buf.rope = ropey::Rope::from_str("![Test](test-image.png)\n");
        buf.generation = 1;
        buf.recompute_display_regions(true, false, 8);
        let has_image = buf.display_regions.iter().any(|r| r.image.is_some());
        assert!(!has_image, "no image regions when inline_images disabled");
    }

    #[test]
    fn recompute_display_regions_includes_tab_regions_even_when_link_and_image_disabled() {
        // #353: tab expansion must NOT be gated behind link_descriptive/
        // inline_images -- unlike those, it's a baseline correctness fix,
        // not an opt-in cosmetic feature.
        let mut buf = Buffer::new();
        buf.rope = ropey::Rope::from_str("\tindented\n");
        buf.generation = 1;
        buf.recompute_display_regions(false, false, 4);
        assert_eq!(buf.display_regions.len(), 1);
        assert_eq!(buf.display_regions[0].replacement.as_deref(), Some("    "));
    }

    #[test]
    fn display_text_and_col_expands_a_leading_tab_and_remaps_the_cursor_column() {
        let mut buf = Buffer::new();
        buf.rope = ropey::Rope::from_str("\tabc\n");
        buf.generation = 1;
        buf.recompute_display_regions(false, false, 4);

        // Cursor at rope col 0 (on the tab itself) -> display col 0.
        let (text, col) = buf.display_text_and_col(0, 0);
        assert_eq!(text, "    abc");
        assert_eq!(col, 0);

        // Cursor at rope col 3 (on 'c': "\t","a","b","c" -> rope cols
        // 0,1,2,3) -> display col 4 (tab expanded to 4) + 2 = 6.
        let (text, col) = buf.display_text_and_col(0, 3);
        assert_eq!(text, "    abc");
        assert_eq!(col, 6);
    }

    #[test]
    fn display_text_and_col_fast_path_when_no_regions_on_the_line() {
        let mut buf = Buffer::new();
        buf.rope = ropey::Rope::from_str("plain\n");
        buf.generation = 1;
        buf.recompute_display_regions(false, false, 4);
        assert!(buf.display_regions.is_empty());
        let (text, col) = buf.display_text_and_col(0, 3);
        assert_eq!(text, "plain");
        assert_eq!(col, 3);
    }

    #[test]
    fn save_streaming_preserves_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stream_test.txt");
        // Build a multi-chunk rope (ropey uses ~1KB chunks internally).
        let chunk = "abcdefghij\n".repeat(200); // ~2.2KB per repeat
        let content = chunk.repeat(5); // ~11KB total, multiple rope chunks
        let mut buf = Buffer::new();
        buf.rope = ropey::Rope::from_str(&content);
        buf.set_file_path(path.clone());
        buf.save().unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(saved, content);
        assert!(!buf.modified);
    }

    #[test]
    fn generation_incremented_on_rope_sync() {
        let mut buf = Buffer::new();
        buf.view = BufferView::Conversation(Box::default());
        let gen_before = buf.generation;

        if let Some(conv) = buf.conversation_mut() {
            conv.push_assistant("Hello");
        }
        let changed = buf.sync_conversation_rope();
        assert!(changed);
        assert!(
            buf.generation > gen_before,
            "generation should increment when rope content changes"
        );

        // Second sync with no new content — generation unchanged.
        let gen_after_first = buf.generation;
        let changed2 = buf.sync_conversation_rope();
        assert!(!changed2);
        assert_eq!(buf.generation, gen_after_first);
    }

    // --- Content hash tests ---

    #[test]
    fn hash_detects_external_edit() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("hash_test.txt");
        std::fs::write(&file, "original").unwrap();
        let buf = Buffer::from_file(&file).unwrap();
        // Modify file externally
        std::fs::write(&file, "modified").unwrap();
        assert!(buf.check_disk_changed_by_hash());
    }

    #[test]
    fn hash_stable_on_no_change() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("hash_test.txt");
        std::fs::write(&file, "unchanged").unwrap();
        let buf = Buffer::from_file(&file).unwrap();
        assert!(!buf.check_disk_changed_by_hash());
    }

    #[test]
    fn hash_handles_missing_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("hash_test.txt");
        std::fs::write(&file, "delete me").unwrap();
        let buf = Buffer::from_file(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        // check_disk_changed_by_hash returns false when file is missing (can't read)
        assert!(!buf.check_disk_changed_by_hash());
    }

    #[test]
    fn hash_handles_empty_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("empty.txt");
        std::fs::write(&file, "").unwrap();
        let buf = Buffer::from_file(&file).unwrap();
        assert!(!buf.check_disk_changed_by_hash());
        assert!(buf.content_hash.is_some());
    }

    #[test]
    fn hash_length_always_64() {
        // SHA-256 hex digest is always 64 chars
        let inputs: Vec<&str> = vec!["", "hello", "日本語"];
        for input in &inputs {
            let tmp = tempfile::TempDir::new().unwrap();
            let file = tmp.path().join("hash_len.txt");
            std::fs::write(&file, input).unwrap();
            let buf = Buffer::from_file(&file).unwrap();
            assert_eq!(buf.content_hash.as_ref().unwrap().len(), 64);
        }
        // Also test a large input
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("hash_len_large.txt");
        std::fs::write(&file, "a".repeat(10000)).unwrap();
        let buf = Buffer::from_file(&file).unwrap();
        assert_eq!(buf.content_hash.as_ref().unwrap().len(), 64);
    }

    // --- Collaborative sync tests ---

    #[test]
    fn enable_sync_populates_doc() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("hello world");
        buf.enable_sync(42);
        assert!(buf.sync_doc.is_some());
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "hello world");
    }

    #[test]
    fn insert_char_generates_sync_update() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_char(&mut win, 'A');
        assert_eq!(buf.pending_sync_updates.len(), 1);
        assert_eq!(buf.text(), "A");
        // Sync doc should match rope
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "A");
    }

    #[test]
    fn delete_generates_sync_update() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("hello");
        buf.enable_sync(1);
        buf.delete_range(1, 3); // delete "el"
        assert_eq!(buf.pending_sync_updates.len(), 1);
        assert_eq!(buf.text(), "hlo");
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "hlo");
    }

    #[test]
    fn apply_sync_update_rebuilds_rope() {
        // A starts with content
        let mut buf_a = Buffer::new();
        buf_a.rope = Rope::from_str("hello");
        buf_a.enable_sync(1);

        // B starts empty, receives A's full state
        let mut buf_b = Buffer::new();
        buf_b.sync_doc = Some(mae_sync::text::TextSync::with_client_id("", 2));

        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        buf_b.apply_sync_update(&state).unwrap();
        assert_eq!(buf_b.text(), "hello");

        // A inserts, B applies the update
        buf_a.insert_text_at(5, " world");
        let update = buf_a.pending_sync_updates.pop().unwrap();
        buf_b.apply_sync_update(&update).unwrap();

        assert_eq!(buf_b.text(), "hello world");
    }

    #[test]
    fn cursor_offset_adjustment_after_remote_insert() {
        // Simulates the cursor drift fix: when a remote peer inserts text
        // before the cursor, the cursor offset must shift right by the
        // insertion length. When text is inserted after, cursor stays.
        let mut buf_a = Buffer::new();
        buf_a.rope = Rope::from_str("hello world");
        buf_a.enable_sync(1);

        let mut buf_b = Buffer::new();
        buf_b.sync_doc = Some(mae_sync::text::TextSync::with_client_id("", 2));
        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        buf_b.apply_sync_update(&state).unwrap();

        // B's cursor is at offset 6 ("w" in "world").
        let cursor_offset: usize = 6;

        // A inserts "dear " at offset 6 (before B's cursor).
        buf_a.insert_text_at(6, "dear ");
        let old_rope = buf_b.rope().clone();
        let old_len = old_rope.len_chars();
        let update = buf_a.pending_sync_updates.pop().unwrap();
        buf_b.apply_sync_update(&update).unwrap();
        let new_len = buf_b.rope().len_chars();
        let delta = new_len as isize - old_len as isize;
        let edit_pos = old_rope
            .chars()
            .zip(buf_b.rope().chars())
            .position(|(a, b)| a != b)
            .unwrap_or(old_len.min(new_len));

        // Cursor was at 6, edit at 6, delta = +5 → cursor should move to 11.
        let adjusted = if cursor_offset <= edit_pos {
            cursor_offset
        } else {
            ((cursor_offset as isize + delta).max(0) as usize).max(edit_pos)
        };
        assert_eq!(edit_pos, 6);
        assert_eq!(delta, 5);
        // Cursor at edit_pos stays put (text inserted at cursor position
        // pushes cursor to the right? Actually no — with <= check, cursor
        // at edit_pos stays. This matches vim behavior: insert before cursor
        // doesn't move cursor conceptually).
        assert_eq!(adjusted, 6);
        assert_eq!(buf_b.text(), "hello dear world");

        // Now test cursor AFTER the edit position.
        let cursor_after: usize = 8; // "r" in original "world" (offset 8)
        let adjusted_after = if cursor_after <= edit_pos {
            cursor_after
        } else {
            ((cursor_after as isize + delta).max(0) as usize).max(edit_pos)
        };
        // 8 + 5 = 13 — correct, "r" moved from 8 to 13 in "hello dear world".
        assert_eq!(adjusted_after, 13);
    }

    #[test]
    fn cursor_offset_adjustment_after_remote_delete() {
        let mut buf_a = Buffer::new();
        buf_a.rope = Rope::from_str("hello dear world");
        buf_a.enable_sync(1);

        let mut buf_b = Buffer::new();
        buf_b.sync_doc = Some(mae_sync::text::TextSync::with_client_id("", 2));
        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        buf_b.apply_sync_update(&state).unwrap();

        // B's cursor is at offset 13 ("r" in "world").
        let cursor_offset: usize = 13;

        // A deletes "dear " (offsets 6..11).
        buf_a.delete_range(6, 11);
        let old_rope = buf_b.rope().clone();
        let old_len = old_rope.len_chars();
        let update = buf_a.pending_sync_updates.pop().unwrap();
        buf_b.apply_sync_update(&update).unwrap();
        let new_len = buf_b.rope().len_chars();
        let delta = new_len as isize - old_len as isize;
        let edit_pos = old_rope
            .chars()
            .zip(buf_b.rope().chars())
            .position(|(a, b)| a != b)
            .unwrap_or(old_len.min(new_len));

        assert_eq!(edit_pos, 6);
        assert_eq!(delta, -5);

        // Cursor at 13, after deleted range → 13 + (-5) = 8
        let adjusted = if cursor_offset <= edit_pos {
            cursor_offset
        } else {
            ((cursor_offset as isize + delta).max(0) as usize).max(edit_pos)
        };
        assert_eq!(adjusted, 8);
        assert_eq!(buf_b.text(), "hello world");
    }

    #[test]
    fn disable_sync_returns_state() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("test");
        buf.enable_sync(1);
        let state = buf.disable_sync();
        assert!(state.is_some());
        assert!(!state.unwrap().is_empty());
        assert!(buf.sync_doc.is_none());
    }

    #[test]
    fn no_sync_updates_when_disabled() {
        let (mut buf, mut win) = new_buf_win();
        // sync_doc is None by default
        buf.insert_char(&mut win, 'X');
        assert!(buf.pending_sync_updates.is_empty());
    }

    #[test]
    fn reload_from_disk_of_a_shared_buffer_is_refused() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("sync_reload.txt");
        std::fs::write(&file, "original").unwrap();
        let mut buf = Buffer::from_file(&file).unwrap();
        buf.enable_sync(1);
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "original");
        // Change file on disk and reload
        std::fs::write(&file, "reloaded content").unwrap();
        assert!(buf.reload_from_disk().is_err());
        assert_eq!(buf.text(), "original");
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "original");
    }

    #[test]
    fn replace_contents_rebuilds_sync() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("before");
        buf.enable_sync(1);
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "before");
        buf.replace_contents("after replacement");
        assert_eq!(buf.text(), "after replacement");
        assert_eq!(
            buf.sync_doc.as_ref().unwrap().content(),
            "after replacement"
        );
    }

    #[test]
    fn replace_contents_bumps_generation() {
        // Regression: replace_contents used to leave `generation` untouched
        // while its sibling replace_rope bumped it, so caches keyed on
        // (buffer_idx, generation) — e.g. WindowRenderCache — could not tell
        // a freshly-repopulated buffer (like a graph-view companion window
        // navigating to a new node) from an unchanged one.
        let mut buf = Buffer::new();
        let gen_before = buf.generation;
        buf.replace_contents("new content");
        assert!(
            buf.generation > gen_before,
            "replace_contents must bump generation so render caches invalidate"
        );
    }

    #[test]
    fn reload_from_disk_bumps_generation() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("gen_reload.txt");
        std::fs::write(&file, "original").unwrap();
        let mut buf = Buffer::from_file(&file).unwrap();
        let gen_before = buf.generation;
        std::fs::write(&file, "reloaded content").unwrap();
        buf.reload_from_disk().unwrap();
        assert!(
            buf.generation > gen_before,
            "reload_from_disk must bump generation so render caches invalidate"
        );
    }

    #[test]
    fn undo_rebuilds_sync() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "hello");
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "hello");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "");
        assert_eq!(buf.sync_doc.as_ref().unwrap().content(), "");
    }

    #[test]
    fn sync_roundtrip_preserves_org_structure() {
        let org_content =
            "* TODO Fix bug\n- [ ] item\n- [x] done\n:PROPERTIES:\n :ID: abc\n:END:\n";
        let mut buf_a = Buffer::new();
        buf_a.rope = Rope::from_str(org_content);
        buf_a.enable_sync(1);

        // B receives A's full state
        let mut buf_b = Buffer::new();
        buf_b.sync_doc = Some(mae_sync::text::TextSync::with_client_id("", 2));
        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        buf_b.apply_sync_update(&state).unwrap();

        // Text survives roundtrip
        assert_eq!(buf_b.text(), org_content);

        // Org structural spans are identical on both sides
        let source_a: String = buf_a.rope().chars().collect();
        let source_b: String = buf_b.rope().chars().collect();
        let spans_a = crate::syntax::markup::compute_org_spans(&source_a);
        let spans_b = crate::syntax::markup::compute_org_spans(&source_b);
        assert_eq!(
            spans_a.len(),
            spans_b.len(),
            "span count mismatch after sync"
        );
        for (a, b) in spans_a.iter().zip(spans_b.iter()) {
            assert_eq!(a.theme_key, b.theme_key, "span theme_key mismatch");
            assert_eq!(a.byte_start, b.byte_start, "span byte_start mismatch");
            assert_eq!(a.byte_end, b.byte_end, "span byte_end mismatch");
        }
    }

    #[test]
    fn sync_update_bumps_generation() {
        let mut buf_a = Buffer::new();
        buf_a.rope = Rope::from_str("hello");
        buf_a.enable_sync(1);

        let mut buf_b = Buffer::new();
        buf_b.sync_doc = Some(mae_sync::text::TextSync::with_client_id("", 2));
        let gen_before = buf_b.generation;

        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        buf_b.apply_sync_update(&state).unwrap();

        assert!(
            buf_b.generation > gen_before,
            "apply_sync_update must bump generation to invalidate display caches"
        );
    }

    #[test]
    fn buffer_close_drops_sync() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("synced content");
        buf.enable_sync(1);
        assert!(buf.sync_doc.is_some());
        // Simulate close by dropping — just verify disable_sync works cleanly
        let state = buf.disable_sync();
        assert!(state.is_some());
        assert!(buf.sync_doc.is_none());
        // No panic = success
    }

    #[test]
    fn load_sync_state_clears_undo_redo() {
        let (mut buf, mut win) = new_buf_win();
        insert_str(&mut buf, &mut win, "first");
        insert_str(&mut buf, &mut win, " second");
        assert!(
            !buf.undo_stack.is_empty(),
            "precondition: undo stack has entries"
        );

        let ts = mae_sync::text::TextSync::new("server content");
        let state = ts.encode_state();
        buf.load_sync_state(&state, 99).unwrap();

        assert_eq!(buf.text(), "server content");
        assert!(
            buf.undo_stack.is_empty(),
            "undo stack must be cleared after load_sync_state"
        );
        assert!(
            buf.redo_stack.is_empty(),
            "redo stack must be cleared after load_sync_state"
        );
        assert!(
            !buf.modified,
            "buffer should not be modified after sync load"
        );
    }

    #[test]
    fn load_sync_state_replaces_existing_content() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("local content that should be replaced");

        let ts = mae_sync::text::TextSync::new("server content");
        let state = ts.encode_state();
        buf.load_sync_state(&state, 42).unwrap();

        assert_eq!(buf.text(), "server content");
        assert!(
            !buf.text().contains("local content"),
            "local content must be fully replaced"
        );
    }

    // --- CRDT undo tests ---

    #[test]
    fn undo_synced_uses_crdt() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_char(&mut win, 'A');
        buf.insert_char(&mut win, 'B');
        assert_eq!(buf.text(), "AB");

        // Undo should use CRDT path (not EditAction stack).
        buf.undo(&mut win);
        // With capture_timeout=u64::MAX and no undo_reset between inserts,
        // both chars merge into one undo item.  Undo removes both.
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn undo_unsynced_unchanged() {
        // Non-synced buffers should still use the EditAction stack.
        let (mut buf, mut win) = new_buf_win();
        buf.insert_char(&mut win, 'X');
        assert_eq!(buf.text(), "X");
        buf.undo(&mut win);
        assert_eq!(buf.text(), "");
    }

    #[test]
    fn undo_synced_generates_pending_updates() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_char(&mut win, 'A');
        // Drain the insert's pending update.
        buf.pending_sync_updates.clear();

        buf.undo(&mut win);
        // CRDT undo should produce updates for broadcast.
        assert!(
            !buf.pending_sync_updates.is_empty(),
            "CRDT undo should generate broadcast updates"
        );
    }

    #[test]
    fn undo_synced_redo_roundtrip() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "hello");
        assert_eq!(buf.text(), "hello");
        buf.pending_sync_updates.clear();

        buf.undo(&mut win);
        assert_eq!(buf.text(), "");

        buf.redo(&mut win);
        assert_eq!(buf.text(), "hello");
    }

    #[test]
    fn redo_survives_remote_update_through_buffer() {
        // Simulate the E2E scenario: A inserts, B inserts, A undoes,
        // B's undo arrives as remote update, then A redoes.
        let (mut buf_a, mut win_a) = new_buf_win();
        buf_a.enable_sync(1);

        // A inserts "base\n"
        buf_a.insert_text_at(0, "base\n");
        buf_a.pending_sync_updates.clear();
        // Explicit boundary so "base\n" and "from-A\n" are separate undo items.
        buf_a.sync_undo_boundary();

        // Create B's doc with A's state
        let mut doc_b = mae_sync::text::TextSync::from_state_with_client_id(
            &buf_a.sync_doc.as_ref().unwrap().encode_state(),
            2,
        )
        .unwrap();
        doc_b.enable_undo();

        // A inserts "from-A\n"
        buf_a.insert_text_at(5, "from-A\n");
        assert!(buf_a.text().contains("from-A"));
        // Send A's update to B
        for u in &buf_a.pending_sync_updates {
            doc_b.apply_update(u).unwrap();
        }
        buf_a.pending_sync_updates.clear();

        // B inserts "from-B\n"
        let update_b = doc_b.insert(5, "from-B\n");
        buf_a.apply_sync_update(&update_b).unwrap();
        assert!(buf_a.text().contains("from-A"));
        assert!(buf_a.text().contains("from-B"));

        // A undoes its insert
        buf_a.undo(&mut win_a);
        assert!(!buf_a.text().contains("from-A"), "from-A should be gone");
        assert!(buf_a.text().contains("from-B"), "from-B should survive");
        // Send A's undo to B
        for u in &buf_a.pending_sync_updates {
            doc_b.apply_update(u).unwrap();
        }
        buf_a.pending_sync_updates.clear();

        // B undoes its insert → remote update arrives at A
        let b_undo_result = doc_b.undo();
        for u in &b_undo_result.updates {
            buf_a.apply_sync_update(u).unwrap();
        }
        assert!(
            !buf_a.text().contains("from-B"),
            "from-B gone after B's undo"
        );
        assert_eq!(buf_a.text(), "base\n");

        // A redoes — should restore from-A
        buf_a.redo(&mut win_a);
        assert!(
            buf_a.text().contains("from-A"),
            "redo should restore from-A; got: {:?}",
            buf_a.text()
        );
    }

    #[test]
    fn load_sync_state_enables_undo() {
        let ts = mae_sync::text::TextSync::new("server content");
        let state = ts.encode_state();

        let mut buf = Buffer::new();
        buf.load_sync_state(&state, 42).unwrap();
        assert!(
            buf.sync_doc.as_ref().unwrap().undo_mgr_active(),
            "load_sync_state should enable undo"
        );
    }

    #[test]
    fn enable_sync_enables_undo() {
        let mut buf = Buffer::new();
        buf.enable_sync(42);
        assert!(
            buf.sync_doc.as_ref().unwrap().undo_mgr_active(),
            "enable_sync should enable undo"
        );
    }

    // --- Modified flag with CRDT undo/redo ---

    #[test]
    fn crdt_undo_to_saved_state_clears_modified() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "hello");
        buf.pending_sync_updates.clear();

        // Save — captures content hash
        let dir = tempfile::tempdir().unwrap();
        buf.file_path = Some(dir.path().join("test.txt"));
        buf.save().unwrap();
        assert!(!buf.modified, "should be clean after save");
        assert!(buf.saved_content_hash.is_some());

        // Edit after save
        buf.sync_undo_boundary();
        buf.insert_text_at(5, " world");
        assert!(buf.modified, "should be modified after edit");

        // Undo back to saved state
        buf.undo(&mut win);
        assert!(
            !buf.modified,
            "undo to saved state should clear modified flag"
        );
        assert_eq!(buf.text(), "hello");
    }

    #[test]
    fn crdt_redo_after_undo_restores_modified() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "base");
        buf.pending_sync_updates.clear();

        let dir = tempfile::tempdir().unwrap();
        buf.file_path = Some(dir.path().join("test.txt"));
        buf.save().unwrap();

        buf.sync_undo_boundary();
        buf.insert_text_at(4, " extra");

        // Undo → clean
        buf.undo(&mut win);
        assert!(!buf.modified);

        // Redo → dirty again
        buf.redo(&mut win);
        assert!(buf.modified, "redo past saved state should set modified");
        assert_eq!(buf.text(), "base extra");
    }

    #[test]
    fn crdt_modified_flag_never_saved_always_modified() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "never saved");
        buf.pending_sync_updates.clear();
        buf.sync_undo_boundary();

        // Undo without ever saving — should remain modified (no saved state)
        buf.undo(&mut win);
        assert!(
            buf.modified,
            "buffer that was never saved should stay modified after undo"
        );
    }

    #[test]
    fn crdt_undo_redo_roundtrip_modified_flag() {
        let (mut buf, mut win) = new_buf_win();
        buf.enable_sync(1);
        buf.insert_text_at(0, "a");
        buf.pending_sync_updates.clear();

        let dir = tempfile::tempdir().unwrap();
        buf.file_path = Some(dir.path().join("test.txt"));
        buf.save().unwrap();

        // Make 3 edits
        for s in &[" b", " c", " d"] {
            buf.sync_undo_boundary();
            let pos = buf.rope.len_chars();
            buf.insert_text_at(pos, s);
        }
        assert!(buf.modified);

        // Undo all 3 → back to saved state
        buf.undo(&mut win);
        buf.undo(&mut win);
        buf.undo(&mut win);
        assert!(
            !buf.modified,
            "3x undo to saved state should clear modified"
        );

        // Redo 1 → dirty
        buf.redo(&mut win);
        assert!(buf.modified);

        // Undo 1 → clean again
        buf.undo(&mut win);
        assert!(!buf.modified);
    }

    // --- Unicode/emoji CRDT sync convergence ---

    #[test]
    fn unicode_emoji_sync_convergence() {
        // Test that multi-byte Unicode and emoji survive CRDT round-trip.
        let mut doc_a = Buffer::new();
        doc_a.rope = Rope::from_str("café 🔥👨‍👩‍👧‍👦 naïve");
        doc_a.enable_sync(1);

        let mut doc_b = Buffer::new();
        doc_b.sync_doc = Some(
            mae_sync::text::TextSync::from_state_with_client_id(
                &doc_a.sync_doc.as_ref().unwrap().encode_state(),
                2,
            )
            .unwrap(),
        );
        doc_b.rope = doc_b.sync_doc.as_ref().unwrap().rope().clone();

        assert_eq!(doc_b.text(), "café 🔥👨‍👩‍👧‍👦 naïve");

        // A inserts emoji at a multi-byte boundary
        doc_a.insert_text_at(5, "🎉");
        let update = doc_a.pending_sync_updates.pop().unwrap();
        doc_b.apply_sync_update(&update).unwrap();
        assert_eq!(
            doc_a.text(),
            doc_b.text(),
            "unicode content must converge after emoji insert"
        );

        // B inserts combining diacritics
        doc_b.sync_doc.as_mut().unwrap().insert(0, "ñ á ö ");
        doc_b.rope = doc_b.sync_doc.as_ref().unwrap().rope().clone();
        let sv_a = doc_a.sync_doc.as_ref().unwrap().state_vector();
        let diff = doc_b.sync_doc.as_ref().unwrap().encode_diff(&sv_a);
        doc_a.apply_sync_update(&diff).unwrap();
        assert_eq!(
            doc_a.text(),
            doc_b.text(),
            "combining diacritics must converge"
        );
    }

    #[test]
    fn unicode_concurrent_inserts_converge() {
        // Both clients insert different emoji at the same position concurrently.
        let mut doc_a = Buffer::new();
        doc_a.rope = Rope::from_str("hello");
        doc_a.enable_sync(1);

        let state = doc_a.sync_doc.as_ref().unwrap().encode_state();
        let mut doc_b = Buffer::new();
        doc_b.sync_doc =
            Some(mae_sync::text::TextSync::from_state_with_client_id(&state, 2).unwrap());
        doc_b.rope = doc_b.sync_doc.as_ref().unwrap().rope().clone();

        // Concurrent emoji inserts at position 5
        doc_a.insert_text_at(5, "🍕");
        doc_b.sync_doc.as_mut().unwrap().insert(5, "🍔");
        doc_b.rope = doc_b.sync_doc.as_ref().unwrap().rope().clone();

        // Cross-sync
        let update_a = doc_a.pending_sync_updates.pop().unwrap();
        let sv_a = doc_a.sync_doc.as_ref().unwrap().state_vector();
        let diff_b = doc_b.sync_doc.as_ref().unwrap().encode_diff(&sv_a);

        doc_b.apply_sync_update(&update_a).unwrap();
        doc_a.apply_sync_update(&diff_b).unwrap();

        assert_eq!(
            doc_a.text(),
            doc_b.text(),
            "concurrent emoji inserts must converge to identical content"
        );
        // Both emoji present regardless of order
        assert!(doc_a.text().contains("🍕"));
        assert!(doc_a.text().contains("🍔"));
    }

    // --- Buffer close mid-sync ---

    #[test]
    fn buffer_close_mid_pending_updates() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("content");
        buf.enable_sync(1);

        // Simulate pending updates that haven't been drained
        buf.insert_text_at(7, " extra");
        assert!(!buf.pending_sync_updates.is_empty());

        // Close buffer (disable sync) while updates are pending
        let state = buf.disable_sync();
        assert!(state.is_some(), "should return state for persistence");
        assert!(buf.sync_doc.is_none());
        // Buffer should still be usable after close
        assert_eq!(buf.text(), "content extra");
    }

    // --- Redo after cascading remote updates ---

    #[test]
    fn redo_survives_two_remote_updates() {
        let (mut buf_a, mut win_a) = new_buf_win();
        buf_a.enable_sync(1);
        buf_a.insert_text_at(0, "base\n");
        buf_a.pending_sync_updates.clear();
        buf_a.sync_undo_boundary();

        // Create B and C from A's state
        let state = buf_a.sync_doc.as_ref().unwrap().encode_state();
        let mut doc_b = mae_sync::text::TextSync::from_state_with_client_id(&state, 2).unwrap();
        let mut doc_c = mae_sync::text::TextSync::from_state_with_client_id(&state, 3).unwrap();

        // A inserts, then undoes
        buf_a.insert_text_at(5, "from-A\n");
        buf_a.pending_sync_updates.clear();
        buf_a.sync_undo_boundary();
        buf_a.undo(&mut win_a);
        buf_a.pending_sync_updates.clear();

        // B inserts
        let update_b = doc_b.insert(5, "from-B\n");
        buf_a.apply_sync_update(&update_b).unwrap();

        // C inserts
        let update_c = doc_c.insert(5, "from-C\n");
        buf_a.apply_sync_update(&update_c).unwrap();

        // A redo should still work after receiving 2 remote updates
        buf_a.redo(&mut win_a);
        assert!(
            buf_a.text().contains("from-A"),
            "redo must restore A's local edit even after 2 remote updates"
        );
        assert!(buf_a.text().contains("from-B"));
        assert!(buf_a.text().contains("from-C"));
    }

    // --- Reload from disk while sync active ---

    /// A temp file whose name no other live process can generate.
    ///
    /// `tempfile` draws names from `fastrand`, seeded from the clock and the
    /// thread id only, so two test processes started together can draw the
    /// same one. On Windows a name whose file is deleted but still open
    /// ("delete pending") fails with ACCESS_DENIED, which `tempfile` does not
    /// retry as a collision (#962). The process id keeps names apart.
    fn unique_temp_file() -> tempfile::NamedTempFile {
        tempfile::Builder::new()
            .prefix(&format!("mae-test-{}-", std::process::id()))
            .tempfile()
            .unwrap()
    }

    #[test]
    fn reload_from_disk_preserves_sync() {
        let tmp = unique_temp_file();
        std::fs::write(tmp.path(), "initial content").unwrap();
        let mut buf = Buffer::from_file(tmp.path()).unwrap();
        buf.enable_sync(1);

        // Make a synced edit
        buf.insert_text_at(0, "prefix ");
        let had_updates = !buf.pending_sync_updates.is_empty();
        assert!(had_updates, "should have pending sync updates");

        // Simulate external file change + reload
        std::fs::write(tmp.path(), "external content").unwrap();
        let _ = buf.reload_from_disk();

        // Sync doc should still be active after reload
        assert!(buf.sync_doc.is_some(), "sync_doc must survive disk reload");
    }

    // --- Sync enable/disable toggle ---

    #[test]
    fn sync_toggle_preserves_content() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("original");
        buf.enable_sync(1);

        buf.insert_text_at(8, " synced");
        assert_eq!(buf.text(), "original synced");

        // Disable sync
        let saved_state = buf.disable_sync();
        assert!(saved_state.is_some());

        // Edit while unsynced
        buf.rope = Rope::from_str("original synced local");

        // Re-enable sync — content should be the new local content
        buf.enable_sync(2);
        assert_eq!(
            buf.text(),
            "original synced local",
            "re-enable should use current rope content"
        );
    }

    // --- 3-client concurrent inserts at same position ---

    #[test]
    fn three_client_concurrent_inserts_same_position() {
        let mut doc_a = Buffer::new();
        doc_a.rope = Rope::from_str("base");
        doc_a.enable_sync(1);

        let state = doc_a.sync_doc.as_ref().unwrap().encode_state();
        let mut doc_b = mae_sync::text::TextSync::from_state_with_client_id(&state, 2).unwrap();
        let mut doc_c = mae_sync::text::TextSync::from_state_with_client_id(&state, 3).unwrap();

        // All three insert at position 4 concurrently
        doc_a.insert_text_at(4, "-A");
        let update_a_b = doc_b.insert(4, "-B");
        let update_a_c = doc_c.insert(4, "-C");

        // Cross-sync everything
        let update_from_a = doc_a.pending_sync_updates.pop().unwrap();
        doc_b.apply_update(&update_from_a).unwrap();
        doc_c.apply_update(&update_from_a).unwrap();

        doc_a.apply_sync_update(&update_a_b).unwrap();
        doc_c.apply_update(&update_a_b).unwrap();

        doc_a.apply_sync_update(&update_a_c).unwrap();
        doc_b.apply_update(&update_a_c).unwrap();

        let text_a = doc_a.text();
        let text_b: String = doc_b.rope().chars().collect();
        let text_c: String = doc_c.rope().chars().collect();

        assert_eq!(text_a, text_b, "A and B must converge");
        assert_eq!(text_b, text_c, "B and C must converge");
        assert!(text_a.contains("-A"));
        assert!(text_a.contains("-B"));
        assert!(text_a.contains("-C"));
    }

    // --- Rapid rejoin cycles ---

    #[test]
    fn rapid_rejoin_no_state_duplication() {
        let mut buf = Buffer::new();
        buf.rope = Rope::from_str("persist");

        for i in 0..5 {
            buf.enable_sync(100 + i);
            buf.insert_text_at(buf.rope.len_chars(), &format!(" r{}", i));
            buf.pending_sync_updates.clear();
            buf.disable_sync();
        }

        // After 5 cycles, content should have all appends, no duplicates
        let text = buf.text();
        assert!(text.starts_with("persist"));
        for i in 0..5 {
            let marker = format!(" r{}", i);
            assert_eq!(
                text.matches(&marker).count(),
                1,
                "marker '{}' should appear exactly once, not duplicated by rejoin",
                marker
            );
        }
    }

    // --- Cursor position preserved across sync update ---

    #[test]
    fn cursor_preserved_after_remote_insert_before() {
        let (mut buf, _win) = new_buf_win();
        buf.rope = Rope::from_str("hello world");
        buf.enable_sync(1);

        let state = buf.sync_doc.as_ref().unwrap().encode_state();
        let mut remote = mae_sync::text::TextSync::from_state_with_client_id(&state, 2).unwrap();

        // Local cursor at "world" (offset 6)
        let cursor_offset = 6usize;
        let (_row, col) = buf.row_col_from_offset(cursor_offset);
        assert_eq!(col, 6);

        // Remote inserts "xxx " before cursor (at position 0)
        let update = remote.insert(0, "xxx ");
        buf.apply_sync_update(&update).unwrap();

        // After remote insert of 4 chars at pos 0, "world" moved to offset 10
        let (new_row, new_col) = buf.row_col_from_offset(cursor_offset);
        // The char_offset_at → row_col_from_offset round-trip preserves the
        // ORIGINAL char offset. The collab_bridge handler captures the offset
        // before apply and restores after, so cursor stays at same content.
        // Here we verify the conversion functions are consistent.
        assert_eq!(buf.char_offset_at(new_row, new_col), cursor_offset);
    }

    // --- saved_content_hash reset on load/enable ---

    #[test]
    fn enable_sync_clears_saved_state_vector() {
        let mut buf = Buffer::new();
        buf.saved_content_hash = Some("stale_hash".to_string()); // fake stale value
        buf.enable_sync(1);
        assert!(
            buf.saved_content_hash.is_none(),
            "enable_sync must clear stale saved state vector"
        );
    }

    #[test]
    fn load_sync_state_clears_saved_state_vector() {
        let ts = mae_sync::text::TextSync::new("content");
        let state = ts.encode_state();

        let mut buf = Buffer::new();
        buf.saved_content_hash = Some("stale_hash".to_string());
        buf.load_sync_state(&state, 42).unwrap();
        assert!(
            buf.saved_content_hash.is_none(),
            "load_sync_state must clear stale saved state vector"
        );
    }
}
