use mae_core::Editor;

use crate::tool_impls::kb::record_kb_visit;
use crate::tool_impls::{
    execute_help_open, execute_kb_add_link, execute_kb_agenda, execute_kb_create,
    execute_kb_decline_project_provisioning, execute_kb_delete, execute_kb_enrich,
    execute_kb_export_guidance, execute_kb_export_subgraph_html, execute_kb_get, execute_kb_graph,
    execute_kb_graph_view_close, execute_kb_graph_view_navigate, execute_kb_graph_view_open,
    execute_kb_graph_view_refresh, execute_kb_graph_view_select_current,
    execute_kb_graph_view_set_depth, execute_kb_graph_view_set_pinned, execute_kb_graph_view_state,
    execute_kb_graph_view_toggle_overlay, execute_kb_graph_view_zoom_to, execute_kb_health,
    execute_kb_history, execute_kb_id_audit, execute_kb_init_project, execute_kb_links_from,
    execute_kb_links_to, execute_kb_list, execute_kb_neighborhood, execute_kb_preview_dismiss,
    execute_kb_preview_show, execute_kb_promote, execute_kb_raw_query, execute_kb_register,
    execute_kb_reimport, execute_kb_related, execute_kb_restore, execute_kb_search,
    execute_kb_search_context, execute_kb_set_ai_residency, execute_kb_set_property,
    execute_kb_set_role, execute_kb_shortest_path, execute_kb_sync_status, execute_kb_unregister,
    execute_kb_update, execute_kb_vector_search, execute_kb_view_query,
};
use crate::types::ToolCall;

/// Dispatch knowledge base and help tools.
/// Returns `Some(result)` if the tool was handled, `None` otherwise.
/// Records visited IDs for kb_get/links_from/links_to to detect manual
/// graph traversal loops and steer the AI toward kb_graph.
/// `requester_provider` -- the caller's AI provider, when known -- is
/// threaded to the ScopedFederatedScanFilterable/SingleTargetFilterable/
/// UnscopedFederatedContentFilterable tools
/// (kb_search, kb_search_context, kb_agenda, kb_related, kb_graph,
/// kb_health, kb_neighborhood, and — #366 — kb_links_from, kb_links_to,
/// kb_shortest_path) so they can post-filter their own results for the
/// AI-residency seed-content exemption (ADR-048/#358, extended #361/#366);
/// every other arm is unaffected.
/// The node-property tools, beside [`dispatch`] (whose preamble has already
/// run for the call by the time this is reached).
/// KB tools dispatched outside [`dispatch`], which is past the function-length
/// ceiling: a new arm goes here rather than lengthening it.
pub(super) fn dispatch_more(
    editor: &mut Editor,
    call: &ToolCall,
    requester_provider: Option<&str>,
) -> Option<Result<String, String>> {
    match call.name.as_str() {
        "kb_set_property" => Some(execute_kb_set_property(editor, &call.arguments)),
        // ADR-127 M1 reads.
        "kb_impact" => Some(crate::tool_impls::execute_kb_impact(
            editor,
            &call.arguments,
            requester_provider,
        )),
        "kb_claim_hash" => Some(crate::tool_impls::execute_kb_claim_hash(
            editor,
            &call.arguments,
        )),
        "kb_suggestions" => Some(crate::tool_impls::execute_kb_suggestions(
            editor,
            &call.arguments,
            requester_provider,
        )),
        "kb_verify" => Some(crate::tool_impls::execute_kb_verify(
            editor,
            &call.arguments,
            requester_provider,
        )),
        _ => None,
    }
}

pub(super) fn dispatch(
    editor: &mut Editor,
    call: &ToolCall,
    requester_provider: Option<&str>,
) -> Option<Result<String, String>> {
    // ADR-058 Phase B: the opt-in-by-default provisioning trigger, hooked into this single,
    // already-established chokepoint (identical for internal AI and external MCP clients —
    // see CLAUDE.md's "MCP tool-dispatch chokepoint" note) rather than scattered across every
    // KB-touching call site. Cheap no-op in the common case; never fires for the provisioning
    // tools themselves to avoid a confusing self-trigger mid-resolution.
    if !matches!(
        call.name.as_str(),
        "kb_init_project" | "kb_decline_project_provisioning"
    ) {
        editor.maybe_suggest_project_kb_provisioning();
    }

    let result = match call.name.as_str() {
        "kb_get" => {
            let r = execute_kb_get(editor, &call.arguments);
            if let Some(id) = call.arguments.get("id").and_then(|v| v.as_str()) {
                record_kb_visit(editor, id);
            }
            r
        }
        "kb_search" => execute_kb_search(editor, &call.arguments, requester_provider),
        "kb_list" => execute_kb_list(editor, &call.arguments),
        "kb_links_from" => {
            let r = execute_kb_links_from(editor, &call.arguments, requester_provider);
            if let Some(id) = call.arguments.get("id").and_then(|v| v.as_str()) {
                record_kb_visit(editor, id);
            }
            r
        }
        "kb_links_to" => {
            let r = execute_kb_links_to(editor, &call.arguments, requester_provider);
            if let Some(id) = call.arguments.get("id").and_then(|v| v.as_str()) {
                record_kb_visit(editor, id);
            }
            r
        }
        "kb_graph" => execute_kb_graph(editor, &call.arguments, requester_provider),
        "kb_related" => {
            let r = execute_kb_related(editor, &call.arguments, requester_provider);
            if let Some(id) = call.arguments.get("id").and_then(|v| v.as_str()) {
                record_kb_visit(editor, id);
            }
            r
        }
        "kb_health" => execute_kb_health(editor, &call.arguments, requester_provider),
        "kb_enrich" => execute_kb_enrich(editor, &call.arguments),
        "kb_id_audit" => execute_kb_id_audit(editor),
        "kb_sync_status" => execute_kb_sync_status(editor),
        "kb_create" => execute_kb_create(editor, &call.arguments),
        "kb_update" => execute_kb_update(editor, &call.arguments),
        "kb_delete" => execute_kb_delete(editor, &call.arguments),
        "kb_register" => execute_kb_register(editor, &call.arguments),
        "kb_unregister" => execute_kb_unregister(editor, &call.arguments),
        "kb_set_ai_residency" => execute_kb_set_ai_residency(editor, &call.arguments),
        "kb_set_role" => execute_kb_set_role(editor, &call.arguments),
        "kb_reimport" => execute_kb_reimport(editor, &call.arguments),
        "kb_export_guidance" => execute_kb_export_guidance(editor, &call.arguments),
        "kb_export_subgraph_html" => {
            execute_kb_export_subgraph_html(editor, &call.arguments, requester_provider)
        }
        "kb_search_context" => {
            execute_kb_search_context(editor, &call.arguments, requester_provider)
        }
        "kb_shortest_path" => execute_kb_shortest_path(editor, &call.arguments, requester_provider),
        "kb_neighborhood" => execute_kb_neighborhood(editor, &call.arguments, requester_provider),
        "kb_add_link" => execute_kb_add_link(editor, &call.arguments),
        "kb_raw_query" => execute_kb_raw_query(editor, &call.arguments),
        "kb_agenda" => execute_kb_agenda(editor, &call.arguments, requester_provider),
        "kb_history" => execute_kb_history(editor, &call.arguments),
        "kb_restore" => execute_kb_restore(editor, &call.arguments),
        "kb_promote" => execute_kb_promote(editor, &call.arguments),
        "kb_init_project" => execute_kb_init_project(editor, &call.arguments),
        "kb_decline_project_provisioning" => {
            execute_kb_decline_project_provisioning(editor, &call.arguments)
        }
        "kb_view_query" => execute_kb_view_query(editor, &call.arguments),
        "kb_vector_search" => execute_kb_vector_search(editor, &call.arguments, requester_provider),
        "kb_graph_view_open" => execute_kb_graph_view_open(editor, &call.arguments),
        "kb_graph_view_close" => execute_kb_graph_view_close(editor, &call.arguments),
        "kb_graph_view_refresh" => execute_kb_graph_view_refresh(editor, &call.arguments),
        "kb_graph_view_set_depth" => execute_kb_graph_view_set_depth(editor, &call.arguments),
        "kb_graph_view_navigate" => execute_kb_graph_view_navigate(editor, &call.arguments),
        "kb_graph_view_select_current" => {
            execute_kb_graph_view_select_current(editor, &call.arguments)
        }
        "kb_graph_view_zoom_to" => execute_kb_graph_view_zoom_to(editor, &call.arguments),
        "kb_graph_view_set_pinned" => execute_kb_graph_view_set_pinned(editor, &call.arguments),
        "kb_graph_view_toggle_overlay" => {
            execute_kb_graph_view_toggle_overlay(editor, &call.arguments)
        }
        "kb_graph_view_state" => {
            execute_kb_graph_view_state(editor, &call.arguments, requester_provider)
        }
        "kb_preview_show" => execute_kb_preview_show(editor, &call.arguments),
        "kb_preview_dismiss" => execute_kb_preview_dismiss(editor, &call.arguments),
        "help_open" => execute_help_open(editor, &call.arguments),
        _ => return None,
    };
    Some(result)
}
