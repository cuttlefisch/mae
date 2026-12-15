//! Editor option registry — single source of truth for all configurable options.
//!
//! Every option has a canonical name (underscore-separated, used by `:set`),
//! optional aliases (hyphen-separated, used by Scheme's `set-option!`),
//! documentation, type, default value, and an optional config.toml key path.
//!
//! Uses `Cow<'static, str>` so built-in options pay zero allocation cost
//! while module-defined options can register at runtime with owned Strings.
//!
//! The registry is queried by:
//! - `:set` ex-command handler
//! - `set-option!` Scheme function (via `Editor::set_option`)
//! - `execute_set_option` AI tool (via `Editor::set_option`)
//! - `describe-option` command
//! - KB auto-generation (`install_option_nodes`)

use std::borrow::Cow;

/// The kind of value an option accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionKind {
    Bool,
    Int,
    String,
    Float,
    Theme,
}

impl std::fmt::Display for OptionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OptionKind::Bool => write!(f, "boolean"),
            OptionKind::Int => write!(f, "integer"),
            OptionKind::String => write!(f, "string"),
            OptionKind::Float => write!(f, "float"),
            OptionKind::Theme => write!(f, "theme name"),
        }
    }
}

/// Metadata for a single editor option.
///
/// Uses `Cow<'static, str>` so built-in options use zero-cost `&'static str`
/// while module-defined options can register with owned `String` at runtime.
pub struct OptionDef {
    /// Canonical name: `"line_numbers"` (underscore-separated).
    pub name: Cow<'static, str>,
    /// Alternative names (e.g. Scheme hyphenated form): `["line-numbers"]`.
    pub aliases: Vec<Cow<'static, str>>,
    /// Human-readable documentation.
    pub doc: Cow<'static, str>,
    /// Value type.
    pub kind: OptionKind,
    /// Default value as a string.
    pub default_value: Cow<'static, str>,
    /// TOML path in config.toml, if persistable. e.g. `"editor.line_numbers"`.
    pub config_key: Option<Cow<'static, str>>,
    /// Valid values for enum-like options (tab completion). Empty = any value.
    pub valid_values: Vec<Cow<'static, str>>,
}

/// Registry of all known editor options.
pub struct OptionRegistry {
    options: Vec<OptionDef>,
    /// Current values for options with no hardcoded Rust field --
    /// `register_dynamic` (e.g. from Scheme's `(define-option! ...)`)
    /// only ever added a NAME/default/doc to `options` above; nothing
    /// backed the actual VALUE, so `Editor::get_option`/`set_option`
    /// both fell through to `None`/`Err("Unknown option")` for any name
    /// not in their own hardcoded match (confirmed a real, live bug this
    /// way -- a module-registered option was listed in `*option-list*`/
    /// docs but genuinely unreadable/unsettable). Seeded with the
    /// option's own default at registration time, so it's readable
    /// immediately; `register_dynamic` never overwrites an existing
    /// entry here (a live-set value must survive `:reload-modules`
    /// re-registering the same option name).
    dynamic_values: std::collections::HashMap<String, String>,
}

impl Default for OptionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Helper macro to construct a static OptionDef without Cow boilerplate.
macro_rules! opt {
    ($name:expr, $aliases:expr, $doc:expr, $kind:expr, $default:expr, $key:expr, $vals:expr) => {
        OptionDef {
            name: Cow::Borrowed($name),
            aliases: {
                const A: &[&str] = $aliases;
                A.iter().map(|s| Cow::Borrowed(*s)).collect()
            },
            doc: Cow::Borrowed($doc),
            kind: $kind,
            default_value: Cow::Borrowed($default),
            config_key: $key.map(Cow::Borrowed),
            valid_values: {
                const V: &[&str] = $vals;
                V.iter().map(|s| Cow::Borrowed(*s)).collect()
            },
        }
    };
}

impl OptionRegistry {
    /// KB maintenance options, held out of the (very large) option vector so it
    /// does not grow further.
    ///
    /// `OptionRegistry::new` is ~1,130 lines against an 80-line ceiling. The
    /// structural gate is per-function precisely so the remedy for touching it is
    /// local — moving a group out — rather than architectural (CLAUDE.md,
    /// 2026-08-25 amendment).
    fn kb_maintenance_options() -> Vec<OptionDef> {
        // Chained from here, not from `new`, so `new` does not grow a line.
        let mut v = Self::kb_remote_hub_options();
        v.extend(Self::scheme_limit_options());
        v.extend(Self::kb_types_options());
        v.extend([
            opt!("kb_daily_chain_gap_max", &["kb-daily-chain-gap-max"],
                "Max days to walk backwards when chain-filling daily notes",
                OptionKind::Int, "90", Some("kb.daily_chain_gap_max"), &[]),
            opt!("kb_backup_interval", &["kb-backup-interval"],
                "RESERVED (not yet wired — no automatic-backup task exists; see issue #263). Minutes between automatic KB backups (0 to disable)",
                OptionKind::Int, "1440", Some("kb.backup_interval"), &[]),
            opt!("kb_backup_retention", &["kb-backup-retention"],
                "RESERVED (not yet wired — see issue #263). Number of KB backup snapshots to retain",
                OptionKind::Int, "7", Some("kb.backup_retention"), &[]),
        ]);
        v
    }

    /// KB type options (ADR-121), held out of the large option vector for the
    /// same reason as `kb_maintenance_options`.
    fn kb_types_options() -> Vec<OptionDef> {
        vec![opt!("kb_show_property_edges", &["kb-show-property-edges"],
            "Which links written in property drawers the editor's graph surfaces show (ADR-121 D1): a node's outgoing links and backlinks in its help page, the KB graph view, the health report's counts, orphans, broken links and hubs, and the broken-link warning. `declared` (the default) shows the links written in note text, plus the property links a pinned KB type declares; no type can be pinned yet, so today that is the note-text links alone. `all` adds every property link, each fact once. A remote hub or a daemon-served KB cannot read property links yet, and the surface says so. Not yet followed by the kb_* AI tools or the Scheme kb- primitives, which read note-text links (ADR-121 T1c), nor by search ranking, orphan cleanup or exports. Takes effect immediately.",
            OptionKind::String, mae_kb::PropertyEdgeReading::default().as_option(), Some("kb.show_property_edges"),
            &["declared", "all"])]
    }

    /// Remote KB hub options (ADR-111 P1), held out of the large option vector
    /// for the same reason as `kb_maintenance_options`.
    fn kb_remote_hub_options() -> Vec<OptionDef> {
        vec![opt!("kb_remote_hub_timeout_ms", &["kb-remote-hub-timeout-ms"],
            "Per-request timeout, in milliseconds, for queries to a registered remote KB hub (ADR-111). A hub that does not answer in time is skipped and the result is reported as partial, never as complete. Takes effect immediately.",
            OptionKind::Int, "1500", Some("kb.remote_hub_timeout_ms"), &[])]
    }

    /// Limits of Scheme primitives (`read-file`, `list-directory-recursive`,
    /// the `regex-*` family). Going past one is an error, never a silent
    /// truncation. Defaults mirror `mae_scheme`'s `DEFAULT_*` constants, which a
    /// bare runtime with no editor uses; tests pin that they agree.
    /// The registered default of one of the Scheme limits, so the editor's own
    /// initial value comes from the one definition.
    pub(crate) fn scheme_limit_default(name: &str) -> usize {
        Self::scheme_limit_options()
            .iter()
            .find(|d| d.name == name)
            .and_then(|d| d.default_value.parse().ok())
            .unwrap_or_else(|| panic!("{name} is not a registered Scheme limit"))
    }

    fn scheme_limit_options() -> Vec<OptionDef> {
        vec![
            opt!("scheme_read_file_max_bytes", &["scheme-read-file-max-bytes"],
                "Largest file, in bytes, the Scheme primitive read-file will read. A larger file raises an error; it is never loaded into memory. Must be a positive integer.",
                OptionKind::Int, "1048576", Some("scheme.read_file_max_bytes"), &[]),
            opt!("scheme_directory_walk_max_entries", &["scheme-directory-walk-max-entries"],
                "Most entries list-directory-recursive will return. A larger tree raises an error rather than returning part of it. Must be a positive integer.",
                OptionKind::Int, "100000", Some("scheme.directory_walk_max_entries"), &[]),
            opt!("scheme_regex_size_limit", &["scheme-regex-size-limit"],
                "Largest compiled size, in bytes, of a pattern given to the Scheme regex-* primitives or to kb_search mode=regex. A pattern that compiles larger raises an error. Matching is linear-time whatever this is. Must be a positive integer.",
                OptionKind::Int, "1048576", Some("scheme.regex_size_limit"), &[]),
        ]
    }

    pub fn new() -> Self {
        OptionRegistry {
            options: vec![
                opt!("line_numbers", &["line-numbers", "show-line-numbers"],
                    "Show line numbers in the gutter",
                    OptionKind::Bool, "true", Some("editor.line_numbers"), &[]),
                opt!("relative_line_numbers", &["relative-line-numbers"],
                    "Use relative line numbering (distance from cursor)",
                    OptionKind::Bool, "false", Some("editor.relative_line_numbers"), &[]),
                opt!("word_wrap", &["word-wrap"],
                    "Soft-wrap long lines at the window edge",
                    OptionKind::Bool, "false", Some("editor.word_wrap"), &[]),
                opt!("break_indent", &["break-indent"],
                    "Indent wrapped continuation lines to match the original indentation",
                    OptionKind::Bool, "true", Some("editor.break_indent"), &[]),
                opt!("show_break", &["show-break"],
                    "Character prefix for wrapped continuation lines",
                    OptionKind::String, "↪ ", Some("editor.show_break"), &[]),
                opt!("tab_width", &["tab-width"],
                    "Display width of a tab character, in columns to the next tab-stop",
                    OptionKind::Int, "8", Some("editor.tab_width"), &[]),
                opt!("ambiguous_width", &["ambiguous-width"],
                    "Resolution for Unicode East_Asian_Width=Ambiguous characters (box-drawing, \
                     Greek/Cyrillic subsets, etc): narrow (1 column, default -- correct for most \
                     terminals/fonts) or wide (2 columns -- for CJK-locale terminals that render \
                     these wide). See ADR-087 Rule 3 -- there is no universally correct answer; \
                     this is Vim's 'ambiwidth' / WezTerm's/Ghostty's equivalent option.",
                    OptionKind::String, "narrow", Some("editor.ambiguous_width"),
                    &["narrow", "wide"]),
                opt!("control_char_width", &["control-char-width"],
                    "Display width (in columns) assigned to a raw control character (U+0000..=U+001F, \
                     U+007F..=U+009F) when one appears in buffer/UI text. Unicode leaves this \
                     undefined (unicode-width returns None); MAE previously collapsed it to a \
                     silent 0. Does not affect tab (see tab_width) or newline handling.",
                    OptionKind::Int, "0", Some("editor.control_char_width"), &[]),
                opt!("org_hide_emphasis_markers", &["org-hide-emphasis-markers"],
                    "Hide *bold* and /italic/ markers in Org-mode",
                    OptionKind::Bool, "false", Some("editor.org_hide_emphasis_markers"), &[]),
                opt!("show_fps", &["show-fps"],
                    "Show FPS/frame-timing overlay in the status bar",
                    OptionKind::Bool, "false", Some("editor.show_fps"), &[]),
                opt!("font_size", &["font-size"],
                    "GUI font size in points (6.0–72.0). Takes effect immediately.",
                    OptionKind::Float, "14.0", Some("editor.font_size"), &[]),
                opt!("font_family", &["font-family"],
                    "Primary GUI monospace font family",
                    OptionKind::String, "", Some("editor.font_family"), &[]),
                opt!("icon_font_family", &["icon-font-family"],
                    "Secondary GUI font family for icons and symbols (fallback)",
                    OptionKind::String, "", Some("editor.icon_font_family"), &[]),
                opt!("theme", &[],
                    "Color theme name (use `:theme <name>` or `SPC t t` to cycle)",
                    OptionKind::Theme, "default", Some("editor.theme"), &[]),
                opt!("splash_art", &["splash-art"],
                    "ASCII art variant for the splash screen",
                    OptionKind::String, "bat", None, &[]),
                opt!("splash_image_width", &["splash-image-width"],
                    "Max width percentage for splash image rendering area (10\u{2013}80)",
                    OptionKind::Int, "25", None, &[]),
                opt!("splash_image_height", &["splash-image-height"],
                    "Max height percentage of viewport for splash image (5\u{2013}50)",
                    OptionKind::Int, "20", None, &[]),
                opt!("splash_show_logo", &["splash-show-logo"],
                    "Show ASCII MAE logo text below splash art/image",
                    OptionKind::Bool, "true", None, &[]),
                opt!("debug_mode", &["debug-mode"],
                    "Show RSS/CPU/frame-time in the status bar (Emacs --debug-init equivalent)",
                    OptionKind::Bool, "false", Some("editor.debug_mode"), &[]),
                opt!("clipboard", &["clipboard-mode"],
                    "Clipboard integration: unnamedplus, unnamed, or internal",
                    OptionKind::String, "unnamed", Some("editor.clipboard"),
                    &["unnamedplus", "unnamed", "internal"]),
                opt!("ai_tier", &["ai-tier"],
                    "AI permission tier auto-approved without asking: readonly, write, shell, privileged (aliases accepted, case-insensitive). Set in init.scm — (set-option! \"ai-tier\" \"shell\") — or config.toml; MAE_AI_PERMISSIONS overrides both. Changing it at runtime takes effect on the next tool call.",
                    OptionKind::String, "readonly", Some("ai.auto_approve_tier"), crate::PermissionTier::VALID_SPELLINGS),
                opt!("ai_editor", &["ai-editor"],
                    "Command to launch for AI agent shell sessions (e.g. mae-agent, claude, aider)",
                    OptionKind::String, "mae-agent", Some("ai.editor"), &[]),
                opt!("ai_agent_login_shell", &["ai-agent-login-shell"],
                    "Wrap the AI agent shell command in the user's login+interactive shell \
                     (sources ~/.bashrc, ~/.zshrc, etc.) so exported env vars — auth tokens, \
                     PATH additions — reach the agent process, matching what a normal \
                     terminal gets. Disable if a slow/noisy shell rc delays agent launch.",
                    OptionKind::Bool, "true", Some("ai.agent_login_shell"), &[]),
                opt!("ai_provider", &["ai-provider"],
                    "AI API provider: claude, openai, gemini, ollama, deepseek",
                    OptionKind::String, "", Some("ai.provider"), &["claude", "openai", "gemini", "ollama", "deepseek"]),
                opt!("ai_model", &["ai-model"],
                    "AI model identifier (empty = provider default)",
                    OptionKind::String, "", Some("ai.model"), &[]),
                opt!("ai_api_key_command", &["ai-api-key-command"],
                    "Shell command whose stdout is the API key",
                    OptionKind::String, "", Some("ai.api_key_command"), &[]),
                opt!("ai_base_url", &["ai-base-url"],
                    "Base URL override for the AI API endpoint",
                    OptionKind::String, "", Some("ai.base_url"), &[]),
                opt!("ai_mode", &["ai-mode"],
                    "AI operating mode: standard, plan, or auto-accept",
                    OptionKind::String, "standard", Some("ai.mode"),
                    &["standard", "plan", "auto-accept"]),
                opt!("ai_profile", &["ai-profile"],
                    "Active AI prompt profile: pair-programmer, explorer, planner, reviewer",
                    OptionKind::String, "pair-programmer", Some("ai.profile"),
                    &["pair-programmer", "explorer", "planner", "reviewer"]),
                opt!("ai_thinking", &["ai-thinking"],
                    "Reasoning/thinking mode for supported providers: true, false, high, medium, low (empty = provider default)",
                    OptionKind::String, "", Some("ai.thinking"),
                    &["", "true", "false", "high", "medium", "low"]),
                opt!("ai_embedding_provider", &["ai-embedding-provider"],
                    "KB enrichment embedding provider (ADR-061). Only local providers are \
                     supported today -- a LocalModelsOnly-residency KB's content must never \
                     reach a hosted API for embedding, same as for chat.",
                    OptionKind::String, "ollama", Some("ai.embedding_provider"), &["ollama"]),
                opt!("ai_embedding_model", &["ai-embedding-model"],
                    "Embedding model name (must be pulled in the target Ollama instance)",
                    OptionKind::String, "nomic-embed-text", Some("ai.embedding_model"), &[]),
                opt!("ai_embedding_base_url", &["ai-embedding-base-url"],
                    "Base URL override for the embedding provider's API endpoint (empty = provider default)",
                    OptionKind::String, "", Some("ai.embedding_base_url"), &[]),
                opt!("ai_embedding_api_key_command", &["ai-embedding-api-key-command"],
                    "Shell command whose stdout is the embedding provider's API key (empty = none)",
                    OptionKind::String, "", Some("ai.embedding_api_key_command"), &[]),
                opt!("ai_embedding_chunk_version", &["ai-embedding-chunk-version"],
                    "ADR-031 cache-key third component -- bump to force re-embedding of every \
                     node under a changed chunking strategy without disturbing entries under \
                     the old key. Must match the daemon's own [enrichment] chunk_version to \
                     share cache entries with its background sweep.",
                    OptionKind::Int, "1", Some("ai.embedding_chunk_version"), &[]),
                opt!("restore_session", &["restore-session"],
                    "Automatically restore the previous session on startup (per-project)",
                    OptionKind::Bool, "false", Some("editor.restore_session"), &[]),
                opt!("insert_ctrl_d", &["insert-ctrl-d"],
                    "Insert-mode C-d behavior: dedent or delete-forward",
                    OptionKind::String, "dedent", Some("editor.insert_ctrl_d"),
                    &["dedent", "delete-forward"]),
                opt!("autosave_interval", &["autosave-interval"],
                    "Auto-save interval in seconds (0 = disabled). Saves all modified file-backed buffers.",
                    OptionKind::Int, "0", Some("editor.autosave_interval"), &[]),
                opt!("ignorecase", &[],
                    "Case-insensitive search (like vim :set ignorecase)",
                    OptionKind::Bool, "false", Some("editor.ignorecase"), &[]),
                opt!("heading_scale", &["heading-scale"],
                    "Scale heading font size in org/markdown buffers (GUI only)",
                    OptionKind::Bool, "true", Some("editor.heading_scale"), &[]),
                opt!("inline_images", &["inline-images"],
                    "Display images inline in org/markdown buffers (GUI renders image, TUI shows placeholder). Toggle with SPC t i.",
                    OptionKind::Bool, "true", Some("editor.inline_images"), &[]),
                opt!("smartcase", &[],
                    "When ignorecase is on and pattern contains uppercase, search case-sensitively",
                    OptionKind::Bool, "false", Some("editor.smartcase"), &[]),
                opt!("swap_file", &["swap-file"],
                    "Enable swap file writing for crash recovery (non-destructive, separate from autosave)",
                    OptionKind::Bool, "true", Some("editor.swap_file"), &[]),
                opt!("swap_directory", &["swap-directory"],
                    "Custom swap file directory (empty = XDG default ~/.local/share/mae/swap/)",
                    OptionKind::String, "", Some("editor.swap_directory"), &[]),
                opt!("scrollbar", &[],
                    "Show vertical scrollbar in the GUI",
                    OptionKind::Bool, "true", Some("editor.scrollbar"), &[]),
                opt!("nyan_mode", &["nyan-mode"],
                    "Show nyan cat progress indicator in the status bar",
                    OptionKind::Bool, "false", Some("editor.nyan_mode"), &[]),
                opt!("keymap_flavor", &["keymap-flavor"],
                    "Keybinding flavor: doom (default, modal) or nonmodal (CUA-style). Selects which keymap-<flavor> module loads at startup; switch live with :keymap-set-flavor.",
                    OptionKind::String, "doom", Some("editor.keymap_flavor"), &[]),
                opt!("default_mode", &["default-mode"],
                    "Editor mode at startup: normal (default, modal) or insert (non-modal). Set by the keymap flavor; applied after modules + config load.",
                    OptionKind::String, "normal", Some("editor.default_mode"), &[]),
                opt!("link_descriptive", &["link-descriptive"],
                    "Show link labels instead of raw markup (Emacs org-link-descriptive). When true, markdown links and org-style links display as styled labels.",
                    OptionKind::Bool, "true", Some("editor.link_descriptive"), &[]),
                opt!("render_markup", &["render-markup"],
                    "Apply inline styling (bold/italic/code) in conversation and KB buffers (both markdown and org syntax)",
                    OptionKind::Bool, "true", Some("editor.render_markup"), &[]),
                opt!("scrolloff", &["scroll-off", "so"],
                    "Minimum lines of context above/below cursor during scrolling",
                    OptionKind::Int, "5", Some("editor.scrolloff"), &[]),
                opt!("lsp_hover_popup", &["lsp-hover-popup"],
                    "Show hover info in a floating popup instead of the status bar",
                    OptionKind::Bool, "true", Some("editor.lsp_hover_popup"), &[]),
                opt!("lsp_diagnostics_inline", &["lsp-diagnostics-inline"],
                    "Show inline diagnostic underlines on error/warning ranges",
                    OptionKind::Bool, "true", Some("editor.lsp_diagnostics_inline"), &[]),
                opt!("lsp_diagnostics_virtual_text", &["lsp-diagnostics-virtual-text"],
                    "Show diagnostic messages as virtual text at end of line",
                    OptionKind::Bool, "true", Some("editor.lsp_diagnostics_virtual_text"), &[]),
                opt!("lsp_completion", &["lsp-completion"],
                    "Enable LSP auto-completion popup in insert mode",
                    OptionKind::Bool, "true", Some("editor.lsp_completion"), &[]),
                opt!("auto_complete", &["auto-complete", "autocomplete"],
                    "Auto-trigger LSP completion on trigger characters (e.g. `.`, `::`)",
                    OptionKind::Bool, "true", Some("editor.auto_complete"), &[]),
                opt!("show_breadcrumbs", &["show-breadcrumbs", "breadcrumbs"],
                    "Show breadcrumb bar (file > symbol ancestry) above buffer",
                    OptionKind::Bool, "false", Some("editor.show_breadcrumbs"), &[]),
                opt!("scroll_speed", &["scroll-speed"],
                    "Mouse scroll speed multiplier (lines per scroll tick)",
                    OptionKind::Int, "3", Some("editor.scroll_speed"), &[]),
                opt!("completion_max_items", &["completion-max-items"],
                    "Maximum items shown in the LSP completion popup",
                    OptionKind::Int, "10", Some("editor.completion_max_items"), &[]),
                opt!("code_action_max_items", &["code-action-max-items"],
                    "Maximum items shown in the LSP code-action popup",
                    OptionKind::Int, "12", Some("editor.code_action_max_items"), &[]),
                opt!("symbol_outline_max_items", &["symbol-outline-max-items"],
                    "Maximum items shown at once in the symbol-outline popup (TUI only — GUI's outline uses a fixed-size popup with scrolling)",
                    OptionKind::Int, "20", Some("editor.symbol_outline_max_items"), &[]),
                opt!("hover_max_lines", &["hover-max-lines"],
                    "Maximum lines shown in the LSP hover popup",
                    OptionKind::Int, "15", Some("editor.hover_max_lines"), &[]),
                opt!("popup_width_pct", &["popup-width-pct"],
                    "File picker/palette popup width as percentage of screen",
                    OptionKind::Int, "70", Some("editor.popup_width_pct"), &[]),
                opt!("popup_height_pct", &["popup-height-pct"],
                    "File picker/palette popup height as percentage of screen",
                    OptionKind::Int, "60", Some("editor.popup_height_pct"), &[]),
                opt!("scrollbar_width", &["scrollbar-width"],
                    "GUI scrollbar width in pixels (1.0\u{2013}20.0)",
                    OptionKind::Float, "6.0", Some("editor.scrollbar_width"), &[]),
                opt!("file_picker_max_depth", &["file-picker-max-depth"],
                    "Maximum directory recursion depth for the file picker",
                    OptionKind::Int, "12", Some("editor.file_picker_max_depth"), &[]),
                opt!("file_picker_max_candidates", &["file-picker-max-candidates"],
                    "Maximum number of file candidates to collect",
                    OptionKind::Int, "50000", Some("editor.file_picker_max_candidates"), &[]),
                opt!("window_title", &["window-title"],
                    "Window title for the GUI",
                    OptionKind::String, "MAE \u{2014} Modern AI Editor", Some("editor.window_title"), &[]),
                opt!("heading_scale_h1", &["heading-scale-h1"],
                    "Font scale factor for level-1 headings (0.5\u{2013}3.0)",
                    OptionKind::Float, "1.5", Some("editor.heading_scale_h1"), &[]),
                opt!("heading_scale_h2", &["heading-scale-h2"],
                    "Font scale factor for level-2 headings (0.5\u{2013}3.0)",
                    OptionKind::Float, "1.3", Some("editor.heading_scale_h2"), &[]),
                opt!("mouse_autoselect_window", &["mouse-autoselect-window"],
                    "Focus follows mouse: hovering over a window selects it (Emacs mouse-autoselect-window)",
                    OptionKind::Bool, "false", Some("editor.mouse_autoselect_window"), &[]),
                opt!("mouse_wheel_follow_mouse", &["mouse-wheel-follow-mouse"],
                    "Scroll wheel targets window under mouse pointer instead of focused window (Emacs mouse-wheel-follow-mouse)",
                    OptionKind::Bool, "true", Some("editor.mouse_wheel_follow_mouse"), &[]),
                opt!("heading_scale_h3", &["heading-scale-h3"],
                    "Font scale factor for level-3 headings (0.5\u{2013}3.0)",
                    OptionKind::Float, "1.15", Some("editor.heading_scale_h3"), &[]),
                opt!("dashboard_dismiss_on_split", &["dashboard-dismiss-on-split"],
                    "Close dashboard windows when any buffer is displayed via a split. Default false (Doom parity: dashboard stays).",
                    OptionKind::Bool, "false", Some("editor.dashboard_dismiss_on_split"), &[]),
                // --- Window split ratios (DisplayPolicy) ---
                // Friendly, clamped (0.1-0.9) options over DisplayPolicy's existing
                // ReuseOrSplit ratios — the pre-existing/editor child's share when a
                // BufferKind first splits open beside it. The Scheme power-user
                // primitive `(set-display-rule! KIND "reuse-or-split:DIR:RATIO")`
                // writes into the SAME DisplayPolicy override table these read/write,
                // so the two can never diverge on one kind's effective ratio; that
                // primitive remains the only way to change a kind's split DIRECTION
                // (a rare, structural lever these options deliberately don't expose).
                opt!("kb_split_ratio", &["kb-split-ratio"],
                    "Editor-side share of the split when a *Help*/*KB* buffer first opens \
                     beside the current window (DisplayPolicy's Kb ratio).",
                    OptionKind::Float, "0.5", Some("editor.kb_split_ratio"), &[]),
                opt!("messages_split_ratio", &["messages-split-ratio"],
                    "Editor-side share of the split when the *Messages* buffer first opens \
                     (DisplayPolicy's Messages ratio).",
                    OptionKind::Float, "0.3", Some("editor.messages_split_ratio"), &[]),
                opt!("shell_split_ratio", &["shell-split-ratio"],
                    "Editor-side share of the split when a shell buffer first opens \
                     (DisplayPolicy's Shell ratio).",
                    OptionKind::Float, "0.35", Some("editor.shell_split_ratio"), &[]),
                opt!("debug_panel_split_ratio", &["debug-panel-split-ratio"],
                    "Editor-side share of the split when the debug panel first opens \
                     (DisplayPolicy's Debug ratio).",
                    OptionKind::Float, "0.4", Some("editor.debug_panel_split_ratio"), &[]),
                opt!("file_tree_split_ratio", &["file-tree-split-ratio"],
                    "Editor-side share of the split when the file tree sidebar first opens \
                     (DisplayPolicy's FileTree ratio).",
                    OptionKind::Float, "0.2", Some("editor.file_tree_split_ratio"), &[]),
                opt!("notifications_split_ratio", &["notifications-split-ratio"],
                    "Editor-side share of the split when the *Notifications* buffer first \
                     opens (DisplayPolicy's Notifications ratio).",
                    OptionKind::Float, "0.4", Some("editor.notifications_split_ratio"), &[]),
                opt!("kb_graph_split_ratio", &["kb-graph-split-ratio"],
                    "Editor-side share of the split when the KB graph view first opens \
                     (DisplayPolicy's Graph ratio) — the graph itself gets 1 minus this. \
                     Default 0.6 gives editor:graph a 3:2 split.",
                    OptionKind::Float, "0.6", Some("editor.kb_graph_split_ratio"), &[]),
                // AI conversation buffers are a pair (output+input), managed outside
                // DisplayPolicy (BufferKind::Conversation is Hidden there) — these two
                // ratios are the pair's own equivalent lever, same clamp convention.
                opt!("agent_display_split_ratio", &["agent-display-split-ratio"],
                    "Editor-side share of the split when the AI agent must place a buffer \
                     beside the conversation window group (display_buffer_for_agent's \
                     fallback split).",
                    OptionKind::Float, "0.5", Some("ai.display_split_ratio"), &[]),
                opt!("ai_conversation_split_ratio", &["ai-conversation-split-ratio"],
                    "Output-pane share of the AI conversation buffer's output/input split.",
                    OptionKind::Float, "0.85", Some("ai.conversation_split_ratio"), &[]),
                opt!("org_agenda_files", &["org-agenda-files"],
                    "Directories/files to ingest into KB for agenda. Use :agenda-add/:agenda-remove to manage.",
                    OptionKind::String, "", Some("org.agenda_files"), &[]),
                opt!("large_file_lines", &["large-file-lines"],
                    "Line count threshold for viewport-local syntax highlighting",
                    OptionKind::Int, "5000", Some("performance.large_file_lines"), &[]),
                opt!("degrade_threshold_chars", &["degrade-threshold-chars"],
                    "Character count above which all features degrade (display regions, full markup)",
                    OptionKind::Int, "500000", Some("performance.degrade_threshold_chars"), &[]),
                opt!("degrade_threshold_line_length", &["degrade-threshold-line-length"],
                    "Maximum line length before degradation triggers",
                    OptionKind::Int, "10000", Some("performance.degrade_threshold_line_length"), &[]),
                opt!("display_region_debounce_ms", &["display-region-debounce-ms"],
                    "Milliseconds to debounce display region recomputation after edits",
                    OptionKind::Int, "150", Some("performance.display_region_debounce_ms"), &[]),
                opt!("syntax_reparse_debounce_ms", &["syntax-reparse-debounce-ms"],
                    "Milliseconds to debounce syntax reparse after edits",
                    OptionKind::Int, "50", Some("performance.syntax_reparse_debounce_ms"), &[]),
                opt!("babel_confirm", &["babel-confirm"],
                    "Prompt before executing org-babel source blocks",
                    OptionKind::Bool, "true", Some("babel.confirm"), &[]),
                opt!("babel_timeout", &["babel-timeout"],
                    "Execution timeout in seconds for babel source blocks",
                    OptionKind::Int, "30", Some("babel.timeout"), &[]),
                opt!("babel_trust_paths", &["babel-trust-paths"],
                    "Comma-separated path patterns whose org files may execute `:eval yes` \
                     source blocks WITHOUT a confirmation prompt, even when babel-confirm is \
                     on. Patterns support `*` (trust everything — strongly discouraged), a \
                     `dir/*` prefix, a `*/suffix`, a `*.ext` extension, and a bare directory \
                     prefix. Empty (default) = nothing is pre-trusted, so every `:eval yes` \
                     block in a file you open still asks. Set this only for directories whose \
                     org files you author yourself: a trusted path is a standing grant to run \
                     arbitrary code on open-and-execute.",
                    OptionKind::String, "", Some("babel.trust_paths"), &[]),
                opt!("babel_inherit_shell_env", &["babel-inherit-shell-env"],
                    "Merge the user's resolved interactive login shell environment (sourcing \
                     .bashrc/.zshrc/.profile via `$SHELL -i -l -c env`, resolved once and \
                     cached) into babel-spawned processes and sessions. Needed because a \
                     GUI-launched editor (desktop launcher, systemd) doesn't inherit shell-rc \
                     variables the way an interactive terminal session does.",
                    OptionKind::Bool, "true", Some("babel.inherit_shell_env"), &[]),
                opt!("babel_cxx_compiler", &["babel-cxx-compiler"],
                    "C++ compiler for org-babel c++/cpp blocks (overridden per-block by :cmd, or by MAE_BABEL_CXX)",
                    OptionKind::String, "c++", Some("babel.cxx_compiler"), &[]),
                opt!("babel_c_compiler", &["babel-c-compiler"],
                    "C compiler for org-babel c blocks (overridden per-block by :cmd, or by MAE_BABEL_CC)",
                    OptionKind::String, "cc", Some("babel.c_compiler"), &[]),
                opt!("babel_cxx_std", &["babel-cxx-std"],
                    "C++ standard passed as -std=<value> for c++/cpp blocks (empty to omit)",
                    OptionKind::String, "c++17", Some("babel.cxx_std"), &[]),
                // --- Knowledge Base ---
                opt!("kb_storage_engine", &["kb-storage-engine"],
                    "Durable KB store backend. sqlite = WAL (default), lets multiple daemon-less mae processes share one store safely. sled = legacy single-writer (exclusive dir lock; a 2nd daemon-less instance can't open it). With sqlite, an existing sled store is auto-migrated ONCE on next launch — a fast bulk conversion (≈1s per few-thousand nodes); the old store is renamed to a .sled.bak (never deleted). Orthogonal to daemon_mode.",
                    OptionKind::String, "sqlite", Some("kb.storage_engine"),
                    &["sqlite", "sled"]),
                opt!("kb_watcher_enabled", &["kb-watcher-enabled"],
                    "Enable/disable file watchers for registered KB instances",
                    OptionKind::Bool, "true", Some("kb.watcher_enabled"), &[]),
                opt!("kb_startup_catch_up", &["kb-startup-catch-up"],
                    "At startup, re-read each watched KB's changed files in the background, \
                     so edits made while no editor ran are picked up without :kb-reimport. \
                     Also removes nodes whose files are gone or now outside the KB's scope (.maeignore).",
                    OptionKind::Bool, "true", Some("kb.startup_catch_up"), &[]),
                opt!("kb_check_on_change", &["kb-check-on-change"],
                    "After each KB write, check the links in the written nodes and in the nodes linking \
                     to them. An agent's write returns the broken links it introduced; other changes go to \
                     the review queue (kb_review_queue) with one notification. Privileged for the agent.",
                    OptionKind::Bool, "true", Some("kb.check_on_change"), &[]),
                opt!("kb_watcher_debounce_ms", &["kb-watcher-debounce-ms"],
                    "Min ms between watcher drains per instance (coalesce rapid saves)",
                    OptionKind::Int, "500", Some("kb.watcher_debounce_ms"), &[]),
                opt!("kb_max_drain_events", &["kb-max-drain-events"],
                    "Max KB file changes applied per idle tick (prevents stalls on burst writes); the rest wait for the next tick, none are dropped",
                    OptionKind::Int, "100", Some("kb.max_drain_events"), &[]),
                opt!("kb_max_node_bytes", &["kb-max-node-bytes"],
                    "Largest body, in UTF-8 bytes, an edit may give a KB node (0 = unlimited). \
                     An edit that would grow a node past it is refused, and a node already past it \
                     may still shrink. Real KBs' largest nodes are a few hundred KB; every reader \
                     parses and renders the whole body, so split very large notes into linked ones. \
                     The daemon refuses past its own, larger limit (ADR-109 D6).",
                    OptionKind::Int, "1048576", Some("kb.max_node_bytes"), &[]),
                opt!("kb_search_excerpt_length", &["kb-search-excerpt-length"],
                    "Max bytes for RAG excerpt truncation in kb_search_context",
                    OptionKind::Int, "500", Some("kb.search_excerpt_length"), &[]),
                opt!("kb_search_max_results", &["kb-search-max-results"],
                    "Hard cap for kb_search_context results",
                    OptionKind::Int, "20", Some("kb.search_max_results"), &[]),
                opt!("kb_auto_register", &["kb-auto-register"],
                    "Auto-register org directories found in project root",
                    OptionKind::Bool, "false", Some("kb.auto_register"), &[]),
                opt!("kb_notes_dir", &["kb-notes-dir"],
                    "Default directory for user-created KB notes (org-roam-directory equivalent). New notes are persisted as .org files here.",
                    OptionKind::String, "", Some("kb.notes_dir"), &[]),
                opt!("kb_activity_tracking", &["kb-activity-tracking"],
                    "Record last-accessed/modified/linked timestamps in org property drawers",
                    OptionKind::Bool, "true", Some("kb.activity_tracking"), &[]),
                opt!("kb_activity_decay", &["kb-activity-decay"],
                    "Decay rate for activity scoring (higher = faster decay)",
                    OptionKind::Float, "0.01", Some("kb.activity_decay"), &[]),
                opt!("kb_search_sort", &["kb-search-sort"],
                    "KB search result ordering: relevance (default), activity (recently accessed/modified), alphabetical, recency (session-visited first)",
                    OptionKind::String, "relevance", Some("kb.search_sort"),
                    &["relevance", "activity", "alphabetical", "recency"]),
                opt!("kb_search_scope", &["kb-search-scope"],
                    "Default KB search scope: all (primary + federated), local (primary only), remote (shared/collaborative instances only), project/project-only (only the instance registered for the current project root, ADR-058 Phase C — falls back to all if no project root can be detected), or a specific instance name",
                    OptionKind::String, "all", Some("kb.search_scope"), &[]),
                opt!("kb_federated_max_fanout_instances", &["kb-federated-max-fanout-instances"],
                    "Max federated KB instances queried per search/agenda/list fan-out (ADR-062 Phase B). Every participating instance costs a full store query, so this bounds worst-case per-query cost; if a registry exceeds it, the lowest-priority instances (kb_instances priority) are excluded from that query, not an arbitrary subset.",
                    OptionKind::Int, "128", Some("kb.federated_max_fanout_instances"), &[]),
                opt!("kb_dailies_dir", &["kb-dailies-dir"],
                    "Directory for daily journal notes. Defaults to kb_notes_dir/daily if unset.",
                    OptionKind::String, "", Some("kb.dailies_dir"), &[]),
                opt!("kb_link_follow_mode", &["kb-link-follow-mode"],
                    "Following a KB-graph link (gx/Enter) outside the *KB* view: kb-view opens the rendered, federation-aware *KB* view (default); source-file jumps straight to the node's raw .org source file instead (#293)",
                    OptionKind::String, "kb-view", Some("kb.link_follow_mode"),
                    &["kb-view", "source-file"]),
                opt!("kb_edit_surface", &["kb-edit-surface"],
                    "Which surface :kb-edit-source opens for a KB node (ADR-092 D5): auto reproduces today's behaviour exactly — the source file when the node has one and its KB still ingests from disk, the node's org source text in a *kb-node:ID* buffer otherwise; file always uses the source file (and refuses when there is none); node always uses the buffer, even for a file-backed node",
                    OptionKind::String, "auto", Some("kb.edit_surface"),
                    &["auto", "file", "node"]),
                opt!("format_on_save", &["format-on-save"],
                    "Run formatter before saving buffers",
                    OptionKind::Bool, "false", Some("format.on_save"), &[]),
                opt!("spell_enabled", &["spell-enabled"],
                    "Enable spell checking",
                    OptionKind::Bool, "false", Some("spell.enabled"), &[]),
                opt!("ai_chat_enabled", &["ai-chat-enabled"],
                    "Enable the legacy embedded AI chat window (SPC a p / :ai-prompt custom \
                     conversation buffer + rendering). Deprecated in favor of the model-agnostic \
                     mae-agent TUI harness (SPC a a). When false (default), SPC a p/:ai-prompt \
                     transparently launches the mae-agent shell instead of opening the old \
                     conversation buffer. See ADR-049.",
                    OptionKind::Bool, "false", Some("ai.chat_enabled"), &[]),
                opt!("ai_guidance_kb", &["ai-guidance-kb"],
                    "Name of a registered KB instance whose content is actively surfaced to AI \
                     agents at session start as standing practices/guidance that should be \
                     followed — both mae-agent-cli's system prompt and, for any MCP-connected \
                     client, the initialize response's instructions field. Defaults to \
                     \"DevPractices\", the bundled vendor-neutral practices KB (ADR-076); set to \
                     empty to disable, or to another registered instance name (e.g. \
                     \"MaePractices\" when working on MAE itself). Not validated against the \
                     KB registry at set time (init.scm evaluates before KB federation loads, so \
                     the default must be settable before it's registered) — an unresolvable name \
                     is a silent no-op at read time instead, never a startup error. \"primary\" \
                     (the built-in help KB) is accepted here but not yet wired in \
                     `crates/ai/src/guidance.rs`'s reader — setting it currently surfaces no \
                     content; use a registered instance name instead.",
                    // @ai-caution: [guidance-delivery] This default was `""` until 2026-08-04,
                    // while `"DevPractices"` lived ONLY in the init.scm template
                    // (`crates/mae/src/config.rs`'s default_init_template), which is written only
                    // when no `~/.config/mae/init.scm` exists. So the "shipped default" reached
                    // fresh installs only — every pre-existing install, including this repo's own
                    // author's, silently received NO guidance despite DevPractices being
                    // registered and visible in `kb_instances`. Verified live before the change:
                    // `get_option ai_guidance_kb` returned `{"value": "", "default": ""}`.
                    // A registry default is the only place that reaches an existing install;
                    // a template is not a default. Safe because the reader is best-effort — an
                    // unregistered name is already a documented silent no-op.
                    OptionKind::String, "DevPractices", Some("ai.guidance_kb"), &[]),
                opt!("ai_guidance_inline_budget_chars", &["ai-guidance-inline-budget-chars"],
                    "Max characters of ai_guidance_kb's rendered content (mae_ai::guidance::build_guidance_context \
                     — the same content mae-agent-cli inlines into its system prompt) to inline \
                     directly into the MCP initialize response's instructions field (ADR-063 Phase A), \
                     so an external MCP client gets the guidance content itself by default instead of \
                     a bare pointer it must separately fetch. When the rendered content exceeds this \
                     budget, falls back cleanly to the pointer-only behavior (never truncates content \
                     mid-stream) to avoid a pathologically large initialize handshake payload.",
                    OptionKind::Int, "8000", Some("ai.guidance_inline_budget_chars"), &[]),
                opt!("ai_guidance_export_live_sync", &["ai-guidance-export-live-sync"],
                    "When true, re-run kb-export-guidance/kb_export_guidance once automatically \
                     at session start whenever ai_guidance_kb is set (ADR-050 D4) — kept in sync \
                     with the guidance KB from one session to the next, not a continuous \
                     file-watcher. Default false: exporting to AGENTS.md/.github/copilot-instructions.md \
                     stays a one-time/on-demand action the user (or an external agent, via the \
                     kb_export_guidance tool) triggers explicitly, matching ai_guidance_kb's own \
                     opt-in-by-default philosophy. A missing project root or export failure never \
                     blocks startup — best-effort, same as ai_guidance_kb's own read path.",
                    OptionKind::Bool, "false", Some("ai.guidance_export_live_sync"), &[]),
                opt!("mcp_tools_tiered_by_default", &["mcp-tools-tiered-by-default"],
                    "When true (default), the MCP server's tools/list response sends only \
                     ToolTier::Core (~85 tools) plus the request_tools/search_tools escalation \
                     tools, instead of the full ~758-tool flat set — the same tiering \
                     crates/ai/src/tools/categories.rs::classify_tool_tier already applies to the \
                     built-in agent (crates/ai/src/session/mod.rs). A large flat tool list \
                     measurably degrades tool-selection accuracy for external MCP clients (see \
                     docs/MODEL_SUPPORT.md); an external agent can still reach any Extended-tier \
                     tool via request_tools/search_tools. Set false to send every tool \
                     unfiltered, e.g. for a deployment already tuned around the full flat list.",
                    OptionKind::Bool, "true", Some("mcp.tools_tiered_by_default"), &[]),
                opt!("mcp_tool_category_allowlist", &["mcp-tool-category-allowlist"],
                    "Comma-separated ToolCategory names (knowledge, execution, lsp, dap, shell, \
                     commands, git, web, ai, visual, debug, mcp — same taxonomy as request_tools) \
                     that this MAE instance restricts MCP tool DISPATCH to, not just advertisement \
                     (ADR-056). Empty (default) = unrestricted. Composes with (never overrides) \
                     any per-session declaration a client makes at initialize (permissionCeiling's \
                     toolCategoryAllowlist analogue) — the effective policy is always the \
                     intersection of both, so this can only ever tighten what a session can do, \
                     never grant more than a session already declared for itself. Intended for a \
                     `mae --headless` engine instance scoped specifically to serve external \
                     editors' AI agents KB+guidance operations only.",
                    OptionKind::String, "", Some("mcp.tool_category_allowlist"), &[]),
                // --- Which-key ---
                opt!("which_key_idle_delay", &["which-key-idle-delay"],
                    "Milliseconds of idle time (no input) after the leader keypad activates \
                     before the which-key popup appears (0 = immediate). Wired via \
                     Editor::on_idle_tick (ROADMAP #83).",
                    OptionKind::Int, "0", Some("which-key.idle-delay"), &[]),
                opt!("which_key_separator", &["which-key-separator"],
                    "Separator between key and description in which-key popup",
                    OptionKind::String, " ", Some("which-key.separator"), &[]),
                opt!("which_key_max_desc_length", &["which-key-max-desc-length"],
                    "Maximum description length in which-key popup",
                    OptionKind::Int, "40", Some("which-key.max-desc-length"), &[]),
                opt!("which_key_max_height_pct", &["which-key-max-height-pct"],
                    "Maximum which-key popup height as percentage of screen (10-90, default 40)",
                    OptionKind::Int, "40", Some("which-key.max-height-pct"), &[]),
                opt!("which_key_sort_order", &["which-key-sort-order"],
                    "Sort order for which-key entries: key (default), desc, none",
                    OptionKind::String, "key", Some("which-key.sort-order"), &["key", "desc", "none"]),
                // --- Auto-revert (research 126 R2) ---
                opt!("auto_revert", &["auto-revert"],
                    "Reload a buffer with no unsaved changes when its file changes on disk \
                     (another program, an agent), keeping the cursor line. A buffer with unsaved \
                     changes is never reloaded: you are told once, and file-changed-on-disk fires. \
                     Off: ask before reloading.",
                    OptionKind::Bool, "true", Some("editor.auto_revert"), &[]),
                opt!("auto_revert_interval_ms", &["auto-revert-interval-ms", "auto-revert-interval"],
                    "Milliseconds between auto-revert checks of the buffers shown in windows \
                     (one stat per buffer).",
                    OptionKind::Int, "2000", Some("editor.auto_revert_interval_ms"), &[]),
                // --- KB-link hover preview (Part D) ---
                opt!("kb_preview_idle_delay", &["kb-preview-idle-delay"],
                    "Milliseconds of cursor idle time over a KB link before a hover preview \
                     popup would appear. Wired via Editor::on_idle_tick.",
                    OptionKind::Int, "300", Some("kb-preview.idle-delay"), &[]),
                opt!("kb_preview_on_hover", &["kb-preview-on-hover"],
                    "Auto-show the KB-link hover preview popup when the cursor idles over a \
                     link in a KB-view-mode buffer (gated by kb_preview_idle_delay). The manual \
                     kb-preview command/keybinding works regardless of this option.",
                    OptionKind::Bool, "true", Some("kb-preview.on-hover"), &[]),
                opt!("kb_preview_max_lines", &["kb-preview-max-lines"],
                    "Maximum lines shown in the KB-link hover preview popup before scrolling. \
                     Mirrors hover_max_lines.",
                    OptionKind::Int, "15", Some("kb-preview.max-lines"), &[]),
                // --- Native KB graph view (Part C Phase 1) ---
                opt!("kb_graph_default_depth", &["kb-graph-default-depth"],
                    "Default hop radius (SubgraphSpec::max_depth) for (kb-graph-view-open) when \
                     no explicit depth is given. Default 1 (not 2): a densely cross-referenced \
                     KB's backlinks compound recursively at depth >= 2, pulling in most of the \
                     KB for almost any well-connected node — matches Obsidian's and org-roam-ui's \
                     own local-graph defaults, both also depth 1.",
                    OptionKind::Int, "1", Some("kb-graph.default-depth"), &[]),
                opt!("kb_graph_include_backlinks", &["kb-graph-include-backlinks"],
                    "Whether the graph view's subgraph extraction walks backlinks as well as \
                     outgoing links.",
                    OptionKind::Bool, "true", Some("kb-graph.include-backlinks"), &[]),
                opt!("kb_graph_node_count_cap", &["kb-graph-node-count-cap"],
                    "Safety-net cap on a single diagram's node count (SubgraphSpec::node_cap), \
                     independent of kb_graph_default_depth/kb_graph_include_backlinks. When a walk \
                     would exceed this, starter nodes plus the highest-degree remaining nodes are \
                     kept and the rest surface as boundary-stub \"... (+N)\" links, same as a \
                     depth cutoff. Mirrors Neo4j Browser's default 300-node initial display cap. \
                     In kb_graph_view_mode=single this IS the view's total node count. In \
                     kb_graph_view_mode=multi it is applied INDEPENDENTLY per diagram — once for \
                     the seed instance's own SubgraphSpec, and again for EACH related instance's \
                     own SubgraphSpec — so the real worst-case total across every diagram in the \
                     merged multi-KB scene is cap × (1 + related-instance-count), not this value \
                     alone; see kb_graph_multi_kb_max_related_instances for that count's own cap.",
                    OptionKind::Int, "300", Some("kb-graph.node-count-cap"), &[]),
                opt!("kb_graph_node_radius", &["kb-graph-node-radius"],
                    "Base node circle radius in logical pixels for the graph view's GUI \
                     rendering, at viewport zoom 1.0 before degree/zoom adjustments — see \
                     kb_graph_node_size_by_degree and kb_graph_node_size_scales_with_zoom.",
                    OptionKind::Int, "18", Some("kb-graph.node-radius"), &[]),
                opt!("kb_graph_node_size_by_degree", &["kb-graph-node-size-by-degree"],
                    "Whether graph-view nodes are sized by their connection count (degree) — \
                     hub nodes render larger, a standard graph-visualization convention \
                     (Obsidian sizes its graph view this way). When off, every node renders at \
                     kb_graph_node_radius regardless of connectivity.",
                    OptionKind::Bool, "true", Some("kb-graph.node-size-by-degree"), &[]),
                opt!("kb_graph_node_degree_scale", &["kb-graph-node-degree-scale"],
                    "Logical pixels added to a node's radius per sqrt(degree) when \
                     kb_graph_node_size_by_degree is on. Tune visually.",
                    OptionKind::Float, "4.0", Some("kb-graph.node-degree-scale"), &[]),
                opt!("kb_graph_node_size_scales_with_zoom", &["kb-graph-node-size-scales-with-zoom"],
                    "Whether graph-view node circles shrink/grow with viewport zoom (sub-linear \
                     — scaled by sqrt(zoom), the documented Sigma.js/org-roam-ui convention, not \
                     full 1:1 geometric scaling). When off, nodes stay a fixed screen-space size \
                     regardless of zoom, which can make a densely zoomed-out graph read as an \
                     undifferentiated mass of same-size overlapping circles.",
                    OptionKind::Bool, "true", Some("kb-graph.node-size-scales-with-zoom"), &[]),
                opt!("kb_graph_node_zoom_scale_exponent", &["kb-graph-node-zoom-scale-exponent"],
                    "Exponent applied to viewport zoom when kb_graph_node_size_scales_with_zoom \
                     is on: radius *= zoom^exponent. 0.5 (default) is the sub-linear sqrt(zoom) \
                     Sigma.js/org-roam-ui convention. Raise toward 1.0 to make node radius shrink \
                     at the SAME rate as inter-node distance when zooming out, so the visual gap \
                     between nodes stays proportionally constant instead of nodes dominating the \
                     view at extreme zoom-out. 0.0 disables zoom scaling entirely (equivalent to \
                     turning kb_graph_node_size_scales_with_zoom off).",
                    OptionKind::Float, "0.5", Some("kb-graph.node-zoom-scale-exponent"), &[]),
                opt!("kb_graph_node_min_radius", &["kb-graph-node-min-radius"],
                    "Minimum node circle radius in logical pixels, applied after degree/zoom \
                     scaling — guarantees a node never shrinks below a clickable/visible size \
                     even at extreme zoom-out.",
                    OptionKind::Int, "4", Some("kb-graph.node-min-radius"), &[]),
                opt!("kb_graph_node_max_radius", &["kb-graph-node-max-radius"],
                    "Maximum node circle radius in logical pixels, applied after degree/zoom \
                     scaling.",
                    OptionKind::Int, "36", Some("kb-graph.node-max-radius"), &[]),
                opt!("kb_graph_label_zoom_threshold", &["kb-graph-label-zoom-threshold"],
                    "Below this viewport zoom level, node labels are hidden in the graph view \
                     to reduce clutter/draw calls on dense graphs at low zoom. Node/edge \
                     rendering (and clickability) is unaffected.",
                    OptionKind::Float, "0.5", Some("kb-graph.label-zoom-threshold"), &[]),
                opt!("kb_graph_label_declutter_enabled", &["kb-graph-label-declutter-enabled"],
                    "Whether the graph view suppresses lower-priority node labels that would \
                     visually overlap a higher-priority one, at zoom levels at/above \
                     kb_graph_label_zoom_threshold — greedy priority-based occlusion culling, \
                     the standard real-time approximation used by cartographic label renderers \
                     (e.g. Gephi's 'adjust text', org-roam-ui's degree-aware filtering). \
                     Priority order: the selected/hovered node's label always wins first, then \
                     higher-degree nodes, tie-broken by a stable node index. The node's circle \
                     is ALWAYS drawn regardless — only the text label can be suppressed, so \
                     nodes stay visible/clickable either way. When off, every node's label \
                     shows above the zoom threshold exactly as before this option existed.",
                    OptionKind::Bool, "true", Some("kb-graph.label-declutter-enabled"), &[]),
                opt!("kb_graph_edge_curvature", &["kb-graph-edge-curvature"],
                    "Curvature of internal (non-boundary) graph-view edges, as a fraction of \
                     edge length. 0.0 renders straight lines (the pre-Phase-2b default \
                     behavior). Adjacent/parallel edges curve in alternating directions so \
                     they bow apart instead of overlapping.",
                    OptionKind::Float, "0.12", Some("kb-graph.edge-curvature"), &[]),
                opt!("kb_graph_edge_alpha", &["kb-graph-edge-alpha"],
                    "Opacity (0.0-1.0) of internal (non-boundary) graph-view edges. Lower values \
                     keep dense/overlapping edges (especially in chord mode, where many curves \
                     converge near the circle's center) readable instead of blending into a \
                     solid mass, while nodes stay fully opaque so they remain the visual focus.",
                    OptionKind::Float, "0.5", Some("kb-graph.edge-alpha"), &[]),
                opt!("kb_graph_edge_width", &["kb-graph-edge-width"],
                    "Stroke width (logical px) of graph-view edges (both internal and boundary \
                     stubs). A real, previously-hardcoded-to-1.0 config gap: edge thickness never \
                     varied by anything. A thinner default reduces baseline ink (Tufte's data-ink \
                     principle) and leans on kb_graph_edge_alpha as the primary density-management \
                     lever — edge thickness scales worse than opacity once density is high enough \
                     to cause real occlusion.",
                    OptionKind::Float, "0.75", Some("kb-graph.edge-width"), &[]),
                opt!("kb_graph_edge_weight_alpha_floor", &["kb-graph-edge-weight-alpha-floor"],
                    "Minimum alpha multiplier (0.0-1.0) for an internal edge whose authored ADR-030 \
                     relationship weight is 0.0 — an edge's effective opacity is kb_graph_edge_alpha \
                     times a linear blend between this floor and 1.0 across the edge's own weight \
                     (0.0-1.0, default 1.0 when unauthored), so an edge with the default/unauthored \
                     weight renders byte-identical to today (a flat kb_graph_edge_alpha), while an \
                     explicitly-authored LOW-weight edge visibly de-emphasizes — surfacing real \
                     authored relationship strength (matches the standard chord-diagram convention \
                     of encoding connection magnitude via width/opacity) instead of a flat blur. \
                     Never 0.0 by default so a weak-but-real connection doesn't fully vanish.",
                    OptionKind::Float, "0.3", Some("kb-graph.edge-weight-alpha-floor"), &[]),
                opt!("kb_graph_edge_taper_enabled", &["kb-graph-edge-taper-enabled"],
                    "Whether internal curved graph-view edges fade toward their own midpoint \
                     (fully opaque at both endpoints, faintest halfway between) instead of a flat \
                     opacity along their whole length — a studied clutter-reduction technique \
                     (Holten & van Wijk's tapered/opacity-gradient edge research) that targets \
                     exactly the 'dense chord diagram looks like a filled circle' symptom: the \
                     overlap-heavy interior (which carries no extra information) fades, while each \
                     endpoint (where the actual connection information lives) stays fully visible. \
                     Off by default: this splits each tapered edge into several segments, a real \
                     draw-call cost — matches this codebase's first-appearance/opt-in posture for \
                     a new potentially-costly rendering feature (kb_graph_multi_kb_full_corpus's \
                     own precedent).",
                    OptionKind::Bool, "false", Some("kb-graph.edge-taper-enabled"), &[]),
                opt!("kb_graph_edge_taper_strength", &["kb-graph-edge-taper-strength"],
                    "How much fainter a tapered edge's midpoint gets relative to its endpoints \
                     (0.0-1.0), only consulted when kb_graph_edge_taper_enabled is on. 0.0 leaves \
                     every segment at the same opacity (no visible taper); 1.0 fades the midpoint \
                     to fully transparent.",
                    OptionKind::Float, "0.6", Some("kb-graph.edge-taper-strength"), &[]),
                opt!("kb_graph_boundary_stub_label_always_shown",
                    &["kb-graph-boundary-stub-label-always-shown"],
                    "Whether a subgraph boundary stub's '... (+N)' collapsed-link-count label is \
                     always drawn (the original behavior). When off (default), the label only \
                     appears when that stub's source node is hovered or selected — the dashed \
                     stub line itself (a 'there are more connections here' signal) is always \
                     visible either way; only the numeric annotation is hidden by default to \
                     reduce default-view clutter.",
                    OptionKind::Bool, "false",
                    Some("kb-graph.boundary-stub-label-always-shown"), &[]),
                opt!("kb_graph_color_tween_enabled", &["kb-graph-color-tween-enabled"],
                    "Whether the graph view animates a node's color transition when it becomes \
                     hovered/selected (asymmetric — only the newly-highlighted node tweens in; \
                     the previous one snaps back instantly). When off, both directions snap \
                     instantly.",
                    OptionKind::Bool, "true", Some("kb-graph.color-tween-enabled"), &[]),
                opt!("kb_graph_color_tween_duration_ms", &["kb-graph-color-tween-duration-ms"],
                    "Duration in milliseconds of the graph view's hover/selection color tween, \
                     when kb_graph_color_tween_enabled is on.",
                    OptionKind::Int, "150", Some("kb-graph.color-tween-duration-ms"), &[]),
                opt!("kb_graph_node_border_enabled", &["kb-graph-node-border-enabled"],
                    "Whether graph-view node circles get a stroke outline (the same flat, muted \
                     color used for edges). Off by default.",
                    OptionKind::Bool, "false", Some("kb-graph.node-border-enabled"), &[]),
                opt!("kb_graph_node_saturation_cap", &["kb-graph-node-saturation-cap"],
                    "Caps the HSL saturation (0.0-1.0) of every graph-view node fill color \
                     (plus selected/hover) resolved from the active theme, preserving hue and \
                     lightness — a fully-saturated theme color reads as visually harsh when \
                     many nodes of that kind render at once in a dense graph. Hue (the primary \
                     categorical differentiator) is untouched, so kind differentiation is \
                     unaffected. 1.0 disables capping entirely, showing the theme's true, \
                     unmuted colors. Applies uniformly to every theme, bundled or user-authored \
                     — not baked into any theme file.",
                    OptionKind::Float, "0.55", Some("kb-graph.node-saturation-cap"), &[]),
                opt!("kb_graph_font_size", &["kb-graph-font-size"],
                    "Node label font size in points for the graph view's GUI rendering. \
                     Independent of the base font_size option (same numeric default, no live \
                     inheritance) — MAE has no general option-inherits-from-option mechanism.",
                    OptionKind::Int, "14", Some("kb-graph.font-size"), &[]),
                opt!("kb_graph_layout_iterations", &["kb-graph-layout-iterations"],
                    "Force-directed layout iteration count run by the background \
                     graph_layout_bridge on each open/refresh/set-depth.",
                    OptionKind::Int, "50", Some("kb-graph.layout-iterations"), &[]),
                opt!("kb_graph_layout_kind_clustering", &["kb-graph-layout-kind-clustering"],
                    "Strength (0.0-1.0) of node-kind-based visual clustering in the graph \
                     view's force-directed layout — same-kind nodes (e.g. two Concepts) pull \
                     together more than cross-kind pairs. 0.0 reproduces the pre-clustering \
                     layout exactly.",
                    OptionKind::Float, "0.5", Some("kb-graph.layout-kind-clustering"), &[]),
                opt!("kb_graph_layout_spacing_scale", &["kb-graph-layout-spacing-scale"],
                    "Multiplies the force-directed layout's per-node area budget before \
                     computing the equilibrium repulsion/attraction distance k = sqrt(area / \
                     n) — the direct lever for nodes being packed too tightly when zoomed out. \
                     k scales with sqrt(spacing_scale): the default of 2.25 gives ~50% more \
                     equilibrium distance between nodes than the original 1.0 baseline; 4.0 \
                     would double it. 1.0 reproduces the original, tighter spacing exactly. \
                     Also scales the initial (pre-layout) node placement identically, so the \
                     two never fall out of sync.",
                    OptionKind::Float, "2.25", Some("kb-graph.layout-spacing-scale"), &[]),
                opt!("kb_graph_layout_algorithm", &["kb-graph-layout-algorithm"],
                    "Graph-view layout algorithm: chord (default — nodes evenly spaced on a \
                     circle's circumference, curved chord edges through the interior, computed \
                     once with no background refinement) or force (force-directed physics \
                     simulation, iteratively refined on a background thread).",
                    OptionKind::String, "chord", Some("kb-graph.layout-algorithm"),
                    &["force", "chord"]),
                opt!("kb_graph_zoom_to_fit_margin", &["kb-graph-zoom-to-fit-margin"],
                    "Margin applied when a freshly opened graph-view window computes its \
                     initial zoom level to fit the whole diagram in view (default behavior — \
                     previously every new graph window opened at a fixed zoom of 1.0 regardless \
                     of diagram size, which for the chord layout in particular meant a \
                     large/dense KB opened way too zoomed in to see anything). 1.0 fits the \
                     diagram's node extent exactly to the viewport edges; lower values (the \
                     default) leave breathing room. Only applied once, when a window's viewport \
                     is first created — never re-applied on resize/pan/zoom, so it can't fight \
                     a later manual zoom.",
                    OptionKind::Float, "0.85", Some("kb-graph.zoom-to-fit-margin"), &[]),
                opt!("kb_graph_follow_current_node", &["kb-graph-follow-current-node"],
                    "Whether the graph view re-centers on the human/AI's current KB node \
                     automatically. Registered ahead of the Phase 2 command-post wiring that \
                     will read it — currently unused.",
                    OptionKind::Bool, "true", Some("kb-graph.follow-current-node"), &[]),
                opt!("kb_graph_animate", &["kb-graph-animate"],
                    "Whether the graph view's force-layout keeps ticking (physics animation) \
                     after the initial layout settles. Registered ahead of the Phase 3 \
                     graph_layout_bridge extension that will read it — currently unused.",
                    OptionKind::Bool, "false", Some("kb-graph.animate"), &[]),
                opt!("kb_graph_hover_enabled", &["kb-graph-hover-enabled"],
                    "Whether hovering the mouse over a graph-view node highlights it in real \
                     time (immediate, not idle-delayed — see kb_preview_idle_delay for the \
                     unrelated idle-triggered KB-link hover preview).",
                    OptionKind::Bool, "true", Some("kb-graph.hover-enabled"), &[]),
                opt!("kb_graph_view_overlay_dim_opacity", &["kb-graph-view-overlay-dim-opacity"],
                    "Opacity (0.0-1.0) of the dark scrim drawn over the rest of the editor when \
                     the graph view is toggled into full-frame overlay mode \
                     (kb-graph-view-toggle-overlay), so underlying text stays legible but \
                     visually de-emphasized while the graph is on top.",
                    OptionKind::Float, "0.6", Some("kb-graph.view-overlay-dim-opacity"), &[]),
                opt!("kb_graph_view_mode", &["kb-graph-view-mode"],
                    "Whether the graph view composes a single KB instance's subgraph (default) \
                     or several at once (multi) — issue #462's multi-KB chord view. In multi \
                     mode, the seed instance's own related instances (per \
                     kb_graph_multi_kb_scope, capped by \
                     kb_graph_multi_kb_max_related_instances) are laid out as a grid of \
                     small-multiple chord diagrams in ONE merged scene, with real cross-instance \
                     links resolved into edges between them. Single mode's own output is \
                     byte-for-byte unchanged by this option's existence.",
                    OptionKind::String, "single", Some("kb-graph.view-mode"),
                    &["single", "multi"]),
                opt!("kb_graph_multi_kb_max_related_instances",
                    &["kb-graph-multi-kb-max-related-instances"],
                    "Safety-net cap on how many related KB instances kb_graph_view_mode=multi \
                     composes alongside the seed instance. When the candidate set (per \
                     kb_graph_multi_kb_scope) exceeds this, the overflow is surfaced as a count \
                     (never silently truncated) rather than composing an unbounded number of \
                     diagrams into one scene.",
                    OptionKind::Int, "6", Some("kb-graph.multi-kb-max-related-instances"), &[]),
                opt!("kb_graph_multi_kb_scope", &["kb-graph-multi-kb-scope"],
                    "Which related KB instances kb_graph_view_mode=multi pulls in alongside the \
                     seed instance. linked (default): the set of instances the seed's own \
                     cross-instance links point to, one hop only — the related instances' OWN \
                     cross-links are not transitively re-walked. all: every registered KB \
                     instance (including primary), regardless of whether it's actually linked \
                     from the seed. Both are capped by \
                     kb_graph_multi_kb_max_related_instances.",
                    OptionKind::String, "linked", Some("kb-graph.multi-kb-scope"),
                    &["linked", "all"]),
                opt!("kb_graph_multi_kb_grid_gap_factor",
                    &["kb-graph-multi-kb-grid-gap-factor"],
                    "Extra spacing between adjacent grid cells in kb_graph_view_mode=multi's \
                     small-multiples chord grid, as a FRACTION of the larger-radius diagram \
                     sharing that row/column boundary — never a fixed pixel gap, so the \
                     breathing room (needed for each diagram's own name caption, drawn just \
                     above it) scales the same sub-linear way every other distance in the chord \
                     layout does. Independent of kb_graph_layout_spacing_scale, which only scales \
                     each diagram's OWN internal ring radius, not the gap BETWEEN diagrams. 0.0 \
                     packs adjacent diagrams edge-to-edge with no gap; the default of 0.6 \
                     matches this option's pre-existing hardcoded behavior exactly.",
                    OptionKind::Float, "0.6", Some("kb-graph.multi-kb-grid-gap-factor"), &[]),
                opt!("kb_graph_multi_kb_full_corpus", &["kb-graph-multi-kb-full-corpus"],
                    "Master opt-in switch (ADR-068 Phase B) for full-corpus retrieval in \
                     kb_graph_view_mode=multi: when on, each diagram (the seed AND every related \
                     instance) is extracted via KnowledgeBase::extract_full_corpus (every node in \
                     that instance, safety-netted by kb_graph_full_corpus_node_cap) instead of a \
                     depth/breadth-bounded BFS from kb_graph_default_depth around one seed node. \
                     A node that would otherwise be truncated is exempt from the cap when it's \
                     either the diagram's own focus/starter node or a cross-instance-link source \
                     (a 'bridge' — losing it would silently sever the only connection between two \
                     diagrams), computed once per diagram via Editor::kb_cross_instance_link_sources. \
                     Off (the default) leaves kb_graph_view_mode=multi's extraction byte-for-byte \
                     unchanged — this option's mere existence changes nothing until explicitly \
                     enabled. Render-time level-of-detail (which full-corpus nodes actually draw \
                     vs. cluster/hide) is a separate layer (ADR-068 Phases B2-B5, see \
                     kb_graph_doi_zoom_threshold / kb_graph_doi_distance_falloff / \
                     kb_graph_dense_cluster_threshold / kb_graph_cluster_group_by) that always runs \
                     alongside this option — a node in-scope only draws individually when its \
                     degree-of-interest tier keeps it above the current clustering threshold.",
                    OptionKind::Bool, "false", Some("kb-graph.multi-kb-full-corpus"), &[]),
                opt!("kb_graph_full_corpus_node_cap", &["kb-graph-full-corpus-node-cap"],
                    "Safety-net cap on a single diagram's node count when \
                     kb_graph_multi_kb_full_corpus is on — analogous to kb_graph_node_count_cap, \
                     but deliberately a separate, much higher default: full-corpus mode's whole \
                     point is showing (near-)everything, and kb_graph_view_mode=multi can compose \
                     up to kb_graph_multi_kb_max_related_instances+1 diagrams, so a pathological-\
                     scale federation (e.g. several thousand-node KBs at once) still needs a real \
                     ceiling. Exempts the diagram's own focus/starter node and any cross-instance- \
                     link source from truncation (see kb_graph_multi_kb_full_corpus); everything \
                     else is kept by highest-degree-first, same selection rule \
                     kb_graph_node_count_cap already uses.",
                    OptionKind::Int, "5000", Some("kb-graph.full-corpus-node-cap"), &[]),
                opt!("kb_graph_doi_zoom_threshold", &["kb-graph-doi-zoom-threshold"],
                    "ADR-068 Phase B: below this viewport zoom level, a node elided by DOI/LOD \
                     tiering (kb_graph_multi_kb_full_corpus) is skipped entirely (RenderTier::Hidden) \
                     rather than folded into a visible '... (+N)' aggregate stub \
                     (RenderTier::Clustered) — too zoomed out for even a stub label to be legible. \
                     Mirrors kb_graph_label_zoom_threshold's exact same-family threshold pattern. \
                     Only consulted when kb_graph_multi_kb_full_corpus is on AND \
                     kb_graph_view_mode=multi; has no effect otherwise.",
                    OptionKind::Float, "0.5", Some("kb-graph.doi-zoom-threshold"), &[]),
                opt!("kb_graph_doi_distance_falloff", &["kb-graph-doi-distance-falloff"],
                    "ADR-068 Phase B: hop-count reach from the DOI focus node (whichever KB node \
                     the human/AI last navigated to, decoupled from the graph's own extraction \
                     center — see kb_graph_multi_kb_full_corpus) within which a node stays fully \
                     rendered. Bridge (cross-instance-link endpoint) and Hub (a diagram's own \
                     default center) tier nodes are exempt entirely — always full detail \
                     regardless of distance. A node one tier more a-priori important (Degree tier, \
                     ranked by connection count) gets one extra hop of reach beyond this value. \
                     Kept as one simple integer knob, not an exposed formula/weighted score — only \
                     consulted when kb_graph_multi_kb_full_corpus is on AND \
                     kb_graph_view_mode=multi.",
                    OptionKind::Int, "2", Some("kb-graph.doi-distance-falloff"), &[]),
                opt!("kb_graph_dense_cluster_threshold", &["kb-graph-dense-cluster-threshold"],
                    "ADR-068 Phase B: minimum count of nodes elided by kb_graph_doi_distance_falloff \
                     before clustering kicks in at all — below this, every node renders at full \
                     detail regardless (not worth the visual overhead of an aggregate stub for a \
                     handful of elided nodes). Subsumes issue #477's own originally-proposed option \
                     of the same shape. Only consulted when kb_graph_multi_kb_full_corpus is on AND \
                     kb_graph_view_mode=multi.",
                    OptionKind::Int, "20", Some("kb-graph.dense-cluster-threshold"), &[]),
                opt!("kb_graph_min_legible_radius_px", &["kb-graph-min-legible-radius-px"],
                    "ADR-068 Phase B follow-up: minimum rendered node-circle radius (screen px, at \
                     the CURRENT zoom — same node_render_radius computation every node's actual \
                     drawn circle uses) below which a node elided by DOI/LOD tiering \
                     (kb_graph_multi_kb_full_corpus) stays elided even if it would otherwise be \
                     legible. A DOI-elision candidate whose rendered radius clears this floor \
                     renders at full detail regardless of hop-distance-from-focus — this is what \
                     makes zooming into one area of a KB progressively 'populate' its nearby nodes \
                     back in as they become big enough to actually see, rather than only ever \
                     toggling between an invisible/hidden node and a '... (+N)' aggregate stub. \
                     Bridge/Hub-tier nodes are unaffected (never DOI-elision candidates in the \
                     first place — see kb_graph_doi_distance_falloff). Only consulted when \
                     kb_graph_multi_kb_full_corpus is on AND kb_graph_view_mode=multi.",
                    OptionKind::Float, "6.0", Some("kb-graph.min-legible-radius-px"), &[]),
                opt!("kb_graph_cluster_group_by", &["kb-graph-cluster-group-by"],
                    "ADR-068 Phase B: how nodes elided by DOI/LOD tiering bucket into aggregate \
                     '... (+N)' stubs — kind (group by NodeKind, e.g. every clustered Concept in a \
                     diagram collapses into one stub) or degree_bucket (group by a coarse log2 \
                     bucket of connection count — useful when a KB's node kinds are too uniform for \
                     kind-grouping to usefully separate hubs-in-waiting from genuine leaves). Only \
                     consulted when kb_graph_multi_kb_full_corpus is on AND \
                     kb_graph_view_mode=multi.",
                    OptionKind::String, "kind", Some("kb-graph.cluster-group-by"),
                    &["kind", "degree_bucket"]),
                opt!("kb_graph_wedge_enabled", &["kb-graph-wedge-enabled"],
                    "ADR-070/071: whether Chord-mode graph-view nodes render as annular-sector \
                     'wedges' (flower-petal-styled ring slices with rounded corners) instead of \
                     plain circles. Off by default (principle #12 — a new, first-appearance Skia \
                     shape primitive ships opt-in until proven). Force-mode nodes are unaffected \
                     either way — they stay circles regardless of this option.",
                    OptionKind::Bool, "false", Some("kb-graph.wedge-enabled"), &[]),
                opt!("kb_graph_wedge_corner_radius_fraction", &["kb-graph-wedge-corner-radius-fraction"],
                    "Fraction (0.0-1.0) of a wedge's own radial half-thickness used as its rounded-\
                     corner radius when kb_graph_wedge_enabled is on — the 'petal' look comes purely \
                     from this rounding (no stroke is ever drawn on a wedge). Always clamped further \
                     at draw time (see wedge_corner_radius_clamp) so a large value can never self-\
                     intersect a narrow or thin wedge's own geometry.",
                    OptionKind::Float, "0.6", Some("kb-graph.wedge-corner-radius-fraction"), &[]),
                opt!("kb_graph_wedge_hover_growth_factor", &["kb-graph-wedge-hover-growth-factor"],
                    "How much a wedge's outer radius grows on hover, as a multiple of the diagram's \
                     minimum node radius (only the outer radius grows — inner radius and angular \
                     span never change, so growth always reads as radially outward, never sideways). \
                     1.0 = no growth; only consulted when kb_graph_wedge_enabled is on.",
                    OptionKind::Float, "1.6", Some("kb-graph.wedge-hover-growth-factor"), &[]),
                opt!("kb_graph_wedge_neighbor_growth_fraction",
                    &["kb-graph-wedge-neighbor-growth-fraction"],
                    "How much a wedge's outer radius grows when it's a directly-linked neighbor of \
                     the current selection (and not itself hovered — hover's own, larger growth \
                     factor above takes priority when both apply), as a fraction of the diagram's \
                     minimum node radius. Only consulted when kb_graph_wedge_enabled is on.",
                    OptionKind::Float, "0.35", Some("kb-graph.wedge-neighbor-growth-fraction"), &[]),
                opt!("kb_graph_wedge_gap_radians", &["kb-graph-wedge-gap-radians"],
                    "Angular gap (radians) left empty between adjacent wedges when \
                     kb_graph_wedge_enabled is on. 0.0 (default) means wedges sit flush against each \
                     other — separation comes entirely from each wedge's own rounded corners \
                     (kb_graph_wedge_corner_radius_fraction), matching the reference 'petal' design \
                     this was ported from, which deliberately uses no drawn gap or border.",
                    OptionKind::Float, "0.0", Some("kb-graph.wedge-gap-radians"), &[]),
                // --- KB subgraph HTML export (kb-export-subgraph-html /
                // kb_export_subgraph_html) -- ADR-081 ---
                opt!("kb_export_default_depth", &["kb-export-default-depth"],
                    "Default BFS hop radius for kb-export-subgraph-html/kb_export_subgraph_html \
                     when a call doesn't specify `depth` explicitly.",
                    OptionKind::Int, "2", Some("kb-export.default-depth"), &[]),
                opt!("kb_export_max_depth", &["kb-export-max-depth"],
                    "Hard ceiling on kb-export-subgraph-html's `depth`, regardless of what a \
                     given call requests -- a per-call `depth` above this is silently clamped, \
                     not rejected. Not itself overridable per-call, unlike the default depth, \
                     by design: a ceiling every call can defeat isn't a real safety net.",
                    OptionKind::Int, "4", Some("kb-export.max-depth"), &[]),
                opt!("kb_export_default_node_cap", &["kb-export-default-node-cap"],
                    "Default reachable-set safety-net cap for kb-export-subgraph-html when a \
                     call doesn't specify `node_cap` explicitly.",
                    OptionKind::Int, "60", Some("kb-export.default-node-cap"), &[]),
                opt!("kb_export_max_node_cap", &["kb-export-max-node-cap"],
                    "Hard ceiling on kb-export-subgraph-html's `node_cap`, regardless of what a \
                     given call requests. Not itself overridable per-call, same rationale as \
                     kb_export_max_depth.",
                    OptionKind::Int, "200", Some("kb-export.max-node-cap"), &[]),
                opt!("kb_export_hover_growth_factor", &["kb-export-hover-growth-factor"],
                    "Multiplier applied to a chord node's world radius on hover in \
                     kb-export-subgraph-html's generated HTML page \
                     (mae_export::html_graph::ChordDiagramConfig). 1.0 disables the \
                     hover-growth effect entirely. Read as this option's value only when a given \
                     export call's `chord_config` JSON/alist argument doesn't override it.",
                    OptionKind::Float, "1.6", Some("kb-export.hover-growth-factor"), &[]),
                opt!("kb_export_stroke_buffer_px", &["kb-export-stroke-buffer-px"],
                    "ChordDiagramConfig::stroke_buffer_px default -- viewBox padding reserved \
                     for stroke width beyond the strict hover-growth radius in the exported \
                     chord diagram.",
                    OptionKind::Float, "2.0", Some("kb-export.stroke-buffer-px"), &[]),
                opt!("kb_export_cosmetic_cushion_px", &["kb-export-cosmetic-cushion-px"],
                    "ChordDiagramConfig::cosmetic_cushion_px default -- extra flat viewBox \
                     padding in the exported chord diagram, beyond the strict correctness \
                     minimum, purely for visual breathing room.",
                    OptionKind::Float, "16.0", Some("kb-export.cosmetic-cushion-px"), &[]),
                opt!("kb_export_min_onscreen_radius_px", &["kb-export-min-onscreen-radius-px"],
                    "ChordDiagramConfig::min_onscreen_radius_px default -- the guaranteed \
                     minimum on-screen wedge thickness (hit-target floor) in the exported chord \
                     diagram.",
                    OptionKind::Float, "12.0", Some("kb-export.min-onscreen-radius-px"), &[]),
                opt!("kb_export_initial_pad_px", &["kb-export-initial-pad-px"],
                    "ChordDiagramConfig::initial_pad_px default -- the exported chord diagram's \
                     two-pass viewBox-fit convergence SEED, not the final padding value (the fit \
                     loop overwrites it). A different seed only changes where the approximation \
                     starts converging from, never the final result.",
                    OptionKind::Float, "40.0", Some("kb-export.initial-pad-px"), &[]),
                opt!("kb_export_edge_pull_back", &["kb-export-edge-pull-back"],
                    "ChordDiagramConfig::edge_pull_back default -- how far a chord's control \
                     point is pulled toward the ring center in the exported chord diagram (0 = \
                     straight line, 1 = fully at center).",
                    OptionKind::Float, "0.55", Some("kb-export.edge-pull-back"), &[]),
                opt!("kb_export_wedge_gap_radians", &["kb-export-wedge-gap-radians"],
                    "ChordDiagramConfig::wedge_gap_radians default -- angular gap left between \
                     adjacent wedge slots in the exported chord diagram (0 = flush, separated \
                     only by rounded corners).",
                    OptionKind::Float, "0.0", Some("kb-export.wedge-gap-radians"), &[]),
                opt!("kb_export_history_depth_cap", &["kb-export-history-depth-cap"],
                    "ChordDiagramConfig::history_depth_cap default -- how many visited nodes the \
                     exported page's history panel keeps before evicting the oldest.",
                    OptionKind::Int, "8", Some("kb-export.history-depth-cap"), &[]),
                opt!("kb_export_wedge_corner_radius_fraction",
                    &["kb-export-wedge-corner-radius-fraction"],
                    "ChordDiagramConfig::wedge_corner_radius_fraction default -- the exported \
                     chord diagram wedges' \"petal\" corner rounding, as a fraction of each \
                     wedge's own thickness.",
                    OptionKind::Float, "0.6", Some("kb-export.wedge-corner-radius-fraction"), &[]),
                opt!("kb_export_search_debounce_ms", &["kb-export-search-debounce-ms"],
                    "ChordDiagramConfig::search_debounce_ms default -- how long the exported \
                     page's node-search input waits before hiding stale results.",
                    OptionKind::Int, "150", Some("kb-export.search-debounce-ms"), &[]),
                opt!("kb_export_ui_transition_ms", &["kb-export-ui-transition-ms"],
                    "ChordDiagramConfig::ui_transition_ms default -- the exported page's dominant \
                     CSS transition/animation duration. Deliberately does NOT touch its two fixed \
                     180ms micro-interaction rules or its 220ms fullscreen-enter asymmetry -- one \
                     coarse knob, not a per-rule timing system.",
                    OptionKind::Int, "200", Some("kb-export.ui-transition-ms"), &[]),
                // --- File tree ---
                opt!("file_tree_focus_on_open", &["file-tree-focus-on-open"],
                    "Auto-focus the file tree window when it opens",
                    OptionKind::Bool, "true", Some("editor.file_tree_focus_on_open"), &[]),
                // --- Collaboration ---
                opt!("collab_server_address", &["collab-server-address"],
                    "TCP address of the mae-daemon",
                    OptionKind::String, "127.0.0.1:9473", Some("collaboration.server_address"), &[]),
                opt!("collab_auto_connect", &["collab-auto-connect"],
                    "Automatically connect to the mae-daemon on startup",
                    OptionKind::Bool, "false", Some("collaboration.auto_connect"), &[]),
                opt!("collab_auto_share", &["collab-auto-share"],
                    "Automatically share new buffers when connected to the mae-daemon",
                    OptionKind::Bool, "false", Some("collaboration.auto_share"), &[]),
                opt!("collab_reconnect_interval", &["collab-reconnect-interval"],
                    "Seconds between automatic reconnection attempts to the mae-daemon",
                    OptionKind::Int, "5", Some("collaboration.reconnect_interval_secs"), &[]),
                opt!("collab_user_name", &["collab-user-name"],
                    "Display name used to attribute collaborative edits",
                    OptionKind::String, "", Some("collaboration.user_name"), &[]),
                opt!("collab_write_timeout_ms", &["collab-write-timeout-ms"],
                    "Peer write timeout in milliseconds",
                    OptionKind::Int, "5000", Some("collaboration.write_timeout_ms"), &[]),
                opt!("collab_max_pending_updates", &["collab-max-pending-updates"],
                    "RESERVED (not yet enforced — see issue #263). Maximum pending updates queued before warning (0 = unlimited)",
                    OptionKind::Int, "1000", Some("collaboration.max_pending_updates"), &[]),
                opt!("collab_reconnect_backoff_factor", &["collab-reconnect-backoff-factor"],
                    "Exponential backoff multiplier for reconnection attempts",
                    OptionKind::Int, "2", Some("collaboration.reconnect_backoff_factor"), &[]),
                opt!("collab_max_reconnect_attempts", &["collab-max-reconnect-attempts"],
                    "Maximum reconnection attempts before giving up (0 = infinite)",
                    OptionKind::Int, "0", Some("collaboration.max_reconnect_attempts"), &[]),
                opt!("collab_batch_update_ms", &["collab-batch-update-ms"],
                    "RESERVED (not yet wired — no coalescing task exists; see issue #263). Milliseconds to batch local updates before sending (0 = immediate)",
                    OptionKind::Int, "0", Some("collaboration.batch_update_ms"), &[]),
                opt!("collab_command_queue_size", &["collab-command-queue-size"],
                    "Bounded capacity of the editor→network command channel (raise for very high edit throughput)",
                    OptionKind::Int, "256", Some("collaboration.command_queue_size"), &[]),
                opt!("collab_force_sync_debounce_secs", &["collab-force-sync-debounce-secs"],
                    "Minimum seconds between force-sync gathers for the same doc (debounce)",
                    OptionKind::Int, "2", Some("collaboration.force_sync_debounce_secs"), &[]),
                opt!("collab_daemon_start_grace_ms", &["collab-daemon-start-grace-ms"],
                    "Milliseconds to wait after spawning a local daemon before connecting to it",
                    OptionKind::Int, "500", Some("collaboration.daemon_start_grace_ms"), &[]),
                opt!("collab_host_key_prompt_timeout_secs", &["collab-host-key-prompt-timeout-secs"],
                    "Seconds to wait for a response to an unknown-daemon host-key trust prompt (key mode) before failing closed",
                    OptionKind::Int, "120", Some("collaboration.host_key_prompt_timeout_secs"), &[]),
                opt!("fill_column", &["fill-column"],
                    "Column at which fill-paragraph wraps text (Emacs fill-column)",
                    OptionKind::Int, "80", Some("editor.fill_column"), &[]),
                opt!("collab_auto_resolve_paths", &["collab-auto-resolve-paths"],
                    "When joining a doc, prompt to map to local project path if project root matches",
                    OptionKind::Bool, "false", Some("collaboration.auto_resolve_paths"), &[]),
                opt!("collab_default_save_dir", &["collab-default-save-dir"],
                    "Default directory for :saveas on joined buffers (empty = CWD)",
                    OptionKind::String, "", Some("collaboration.default_save_dir"), &[]),
                opt!("collab_save_on_remote_update", &["collab-save-on-remote-update"],
                    "Auto-save local file when CRDT update arrives (requires file_path set)",
                    OptionKind::Bool, "false", Some("collaboration.save_on_remote_update"), &[]),
                opt!("collab_heartbeat_interval", &["collab-heartbeat-interval"],
                    "Seconds between heartbeat pings to the mae-daemon (0 = disabled)",
                    OptionKind::Int, "30", Some("collaboration.heartbeat_interval_secs"), &[]),
                opt!("collab_kb_sync_mode", &["collab-kb-sync-mode"],
                    "KB sync mode: \"manual\" (explicit :kb-sync) or \"on_save\" (auto on node edit)",
                    OptionKind::String, "on_save", Some("collaboration.kb_sync_mode"), &[]),
                opt!("collab_psk", &["collab-psk"],
                    "Pre-shared key for mutual authentication with the mae-daemon (plaintext fallback)",
                    OptionKind::String, "", Some("collaboration.psk"), &[]),
                opt!("collab_psk_command", &["collab-psk-command"],
                    "Shell command to retrieve the PSK (preferred over collab_psk for security)",
                    OptionKind::String, "", Some("collaboration.psk_command"), &[]),
                opt!("collab_auth_mode", &["collab-auth-mode"],
                    "Auth for the mae-daemon: none | psk | key (key = Ed25519 trusted-peer identity over mTLS)",
                    OptionKind::String, "psk", Some("collaboration.auth_mode"),
                    &["none", "psk", "key"]),
                opt!("collab_host_key_policy", &["collab-host-key-policy"],
                    "Trust policy for an unknown daemon identity in key mode: prompt | accept-new | strict",
                    OptionKind::String, "prompt", Some("collaboration.host_key_policy"),
                    &["prompt", "accept-new", "strict"]),
                opt!("collab_tls", &["collab-tls"],
                    "Use native mTLS in key mode (recommended; false = plaintext JSON KeyAuth)",
                    OptionKind::Bool, "true", Some("collaboration.tls"), &[]),
                opt!("collab_fence_resolution", &["collab-fence-resolution"],
                    "How to resolve an epoch-fenced KB edit ('rebase required'): prompt (ask via the *Notifications* bus) or auto (adopt authoritative + re-author in the background)",
                    OptionKind::String, "prompt", Some("collaboration.fence_resolution"),
                    &["prompt", "auto"]),

                // --- Notifications / attention bus (ADR-024) ---
                opt!("notify_route_info", &["notify-route-info"],
                    "Surface for Info notifications: status | badge | modal | buffer | silent",
                    OptionKind::String, "status", None,
                    &["status", "badge", "modal", "buffer", "silent"]),
                opt!("notify_route_success", &["notify-route-success"],
                    "Surface for Success notifications: status | badge | modal | buffer | silent",
                    OptionKind::String, "status", None,
                    &["status", "badge", "modal", "buffer", "silent"]),
                opt!("notify_route_warning", &["notify-route-warning"],
                    "Surface for Warning notifications: status | badge | modal | buffer | silent",
                    OptionKind::String, "badge", None,
                    &["status", "badge", "modal", "buffer", "silent"]),
                opt!("notify_route_error", &["notify-route-error"],
                    "Surface for Error notifications: status | badge | modal | buffer | silent",
                    OptionKind::String, "badge", None,
                    &["status", "badge", "modal", "buffer", "silent"]),
                opt!("notify_route_action_required", &["notify-route-action-required"],
                    "Surface for ActionRequired notifications: status | badge | modal | buffer | silent",
                    OptionKind::String, "buffer", None,
                    &["status", "badge", "modal", "buffer", "silent"]),
                opt!("notify_badge_min_severity", &["notify-badge-min-severity"],
                    "Minimum severity counted in the mode-line attention badge",
                    OptionKind::String, "warning", None,
                    &["info", "success", "warning", "error", "action-required"]),

                // --- Daemon ---
                opt!("daemon_mode", &["daemon-mode"],
                    "Editor↔daemon relationship (ADR-035): off = in-process embedded KB only (the floor, no daemon); on-demand = attach to a running daemon or auto-spawn a co-located one (persistence/collab without ceremony); shared = attach to an existing OS-supervised/remote daemon, never spawn (multi-session + P2P). Supersedes daemon_enabled.",
                    OptionKind::String, "off", Some("daemon.mode"),
                    &["off", "on-demand", "shared"]),
                opt!("daemon_enabled", &["daemon-enabled"],
                    "DEPRECATED alias for daemon_mode: true ⇒ on-demand, false ⇒ off. Prefer daemon_mode.",
                    OptionKind::Bool, "false", Some("daemon.enabled"), &[]),
                opt!("daemon_socket", &["daemon-socket"],
                    "Unix socket path for daemon communication (empty = auto: $XDG_RUNTIME_DIR/mae-daemon.sock, matching the daemon's bind path)",
                    OptionKind::String, "", Some("daemon.socket"), &[]),
                opt!("daemon_cache_size", &["daemon-cache-size"],
                    "Maximum nodes in LRU cache (0 = unbounded)",
                    OptionKind::Int, "200", Some("daemon.cache_size"), &[]),
                opt!("daemon_default", &["daemon-default"],
                    "EXPERIMENTAL (Phase D, ADR-029): when a local daemon hosts the primary KB, host + thin-start it on the daemon (CRDT source of truth) instead of the editor's on-disk store. Default off. Known gaps until the thin-client ADR: agenda + ranked KB search are not yet daemon-routed and read empty under a thin mirror.",
                    OptionKind::Bool, "false", Some("daemon.host_primary"), &[]),
            ]
            .into_iter()
            .chain(Self::kb_maintenance_options())
            .collect(),
            dynamic_values: std::collections::HashMap::new(),
        }
    }

    /// Find an option by canonical name or alias.
    pub fn find(&self, name: &str) -> Option<&OptionDef> {
        self.options
            .iter()
            .find(|o| o.name.as_ref() == name || o.aliases.iter().any(|a| a.as_ref() == name))
    }

    /// List all registered options.
    pub fn list(&self) -> &[OptionDef] {
        &self.options
    }

    /// Return all canonical option names (for tab completion).
    pub fn all_names(&self) -> Vec<String> {
        self.options.iter().map(|o| o.name.to_string()).collect()
    }

    /// Check if an option exists by canonical name or alias.
    pub fn has_option(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// Register an option at runtime (from modules or Scheme `define-option!`).
    /// Logs a warning if overwriting an existing option.
    pub fn register_dynamic(
        &mut self,
        name: String,
        aliases: Vec<String>,
        doc: String,
        kind: OptionKind,
        default_value: String,
        config_key: Option<String>,
    ) {
        if let Some(existing) = self.find(&name) {
            eprintln!(
                "[warn] Option '{}' already registered (overwriting, was: {})",
                name, existing.doc
            );
            self.options.retain(|o| o.name.as_ref() != name);
        }
        // Seed the live value from this registration's default, but ONLY
        // if nothing's there yet -- re-registering the same name (e.g. a
        // module re-running `(define-option! ...)` on `:reload-modules`)
        // must not silently reset a value the user already `:set-save`d.
        self.dynamic_values
            .entry(name.clone())
            .or_insert_with(|| default_value.clone());
        self.options.push(OptionDef {
            name: Cow::Owned(name),
            aliases: aliases.into_iter().map(Cow::Owned).collect(),
            doc: Cow::Owned(doc),
            kind,
            default_value: Cow::Owned(default_value),
            config_key: config_key.map(Cow::Owned),
            valid_values: vec![],
        });
    }

    /// Unregister an option by canonical name (for module unload).
    pub fn unregister(&mut self, name: &str) -> bool {
        let before = self.options.len();
        self.options.retain(|o| o.name.as_ref() != name);
        self.dynamic_values.remove(name);
        self.options.len() < before
    }

    /// Current value of a dynamically-registered option (one with no
    /// hardcoded Rust field on `Editor`) -- the read side `Editor::
    /// get_option`'s fallback arm uses. `None` if `name` was never
    /// registered via `register_dynamic` at all (a hardcoded/built-in
    /// option never has an entry here; its value lives in a real
    /// `Editor` field instead).
    pub fn dynamic_value(&self, name: &str) -> Option<&str> {
        self.dynamic_values.get(name).map(|s| s.as_str())
    }

    /// Set a dynamically-registered option's current value -- the write
    /// side `Editor::set_option`'s fallback arm uses. Silently a no-op if
    /// `name` was never registered (mirrors `dynamic_value`'s `None`
    /// case; the caller is expected to have already confirmed the option
    /// exists via `find`/`has_option` before calling this).
    pub fn set_dynamic_value(&mut self, name: &str, value: String) {
        if let Some(slot) = self.dynamic_values.get_mut(name) {
            *slot = value;
        }
    }
}

/// Escape `value` for embedding inside a double-quoted Scheme string literal.
///
/// @ai-caution: [config-corruption] The ONE place this escaping lives. Every
/// writer of `(set-option! "name" "value")` into `init.scm` must call it —
/// `Editor::save_option_to_init` (the `:set-save` path) and
/// `config::write_managed_init_options` (the first-run/wizard path). An
/// unescaped `"` or `\` in a value produces a malformed literal, and init.scm
/// is the file MAE reads at startup: corrupting it breaks the user's entire
/// config, not just the one option. The second writer was missing the escaping
/// entirely (audit #599.2) — values like an `ai_api_key_command` containing a
/// quoted shell argument reach both paths.
pub fn scheme_string_literal(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Parse a string as an integer value.
/// Options MAE registered once and has removed: `(name, Scheme aliases, why)`.
/// Setting one is not an error, so a config written for an older release still
/// loads; it reports the removal instead. Reading one is refused, like any
/// unknown option.
pub const RETIRED_OPTIONS: &[(&str, &[&str], &str)] = &[(
    "org_export_allow_raw_html_blocks",
    &["org-export-allow-raw-html-blocks"],
    "org export renders through mae-org, which never emits raw HTML (#942)",
)];

/// Why `name` (an option name or alias) was removed, if it is retired.
pub fn retired_option(name: &str) -> Option<&'static str> {
    RETIRED_OPTIONS
        .iter()
        .find(|(n, aliases, _)| *n == name || aliases.contains(&name))
        .map(|(_, _, why)| *why)
}

pub fn parse_option_int(s: &str) -> Result<i64, String> {
    s.parse().map_err(|_| format!("Invalid integer: '{}'", s))
}

/// Parse a string as a boolean value. Accepts: true, #t, 1, yes, on → true; everything else → false.
pub fn parse_option_bool(s: &str) -> Result<bool, String> {
    match s {
        "true" | "#t" | "1" | "yes" | "on" => Ok(true),
        "false" | "#f" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("Invalid boolean: '{}' (expected true/false)", s)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_finds_by_canonical_name() {
        let reg = OptionRegistry::new();
        assert!(reg.find("line_numbers").is_some());
        assert!(reg.find("word_wrap").is_some());
        assert!(reg.find("theme").is_some());
    }

    #[test]
    fn registry_finds_by_alias() {
        let reg = OptionRegistry::new();
        let opt = reg.find("line-numbers").unwrap();
        assert_eq!(opt.name, "line_numbers");

        let opt = reg.find("show-line-numbers").unwrap();
        assert_eq!(opt.name, "line_numbers");
    }

    #[test]
    fn registry_returns_none_for_unknown() {
        let reg = OptionRegistry::new();
        assert!(reg.find("nonexistent").is_none());
    }

    #[test]
    fn registry_lists_all_options() {
        let reg = OptionRegistry::new();
        assert!(reg.list().len() >= 8);
    }

    /// Real, previously-confirmed bug: `register_dynamic` added a NAME to
    /// `list()`/`find()`, but nothing backed an actual readable value --
    /// `dynamic_value` returned nothing for it at all. This is the fix's
    /// core round-trip: register, read back the seeded default, write a
    /// new value, read that back too.
    #[test]
    fn dynamic_option_value_is_readable_and_writable_after_registration() {
        let mut reg = OptionRegistry::new();
        assert!(reg.dynamic_value("kb_export_default_depth").is_none());

        reg.register_dynamic(
            "kb_export_default_depth".to_string(),
            vec![],
            "doc".to_string(),
            OptionKind::Int,
            "2".to_string(),
            None,
        );
        assert!(reg.find("kb_export_default_depth").is_some());
        assert_eq!(reg.dynamic_value("kb_export_default_depth"), Some("2"));

        reg.set_dynamic_value("kb_export_default_depth", "3".to_string());
        assert_eq!(reg.dynamic_value("kb_export_default_depth"), Some("3"));
    }

    /// Re-registering the SAME dynamic option (e.g. `:reload-modules`
    /// re-running a module's `(define-option! ...)`) must not silently
    /// reset a value the user already set -- confirmed the fix's
    /// `.entry(...).or_insert_with(...)` seeding actually preserves it,
    /// not just that it compiles.
    #[test]
    fn re_registering_a_dynamic_option_preserves_its_current_value() {
        let mut reg = OptionRegistry::new();
        reg.register_dynamic(
            "kb_export_default_depth".to_string(),
            vec![],
            "doc".to_string(),
            OptionKind::Int,
            "2".to_string(),
            None,
        );
        reg.set_dynamic_value("kb_export_default_depth", "5".to_string());

        reg.register_dynamic(
            "kb_export_default_depth".to_string(),
            vec![],
            "doc".to_string(),
            OptionKind::Int,
            "2".to_string(),
            None,
        );
        assert_eq!(
            reg.dynamic_value("kb_export_default_depth"),
            Some("5"),
            "expected the live-set value to survive re-registration"
        );
    }

    #[test]
    fn unregister_removes_the_dynamic_value_too() {
        let mut reg = OptionRegistry::new();
        reg.register_dynamic(
            "kb_export_default_depth".to_string(),
            vec![],
            "doc".to_string(),
            OptionKind::Int,
            "2".to_string(),
            None,
        );
        assert!(reg.unregister("kb_export_default_depth"));
        assert!(reg.dynamic_value("kb_export_default_depth").is_none());
    }

    #[test]
    fn lsp_options_registered() {
        let reg = OptionRegistry::new();
        assert!(reg.find("lsp_hover_popup").is_some());
        assert!(reg.find("lsp-hover-popup").is_some());
        assert!(reg.find("lsp_diagnostics_inline").is_some());
        assert!(reg.find("lsp_diagnostics_virtual_text").is_some());
        assert!(reg.find("lsp_completion").is_some());
        assert!(reg.find("lsp-completion").is_some());
    }

    #[test]
    fn lsp_options_defaults() {
        let reg = OptionRegistry::new();
        assert_eq!(reg.find("lsp_hover_popup").unwrap().default_value, "true");
        assert_eq!(
            reg.find("lsp_diagnostics_inline").unwrap().default_value,
            "true"
        );
        assert_eq!(
            reg.find("lsp_diagnostics_virtual_text")
                .unwrap()
                .default_value,
            "true"
        );
        assert_eq!(reg.find("lsp_completion").unwrap().default_value, "true");
    }

    #[test]
    fn parse_bool_variants() {
        assert_eq!(parse_option_bool("true"), Ok(true));
        assert_eq!(parse_option_bool("#t"), Ok(true));
        assert_eq!(parse_option_bool("1"), Ok(true));
        assert_eq!(parse_option_bool("false"), Ok(false));
        assert_eq!(parse_option_bool("0"), Ok(false));
        assert!(parse_option_bool("maybe").is_err());
    }

    #[test]
    fn scrolloff_option_registered() {
        let reg = OptionRegistry::new();
        let opt = reg.find("scrolloff").unwrap();
        assert_eq!(opt.name, "scrolloff");
        assert_eq!(opt.default_value, "5");
        assert_eq!(opt.config_key.as_deref(), Some("editor.scrolloff"));
        // Alias lookup
        assert!(reg.find("so").is_some());
        assert_eq!(reg.find("so").unwrap().name, "scrolloff");
        assert!(reg.find("scroll-off").is_some());
    }

    #[test]
    fn int_option_kind_display() {
        assert_eq!(format!("{}", OptionKind::Int), "integer");
    }

    #[test]
    fn parse_option_int_valid() {
        assert_eq!(parse_option_int("42"), Ok(42));
        assert_eq!(parse_option_int("-1"), Ok(-1));
        assert!(parse_option_int("abc").is_err());
    }

    #[test]
    fn new_options_registered() {
        let reg = OptionRegistry::new();
        assert!(reg.find("scroll_speed").is_some());
        assert!(reg.find("completion_max_items").is_some());
        assert!(reg.find("code_action_max_items").is_some());
        assert!(reg.find("symbol_outline_max_items").is_some());
        assert!(reg.find("hover_max_lines").is_some());
        assert!(reg.find("popup_width_pct").is_some());
        assert!(reg.find("popup_height_pct").is_some());
        assert!(reg.find("scrollbar_width").is_some());
        assert!(reg.find("file_picker_max_depth").is_some());
        assert!(reg.find("file_picker_max_candidates").is_some());
        assert!(reg.find("window_title").is_some());
        assert!(reg.find("heading_scale_h1").is_some());
        assert!(reg.find("heading_scale_h2").is_some());
        assert!(reg.find("heading_scale_h3").is_some());
        assert!(reg.find("kb_graph_wedge_enabled").is_some());
        assert!(reg.find("kb_graph_wedge_corner_radius_fraction").is_some());
        assert!(reg.find("kb_graph_wedge_hover_growth_factor").is_some());
        assert!(reg
            .find("kb_graph_wedge_neighbor_growth_fraction")
            .is_some());
        assert!(reg.find("kb_graph_wedge_gap_radians").is_some());
    }

    #[test]
    fn kb_graph_wedge_options_have_correct_defaults_and_kebab_aliases() {
        // ADR-070 D: registration correctness + default values a Phase G
        // consumer will rely on, plus the kebab-case Scheme-alias
        // convention every other kb_graph_* option already follows.
        let reg = OptionRegistry::new();
        assert_eq!(
            reg.find("kb_graph_wedge_enabled").unwrap().default_value,
            "false",
            "ships opt-in per principle #12"
        );
        assert_eq!(
            reg.find("kb-graph-wedge-enabled").unwrap().name,
            "kb_graph_wedge_enabled"
        );
        assert_eq!(
            reg.find("kb_graph_wedge_corner_radius_fraction")
                .unwrap()
                .default_value,
            "0.6"
        );
        assert_eq!(
            reg.find("kb_graph_wedge_hover_growth_factor")
                .unwrap()
                .default_value,
            "1.6"
        );
        assert_eq!(
            reg.find("kb_graph_wedge_neighbor_growth_fraction")
                .unwrap()
                .default_value,
            "0.35"
        );
        assert_eq!(
            reg.find("kb_graph_wedge_gap_radians")
                .unwrap()
                .default_value,
            "0.0",
            "flush by default — separation is rounding-only, matching the reference design"
        );
    }

    #[test]
    fn new_options_aliases() {
        let reg = OptionRegistry::new();
        assert_eq!(reg.find("scroll-speed").unwrap().name, "scroll_speed");
        assert_eq!(
            reg.find("heading-scale-h1").unwrap().name,
            "heading_scale_h1"
        );
    }

    #[test]
    fn no_duplicate_canonical_option_names() {
        // CLAUDE.md #7: the OptionRegistry is the single source of truth for
        // user-visible config. A duplicate canonical name means `find()` silently
        // shadows one definition (last-write-wins on `:set-save` persistence).
        let reg = OptionRegistry::new();
        let mut seen = std::collections::HashSet::new();
        for opt in reg.list() {
            assert!(
                seen.insert(opt.name.as_ref()),
                "duplicate canonical option name: {}",
                opt.name
            );
        }
    }

    #[test]
    fn snake_case_options_expose_kebab_case_alias() {
        // Invariant guard: every snake_case canonical name (`collab_x`, `foo_bar`)
        // must also resolve under its kebab-case spelling (`collab-x`, `foo-bar`),
        // because Scheme's `(set-option! …)` and the `:set` command accept the
        // hyphenated form. A new `opt!` that forgets the alias regresses the
        // config surface uniformly across the editor; this catches it at compile-
        // adjacent test time rather than in a live session. (Verifies the whole
        // registry, with the security/connect-critical `collab_*` keys as the
        // motivating case — see B2 in the collab test-gap plan.)
        let reg = OptionRegistry::new();
        for opt in reg.list() {
            if !opt.name.contains('_') {
                continue;
            }
            let kebab = opt.name.replace('_', "-");
            let found = reg.find(&kebab);
            assert!(
                found.is_some(),
                "option `{}` has no kebab-case alias `{}`",
                opt.name,
                kebab
            );
            assert_eq!(
                found.unwrap().name,
                opt.name,
                "kebab alias `{}` resolves to `{}`, not its own canonical `{}`",
                kebab,
                found.unwrap().name,
                opt.name
            );
        }
    }

    #[test]
    fn every_collab_option_has_kebab_alias_and_config_key() {
        // Connect-critical + security-relevant collab keys specifically: each must
        // carry both its kebab alias (Scheme/`:set` access) and a `config_key`
        // (so `:set-save` persists it to init.scm). Without the config_key a
        // collab setting can be set live but silently fails to survive a restart.
        let reg = OptionRegistry::new();
        let collab: Vec<_> = reg
            .list()
            .iter()
            .filter(|o| o.name.starts_with("collab_"))
            .collect();
        assert!(
            collab.len() >= 10,
            "expected the full collab option set, found {}",
            collab.len()
        );
        for opt in collab {
            let kebab = opt.name.replace('_', "-");
            assert_eq!(
                reg.find(&kebab).map(|o| o.name.as_ref()),
                Some(opt.name.as_ref()),
                "collab option `{}` missing kebab alias `{}`",
                opt.name,
                kebab
            );
            assert!(
                opt.config_key.is_some(),
                "collab option `{}` has no config_key (not :set-save persistable)",
                opt.name
            );
        }
    }
}
