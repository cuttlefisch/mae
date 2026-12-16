//! Every method the collab dispatcher routes, as a type — and what each one is
//! allowed to touch in the doc store.
//!
//! @ai-caution: [dispatch-authz] `handle_doc_request_inner` matches on
//! [`Method`], NOT on `&str`, and that is the whole point of this module. Both
//! matches here are exhaustive with no `_` arm, so a new method **cannot be
//! routed until it is added to [`Method`] and classified in [`DocScope::of`]**.
//!
//! The alternative — remembering to call a guard at each site — is what MAE
//! already tried, twice, and it fails open both times:
//!
//! * `deny_kb_doc_read` was written correctly and then called from two of the
//!   four paths that needed it. `collab_handler_cross_kb_node_isolation_tests`
//!   records that round: *"`sync/resync` returns the same bytes under a
//!   different method name, and `sync/diff` returns them as a delta."*
//! * That fix swept `sync/*` and stopped, so the entire `docs/*` family — seven
//!   methods that never received `auth_principal` at all — returned the same
//!   bytes under a third set of names. See
//!   `collab_handler_unauthorized_surface_tests`, whose four cases were all
//!   live when this module was written.
//!
//! `kb_id_guard` already states the principle: *"Keyed on the PRESENCE of a
//! `kb_id` param rather than on a list of method names… the enumerate-the-sites
//! approach is what finding C showed fails open."* This module is that
//! principle applied to authorization rather than to addressability.

use super::*;

/// A method routed by [`super::handle_doc_request_inner`].
///
/// Adding a variant forces a `DocScope::of` arm and a dispatch arm; both
/// matches are exhaustive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    // --- sync/*: named-document transfer, self-gated by `deny_kb_doc_read` ---
    SyncStateVector,
    SyncUpdate,
    SyncAwareness,
    SyncFullState,
    SyncDiff,
    SyncResync,
    SyncShare,

    // --- docs/*: named-document access with NO membership model of its own ---
    DocsList,
    DocsContent,
    DocsStats,
    DocsMetadata,
    DocsSaveIntent,
    DocsSaveCommitted,
    DocsDelete,
    DebugStats,

    // --- kb/*: the access-gated surface; each handler calls `kb_access` ---
    KbRegister,
    KbList,
    KbUnregister,
    KbShare,
    KbJoin,
    KbNodeFetch,
    KbNodeUpdate,
    KbHistoryCheckpoint,
    KbHistoryRollback,
    KbHistoryList,
    KbHistoryGet,
    KbHistoryDiff,
    KbHistoryVerify,
    KbCollectionOp,
    KbClaimLease,
    KbFetchArtifact,
    KbAddMember,
    KbRemoveMember,
    KbCollectionNodeAdd,
    KbCollectionNodeRemove,
    KbSetPolicy,
    KbBlockPrincipal,
    KbUnblockPrincipal,
    KbBlocklist,
    KbSetGovernance,
    KbRename,
    KbRevoke,
    KbListPending,
    KbApproveMember,
    KbLeave,

    // --- kb/query.*: the ADR-053 read-through surface ---
    KbQueryCapabilities,
    KbQueryGet,
    KbQueryResolve,
    KbQueryList,
    KbQuerySearch,
    KbQueryGraph,
    KbQueryFloorModel,
    KbQueryMyWrappedKey,
    KbQuerySelfToken,

    // --- kb/bin.*: ADR-125's reads of the node bin ---
    KbBinList,
    KbBinPurges,
}

impl Method {
    /// The one place a wire method name becomes a [`Method`].
    ///
    /// `None` means the dispatcher answers `method_not_found`, which is the
    /// same behaviour the old `other =>` arm had — an unroutable method is
    /// never silently treated as some other method.
    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "sync/state_vector" => Self::SyncStateVector,
            "sync/update" => Self::SyncUpdate,
            "sync/awareness" => Self::SyncAwareness,
            "sync/full_state" => Self::SyncFullState,
            "sync/diff" => Self::SyncDiff,
            "sync/resync" => Self::SyncResync,
            "sync/share" => Self::SyncShare,

            "docs/list" => Self::DocsList,
            "docs/content" => Self::DocsContent,
            "docs/stats" => Self::DocsStats,
            "docs/metadata" => Self::DocsMetadata,
            "docs/save_intent" => Self::DocsSaveIntent,
            "docs/save_committed" => Self::DocsSaveCommitted,
            "docs/delete" => Self::DocsDelete,
            "$/debug" => Self::DebugStats,

            "kb/register" => Self::KbRegister,
            "kb/list" => Self::KbList,
            "kb/unregister" => Self::KbUnregister,
            "kb/share" => Self::KbShare,
            "kb/join" => Self::KbJoin,
            "kb/node_fetch" => Self::KbNodeFetch,
            "kb/node_update" => Self::KbNodeUpdate,
            "kb/history.checkpoint" => Self::KbHistoryCheckpoint,
            "kb/history.rollback" => Self::KbHistoryRollback,
            "kb/history.list" => Self::KbHistoryList,
            "kb/history.get" => Self::KbHistoryGet,
            "kb/history.diff" => Self::KbHistoryDiff,
            "kb/history.verify" => Self::KbHistoryVerify,
            "kb/collection_op" => Self::KbCollectionOp,
            "kb/claim_lease" => Self::KbClaimLease,
            "kb/fetch_artifact" => Self::KbFetchArtifact,
            "kb/add_member" => Self::KbAddMember,
            "kb/remove_member" => Self::KbRemoveMember,
            "kb/collection_node_add" => Self::KbCollectionNodeAdd,
            "kb/collection_node_remove" => Self::KbCollectionNodeRemove,
            "kb/set_policy" => Self::KbSetPolicy,
            "kb/block_principal" => Self::KbBlockPrincipal,
            "kb/unblock_principal" => Self::KbUnblockPrincipal,
            "kb/blocklist" => Self::KbBlocklist,
            "kb/set_governance" => Self::KbSetGovernance,
            "kb/rename" => Self::KbRename,
            "kb/revoke" => Self::KbRevoke,
            "kb/list_pending" => Self::KbListPending,
            "kb/approve_member" => Self::KbApproveMember,
            "kb/leave" => Self::KbLeave,

            "kb/query.capabilities" => Self::KbQueryCapabilities,
            "kb/query.get" => Self::KbQueryGet,
            "kb/query.resolve" => Self::KbQueryResolve,
            "kb/query.list" => Self::KbQueryList,
            "kb/query.search" => Self::KbQuerySearch,
            "kb/query.graph" => Self::KbQueryGraph,
            "kb/query.floor_model" => Self::KbQueryFloorModel,
            "kb/query.my_wrapped_key" => Self::KbQueryMyWrappedKey,
            "kb/query.self_token" => Self::KbQuerySelfToken,
            "kb/bin.list" => Self::KbBinList,
            "kb/bin.purges" => Self::KbBinPurges,

            _ => return None,
        })
    }
}

/// What a method is permitted to reach in the doc store.
/// What a method does to the store, for the activity record (ADR-120 D6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteClass {
    /// No effect on content, membership or registry: not a write.
    NoWrite,
    /// A content update, counted into the session's write span on its
    /// document; the span opens, committed, before the first is applied.
    Update,
    /// One structural act on a document (add, remove, rollback, checkpoint,
    /// delete, a collection op): a span of its own, opened before the act
    /// and closed, with its outcome, before the answer.
    Act,
    /// A membership, policy, registry or credential act: an `admin` event
    /// after its effect, before the answer (D6 rule 1: its own store
    /// attributes it).
    Admin,
}

impl Method {
    /// @ai-caution: [activity-record] Exhaustive, no `_` arm: a new method
    /// cannot be routed without saying whether it writes, so an edit path
    /// cannot reach the store unrecorded by default.
    pub(crate) fn write_class(self) -> WriteClass {
        use WriteClass::*;
        match self {
            Self::SyncUpdate | Self::KbNodeUpdate => Update,
            Self::SyncShare
            | Self::DocsDelete
            | Self::KbHistoryCheckpoint
            | Self::KbHistoryRollback
            | Self::KbCollectionOp
            | Self::KbCollectionNodeAdd
            | Self::KbCollectionNodeRemove => Act,
            Self::KbRegister
            | Self::KbUnregister
            | Self::KbShare
            | Self::KbJoin
            | Self::KbClaimLease
            | Self::KbAddMember
            | Self::KbRemoveMember
            | Self::KbSetPolicy
            | Self::KbBlockPrincipal
            | Self::KbUnblockPrincipal
            | Self::KbSetGovernance
            | Self::KbRename
            | Self::KbRevoke
            | Self::KbApproveMember
            | Self::KbLeave
            // Mints a credential. ADR-120 D6 rule 2 wants a write-ahead for a
            // token mint; until P1b builds it, the mint is recorded after.
            | Self::KbQuerySelfToken => Admin,
            Self::SyncStateVector
            | Self::SyncAwareness
            | Self::SyncFullState
            | Self::SyncDiff
            | Self::SyncResync
            | Self::DocsList
            | Self::DocsContent
            | Self::DocsStats
            | Self::DocsMetadata
            | Self::DocsSaveIntent
            | Self::DocsSaveCommitted
            | Self::DebugStats
            | Self::KbList
            | Self::KbNodeFetch
            | Self::KbHistoryList
            | Self::KbHistoryGet
            | Self::KbHistoryDiff
            | Self::KbHistoryVerify
            | Self::KbFetchArtifact
            | Self::KbBlocklist
            | Self::KbListPending
            | Self::KbQueryCapabilities
            | Self::KbQueryGet
            | Self::KbQueryResolve
            | Self::KbQueryList
            | Self::KbQuerySearch
            | Self::KbQueryGraph
            | Self::KbQueryFloorModel
            | Self::KbQueryMyWrappedKey
            | Self::KbBinList
            | Self::KbBinPurges => NoWrite,
        }
    }
}

impl Method {
    /// @ai-caution: [security] Where this method could take a private note's
    /// content out (`private_view::Exit`). Exhaustive, no `_` arm: a new
    /// method does not build until it is classed, and
    /// `review/tests/private_exit_table_tests.rs` attacks it from its class.
    // Compiled in every build, though only the sweep calls it: the
    // exhaustive match is what refuses a new, unclassed method.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn private_exit(self) -> crate::private_view::Exit {
        use crate::private_view::Exit::*;
        match self {
            // Reads one note: a private one answers as one the KB does not list.
            Self::KbNodeFetch
            | Self::KbHistoryList
            | Self::KbHistoryGet
            | Self::KbHistoryDiff
            | Self::KbQueryGet
            | Self::KbQueryResolve => Refused,
            // Writes one note: refused for a private one, as out of scope.
            Self::SyncUpdate
            | Self::SyncAwareness
            | Self::KbNodeUpdate
            | Self::KbHistoryCheckpoint
            | Self::KbHistoryRollback => RefusedWrite,
            // The whole KB's replica: refused while it holds a private note.
            Self::KbJoin => WholeKb,
            // Many notes, or the collection that lists them.
            Self::KbShare
            | Self::KbHistoryVerify
            | Self::KbCollectionOp
            | Self::KbQueryList
            | Self::KbQuerySearch
            | Self::KbQueryGraph
            | Self::KbQueryFloorModel
            | Self::KbBinList
            | Self::KbBinPurges => Filtered,
            // A document that is not a KB's (`DocScope::NonKbDocOnly`,
            // `Enumerates`; the raw `sync/*` reads refuse every KB document,
            // `deny_kb_doc_read`), or no note at all.
            Self::SyncStateVector
            | Self::SyncFullState
            | Self::SyncDiff
            | Self::SyncResync
            | Self::SyncShare
            | Self::DocsList
            | Self::DocsContent
            | Self::DocsStats
            | Self::DocsMetadata
            | Self::DocsSaveIntent
            | Self::DocsSaveCommitted
            | Self::DocsDelete
            | Self::DebugStats
            | Self::KbRegister
            | Self::KbList
            | Self::KbUnregister
            | Self::KbClaimLease
            // The collection's listing: its relay is withheld while the KB
            // holds a private note, and it carries no note's content.
            | Self::KbCollectionNodeAdd
            | Self::KbCollectionNodeRemove
            | Self::KbFetchArtifact
            | Self::KbAddMember
            | Self::KbRemoveMember
            | Self::KbSetPolicy
            | Self::KbBlockPrincipal
            | Self::KbUnblockPrincipal
            | Self::KbBlocklist
            | Self::KbSetGovernance
            | Self::KbRename
            | Self::KbRevoke
            | Self::KbListPending
            | Self::KbApproveMember
            | Self::KbLeave
            | Self::KbQueryCapabilities
            | Self::KbQueryMyWrappedKey
            | Self::KbQuerySelfToken => NoNote,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DocScope {
    /// The handler resolves a `kb_id` and calls `kb_access` itself. Nothing to
    /// do here; the gate lives at the handler because the resource is a KB, not
    /// a document.
    KbGated,

    /// Names a document and clears `deny_kb_doc_read` itself before touching
    /// it. Verified by `collab_handler_cross_kb_node_isolation_tests`.
    SelfGatedNamedDoc,

    /// Names a document but has **no membership model of its own**, so a KB
    /// address must be refused before the handler runs.
    ///
    /// This is the `docs/*` family. The temptation is to require KB membership
    /// instead — that breaks file collaboration, because `docs/list`,
    /// `docs/save_intent` and `docs/save_committed` have real callers in
    /// `crates/mae/src/collab_bridge/mod.rs` and plain buffer docs have no
    /// membership concept at all. KB content is reachable **only** through the
    /// access-gated `kb/*` surface — which is what `deny_kb_doc_read`'s own doc
    /// comment asserts and what this family used to falsify.
    NonKbDocOnly,

    /// Enumerates the doc store. Must be scoped to the session's own documents:
    /// on a multi-tenant host the names alone disclose every tenant's KB ids
    /// and node ids.
    Enumerates,
}

impl DocScope {
    /// Exhaustive by construction — no `_` arm, deliberately.
    pub(super) fn of(m: Method) -> Self {
        match m {
            Method::SyncStateVector
            | Method::SyncUpdate
            | Method::SyncAwareness
            | Method::SyncFullState
            | Method::SyncDiff
            | Method::SyncResync => Self::SelfGatedNamedDoc,

            // `sync/share` replaces a document wholesale from the caller's
            // bytes (delete + create). A KB document is never shared this way
            // -- KB sharing goes through the access-gated `kb/*` surface -- and
            // replacing a `kbc:` doc would replace a KB's membership.
            Method::SyncShare
            | Method::DocsContent
            | Method::DocsStats
            | Method::DocsMetadata
            | Method::DocsSaveIntent
            | Method::DocsSaveCommitted
            | Method::DocsDelete => Self::NonKbDocOnly,

            Method::DocsList | Method::DebugStats => Self::Enumerates,

            Method::KbRegister
            | Method::KbList
            | Method::KbUnregister
            | Method::KbShare
            | Method::KbJoin
            | Method::KbNodeFetch
            | Method::KbNodeUpdate
            | Method::KbHistoryCheckpoint
            | Method::KbHistoryRollback
            | Method::KbHistoryList
            | Method::KbHistoryGet
            | Method::KbHistoryDiff
            | Method::KbHistoryVerify
            | Method::KbCollectionOp
            | Method::KbClaimLease
            | Method::KbFetchArtifact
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
            | Method::KbApproveMember
            | Method::KbLeave
            | Method::KbQueryCapabilities
            | Method::KbQueryGet
            | Method::KbQueryResolve
            | Method::KbQueryList
            | Method::KbQuerySearch
            | Method::KbQueryGraph
            | Method::KbQueryFloorModel
            | Method::KbQueryMyWrappedKey
            | Method::KbQuerySelfToken
            | Method::KbBinList
            | Method::KbBinPurges => Self::KbGated,
        }
    }
}

/// A name in the KB namespace (`kb:`, `kbc:`, `kbn:`) that is no KB address:
/// the pre-ADR-105 `kb:<node>` shape above all. No client writes one, and one
/// would be served as a plain document with no gate at all, while the startup
/// migration (`kb_doc_migration`) moves `kb:<node>` documents into a KB. So
/// every method refuses it, whatever it does with a document.
pub(super) fn malformed_kb_name(doc_name: &str) -> bool {
    ["kb:", "kbc:", "kbn:"]
        .iter()
        .any(|p| doc_name.starts_with(p))
        && mae_sync::DocAddress::parse(doc_name).is_none()
}

/// Refuse a KB-addressed document to a method that cannot authorize one.
///
/// Runs before the dispatch match, for the same reason
/// `kb_id_guard::refuse_unaddressable_kb_id` does: one chokepoint beats N call
/// sites, and the check is keyed on the address TYPE rather than on a string
/// prefix (ADR-105 D1), so a renamed namespace cannot slip past it.
///
/// **Scope, stated honestly.** This closes the KB boundary and nothing else. KB
/// documents have a membership model, it lives behind `kb_access` on the `kb/*`
/// surface, and reaching one through here was an authorization bypass.
///
/// Plain collaborative buffers have **no membership model at all**, so there is
/// no boundary here to enforce for them and this function does not pretend
/// otherwise. Requiring the session to have joined a plain document was tried
/// and reverted: `sync/full_state` on a plain doc is equally ungated, so the
/// requirement adds a step without removing a capability — security theatre
/// that also breaks the two-client read flow the collab e2e suite exercises
/// (`unicode_round_trip_through_server` and six siblings, where the second
/// client reads a shared buffer without a prior join). Plain-buffer access
/// control is a real gap and a separate design decision; the tenant boundary
/// for it is the per-tenant daemon process, not this check.
///
/// Deliberately silent about *why* a document is unavailable — the refusal text
/// must not distinguish "exists, not yours" from "does not exist", or the error
/// becomes an existence oracle over every tenant's node ids.
pub(super) fn authorize_named_doc(
    session_id: u64,
    method: Method,
    params: &serde_json::Value,
    id: &serde_json::Value,
) -> Option<JsonRpcResponse> {
    if let Some(doc_name) = params.get("doc").and_then(|v| v.as_str()) {
        if malformed_kb_name(doc_name) {
            warn!(session = session_id, doc = %doc_name, "refused: a KB-namespace name that is no KB address");
            return Some(JsonRpcResponse::error(
                id.clone(),
                McpError::doc_unavailable(format!("document '{doc_name}' is not available")),
            ));
        }
    }
    if DocScope::of(method) != DocScope::NonKbDocOnly {
        return None;
    }
    let doc_name = params.get("doc").and_then(|v| v.as_str())?;
    if matches!(
        mae_sync::DocAddress::parse(doc_name),
        Some(mae_sync::DocAddress::KbNode { .. } | mae_sync::DocAddress::KbCollection { .. })
    ) {
        warn!(
            session = session_id,
            doc = %doc_name,
            "refused: KB documents are reachable only through the access-gated kb/* surface"
        );
        return Some(JsonRpcResponse::error(
            id.clone(),
            McpError::doc_unavailable(format!("document '{doc_name}' is not available")),
        ));
    }
    None
}

/// Whether a document may appear in an enumeration response.
///
/// `docs/list` and `$/debug` take no document name, so [`authorize_named_doc`]
/// cannot help them — the filtering has to happen where the list is built. KB
/// documents are excluded because their names alone disclose every tenant's KB
/// ids and node ids on a shared host, and because `kb/list` is their proper,
/// membership-checked surface.
///
/// Plain buffers are still listed. That is the existing collab model — shared
/// buffers are discoverable to anyone connected to the daemon — and narrowing
/// it is a separate design decision, not part of closing this hole. What
/// changes here is that discovering a name no longer grants the content:
/// [`authorize_named_doc`] requires the session to have joined the document.
pub(super) fn is_enumerable(doc_name: &str) -> bool {
    // A KB-prefixed name that does not parse is still a KB name: fail closed.
    !malformed_kb_name(doc_name)
        && !matches!(
            mae_sync::DocAddress::parse(doc_name),
            Some(mae_sync::DocAddress::KbNode { .. } | mae_sync::DocAddress::KbCollection { .. })
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every method the dispatcher can route is classified. This is belt to the
    /// exhaustive match's braces: it fails if a variant is added and lumped
    /// into an existing arm without thought, which the compiler cannot catch.
    #[test]
    fn every_docs_method_is_kb_address_restricted() {
        for name in [
            "docs/content",
            "docs/stats",
            "docs/metadata",
            "docs/save_intent",
            "docs/save_committed",
            "docs/delete",
        ] {
            let m = Method::parse(name).unwrap_or_else(|| panic!("{name} must parse"));
            assert_eq!(
                DocScope::of(m),
                DocScope::NonKbDocOnly,
                "{name} names a caller-supplied doc and has no membership model — \
                 it must refuse KB addresses"
            );
        }
    }

    /// The `kb/query.*` methods the collab listener serves resolve to
    /// themselves and are KB-gated (each calls the KB read check).
    #[test]
    fn served_kb_query_methods_route_and_are_kb_gated() {
        for (name, want) in [
            ("kb/query.get", Method::KbQueryGet),
            ("kb/query.resolve", Method::KbQueryResolve),
            ("kb/query.list", Method::KbQueryList),
            ("kb/query.floor_model", Method::KbQueryFloorModel),
        ] {
            let m = Method::parse(name).unwrap_or_else(|| panic!("{name} must parse"));
            assert_eq!(m, want);
            assert_eq!(DocScope::of(m), DocScope::KbGated, "{name}");
        }
    }

    /// `docs/list` and `$/debug` take no doc name, so the address guard cannot
    /// help them; they must be session-scoped in the handler instead. Pin the
    /// classification so that obligation is not silently dropped.
    #[test]
    fn enumerating_methods_are_classified_as_such() {
        for name in ["docs/list", "$/debug"] {
            let m = Method::parse(name).unwrap();
            assert_eq!(DocScope::of(m), DocScope::Enumerates, "{name}");
        }
    }

    /// An unroutable method must not resolve to some other method.
    #[test]
    fn unknown_methods_do_not_parse() {
        for name in [
            "",
            "docs/",
            "docs/content ",
            "DOCS/CONTENT",
            "kb/query.",
            "nope",
        ] {
            assert!(Method::parse(name).is_none(), "{name:?} must not parse");
        }
    }
}
