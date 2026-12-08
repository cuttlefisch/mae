//! ADR-125 D5: `kb/bin.purge {kb_id, node_id, confirm}`, served on the OAuth
//! listener only (Amendment 2): the check it shares with approval reads the
//! sign-in claims of a bearer token the listener verified, which a collab
//! session does not carry.
//!
//! Refusals, in order:
//! 1. `confirm` absent or not `node_id`: `invalid_params` (`field: "confirm"`);
//! 2. a non-member or an unknown KB: `not_member`; a member that is not the
//!    owner, or an owner that is not a person: `role_forbidden`;
//! 3. ADR-113 E8's second factor and fresh sign-in (`second_factor_unconfigured`,
//!    `mfa_required`, `reauthentication_required`), within the operator's
//!    window, narrowed by the KB's review policy when it sets one;
//! 4. no bin row: `not_in_bin`;
//! 5. before `deleted_at + purge_after`: `retention_not_elapsed`.
//!
//! @ai-caution: [data-loss] A purge cannot be undone. Every refusal above is
//! decided before `DocStore::purge_binned`, which re-checks the bin row in its
//! own transaction: a row that changed since it was read (a restore and a new
//! delete) is judged again from the start, never purged on the old judgement.

use serde_json::{json, Value};

use crate::collab_handler::Caller;
use crate::doc_store::DocStore;
use crate::node_bin::{BinRow, PurgeOutcome};
use crate::oauth_self_issue::{PrincipalKind, ValidatedPrincipal};
use crate::review::{optional_str, required_str};
use mae_mcp::protocol::McpError;
use mae_sync::kb::Transport;

/// Every method [`dispatch`] serves.
pub const METHODS: &[&str] = &["kb/bin.purge"];

/// How many times a purge is judged again when its bin row changes under it
/// before it gives up: each retry needs a restore and a new delete of the same
/// node in between, so a third is a node being fought over, not a race.
const ATTEMPTS: usize = 3;

/// Dispatch one method of [`METHODS`] for `who`.
pub async fn dispatch(
    method: &str,
    params: &Value,
    store: &DocStore,
    who: &ValidatedPrincipal,
) -> Result<Value, McpError> {
    match method {
        "kb/bin.purge" => purge(params, store, who).await,
        other => Err(McpError::method_not_found(format!(
            "unknown kb/bin method '{other}'"
        ))),
    }
}

async fn purge(
    params: &Value,
    store: &DocStore,
    who: &ValidatedPrincipal,
) -> Result<Value, McpError> {
    let kb_id = required_str(params, "kb_id")?;
    let node_id = required_str(params, "node_id")?;
    if optional_str(params, "confirm")? != Some(node_id) {
        return Err(McpError::invalid_params(
            "confirm",
            "confirm must repeat node_id".into(),
        ));
    }
    let (reader, coll) =
        crate::node_bin_reads::reader(store, kb_id, Caller::signed_in(who), Transport::Hub).await?;
    if !reader.owner || who.kind != PrincipalKind::Person {
        return Err(McpError::role_forbidden(
            "only the owner purges, as a person".into(),
            None,
        ));
    }
    let now = store.now_secs();
    second_factor(store, kb_id, who, now).await?;
    let e2e = crate::collab_handler::kb_is_e2e(store, kb_id, &coll).await;
    for _ in 0..ATTEMPTS {
        let row = binned(store, kb_id, node_id, now).await?;
        let (outcome, record) = store
            .purge_binned(&row, e2e, &who.principal, now)
            .await
            .map_err(crate::collab_handler::storage_error)?;
        match outcome {
            PurgeOutcome::Purged => {
                return Ok(json!({
                    "kb_id": kb_id,
                    "node_id": node_id,
                    "purged": true,
                    "record": {
                        "purged_at": record.purged_at,
                        "content_sha256": record.content_sha256,
                        "content_hash_of": record.content_hash_of.as_str(),
                    },
                }))
            }
            // restored since it was read
            PurgeOutcome::NotInBin => return Err(not_in_bin()),
            PurgeOutcome::Changed => continue,
        }
    }
    tracing::warn!(kb_id, node_id, "purge: the bin row kept changing; refused");
    Err(McpError::internal_fault(
        "the node's bin entry kept changing while it was purged; nothing was purged".into(),
    ))
}

/// ADR-113 E8's check, as approval runs it, within the operator's window or
/// the KB's narrower one. A review policy that cannot be read refuses.
async fn second_factor(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    now: u64,
) -> Result<(), McpError> {
    let kb = kb_id.to_string();
    let policy = store
        .review_read(move |c| crate::review::store::policy(c, &kb))
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "purge: review policy unreadable");
            McpError::internal_fault("the KB's review policy could not be read".into())
        })?;
    let op = store.step_up_rule();
    let window = crate::review::strength::window(&op, &policy);
    crate::review::strength::check(who, &op, window, now).map(|_| ())
}

/// `node_id`'s bin row, if its retention period has ended at `now`.
async fn binned(
    store: &DocStore,
    kb_id: &str,
    node_id: &str,
    now: u64,
) -> Result<BinRow, McpError> {
    let row = store
        .bin_rows(kb_id, &[node_id.to_string()])
        .await
        .map_err(crate::collab_handler::storage_error)?
        .into_iter()
        .next()
        .ok_or_else(not_in_bin)?;
    let after = store.bin_policy().purgeable_after(&row);
    if !store.bin_policy().may_purge(&row, true, now) {
        return Err(McpError::retention_not_elapsed(
            "the retention period has not elapsed".into(),
            after,
        ));
    }
    Ok(row)
}

fn not_in_bin() -> McpError {
    McpError::not_in_bin("node is not in the bin".into())
}
