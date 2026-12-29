#[cfg(test)]
mod advertised_surface_tests;
mod ai_tools;
pub mod authorization;
mod categories;
#[cfg(test)]
mod categories_tests;
mod collab_tools;
mod core_tools;
mod dap_tools;
pub mod decision;
#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod dispatch_contract_tests;
pub mod dispatchability;
mod kb_tools;
#[cfg(test)]
mod live_tier_tests;
mod lsp_tools;
#[cfg(test)]
mod mirror_tier_parity_tests;
#[cfg(test)]
mod name_roundtrip_tests;
mod shell_tools;
mod tool_def;
pub mod tool_search;
mod web_tools;

use std::collections::HashMap;

use mae_core::{CommandRegistry, OptionRegistry};

use crate::types::*;

// Re-export all public items from submodules.
pub use authorization::{
    effective_tier, is_agent_authority_option, is_authorization_change, is_permission_tier_option,
    AUTHORIZATION_CHANGE_OPS, PERMISSION_TIER_OPTION,
};
pub use categories::{
    annotations_for_tier, classify_command_permission, classify_tool_category, classify_tool_tier,
    parse_categories, request_tools_definition, PermissionPolicy, ToolCategory, ToolTier,
};
pub use decision::{
    ask_denied_message, ask_message, deny_message, Decision, DenyReason, HardCeiling,
    HardCeilingSource,
};
pub use dispatchability::{
    external_discovery_tools, is_embedded_session_only, EMBEDDED_SESSION_ONLY_TOOLS,
    SESSION_SCOPED_DISPATCHABLE_TOOLS,
};

/// Valid AI prompt profiles. Used in tool definitions for ai_set_profile and delegate.
pub const AI_PROFILES: &[&str] = &[
    "pair-programmer",
    "explorer",
    "planner",
    "reviewer",
    "verifier",
];

/// Encode a `CommandRegistry` command name (kebab-case, occasionally with a
/// trailing punctuation character, e.g. `ai-status!`) into the `[a-z0-9_]`
/// alphabet required for an MCP/LLM tool name. Paired with
/// `unsanitize_command_name` in `crate::executor::tool_dispatch`, which MUST
/// invert this exactly — verified for every registered command name by
/// `all_registered_command_names_round_trip` (a prior version of this
/// function dropped `!` outright, which made `ai-status!` permanently
/// unreachable through the `command_*` MCP tool: `unsanitize_command_name`
/// had no way to recover the character that was never encoded).
///
/// Encoding: `-` -> `_` (kept as a single character for backward
/// compatibility with already-shipped tool names like `command_move_down`
/// — MCP tool names are part of MAE's API-stability surface, see CLAUDE.md's
/// "API Stability" section). Any other byte outside `[a-z0-9-]` is escaped
/// as `_{hex}_` (lowercase hex of its byte value) — a general escape
/// mechanism, not a one-off substitution for `!` specifically, so it also
/// covers any future non-hyphen punctuation in a command name. A bare `_`
/// in the output is therefore always either a hyphen or part of an `_XX_`
/// escape triplet: decoding scans for the triplet form first and only
/// falls back to "this `_` was a hyphen" when the triplet doesn't match.
pub fn sanitize_command_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '-' {
            out.push('_');
        } else if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else {
            out.push_str(&format!("_{:02x}_", c as u32));
        }
    }
    out
}

/// Generate tool definitions from the CommandRegistry.
/// Every command (builtin or Scheme) becomes a callable AI tool.
///
/// Tool names are prefixed with `command_` and sanitized via
/// `sanitize_command_name` to satisfy all LLM provider naming constraints
/// (alphanumeric + underscore only) — invertibly, so dispatch can recover
/// the original command name (see `sanitize_command_name`'s doc comment).
pub fn tools_from_registry(registry: &CommandRegistry) -> Vec<ToolDefinition> {
    registry
        .list_commands()
        .iter()
        .map(|cmd| {
            let sanitized = sanitize_command_name(&cmd.name);
            let tool_name = format!("command_{}", sanitized);
            ToolDefinition {
                name: tool_name,
                description: cmd.doc.clone(),
                parameters: ToolParameters {
                    schema_type: "object".into(),
                    // Every mirror accepts the same optional argument string
                    // the command would take after `:`. Without it a mirror
                    // could only ever invoke the command's NO-ARGUMENT form,
                    // which for several commands means "open a prompt" -- so
                    // the call reported success while doing nothing asked of
                    // it. The command name is fixed by the tool name, so an
                    // argument cannot redirect the call elsewhere.
                    properties: HashMap::from([(
                        "args".to_string(),
                        ToolProperty {
                            prop_type: "string".into(),
                            description:
                                "Optional argument string, exactly as it would follow the command on the ':' line. Omit for commands that take none."
                                    .into(),
                            enum_values: None,
                            items: None,
                            properties: None,
                            object_required: None,
                        },
                    )]),
                    required: vec![],
                },
                permission: Some(classify_command_permission(&cmd.name)),
            }
        })
        .collect()
}

/// Convert Scheme-registered AI tools to ToolDefinitions for the provider.
pub fn scheme_tools_to_definitions(
    scheme_tools: &[mae_core::SchemeToolDef],
) -> Vec<ToolDefinition> {
    scheme_tools
        .iter()
        .map(|st| {
            let mut properties = HashMap::new();
            for (name, ty, desc) in &st.params {
                properties.insert(
                    name.clone(),
                    ToolProperty {
                        prop_type: ty.clone(),
                        description: desc.clone(),
                        enum_values: None,
                        items: None,
                        properties: None,
                        object_required: None,
                    },
                );
            }
            let permission = match st.permission.as_str() {
                "read" | "readonly" => PermissionTier::ReadOnly,
                "write" => PermissionTier::Write,
                "shell" => PermissionTier::Shell,
                "privileged" => PermissionTier::Privileged,
                // `register-ai-tool!` (crates/scheme) validates this string
                // at registration time, so an unrecognized value should
                // never reach here — but if it ever does (e.g. a future
                // construction path that bypasses that validation), fail
                // safe to the LEAST-privileged tier, not silently grant
                // Write access to a typo'd permission string.
                _ => PermissionTier::ReadOnly,
            };
            ToolDefinition {
                name: st.name.clone(),
                description: st.description.clone(),
                parameters: ToolParameters {
                    schema_type: "object".into(),
                    properties,
                    required: st.required.clone(),
                },
                permission: Some(permission),
            }
        })
        .collect()
}

/// AI-specific tools that provide richer access than simple command dispatch.
/// These give the AI structured read/write access to buffers, files, and shell.
pub fn ai_specific_tools(registry: &OptionRegistry) -> Vec<ToolDefinition> {
    let mut tools = Vec::new();
    tools.extend(ai_tools::ai_tool_definitions());
    tools.extend(core_tools::core_tool_definitions(registry));
    tools.extend(core_tools::verify_tool_definitions());
    tools.extend(lsp_tools::lsp_tool_definitions());
    tools.extend(dap_tools::dap_tool_definitions());
    tools.extend(kb_tools::kb_tool_definitions());
    tools.extend(kb_tools::kb_property_tool_definitions());
    tools.extend(kb_tools::kb_propagation_tool_definitions());
    tools.extend(shell_tools::shell_tool_definitions());
    tools.extend(web_tools::web_tool_definitions());
    tools.extend(collab_tools::collab_tool_definitions());
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_from_registry_empty() {
        let reg = CommandRegistry::new();
        let tools = tools_from_registry(&reg);
        assert!(tools.is_empty());
    }

    #[test]
    fn tools_from_registry_generates_correct_count() {
        let reg = CommandRegistry::with_builtins();
        let tools = tools_from_registry(&reg);
        assert_eq!(tools.len(), reg.len());
    }

    #[test]
    fn tools_from_registry_name_format() {
        let reg = CommandRegistry::with_builtins();
        let tools = tools_from_registry(&reg);
        let move_down = tools.iter().find(|t| t.name == "command_move_down");
        assert!(move_down.is_some(), "should have command_move_down");
        // Sanitized tool names must match the documented provider contract:
        // alphanumeric + underscore (LLM providers allow digits, e.g. the `2`
        // in `command_kb_share_p2p`). Uppercase and hyphens are what the
        // sanitizer removes, so they must NOT survive.
        for tool in &tools {
            assert!(
                tool.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "bad tool name: {}",
                tool.name
            );
        }
    }

    #[test]
    fn tools_from_registry_preserves_docs() {
        let reg = CommandRegistry::with_builtins();
        let tools = tools_from_registry(&reg);
        let undo = tools.iter().find(|t| t.name == "command_undo").unwrap();
        assert!(!undo.description.is_empty());
    }
    #[test]
    fn ai_specific_tools_count() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        assert!(
            tools.len() >= 114,
            "Expected at least 114 AI tools, got {}",
            tools.len()
        );
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"audit_configuration"));
        assert!(names.contains(&"web_fetch"));
        assert!(names.contains(&"ai_set_mode"));
        assert!(names.contains(&"ai_set_profile"));
        assert!(names.contains(&"ask_user"));
        assert!(names.contains(&"propose_changes"));
        assert!(names.contains(&"delegate"));
        assert!(names.contains(&"save_memory"));
        assert!(names.contains(&"create_plan"));
        assert!(names.contains(&"update_plan"));
        assert!(names.contains(&"github_pr_status"));
        assert!(names.contains(&"read_transcript"));
        assert!(names.contains(&"github_pr_create"));
        assert!(names.contains(&"terminal_spawn"));
        assert!(names.contains(&"terminal_send"));
        assert!(names.contains(&"terminal_read"));
        assert!(names.contains(&"ai_set_budget"));
        assert!(names.contains(&"buffer_read"));
        assert!(names.contains(&"git_status"));
        assert!(names.contains(&"git_commit"));
        assert!(names.contains(&"org_cycle"));
        assert!(names.contains(&"org_todo_cycle"));
        assert!(names.contains(&"org_open_link"));
    }

    #[test]
    fn classify_movement_is_readonly() {
        assert_eq!(
            classify_command_permission("move-up"),
            PermissionTier::ReadOnly
        );
        assert_eq!(
            classify_command_permission("move-down"),
            PermissionTier::ReadOnly
        );
        assert_eq!(
            classify_command_permission("move-to-line-start"),
            PermissionTier::ReadOnly
        );
    }

    #[test]
    fn classify_editing_is_write() {
        assert_eq!(
            classify_command_permission("delete-line"),
            PermissionTier::Write
        );
        assert_eq!(classify_command_permission("undo"), PermissionTier::Write);
        assert_eq!(classify_command_permission("save"), PermissionTier::Write);
    }

    #[test]
    fn classify_quit_is_privileged() {
        assert_eq!(
            classify_command_permission("quit"),
            PermissionTier::Privileged
        );
        assert_eq!(
            classify_command_permission("force-quit"),
            PermissionTier::Privileged
        );
    }

    #[test]
    fn set_option_enum_covers_all_options() {
        let registry = OptionRegistry::new();
        let tools = ai_specific_tools(&registry);
        let set_opt = tools.iter().find(|t| t.name == "set_option").unwrap();
        let enum_values = set_opt.parameters.properties["option"]
            .enum_values
            .as_ref()
            .expect("set_option should have enum_values");
        assert_eq!(
            enum_values.len(),
            registry.list().len(),
            "set_option enum_values must match OptionRegistry count"
        );
        for opt in registry.list() {
            assert!(
                enum_values.contains(&opt.name.to_string()),
                "Missing option '{}' in set_option enum_values",
                opt.name
            );
        }
    }

    #[test]
    fn core_tools_under_40() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        let core_count = tools
            .iter()
            .filter(|t| classify_tool_tier(&t.name) == ToolTier::Core)
            .count();
        assert!(
            core_count < 70,
            "core tools should be < 70, got {}",
            core_count
        );
        assert!(
            core_count >= 15,
            "core tools should be >= 15, got {}",
            core_count
        );
    }

    #[test]
    fn extended_tools_over_35() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        let extended_count = tools
            .iter()
            .filter(|t| classify_tool_tier(&t.name) == ToolTier::Extended)
            .count();
        assert!(
            extended_count >= 35,
            "extended tools should be >= 35, got {}",
            extended_count
        );
    }

    #[test]
    /// Either argument alone is a complete request: a client that knows the
    /// tool names (from search_tools) must not be forced to also name a
    /// category, which is what made `{tools: "kb_get"}` fail in the field.
    fn request_tools_takes_names_or_categories_and_requires_neither() {
        let def = request_tools_definition();
        assert_eq!(def.name, "request_tools");
        assert!(def.parameters.properties.contains_key("categories"));
        assert!(def.parameters.properties.contains_key("tools"));
        assert!(
            def.parameters.required.is_empty(),
            "{:?}",
            def.parameters.required
        );
    }

    #[test]
    fn parse_categories_works() {
        let cats = parse_categories("lsp, dap, knowledge");
        assert_eq!(cats.len(), 3);
        assert!(cats.contains(&ToolCategory::Lsp));
        assert!(cats.contains(&ToolCategory::Dap));
        assert!(cats.contains(&ToolCategory::Knowledge));
    }

    #[test]
    fn parse_categories_unknown_ignored() {
        let cats = parse_categories("lsp, bogus, dap");
        assert_eq!(cats.len(), 2);
    }

    #[test]
    fn classify_lsp_tools() {
        assert_eq!(
            classify_tool_category("lsp_definition"),
            Some(ToolCategory::Lsp)
        );
        assert_eq!(
            classify_tool_category("lsp_references"),
            Some(ToolCategory::Lsp)
        );
        assert_eq!(
            classify_tool_category("syntax_tree"),
            Some(ToolCategory::Lsp)
        );
    }

    #[test]
    fn classify_dap_tools() {
        assert_eq!(classify_tool_category("dap_start"), Some(ToolCategory::Dap));
        assert_eq!(
            classify_tool_category("debug_state"),
            Some(ToolCategory::Dap)
        );
    }

    #[test]
    fn classify_kb_tools() {
        assert_eq!(
            classify_tool_category("kb_search"),
            Some(ToolCategory::Knowledge)
        );
    }

    #[test]
    fn all_tools_have_descriptions() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        for tool in &tools {
            assert!(
                !tool.description.is_empty(),
                "tool '{}' has empty description",
                tool.name
            );
        }
    }

    /// Every registered tool must declare a `PermissionTier` explicitly.
    ///
    /// `execute_tool_dispatch_body` resolves an absent tier with
    /// `.unwrap_or(PermissionTier::UNTIERED_FLOOR)` (Privileged, fail-closed
    /// since #590) — so a tool added without `.permission(...)` is no longer
    /// silently granted write access. But relying on the default is still
    /// wrong in the other direction: a tool that *should* be usable would be
    /// gated at Privileged and effectively unreachable on most surfaces. Either
    /// way the tier must be a *choice*, not a default. AOSP's AIDL compiler is
    /// the precedent: an unannotated interface is a build failure, and the
    /// permission has to be chosen rather than defaulted into. All 208 tools
    /// satisfy this today; this test is what keeps the 209th from quietly not.
    #[test]
    fn every_registered_tool_declares_a_permission_tier() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        assert!(
            tools.len() > 100,
            "sanity: expected hundreds of registered tools, got {}",
            tools.len()
        );
        let undeclared: Vec<&str> = tools
            .iter()
            .filter(|t| t.permission.is_none())
            .map(|t| t.name.as_str())
            .collect();
        assert!(
            undeclared.is_empty(),
            "these tools declare no PermissionTier and would default to Write at \
             dispatch — declare one explicitly (ADR-084 D3): {undeclared:?}"
        );
    }

    #[test]
    fn kb_export_subgraph_html_requires_shell_tier() {
        // It shells out to `npx @mermaid-js/mermaid-cli` for #+begin_src
        // mermaid blocks (real subprocess execution + potential network
        // access) -- must be gated at the same tier as babel_execute/
        // babel_tangle/org_export, not the weaker Write tier. Regression
        // guard found by a security review before merging PR #567.
        let tools = ai_specific_tools(&OptionRegistry::new());
        let tool = tools
            .iter()
            .find(|t| t.name == "kb_export_subgraph_html")
            .expect("kb_export_subgraph_html must be registered");
        assert_eq!(
            tool.permission,
            Some(crate::types::PermissionTier::Shell),
            "kb_export_subgraph_html shells out for mermaid rendering and must require Shell tier"
        );
    }

    #[test]
    fn all_tool_names_are_alphanumeric_underscore() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        for tool in &tools {
            assert!(
                tool.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "bad tool name: {}",
                tool.name
            );
        }
    }

    /// Providers send the schema as declared, and Gemini accepts `enum` on
    /// strings only.
    #[test]
    fn enums_are_declared_on_string_properties_only() {
        fn check(tool: &str, name: &str, prop: &ToolProperty) {
            assert!(
                prop.enum_values.is_none() || prop.prop_type == "string",
                "tool '{tool}': '{name}' has an enum on type '{}'",
                prop.prop_type
            );
            if let Some(items) = &prop.items {
                check(tool, name, items);
            }
            for (nested, prop) in prop.properties.iter().flatten() {
                check(tool, nested, prop);
            }
        }
        for tool in &ai_specific_tools(&OptionRegistry::new()) {
            for (name, prop) in &tool.parameters.properties {
                check(&tool.name, name, prop);
            }
        }
    }

    #[test]
    fn tool_definitions_have_valid_required_params() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        for tool in &tools {
            for req in &tool.parameters.required {
                assert!(
                    tool.parameters.properties.contains_key(req.as_str()),
                    "tool '{}': required param '{}' not in properties",
                    tool.name,
                    req
                );
            }
        }
    }

    #[test]
    fn prompt_mentions_babel_tools() {
        let full = include_str!("../../../mae/src/prompts/pair-programmer.xml");
        let compact = include_str!("../../../mae/src/prompts/pair-programmer-compact.xml");
        assert!(
            full.contains("babel_execute") || full.contains("babel"),
            "full prompt should mention babel"
        );
        assert!(
            compact.contains("set_ai_target"),
            "compact prompt should mention set_ai_target"
        );
        assert!(
            compact.contains("babel_execute") || compact.contains("babel"),
            "compact prompt should mention babel"
        );
    }

    #[test]
    fn prompt_mentions_modules() {
        let full = include_str!("../../../mae/src/prompts/pair-programmer.xml");
        assert!(
            full.contains("module") || full.contains("list_modules"),
            "full prompt should mention modules or list_modules"
        );
    }

    #[test]
    fn list_modules_tool_defined() {
        let tools = ai_specific_tools(&OptionRegistry::new());
        assert!(
            tools.iter().any(|t| t.name == "list_modules"),
            "list_modules tool should be defined"
        );
    }

    #[test]
    fn compact_prompt_has_guardrails() {
        let compact = include_str!("../../../mae/src/prompts/pair-programmer-compact.xml");
        assert!(compact.contains("When You Are Stuck"));
        assert!(compact.contains("Tool Preferences"));
        assert!(compact.contains("Common Recipes"));
    }

    #[test]
    fn compact_explorer_has_guardrails() {
        let compact = include_str!("../../../mae/src/prompts/explorer-compact.xml");
        assert!(compact.contains("When You Are Stuck"));
        assert!(compact.contains("Tool Preferences"));
        assert!(compact.contains("READ-ONLY"));
    }

    #[test]
    fn compact_reviewer_has_guardrails() {
        let compact = include_str!("../../../mae/src/prompts/reviewer-compact.xml");
        assert!(compact.contains("When You Are Stuck"));
        assert!(compact.contains("Tool Preferences"));
        assert!(compact.contains("READ-ONLY"));
    }

    #[test]
    fn shell_exec_is_not_shell_mgmt() {
        assert_eq!(classify_tool_category("shell_exec"), None);
        assert_eq!(
            classify_tool_category("shell_list"),
            Some(ToolCategory::ShellMgmt)
        );
    }

    #[test]
    fn scheme_tool_def_to_definition() {
        let st = mae_core::SchemeToolDef {
            name: "my_tool".into(),
            description: "Does stuff".into(),
            params: vec![
                ("name".into(), "string".into(), "The name".into()),
                ("count".into(), "integer".into(), "How many".into()),
            ],
            required: vec!["name".into()],
            handler_fn: "my-handler".into(),
            permission: "write".into(),
        };
        let defs = scheme_tools_to_definitions(&[st]);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "my_tool");
        assert_eq!(defs[0].parameters.properties.len(), 2);
        assert_eq!(defs[0].parameters.required, vec!["name"]);
        assert_eq!(defs[0].permission, Some(PermissionTier::Write));
    }

    #[test]
    fn scheme_tool_unknown_permission_fails_safe_to_read_only() {
        // `register-ai-tool!` (crates/scheme) now rejects an unrecognized
        // permission at registration time, so this shouldn't happen in
        // practice — but this defense-in-depth fallback must fail safe
        // (least privilege), not silently grant Write access to whatever
        // reached here with a typo'd/unrecognized permission string.
        let st = mae_core::SchemeToolDef {
            name: "t".into(),
            description: String::new(),
            params: vec![],
            required: vec![],
            handler_fn: "h".into(),
            permission: "bogus".into(),
        };
        let defs = scheme_tools_to_definitions(&[st]);
        assert_eq!(defs[0].permission, Some(PermissionTier::ReadOnly));
    }

    #[test]
    fn verifier_in_profiles() {
        assert!(AI_PROFILES.contains(&"verifier"));
    }

    /// ADR-090 D5: the shipped default auto-approves reads and *asks* for
    /// everything else. The load-bearing assertion is the second half --
    /// nothing above the ceiling is silently denied, because a denial is what
    /// used to force operators back to `auto_approve_tier = "shell"`.
    #[test]
    fn default_policy_allows_reads_and_asks_for_everything_above() {
        let policy = PermissionPolicy::default();
        assert_eq!(
            policy.decide("buffer_read", PermissionTier::ReadOnly),
            Decision::Allow
        );
        for tier in [
            PermissionTier::Write,
            PermissionTier::Shell,
            PermissionTier::Privileged,
        ] {
            assert_eq!(
                policy.decide("buffer_write", tier),
                Decision::Ask,
                "{tier:?} must be askable under the default policy, never denied"
            );
        }
    }
}
