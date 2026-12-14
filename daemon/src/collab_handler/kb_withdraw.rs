//! A KB withdrawn from this daemon (G3.3): `mae-daemon kb withdraw`, run by
//! the operator. While withdrawn, every request that reaches the KB is
//! refused `kb_withdrawn` by `kb_access`, for whoever its role check let
//! through, on every transport; a caller it refuses gets the answer it got
//! before. `mae-daemon kb restore` reverses it at once. The KB's documents,
//! history and attachments are untouched, and backups still carry it.
//!
//! Any KB on this daemon may be withdrawn, whoever owns it: it is the
//! operator's control over what this server serves, not a property of the KB.
//!
//! @ai-caution: [security] Operator-only, like `kb member` and `kb
//! set-writers`. Never an MCP tool or an agent-reachable RPC (CLAUDE.md
//! principle #16): it decides who may read a KB.

use super::*;

/// The longest reason a withdrawal or restoration records, in characters.
pub const MAX_REASON_CHARS: usize = 500;

/// Whether `reason` may be recorded: not blank, at most
/// [`MAX_REASON_CHARS`], no control characters.
pub fn valid_reason(reason: &str) -> bool {
    !reason.trim().is_empty()
        && reason.chars().count() <= MAX_REASON_CHARS
        && !reason.chars().any(char::is_control)
}

/// Withdraw `kb_id` (`withdrawn`) or restore it, recorded as set by `set_by`
/// (the operator's login name) with `reason`. Refused for a KB this daemon
/// does not hold. Takes effect for every request from the moment it returns.
pub async fn operator_set_withdrawn(
    doc_store: &DocStore,
    kb_id: &str,
    withdrawn: bool,
    set_by: &str,
    reason: &str,
) -> Result<serde_json::Value, String> {
    if !valid_reason(reason) {
        return Err(format!(
            "a reason is required: at most {MAX_REASON_CHARS} characters, no control characters"
        ));
    }
    // Only a KB this daemon holds can be withdrawn. A restore needs nothing
    // but the flag: a KB whose collection is gone or unreadable must still be
    // restorable, or its id would stay withdrawn for any KB later made under it.
    if withdrawn {
        load_collection(doc_store, kb_id)
            .await
            .map_err(|e| format!("KB '{kb_id}': {}", McpError::from(e).message))?;
    }
    let changed = doc_store
        .set_kb_withdrawn(kb_id, withdrawn, set_by, reason)
        .await
        .map_err(|e| format!("KB '{kb_id}' was NOT changed: {e}"))?;
    info!(kb_id, withdrawn, changed, set_by, "kb withdraw");
    Ok(serde_json::json!({ "kb_id": kb_id, "withdrawn": withdrawn, "changed": changed }))
}
