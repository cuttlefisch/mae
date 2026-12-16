//! The HTTPS listener's JSON-RPC answer for one authenticated method (moved
//! from the binary's `oauth.rs`, which calls it), so a test drives the
//! router the listener runs rather than a copy of it.

use mae_mcp::protocol::McpError;
use serde_json::Value;

use crate::doc_store::DocStore;
use crate::oauth_self_issue::ValidatedPrincipal;

/// One authenticated method's answer, by family: `kb/review.*` (ADR-113 E9,
/// for any bearer principal the KB admits; the module applies its own
/// gate), the bin, the history reads (ADR-116 D7, gated as on `/ws`), else
/// `kb/query.*`. Every method it answers is in
/// `private_view::HTTP_METHOD_LISTS`.
pub async fn answer(
    method: &str,
    params: &Value,
    store: &DocStore,
    principal: &ValidatedPrincipal,
    limits: crate::kb_query::KbQueryLimits,
) -> Result<Value, McpError> {
    if crate::review::is_review_method(method) {
        return crate::review::dispatch(method, params, store, principal, limits).await;
    }
    let caller = crate::collab_handler::Caller::signed_in(principal);
    // ADR-125 D5: purge here only, where the sign-in's claims were verified
    if crate::node_bin_purge::METHODS.contains(&method) {
        return crate::node_bin_purge::dispatch(method, params, store, principal).await;
    }
    if crate::node_bin_reads::METHODS.contains(&method) {
        let hub = mae_sync::kb::Transport::Hub;
        return crate::node_bin_reads::dispatch(method, params, store, caller, hub).await;
    }
    if let Some(read) =
        crate::collab_handler::history_https_read(method, params, store, caller).await
    {
        return read;
    }
    crate::kb_query::dispatch(method, params, store, caller, limits).await
}
