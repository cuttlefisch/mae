use super::decision::{Decision, DenyReason, HardCeiling};
use crate::types::*;

/// Tool tiers for payload optimization — only core tools are sent by default.
///
/// **The size of the Core tier is measured, not asserted here.** This comment
/// read "~15 tools" while the real figure was **67** — a hand-maintained number
/// in prose, drifted more than fourfold, in exactly the way CLAUDE.md records
/// that a moving number cannot survive in prose. The figure and its ratchet live
/// in `advertised_surface_tests.rs`, next to the code that measures them.
///
/// Do not restore a count here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolTier {
    /// Always sent. Intended to be the small set essential for basic editing
    /// workflows — see the ratchet in `advertised_surface_tests.rs` for what it
    /// actually is, and for why the gap to the published degradation threshold
    /// is recorded rather than closed by judgement.
    Core,
    /// Sent on request via `request_tools` meta-tool.
    Extended,
}

/// Tool categories for the `request_tools` meta-tool.
///
/// A category answers "what subject is this tool about?" — **not** "how much
/// damage can it do?" That second question is `PermissionTier`'s, and the two
/// axes are independent and both enforced (ADR-085, ADR-056). Do not encode
/// risk here, and do not assume a category grant bounds blast radius.
///
/// The one property a category must have is that it does not *span* blast
/// radii, so that restricting by subject is not silently a lie about risk.
/// [`ToolCategory::is_read_flavoured`] plus the registry-wide invariant test in
/// this module's tests enforce that mechanically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolCategory {
    Lsp,
    Dap,
    Knowledge,
    /// Tools that execute code, run arbitrary queries, or touch the network/
    /// filesystem beyond ordinary editing as their *purpose*, split out of
    /// `Knowledge` by ADR-085. `babel_execute` runs org source blocks in twelve
    /// languages and `babel_tangle` writes them to arbitrary paths; `org_export`
    /// can shell out (mermaid rendering); `kb_register`/`kb_reimport` do
    /// filesystem discovery/rebuild of a KB instance; `kb_raw_query` runs
    /// arbitrary Datalog; `kb_enrich` and `kb_export_subgraph_html` make real
    /// network calls (embedding provider / `npx`). All are genuinely
    /// knowledge-work operations, which is exactly why classifying by subject
    /// alone put them inside a category an operator reads as "only my notes".
    Execution,
    ShellMgmt,
    Commands,
    Git,
    Web,
    Ai,
    Visual,
    Debug,
    Mcp,
}

impl ToolCategory {
    /// Every category, so registry-wide invariants can iterate rather than
    /// depend on someone remembering to extend a hand-written list.
    pub const ALL: &'static [ToolCategory] = &[
        ToolCategory::Lsp,
        ToolCategory::Dap,
        ToolCategory::Knowledge,
        ToolCategory::Execution,
        ToolCategory::ShellMgmt,
        ToolCategory::Commands,
        ToolCategory::Git,
        ToolCategory::Web,
        ToolCategory::Ai,
        ToolCategory::Visual,
        ToolCategory::Debug,
        ToolCategory::Mcp,
    ];

    /// Does this category's *name* invite an operator to read it as
    /// non-destructive?
    ///
    /// Read-flavoured categories may not contain tools above `Write` tier — the
    /// ADR-085 invariant. This is a judgement, deliberately written down as code
    /// and asserted by a test rather than left implicit in a taxonomy nobody
    /// re-reads. When adding a category, decide this explicitly: the honest
    /// answer is "would someone allowlisting only this category be surprised to
    /// get shell access?"
    pub fn is_read_flavoured(self) -> bool {
        match self {
            // Query/inspect surfaces. Their names promise looking, not doing.
            ToolCategory::Lsp | ToolCategory::Knowledge | ToolCategory::Debug => true,
            // Names that already say they act, or that span subsystems whose
            // whole point is mutation. `Web` sits here, not above: its only
            // current member, `web_fetch`, is a real network fetch (Shell
            // tier) -- "web" does not promise looking any more than "git"
            // does, and treating it as read-flavoured was the same
            // subject-vs-blast-radius conflation ADR-085 fixes for `babel_`.
            ToolCategory::Execution
            | ToolCategory::Dap
            | ToolCategory::ShellMgmt
            | ToolCategory::Commands
            | ToolCategory::Git
            | ToolCategory::Web
            | ToolCategory::Ai
            | ToolCategory::Visual
            | ToolCategory::Mcp => false,
        }
    }
}

/// Classify a tool into Core or Extended tier.
pub fn classify_tool_tier(name: &str) -> ToolTier {
    match name {
        // Core tools — always sent
        "buffer_read"
        | "buffer_write"
        | "cursor_info"
        | "open_file"
        | "switch_buffer"
        | "create_file"
        | "close_buffer"
        | "list_buffers"
        | "editor_state"
        | "project_search"
        | "project_files"
        | "project_info"
        | "shell_exec"
        | "get_option"
        | "set_option"
        | "help_open"
        | "file_read"
        | "self_test_suite"
        | "introspect"
        | "perf_stats"
        | "window_layout"
        | "ai_permissions"
        | "input_lock"
        | "git_status"
        | "git_diff"
        | "git_log"
        | "org_cycle"
        | "org_todo_cycle"
        | "org_open_link"
        | "babel_execute"
        | "babel_tangle"
        | "org_export"
        | "kb_instances"
        | "kb_register"
        | "kb_unregister"
        | "kb_reimport"
        | "kb_search_context"
        | "kb_shortest_path"
        | "kb_neighborhood"
        | "kb_add_link"
        | "kb_raw_query"
        | "command_list"
        | "editor_save_state"
        | "editor_restore_state"
        | "github_pr_status"
        | "ask_user"
        | "rename_file"
        | "create_plan"
        | "update_plan"
        | "save_memory"
        | "debug_state"
        | "read_messages"
        | "syntax_tree"
        | "switch_project"
        | "audit_configuration"
        | "list_modules"
        | "format_buffer"
        | "run_build"
        | "run_test"
        | "spell_check"
        | "lookup_online"
        | "next_error"
        | "search_tools"
        | "keymap_query"
        // Named by the MCP instructions (guidance links, saving after
        // buffer_write), so they must be callable without a request_tools
        // round trip: `crates/mae/src/main.rs` pins this. kb_get and kb_search
        // were the two most-called tools in client logs (2026-10-31: 135 and
        // 78 of 842 calls) while Extended; perf_benchmark, ai_save, ai_load and
        // toggle_file_tree (0 calls) moved to Extended to hold the
        // advertised-list ratchet.
        | "kb_get"
        | "kb_search"
        | "execute_command"
        | "request_tools" => ToolTier::Core,
        // Everything else is extended
        _ => ToolTier::Extended,
    }
}

/// Classify a tool into its category for request_tools.
pub fn classify_tool_category(name: &str) -> Option<ToolCategory> {
    if name.starts_with("mcp_") || name.starts_with("collab_") {
        return Some(ToolCategory::Mcp);
    }
    // Decision #6 relocations. These are the `kb_` tools that grant, revoke,
    // or relax another principal's access to a knowledge base — raised to
    // `Privileged` because an authorization change is not an edit. That raise
    // makes them illegal members of `Knowledge`, which `is_read_flavoured`
    // declares read-flavoured and the invariant test below caps at `Write`:
    // an operator who allowlists "knowledge" for a note-taking agent must not
    // thereby hand it the ability to add a member to a shared KB.
    //
    // Relocated to `Mcp` (the peer-collaboration/external category) rather
    // than `Execution`, because that is what they are *about* — `collab_share`,
    // the buffer-level sibling of `kb_share`, already lives there via the
    // `collab_` prefix. Named explicitly rather than splitting the `kb_`
    // prefix wholesale, following ADR-085's own precedent for the
    // `kb_raw_query`/`kb_enrich` outliers a few branches down. The read-only
    // `kb_sharing_status` deliberately stays in `Knowledge`: it is
    // introspection, the invariant does not touch it, and moving it would take
    // "who are the members?" away from knowledge-scoped sessions for no
    // security gain.
    if super::authorization::is_authorization_change(name) {
        return Some(ToolCategory::Mcp);
    }
    if name.starts_with("lsp_") || name == "syntax_tree" {
        Some(ToolCategory::Lsp)
    } else if name.starts_with("dap_") || name == "debug_state" {
        Some(ToolCategory::Dap)
    } else if name.starts_with("babel_")
        || matches!(
            name,
            "org_export"
                | "kb_enrich"
                | "kb_register"
                | "kb_reimport"
                | "kb_raw_query"
                | "kb_export_subgraph_html"
        )
    {
        // ADR-085: subject-matter prefix rules (`babel_`, `kb_`, `org_`) put
        // these tools in Knowledge, but each is Shell/Privileged tier --
        // genuine code execution, arbitrary Datalog, filesystem
        // registration/reimport, or a shell-out to `npx` for mermaid
        // rendering. Knowledge is read-flavoured (`is_read_flavoured`), so
        // leaving them there would let `mcp_tool_category_allowlist =
        // "knowledge"` reach them -- the exact defect this ADR fixes for
        // `babel_*`. The `babel_` prefix moves wholesale (D5: every
        // babel_ tool is Shell-tier). The handful of `kb_`/`org_` outliers
        // are named explicitly rather than splitting those prefixes
        // wholesale, because the overwhelming majority of `kb_`/`org_`
        // tools are genuinely ReadOnly/Write -- this mirrors the existing
        // `shell_exec`/`ai_permissions` exact-name carve-outs a few
        // branches down, not a departure from the mechanical-prefix
        // design. The registry-wide invariant test below (`is_read_flavoured`
        // + tier <= Write) is what actually enforces this, not this comment.
        Some(ToolCategory::Execution)
    } else if name.starts_with("kb_") || name == "help_open" || name.starts_with("org_") {
        Some(ToolCategory::Knowledge)
    } else if name.starts_with("shell_") && name != "shell_exec" {
        Some(ToolCategory::ShellMgmt)
    } else if name.starts_with("command_") {
        Some(ToolCategory::Commands)
    } else if name.starts_with("git_") || name.starts_with("github_") {
        Some(ToolCategory::Git)
    } else if name.starts_with("web_") {
        Some(ToolCategory::Web)
    } else if name.starts_with("ai_") && name != "ai_permissions" {
        // ai_set_mode, ai_set_profile, ai_set_budget, ai_save, ai_load
        Some(ToolCategory::Ai)
    } else if name.starts_with("visual_buffer_") {
        Some(ToolCategory::Visual)
    } else if matches!(
        name,
        "delegate"
            | "save_memory"
            | "create_plan"
            | "update_plan"
            | "ask_user"
            | "log_activity"
            | "read_transcript"
            | "propose_changes"
    ) {
        Some(ToolCategory::Ai)
    } else if matches!(
        name,
        "theme_inspect" | "mouse_event" | "render_inspect" | "event_recording" | "trigger_hook"
    ) {
        Some(ToolCategory::Debug)
    } else {
        None
    }
}

/// Parse category names from a comma-separated string.
pub fn parse_categories(input: &str) -> Vec<ToolCategory> {
    input
        .split(',')
        .filter_map(|s| match s.trim().to_ascii_lowercase().as_str() {
            "lsp" => Some(ToolCategory::Lsp),
            "dap" => Some(ToolCategory::Dap),
            "knowledge" | "kb" => Some(ToolCategory::Knowledge),
            "execution" | "exec" => Some(ToolCategory::Execution),
            "shell" | "shell_mgmt" => Some(ToolCategory::ShellMgmt),
            "commands" | "command" => Some(ToolCategory::Commands),
            "git" | "github" => Some(ToolCategory::Git),
            "web" => Some(ToolCategory::Web),
            "ai" | "agent" => Some(ToolCategory::Ai),
            "visual" | "canvas" => Some(ToolCategory::Visual),
            "debug" | "profiling" => Some(ToolCategory::Debug),
            "mcp" | "external" => Some(ToolCategory::Mcp),
            _ => None,
        })
        .collect()
}

/// Build the `request_tools` meta-tool definition.
pub fn request_tools_definition() -> ToolDefinition {
    super::tool_def::ToolDefBuilder::new(
        "request_tools",
        "Add tools to your tool list by name and/or category; give at least one of `tools` or `categories`, each a comma-separated STRING (e.g. {\"tools\": \"kb_update,kb_delete\"}). Use search_tools first to find names. Categories: lsp, dap, knowledge, execution, shell, commands, git, web, ai, visual, debug, mcp. The `commands` category is every editor command (hundreds of tools); prefer naming tools, or execute_command.",
    )
    .prop(
        "categories",
        "string",
        "Comma-separated categories: lsp, dap, knowledge, execution, shell, commands, git, web, ai, visual, debug, mcp",
    )
    .prop("tools", "string", "Comma-separated tool names to add (e.g. from search_tools results)")
    .permission(PermissionTier::ReadOnly)
    .build()
}

/// The tier of the hand-authored tool that mirrors this command, if any.
///
/// `kb-raw-query` <-> `kb_raw_query`, `git-push` <-> `git_push`. Built once and
/// cached: `ai_specific_tools` allocates the whole tool table.
fn mirrored_tool_tier(command: &str) -> Option<PermissionTier> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<String, PermissionTier>> = OnceLock::new();
    MAP.get_or_init(|| {
        super::ai_specific_tools(&mae_core::OptionRegistry::new())
            .into_iter()
            .filter_map(|t| Some((t.name.replace('_', "-"), t.permission?)))
            .collect()
    })
    .get(command)
    .copied()
}

/// Classify a command's permission tier based on its name.
///
/// **A command may never be a weaker route than the tool that mirrors it.**
/// Most commands reach the agent three ways -- the hand-authored MCP tool, the
/// generated `command_<name>` mirror, and `execute_command` -- and the last two
/// both take their tier from here. So raising a *tool* did nothing on its own,
/// and that has been the defect three times:
///
/// * `kb_share` raised to Privileged, its command left at Write. Fixed by the
///   `is_authorization_change` arm below.
/// * `kb_raw_query` raised to Privileged by ADR-085 (arbitrary Datalog reaches
///   every relation, bypassing every per-tool result filter), its command left at
///   Write.
/// * `git_push`/`git_pull` are Shell tools -- `dispatch_builtin` runs
///   `self.git_push()` directly, so a Write-tier agent could push to a remote.
///
/// Three instances of one shape is a mechanism problem, so the rule is
/// **inverted**, the same way [`ORDINARY_AI_OPTIONS`] inverts the option rule:
/// a command inherits its mirroring tool's tier automatically, and the match
/// below can only ever raise it further. Nobody has to remember to add a name.
/// `command_mirror_tier_parity` asserts the property holds.
///
/// Raising is always the safe direction -- it restricts the agent, never the
/// human, since keybindings and `:` lines do not consult this.
pub fn classify_command_permission(name: &str) -> PermissionTier {
    let floor = mirrored_tool_tier(name).unwrap_or(PermissionTier::ReadOnly);
    classify_command_permission_by_name(name).max(floor)
}

fn classify_command_permission_by_name(name: &str) -> PermissionTier {
    match name {
        // Movement and read-only state changes
        n if n.starts_with("move-") => PermissionTier::ReadOnly,
        "enter-normal-mode"
        | "enter-insert-mode"
        | "enter-command-mode"
        | "enter-insert-mode-after"
        | "enter-insert-mode-eol" => PermissionTier::ReadOnly,

        // Editing commands
        n if n.starts_with("delete-") || n.starts_with("open-line-") => PermissionTier::Write,
        "undo" | "redo" => PermissionTier::Write,
        "save" | "save-and-quit" => PermissionTier::Write,

        // @ai-caution: [permission] Effects that are shell execution. Each has
        // a hand-authored twin already at `Shell`; without these arms they hit
        // `_ => Write` and become a weaker route to it. Generated mirrors are
        // not read-flavoured, so ADR-085's registry-wide audit skips them —
        // `mirror_tier_parity_tests` holds this list to account instead.
        "terminal" | "terminal-here" => PermissionTier::Shell,
        "send-to-shell" | "send-region-to-shell" => PermissionTier::Shell,
        "babel-execute" | "babel-execute-all" | "babel-tangle" => PermissionTier::Shell,
        "kb-register" | "kb-reimport" => PermissionTier::Shell,
        // Re-arms ingest over a store (#825): with `confirm` it is the same
        // effect as `kb-reimport`, so it cannot sit at a weaker tier than it.
        // The Scheme primitive is already Shell.
        "kb-attach" => PermissionTier::Shell,
        n if n.starts_with("org-export") => PermissionTier::Shell,

        // Dangerous operations
        "quit" | "force-quit" => PermissionTier::Privileged,

        // Authorization changes (decision #6). Placed AFTER the explicit arms
        // above so the list stays the single source of truth for this one
        // question and does not quietly reclassify anything else. Without
        // this, `command_kb_share` — generated from the registry and landing
        // on the `_ => Write` default below — is a Write-tier path to the
        // exact effect `kb_share` was raised to Privileged to gate, and it
        // needs no arguments: it shares the *active* KB.
        n if super::authorization::is_authorization_change(n) => PermissionTier::Privileged,

        // Same reasoning one door over: arbitrary Datalog reaches every relation
        // in the store, which is why ADR-085 raised the `kb_raw_query` TOOL to
        // Privileged. Its generated `command_kb_raw_query` mirror inherited
        // `_ => Write` below and was a weaker route to the identical effect.
        n if super::authorization::is_raw_datalog_op(n) => PermissionTier::Privileged,

        // Default to Write for unknown commands
        _ => PermissionTier::Write,
    }
}

/// Mechanically derive MCP tool-annotation hints from a tool's
/// `PermissionTier` (ADR-050 D2). Returns `(read_only_hint, destructive_hint,
/// idempotent_hint)`. This is the single source of truth for the mapping --
/// never hand-author a tool's annotations elsewhere, since doing so per tool
/// across 700+ registered tools would be an unauditable drift risk (a false
/// `read_only_hint: true` on a mutating tool would make external clients
/// like VS Code's Copilot skip their own confirmation dialog on a real
/// write). `ReadOnly` tools are read-only and idempotent by construction;
/// `Write` tools mutate but are ordinary, reversible editing operations;
/// `Shell`/`Privileged` tools can perform effects MAE cannot reason about or
/// undo (arbitrary shell commands, host filesystem/network access), so both
/// are flagged destructive.
pub fn annotations_for_tier(tier: PermissionTier) -> (bool, bool, bool) {
    match tier {
        PermissionTier::ReadOnly => (true, false, true),
        PermissionTier::Write => (false, false, false),
        PermissionTier::Shell => (false, true, false),
        PermissionTier::Privileged => (false, true, false),
    }
}

/// The MCP `openWorldHint` for a tool: `Some(true)` if it reaches entities
/// *outside* MAE and the user's own machine (the open internet, an arbitrary
/// shell, a remote service); `Some(false)` if it provably touches only local,
/// in-process or local-process state (LSP servers, DAP adapters, the debugger);
/// `None` otherwise, leaving the client on the MCP spec's own default (`true`,
/// i.e. assume open world) rather than asserting a closed world we are not
/// certain of.
///
/// Single source of truth, like [`annotations_for_tier`] — the mapping lives
/// here and `open_world_hint_*` tests pin it, never hand-authored per tool.
/// The bias is deliberately toward `true`/absent: a wrong `false` would tell a
/// client (e.g. VS Code's Copilot) that a network/shell tool is safe to run
/// unattended, the same failure mode a wrong `read_only_hint: true` has. Tier
/// cannot express this (a `Privileged` tool may be purely local; a `Shell` tool
/// reaches the world), so it is classified by name/category here.
pub fn tool_open_world_hint(name: &str) -> Option<bool> {
    // Explicit open-world set + families. `classify_tool_category` returns
    // `None` for `shell_exec`, so the shell family is matched by name, not
    // category.
    let open_world = matches!(
        name,
        "web_fetch"
            | "lookup_online"
            | "github_pr_status"
            | "kb_enrich"
            | "kb_export_subgraph_html"
    ) || name.starts_with("shell_")
        || name.starts_with("org_export")
        || classify_tool_category(name) == Some(ToolCategory::Web);
    if open_world {
        return Some(true);
    }
    // Provably local: a language server, a debug adapter and the debugger are
    // local processes, not external internet entities.
    match classify_tool_category(name) {
        Some(ToolCategory::Lsp | ToolCategory::Dap | ToolCategory::Debug) => Some(false),
        _ => None,
    }
}

/// Policy for auto-approving or prompting for tool calls.
///
/// ADR-090: the check ([`PermissionPolicy::decide`]) is three-state. There is
/// deliberately no `is_allowed(...) -> bool` any more — a bool cannot
/// distinguish "not auto-approved" from "forbidden", and collapsing them is
/// what forced the shipped default to be permissive.
#[derive(Debug, Clone)]
pub struct PermissionPolicy {
    /// Maximum tier that is auto-approved without user confirmation.
    /// **Above** this tier the answer is [`Decision::Ask`], not a denial.
    pub auto_approve_up_to: PermissionTier,
    /// ADR-090 D2: a ceiling that forbids rather than prompts. `None` means
    /// the only limit is `auto_approve_up_to`, so everything above it is
    /// askable. `Some(..)` is set by a session that declared its own ceiling
    /// (ADR-051) or by a declaration that failed to parse (ADR-084 D4) —
    /// neither of which a prompt may undo.
    pub hard_ceiling: Option<HardCeiling>,
    /// ADR-056: categories this session/instance is restricted to. `None`
    /// (default, backward compatible) = unrestricted. `Some(set)` = only
    /// tools whose `classify_tool_category` is in `set` may be dispatched.
    /// A tool with NO classified category (`classify_tool_category` returns
    /// `None` — notably `execute_command`, `shell_exec`) is DENIED when a
    /// restriction is active: fail-closed, not fail-open, since an
    /// uncategorized tool is exactly the case where the taxonomy hasn't made
    /// a judgment yet and this is a trust boundary. Orthogonal to
    /// `auto_approve_up_to` — tier answers "how mutating," category answers
    /// "which subsystem"; both gates must pass.
    pub allowed_categories: Option<std::collections::HashSet<ToolCategory>>,
    /// ADR-084 D7: when present, the auto-approval line follows this shared cell
    /// instead of `auto_approve_up_to`, so `:set ai-tier` takes effect without a
    /// relaunch — including inside the already-spawned `AgentSession`, which
    /// holds a clone of this policy.
    ///
    /// `None` means "fixed policy": used by one-time approvals, and by every
    /// construction that must not move under the caller (see
    /// [`PermissionPolicy::with_one_time_approval`]).
    pub live: Option<mae_core::LiveTier>,
}

impl Default for PermissionPolicy {
    fn default() -> Self {
        // ADR-090 D5: reads are auto-approved; writes and shell are *asked*,
        // not denied. This is the Devin Local posture ("read-only operations
        // are auto-approved while writes and shell commands require your
        // explicit approval"), and it is only affordable because `decide`
        // returns `Ask` rather than a denial above this line. Raising it back
        // to `Shell` re-creates the fail-open default ADR-084 D4 identified;
        // don't, without reading ADR-090's "Alternatives considered".
        PermissionPolicy {
            auto_approve_up_to: PermissionTier::ReadOnly,
            hard_ceiling: None,
            allowed_categories: None,
            live: None,
        }
    }
}

impl PermissionPolicy {
    /// **The** permission decision (ADR-090 D1, ADR-084 D1's PDP). Every
    /// enforcement point calls this; none re-derives it.
    ///
    /// Evaluation order is deny-first, matching the near-universal prior art
    /// (Claude Code's deny → ask → allow, Windsurf/Devin's Deny > Ask >
    /// Allow): a category restriction and a hard ceiling are checked before
    /// the auto-approval ceiling, so neither can be softened into an `Ask`.
    pub fn decide(&self, tool_name: &str, tier: PermissionTier) -> Decision {
        if !self.is_category_allowed(tool_name) {
            return Decision::Deny(DenyReason::Category);
        }
        self.decide_tier(tier)
    }

    /// The tier half of [`PermissionPolicy::decide`], for enforcement points
    /// that have a tier but no tool name (the Scheme VM's ambient tier, the
    /// `execute_command` Scheme bridge's blanket `Write` bar).
    /// The auto-approval line actually in force: the live cell when one is
    /// attached, otherwise the fixed `auto_approve_up_to`.
    ///
    /// @ai-caution: [permission] Every read of the auto-approval line must go
    /// through here. Reading `auto_approve_up_to` directly re-creates the bug
    /// this replaced — a policy that reports one tier and enforces another.
    pub fn effective_auto_approve(&self) -> PermissionTier {
        match &self.live {
            Some(cell) => cell.get(),
            None => self.auto_approve_up_to,
        }
    }

    pub fn decide_tier(&self, tier: PermissionTier) -> Decision {
        if let Some(hc) = self.hard_ceiling {
            if tier > hc.tier {
                return Decision::Deny(DenyReason::HardCeiling(hc));
            }
        }
        if tier <= self.effective_auto_approve() {
            Decision::Allow
        } else {
            Decision::Ask
        }
    }

    /// The tier at which evaluated Scheme should run under this policy
    /// (ADR-084 D2/D7). The ambient tier is set *before* guest code starts and
    /// there is no way to prompt mid-evaluation, so it is the highest tier
    /// this policy answers `Allow` for — anything askable is not ambiently
    /// granted.
    ///
    /// @ai-caution: [permission] This must stay the `Allow` line, not the hard
    /// ceiling. Raising it to the hard ceiling would ambiently grant every
    /// tier a human would otherwise have been asked about, which is exactly
    /// the silent `Ask`-as-`Allow` promotion ADR-090 D3 forbids.
    pub fn ambient_scheme_tier(&self) -> PermissionTier {
        match self.hard_ceiling {
            Some(hc) => self.effective_auto_approve().min(hc.tier),
            None => self.effective_auto_approve(),
        }
    }

    /// A copy of this policy in which a human has approved **one specific
    /// call** at `tier`, after being shown it (ADR-090 D3).
    ///
    /// @ai-caution: [security] This raises the auto-approval ceiling *only*.
    /// The hard ceiling and the category allowlist are carried through
    /// untouched, so an approval can never convert a `Deny` into an `Allow` —
    /// asserted by `approval_can_never_promote_a_deny`. Do not "simplify" this
    /// into setting `auto_approve_up_to = Privileged` and clearing the rest.
    /// @ai-caution: [permission] The result is a FIXED policy — `live` is
    /// dropped deliberately. A human approved one specific call after being
    /// shown it; that decision must not keep following a setting that can change
    /// underneath it, in either direction. Re-attaching `live` here would make
    /// an approval either evaporate or silently widen on the next `:set`.
    pub fn with_one_time_approval(&self, tier: PermissionTier) -> Self {
        PermissionPolicy {
            auto_approve_up_to: self.effective_auto_approve().max(tier),
            live: None,
            ..self.clone()
        }
    }

    /// Tighten this policy with a hard ceiling (ADR-051/ADR-084 D4). Only ever
    /// lowers: a declared ceiling above an existing one is ignored, and the
    /// auto-approval ceiling is clamped along with it so a hard ceiling below
    /// it does not leave a nonsensical `Allow` band above the `Deny` line.
    pub fn with_hard_ceiling(&self, ceiling: HardCeiling) -> Self {
        let tier = match self.hard_ceiling {
            Some(existing) => existing.tier.min(ceiling.tier),
            None => ceiling.tier,
        };
        let source = match self.hard_ceiling {
            Some(existing) if existing.tier <= ceiling.tier => existing.source,
            _ => ceiling.source,
        };
        PermissionPolicy {
            auto_approve_up_to: self.effective_auto_approve().min(tier),
            hard_ceiling: Some(HardCeiling { tier, source }),
            ..self.clone()
        }
    }

    /// Check if `tool_name` is allowed under this policy's category
    /// restriction (ADR-056). Always `true` when unrestricted.
    pub fn is_category_allowed(&self, tool_name: &str) -> bool {
        match &self.allowed_categories {
            None => true,
            // request_tools/search_tools are pure discovery (return JSON,
            // invoke nothing) -- exempt so a restricted session can still
            // see what it's missing. Escalation is still blocked: calling
            // the *discovered* tool re-enters this same check.
            Some(_) if matches!(tool_name, "request_tools" | "search_tools") => true,
            Some(set) => classify_tool_category(tool_name)
                .map(|c| set.contains(&c))
                .unwrap_or(false),
        }
    }
}
