//! ADR-113 Amendment 5: a reader of a review-enabled KB has the published view
//! only, on every surface.
//!
//! A **reader** is a member whose role on a KB with publication review on is
//! below `editor` (P1). A reader receives only content derived from published
//! revisions, and nothing from which it could tell that a draft exists (P2).
//! A reader the KB's draft-read list names is a *draft reader* ([`Reader::Drafts`],
//! Amendment 9): a reader everywhere, who also reads an unserved node's working
//! copy on the surfaces that decide per node (`kb/query` get, resolve, list and
//! search, `kb/node_fetch`, history, blobs and the review reads).
//!
//! Deny by default (P3): every method the collab dispatcher routes declares,
//! in [`reader_view`], how it honours the published view. The match is
//! exhaustive with no `_` arm, so a new method cannot compile without a
//! declaration. Each declaration is enforced where the method is served:
//! - `Refused` methods that name a KB document are refused here, at the
//!   dispatcher's chokepoint ([`refuse_reader`]);
//! - the history methods, the derived `kb/query.*` methods and the published
//!   reads are enforced in the module that serves them, which the HTTPS
//!   listener shares (`kb_history`, `kb_query`), so one rule covers both
//!   surfaces;
//! - deliveries are enforced by the delivery gate.
//!
//! @ai-caution: [authz] Never add a read path for KB content without a
//! declaration here and a reader test. A reader must never be the one to find
//! out that a path was missed.

use super::method_authz::Method;
use super::*;

/// Who asks, for the published-view decision: the principal and, when the
/// request carries an IdP sign-in, the groups that sign-in holds. A draft-read
/// grant may name a group (Amendment 6, by group): it is read from the caller's
/// sign-in at each decision, never stored.
///
/// @ai-caution: [authz] Only [`Caller::signed_in`] carries groups. A caller
/// with no IdP sign-in (mTLS, the Unix socket, a daemon-issued token) holds
/// none, so a group grant gives it the published view: fail closed.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    pub principal: Option<&'a str>,
    pub groups: &'a [String],
}

impl<'a> Caller<'a> {
    /// A caller whose principal a key or a daemon token established: no groups.
    pub fn keyed(principal: Option<&'a str>) -> Self {
        Self {
            principal,
            groups: &[],
        }
    }

    /// A caller with a validated token: its principal, and its sign-in's
    /// groups when the token is an IdP's.
    pub fn signed_in(who: &'a crate::oauth_self_issue::ValidatedPrincipal) -> Self {
        Self {
            principal: Some(&who.principal),
            groups: who.sign_in.as_ref().map_or(&[], |s| s.groups.as_slice()),
        }
    }
}

/// How a surface honours the published view for a reader (A5 P3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReaderView {
    /// It serves a reader the published derivation.
    Published,
    /// A reader gets `published_view_only`, the same answer whatever the
    /// address.
    Refused,
    /// It carries no node content: membership, policy, the caller's own key.
    NoContent,
    /// A write or an administrative act: a reader (below editor) is already
    /// refused it by its role gate.
    RoleGated,
    /// It cannot reach a KB document at all (`DocScope::NonKbDocOnly`,
    /// `Enumerates`).
    NotKb,
}

/// The declaration for each collab method. Exhaustive by construction.
pub(super) fn reader_view(m: Method) -> ReaderView {
    use ReaderView::*;
    match m {
        Method::SyncStateVector
        | Method::SyncAwareness
        | Method::SyncFullState
        | Method::SyncDiff
        | Method::SyncResync => Refused,
        Method::SyncUpdate => RoleGated,

        Method::SyncShare
        | Method::DocsList
        | Method::DocsContent
        | Method::DocsStats
        | Method::DocsMetadata
        | Method::DocsSaveIntent
        | Method::DocsSaveCommitted
        | Method::DocsDelete
        | Method::DebugStats => NotKb,

        // The join admits a reader but sends it no document (kb_membership).
        Method::KbJoin => Published,
        Method::KbNodeFetch | Method::KbQueryGet | Method::KbQueryList => Published,
        // Answers from in-force revisions only (`review::published::resolve`).
        Method::KbQueryResolve => Published,
        // Searches in-force revisions only (`review::published_search`).
        Method::KbQuerySearch => Published,

        Method::KbHistoryList
        | Method::KbHistoryGet
        | Method::KbHistoryDiff
        | Method::KbHistoryVerify
        // Keyed by a content hash: the working copy's hash is an oracle.
        | Method::KbFetchArtifact
        // Derived from the working copy until a published derivation exists
        // (the owner, 2026-11-28: refused in the first phase).
        | Method::KbQueryGraph
        // the map reads every node of the KB and the KBs tied to it
        | Method::KbQueryFloorModel => Refused,

        // `kb/list` leaves a reader out of its draft-inclusive `node_count`;
        // `capabilities` describes the KB, not its content.
        Method::KbList
        | Method::KbLeave
        | Method::KbQueryCapabilities
        | Method::KbQueryMyWrappedKey
        | Method::KbQuerySelfToken => NoContent,
        // KB metadata, with no access check of their own (#1082): no node
        // content, and the collection subscription `kb/register` makes is
        // closed to a reader by the delivery gate.
        Method::KbRegister | Method::KbUnregister => NoContent,

        Method::KbShare
        | Method::KbNodeUpdate
        // ADR-125: the bin is an editor's (Edit gate in node_bin_reads)
        | Method::KbBinList
        | Method::KbBinPurges
        | Method::KbHistoryCheckpoint
        | Method::KbHistoryRollback
        | Method::KbCollectionOp
        | Method::KbClaimLease
        | Method::KbAddMember
        | Method::KbRemoveMember
        | Method::KbCollectionNodeAdd
        | Method::KbCollectionNodeRemove
        | Method::KbSetPolicy
        | Method::KbBlockPrincipal
        | Method::KbUnblockPrincipal
        | Method::KbBlocklist
        | Method::KbSetGovernance
        | Method::KbRename
        | Method::KbRevoke
        | Method::KbListPending
        | Method::KbApproveMember => RoleGated,
    }
}

/// Whether publication review is on for `kb_id`. A policy that cannot be read
/// reads as on: fail closed.
pub(crate) async fn review_on(doc_store: &DocStore, kb_id: &str) -> bool {
    let kb = kb_id.to_string();
    let on = doc_store
        .review_read(move |c| crate::review::store::policy(c, &kb).map(|p| p.review_enabled))
        .await;
    on.unwrap_or_else(|e| {
        warn!(kb_id, error = %e, "published view: review policy unreadable; read as on");
        true
    })
}

/// Which reader a caller is (A5 P1, Amendment 9 D2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    /// Published revisions only.
    Published,
    /// On the KB's draft-read list: as [`Reader::Published`] for a served
    /// node, and the working copy, read-only, for an unserved one. Every
    /// surface that does not decide per node serves it as a plain reader.
    Drafts,
}

/// Whether `principal` is a reader of `kb_id` now: [`reader`] is `Some`.
/// Surfaces with no per-node decision use this, so a draft reader is a reader
/// there (Amendment 9 D5).
pub(crate) async fn is_reader(
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    transport: Transport,
) -> bool {
    reader(doc_store, kb_id, caller, transport).await.is_some()
}

/// Which reader `principal` is of `kb_id` now (A5 P1): a MEMBER below
/// `editor` whom the KB admits to read over `transport`, on a plaintext KB
/// with review on; [`Reader::Drafts`] when its draft-read list names it
/// (Amendment 9 D2). Anyone the KB does not admit (a non-member, a blocked or
/// expired member, a transport the KB refuses) is not a reader: the access
/// gates refuse it with their own kind, and answering it
/// `published_view_only` would tell it the KB has review on. The loopback operator (no principal) is
/// trusted for every KB and is not a reader. A collection that cannot be read
/// makes no reader: every path that serves content needs the collection too,
/// and refuses without it, with its own kind (`kb_not_found`, …).
pub(crate) async fn reader(
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    transport: Transport,
) -> Option<Reader> {
    let principal = caller.principal?;
    let coll = load_collection(doc_store, kb_id).await.ok()?;
    // A non-member is no reader: the access check below refuses it.
    let role = member_role(doc_store, kb_id, &coll, principal).await.0;
    if role.is_some_and(|r| r.includes(SyncRole::Editor)) {
        return None;
    }
    let read = kb_access_with_coll(
        doc_store,
        kb_id,
        Some(principal),
        KbOp::Read,
        transport,
        Some(&coll),
    );
    if !matches!(read.await, Ok(AccessDecision::Allow)) {
        return None;
    }
    // E2E by the owner's signed switch only (#1111 review): this decision GRANTS
    // (a full member's view to a viewer), so the unsigned flag, which any writer
    // of the collection can set, must not make it. A KB review serves holds no
    // ciphertext the reader would need anyway.
    if doc_store.signed_e2e(kb_id, &coll).await {
        return None;
    }
    reader_by_policy(doc_store, kb_id, caller).await
}

/// With review on for `kb_id`, which reader its draft-read list makes `caller`
/// (A5 P1, Amendment 9 D2); `None` with review off. A policy that cannot be
/// read reads as on, with nobody on the list: fail closed.
async fn reader_by_policy(doc_store: &DocStore, kb_id: &str, caller: Caller<'_>) -> Option<Reader> {
    let kb = kb_id.to_string();
    let policy = doc_store
        .review_read(move |c| crate::review::store::policy(c, &kb))
        .await;
    match policy {
        Ok(p) if !p.review_enabled => None,
        Ok(p) if p.reads_drafts(caller) => Some(Reader::Drafts),
        Ok(_) => Some(Reader::Published),
        Err(e) => {
            warn!(kb_id, error = %e, "published view: review policy unreadable; read as on");
            Some(Reader::Published)
        }
    }
}

/// The refusal a reader gets, whatever it asked for.
pub(crate) fn refusal(kb_id: &str) -> McpError {
    McpError::published_view_only(format!(
        "KB '{kb_id}' shows readers its published pages only; this needs the editor role"
    ))
}

/// Every KB a request names: the KB of its `doc`, and its `kb_id`. A
/// handler reads one or the other (`sync/*` the document, `kb/fetch_artifact`
/// the id), so the request is judged on both: naming a second KB beside the
/// one a handler serves changes nothing.
fn kbs_named(params: &serde_json::Value) -> Vec<String> {
    let doc_kb = params
        .get("doc")
        .and_then(|v| v.as_str())
        .and_then(super::delivery_gate::kb_of);
    let id_kb = params
        .get("kb_id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let mut kbs: Vec<String> = doc_kb.into_iter().chain(id_kb).collect();
    kbs.dedup();
    kbs
}

/// The dispatcher's chokepoint for the `Refused` methods that are served in
/// this module's caller (`sync/*` on a KB document, `kb/fetch_artifact`). The
/// history and query methods are enforced where they are served (see the
/// module header). `None` lets the request through to its own gate.
pub(super) async fn refuse_reader(
    doc_store: &DocStore,
    method: Method,
    params: &serde_json::Value,
    (caller, transport): (Caller<'_>, Transport),
    id: &serde_json::Value,
) -> Option<JsonRpcResponse> {
    // Enforced where they are served, which the HTTPS listener shares: one
    // place per rule, never a second copy here.
    let shared = matches!(
        method,
        Method::KbHistoryList
            | Method::KbHistoryGet
            | Method::KbHistoryDiff
            | Method::KbHistoryVerify
            | Method::KbQueryGraph
            | Method::KbQueryFloorModel
    );
    if shared || reader_view(method) != ReaderView::Refused {
        return None;
    }
    for kb_id in kbs_named(params) {
        if is_reader(doc_store, &kb_id, caller, transport).await {
            info!(method = ?method, kb_id = %kb_id, "published view: a reader refused");
            return Some(JsonRpcResponse::error(id.clone(), refusal(&kb_id)));
        }
    }
    None
}

/// The declaration for the collab method named `name`, `None` for a name the
/// dispatcher does not route. For the test that sweeps every method.
#[cfg(test)]
pub(crate) fn declaration(name: &str) -> Option<ReaderView> {
    Method::parse(name).map(reader_view)
}
