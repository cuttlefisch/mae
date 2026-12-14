//! The "Asking MAE" section of the MCP `initialize.instructions`
//! (docs/research/126-agent-tool-usage-study.md, R7).
//!
//! Agents answered KB-shaped questions with the shell even where MAE had a
//! better tool, and no instruction said which questions MAE answers or which
//! it cannot. This section says both. It is generated from [`ASKING_MAE`], one
//! table, so a test can hold every tool it names to two properties: the tool
//! exists, and a fresh client that defers tools is given it by default
//! (`tools::advertised_surface_tests`). Prose naming a tool cannot be checked;
//! a table can.

/// One question an agent asks, and the tool that answers it.
pub struct AskingMaeRow {
    /// The question, as the agent would put it.
    pub question: &'static str,
    /// The tool that answers it. Must exist and be Core tier.
    pub tool: &'static str,
    /// Arguments worth naming, or "" when the tool's own schema is enough.
    pub hint: &'static str,
}

/// Which question goes to which tool. Order is the order an agent reads.
pub const ASKING_MAE: &[AskingMaeRow] = &[
    AskingMaeRow {
        question: "find a node",
        tool: "kb_search",
        hint: "",
    },
    AskingMaeRow {
        question: "every exact or regex mention, with line and context",
        tool: "kb_search",
        hint: "mode=exact|regex",
    },
    AskingMaeRow {
        question: "a node by id, with its source file",
        tool: "kb_get",
        hint: "",
    },
    AskingMaeRow {
        question: "who links here",
        tool: "kb_links_to",
        hint: "",
    },
    AskingMaeRow {
        question: "what it links to",
        tool: "kb_links_from",
        hint: "",
    },
    AskingMaeRow {
        question: "list node ids",
        tool: "kb_list",
        hint: "prefix",
    },
    AskingMaeRow {
        question: "filter by todo state, tag or priority",
        tool: "kb_agenda",
        hint: "",
    },
    AskingMaeRow {
        question: "set one property",
        tool: "kb_set_property",
        hint: "",
    },
    AskingMaeRow {
        question: "is MAE current with the files on disk",
        tool: "kb_sync_status",
        hint: "",
    },
    AskingMaeRow {
        question: "a file's lines",
        tool: "file_read",
        hint: "offset, limit",
    },
];

/// What MAE cannot see, so the shell is the right tool. Not generated from a
/// table of tools because it names none.
const SHELL_IS_RIGHT: &str = "MAE cannot see git worktrees, git revisions, unregistered \
     directories, non-org data (JSON, CSV) or daemon administration; use the shell for those. \
     For an org tree by path or at a git revision, see `mae org --help`.";

/// The longest the section may be, in characters. The instructions are read
/// by every session before its first call, and each line of them competes with
/// the guidance KB the operator chose for the same budget.
pub const ASKING_MAE_MAX_CHARS: usize = 1_200;

/// The section, ready to append to the instructions.
pub fn asking_mae_section() -> String {
    let mut s = String::from(
        "\n\nAsking MAE: questions about the registered KBs go to MAE, which answers from \
         the parsed nodes and links rather than the raw text.\n",
    );
    for row in ASKING_MAE {
        s.push_str("- ");
        s.push_str(row.question);
        s.push_str(": ");
        s.push_str(row.tool);
        if !row.hint.is_empty() {
            s.push(' ');
            s.push_str(row.hint);
        }
        s.push('\n');
    }
    s.push_str(SHELL_IS_RIGHT);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_fits_its_budget_and_says_what_mae_cannot_see() {
        let s = asking_mae_section();
        assert!(
            s.chars().count() <= ASKING_MAE_MAX_CHARS,
            "{} chars:\n{s}",
            s.chars().count()
        );
        for needed in ["git worktrees", "git revisions", "JSON", "mae org --help"] {
            assert!(s.contains(needed), "missing `{needed}`:\n{s}");
        }
    }
}
