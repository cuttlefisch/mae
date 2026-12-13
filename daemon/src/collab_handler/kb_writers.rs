//! Who may write a KB's content (G1.2): `mae-daemon kb set-writers`, run by
//! the operator on a KB this daemon owns. `--none` makes it read-only: every
//! content write is refused, signed or not, by any member on any transport
//! (`kb_access`, and again in the store for paths that do not come through
//! it), while `kb seed --update` keeps it current. `--members` reverses it.
//!
//! Daemon-owned KBs only: a KB a person owns is theirs to govern, and its
//! owner's own collab writes would be refused by a switch they cannot reach.
//!
//! @ai-caution: [security] Operator-only, like `kb member` and `kb rename`.
//! Never an MCP tool or an agent-reachable RPC (CLAUDE.md principle #16): it
//! decides who may write a KB.

use super::*;

/// Make `kb_id` read-only (`read_only`) or writable by its members again,
/// recorded as set by `set_by` (the operator's login name).
pub async fn operator_set_writers(
    doc_store: &DocStore,
    operator: &mae_mcp::identity::Identity,
    kb_id: &str,
    read_only: bool,
    set_by: &str,
) -> Result<serde_json::Value, String> {
    let coll = load_collection(doc_store, kb_id)
        .await
        .map_err(|e| format!("KB '{kb_id}': {}", McpError::from(e).message))?;
    let owner = coll.owner();
    if owner.is_empty() || owner != operator.fingerprint() {
        return Err(format!(
            "KB '{kb_id}' is owned by {owner}, not this daemon ({}); only a KB this daemon \
             owns (e.g. a seeded KB) is made read-only here",
            operator.fingerprint()
        ));
    }
    doc_store
        .set_kb_read_only(kb_id, read_only, set_by)
        .await
        .map_err(|e| format!("KB '{kb_id}' was NOT changed: {e}"))?;
    info!(kb_id, read_only, set_by, "kb set-writers");
    Ok(serde_json::json!({ "kb_id": kb_id, "read_only": read_only }))
}
