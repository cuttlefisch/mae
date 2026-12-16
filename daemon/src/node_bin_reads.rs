//! ADR-125 D6: reads of the node bin, served on a collab session (/ws) and on
//! the OAuth listener alike, as `kb/query.*` is.
//!
//! `kb/bin.list`: the owner sees every entry; any other editor only the entries
//! it deleted, so it can find what it may undo; a viewer is refused
//! `role_forbidden`; a non-member, or a KB that does not exist, gets the one
//! `not_member` refusal. `deleted_by` shows a principal to the owner only
//! (ADR-117 D1), and its kind is read from the identity bindings at read time,
//! as `kb/members.list` reads it.
//!
//! `kb/bin.purges`: the purge record (D5), newest first, for the owner only;
//! ADR-117 D9's auditor joins when it is built, as for `kb/review.events`.
//! Any other editor is refused `role_forbidden`.

use serde_json::{json, Value};

use crate::collab_handler::{kb_access, AccessDecision, Caller, KbOp, Refusal, RefusalKind};
use crate::doc_store::DocStore;
use crate::node_bin::{BinCursor, BinPolicy, BinRow, PurgeCursor, PurgeRecord, Restorer};
use crate::review::{optional_str, required_str};
use mae_mcp::protocol::McpError;
use mae_sync::kb::{Role, Transport};

/// Every method [`dispatch`] serves.
pub const METHODS: &[&str] = &["kb/bin.list", "kb/bin.purges"];

/// The most entries one page holds; a larger `limit` is clamped, not refused.
pub const MAX_PAGE: u32 = 200;
const DEFAULT_PAGE: u32 = 50;

/// Dispatch one `kb/bin.*` method for `caller`, reached over `transport`.
pub async fn dispatch(
    method: &str,
    params: &Value,
    store: &DocStore,
    caller: Caller<'_>,
    transport: Transport,
) -> Result<Value, McpError> {
    let kb_id = required_str(params, "kb_id")?;
    match method {
        "kb/bin.list" => list(store, kb_id, caller, params, transport).await,
        "kb/bin.purges" => purges(store, kb_id, caller, params, transport).await,
        other => Err(McpError::method_not_found(format!(
            "unknown kb/bin method '{other}'"
        ))),
    }
}

/// Who may read the bin, and as whom: the owner, or an editor reading its own.
pub(crate) struct Reader<'a> {
    pub(crate) principal: Option<&'a str>,
    pub(crate) owner: bool,
}

/// The gate: an editor or above, else `role_forbidden`; not a member (or no
/// such KB), `not_member`, the same for both so the answer says nothing about
/// whether the KB exists.
pub(crate) async fn reader<'a>(
    store: &DocStore,
    kb_id: &str,
    caller: Caller<'a>,
    transport: Transport,
) -> Result<(Reader<'a>, mae_sync::kb::KbCollectionDoc), McpError> {
    let decision = kb_access(store, kb_id, caller.principal, KbOp::EditorRead, transport).await;
    let not_member = || McpError::not_member("not a member of this KB".into());
    // an unknown KB and a foreign one answer alike; any other refusal (a
    // viewer's `role_forbidden`) keeps its kind
    let refused = |r: Refusal| match r.kind {
        RefusalKind::NotMember | RefusalKind::KbNotFound => not_member(),
        _ => r.into(),
    };
    match decision {
        Ok(AccessDecision::Allow) => {}
        Ok(AccessDecision::Deny(r)) | Err(r) => return Err(refused(r)),
        // a pending request or an auto-join is not yet a member
        Ok(AccessDecision::Pending | AccessDecision::AllowAutoJoin) => return Err(not_member()),
    }
    let coll = crate::collab_handler::load_collection(store, kb_id)
        .await
        .map_err(McpError::from)?;
    let owner = match caller.principal {
        // the trusted unauthenticated mode `kb_access` allows everything to
        None => true,
        Some(p) => {
            let (role, _) = crate::collab_handler::member_role(store, kb_id, &coll, p).await;
            role == Some(Role::Owner)
        }
    };
    Ok((
        Reader {
            principal: caller.principal,
            owner,
        },
        coll,
    ))
}

async fn list(
    store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    params: &Value,
    transport: Transport,
) -> Result<Value, McpError> {
    let after = match optional_str(params, "after")? {
        None => None,
        Some(s) => Some(BinCursor::parse(s).ok_or_else(|| {
            McpError::invalid_params("after", "not a cursor this list handed out".into())
        })?),
    };
    let limit = page_limit(params)?;
    let (who, coll) = reader(store, kb_id, caller, transport).await?;
    let only = match who.owner {
        true => None,
        false => who.principal,
    };
    // one more than the page, to know whether another follows
    let mut rows = store
        .bin_page(kb_id, after.as_ref(), limit + 1, only)
        .await
        .map_err(crate::collab_handler::storage_error)?;
    let next = (rows.len() > limit as usize).then(|| {
        rows.truncate(limit as usize);
        rows.last().map(|r| BinCursor::of(r).to_string())
    });
    let labels = crate::review::Labels::of(&coll);
    let persons = persons(store)?;
    let (policy, now) = (store.bin_policy(), store.now_secs());
    // A private note's row names it: left out, as from every other read
    // (`crate::private_view`). The page may then hold fewer than `limit`.
    let mut entries: Vec<Value> = Vec::with_capacity(rows.len());
    for r in &rows {
        if !crate::private_view::binned_withheld(store, kb_id, &r.node_id).await {
            entries.push(entry(r, &who, (&labels, &persons), policy, now));
        }
    }
    Ok(json!({ "kb_id": kb_id, "entries": entries, "next": next.flatten() }))
}

async fn purges(
    store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    params: &Value,
    transport: Transport,
) -> Result<Value, McpError> {
    let after = match optional_str(params, "after")? {
        None => None,
        Some(s) => Some(PurgeCursor::parse(s).ok_or_else(|| {
            McpError::invalid_params("after", "not a cursor this list handed out".into())
        })?),
    };
    let limit = page_limit(params)?;
    let (who, coll) = reader(store, kb_id, caller, transport).await?;
    if !who.owner {
        return Err(McpError::role_forbidden(
            "the purge record is readable by the owner only".into(),
            None,
        ));
    }
    let mut rows = store
        .bin_purges_page(kb_id, after, limit + 1)
        .await
        .map_err(crate::collab_handler::storage_error)?;
    let next = (rows.len() > limit as usize).then(|| {
        rows.truncate(limit as usize);
        rows.last().map(|(c, _)| c.to_string())
    });
    let labels = crate::review::Labels::of(&coll);
    let persons = persons(store)?;
    let principal = |p: &str| {
        let kind = match persons.contains(p) {
            true => "person",
            false => "agent",
        };
        json!({ "principal": p, "label": labels.label(p), "kind": kind })
    };
    // A private note's record names it: left out (`crate::private_view`).
    let mut kept: Vec<&PurgeRecord> = Vec::with_capacity(rows.len());
    for (_, r) in &rows {
        if !crate::private_view::purged_withheld(store, kb_id, &r.node_id).await {
            kept.push(r);
        }
    }
    let entries: Vec<Value> = kept
        .into_iter()
        .map(|r: &PurgeRecord| {
            json!({
                "node_id": r.node_id,
                "title": r.title,
                "version": r.version,
                "deleted_by": principal(&r.deleted_by),
                "deleted_at": r.deleted_at,
                "purged_by": principal(&r.purged_by),
                "purged_at": r.purged_at,
                "content_sha256": r.content_sha256,
                "content_hash_of": r.content_hash_of.as_str(),
            })
        })
        .collect();
    Ok(json!({ "kb_id": kb_id, "entries": entries, "next": next.flatten() }))
}

/// `limit`: at least 1, clamped to [`MAX_PAGE`].
fn page_limit(params: &Value) -> Result<u32, McpError> {
    match params.get("limit") {
        None | Some(Value::Null) => Ok(DEFAULT_PAGE),
        Some(v) => match v.as_u64() {
            Some(n) if n >= 1 => Ok(n.min(u64::from(MAX_PAGE)) as u32),
            _ => Err(McpError::invalid_params(
                "limit",
                "'limit' must be an integer of at least 1".into(),
            )),
        },
    }
}

/// The principals bound as persons (ADR-098 A1). A table that cannot be read
/// refuses the read rather than showing every deleter as an agent.
fn persons(store: &DocStore) -> Result<std::collections::BTreeSet<String>, McpError> {
    let Some(b) = store.bindings() else {
        return Ok(Default::default());
    };
    let list = b.list().map_err(|e| {
        tracing::warn!(error = %e, "bin: binding table unreadable");
        McpError::internal_fault("the identity bindings could not be read".into())
    })?;
    Ok(list
        .into_iter()
        .filter(|b| b.kind == crate::oauth_self_issue::PrincipalKind::Person)
        .map(|b| b.fingerprint)
        .collect())
}

fn entry(
    r: &BinRow,
    who: &Reader<'_>,
    (labels, persons): (&crate::review::Labels, &std::collections::BTreeSet<String>),
    policy: BinPolicy,
    now: u64,
) -> Value {
    let kind = match persons.contains(&r.deleted_by) {
        true => "person",
        false => "agent",
    };
    let mut by = json!({ "label": labels.label(&r.deleted_by), "kind": kind });
    if who.owner {
        by["principal"] = json!(r.deleted_by);
    }
    let restorer = match who.principal {
        Some(p) => Restorer::Member {
            principal: p,
            owner: who.owner,
        },
        None => Restorer::Trusted,
    };
    let mut e = json!({
        "node_id": r.node_id,
        "title": r.title,
        "version": r.version,
        "deleted_at": r.deleted_at,
        "deleted_by": by,
        "incoming_links": r.incoming_links,
        "purgeable_after": policy.purgeable_after(r),
        "you": {
            "may_restore": policy.may_restore(r, &restorer, now),
            // the second factor is the purge request's own
            "may_purge": policy.may_purge(r, who.owner, now),
        },
    });
    // the caller's own undo window, while it is open
    let own = who.principal == Some(r.deleted_by.as_str());
    if own && now <= policy.undo_until(r) {
        e["undo_until"] = json!(policy.undo_until(r));
    }
    e
}
