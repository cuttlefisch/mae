//! `kb/query.*` RPC method implementations (ADR-053/Phase G, #382) — the live
//! scoped read-through KB query surface served by the OAuth HTTPS listener
//! (`daemon/src/oauth.rs`). Reuses `collab_handler`'s `check_kb_read_access`
//! (Read-only gate) and `load_collection`, and `DocStore`'s existing
//! `kbc:{kb_id}`/`kb:{node_id}` document model — the SAME data a hub-hosted,
//! collaboratively-shared KB uses. Deliberately NOT `daemon/src/handler.rs`'s
//! `KbQueryLayer`/`CozoKbStore` — that machinery serves the daemon's
//! locally-federated KB instances, a structurally different data model (see
//! ADR-053's Implementation-note addendum).
//!
//! Encryption-aware by construction: every method resolves `Encryption::{None|
//! E2e}` from the KB's SIGNED op-log (`membership::derive_encryption` — the
//! trustworthy source; the unsigned collection-doc flag is spoofable by a
//! relay and never consulted here) before touching any node content, and
//! branches accordingly. For `Encryption::E2e`, `search`/`graph` never even
//! attempt server-side plaintext operations — this is a structural property
//! of the code path taken, not a runtime check that could be bypassed.
//!
//! Lives in the `mae-daemon` LIBRARY crate (ADR-067 Phase D1), not the binary
//! crate — moved here specifically so the mTLS collab handler
//! (`crate::collab_handler`, itself lib-crate-only) can call `dispatch`
//! directly as a sibling module. A binary crate can depend on its own lib
//! crate but never the reverse, so this module could not stay bin-crate-
//! private once a second, lib-crate caller needed it; `daemon/src/oauth.rs`
//! (still bin-crate-private) reaches it as `mae_daemon::kb_query::dispatch`,
//! the same pattern it already uses for `mae_daemon::collab_handler`/
//! `mae_daemon::doc_store`. Every dependency this module has was already
//! either lib-crate-local or an external shared crate — this was a pure code
//! move, no behavior change.

use crate::collab_handler::published_view::Caller;
use crate::collab_handler::{self, AccessDecision};
use crate::doc_store::DocStore;
use crate::review::published_search::search as published_search;
use mae_mcp::protocol::McpError;
use mae_sync::encoding::update_to_base64;
use mae_sync::kb::{Encryption, KbCollectionDoc, KbNodeDoc, Transport};
use mae_sync::membership;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// One edge a node's text declares (#1119): its target, relation and origin
/// (`body`, `continuation` or `property`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Edge {
    dst: String,
    rel: String,
    origin: &'static str,
}

impl Edge {
    fn json(&self) -> Value {
        json!({"dst": self.dst, "rel": self.rel, "origin": self.origin})
    }
}

/// The edges `doc`'s text declares under `reading`, by the derivation the
/// store writes its rows with (`mae_kb::node_edges`, ADR-029/030), so the
/// editor, the projector and this surface give one answer (#1119). The node
/// document's own `links` field is ADR-101's, for machine-made edges, and no
/// inline link is ever written there: reading it served every KB edge-less.
fn doc_edges(doc: &KbNodeDoc, reading: mae_kb::PropertyEdgeReading) -> Vec<Edge> {
    let node =
        mae_kb::Node::from_crdt_doc(doc, mae_kb::NodeKind::Note, mae_kb::NodeSource::Federation);
    let origins: HashMap<(String, String), &'static str> =
        mae_kb::CozoKbStore::derived_links_full(&node)
            .into_iter()
            .map(|e| ((e.dst, e.rel_type), e.origin))
            .collect();
    let mut edges: Vec<Edge> = mae_kb::node_edges(&node, reading)
        .into_iter()
        .map(|l| {
            let origin = origins
                .get(&(l.dst.clone(), l.rel_type.clone()))
                .copied()
                .unwrap_or(mae_kb::org_ingest::ORIGIN_PROPERTY);
            Edge {
                dst: l.dst,
                rel: l.rel_type,
                origin,
            }
        })
        .collect();
    // ADR-101's structured edges, in the node document's own `links` field:
    // today only a rebirth or an assign copies a node's links there, so they
    // are the text's again and add nothing; any other target is kept, marked.
    for dst in doc.links() {
        if !edges.iter().any(|e| e.dst == dst) {
            edges.push(Edge {
                dst,
                rel: "references".into(),
                origin: "structured",
            });
        }
    }
    edges
}

/// The optional `reading` param (ADR-121 D1): `declared` (the default: what
/// the text's links say) or `all` (also the drawer's property edges).
fn reading_param(params: &Value) -> Result<mae_kb::PropertyEdgeReading, McpError> {
    match optional_str(params, "reading")? {
        None | Some("declared") => Ok(mae_kb::PropertyEdgeReading::Declared),
        Some("all") => Ok(mae_kb::PropertyEdgeReading::All),
        Some(other) => Err(McpError::invalid_params(
            "reading",
            format!("unknown reading '{other}' (expected 'declared' or 'all')"),
        )),
    }
}

/// Each target once, in first-occurrence order: the `links` id list.
fn targets(edges: &[Edge]) -> Vec<String> {
    let mut seen = HashSet::new();
    edges
        .iter()
        .filter(|e| seen.insert(e.dst.clone()))
        .map(|e| e.dst.clone())
        .collect()
}

#[path = "kb_query_drafts.rs"]
mod drafts;
#[path = "kb_query_node_fields.rs"]
mod node_fields;
#[path = "kb_query_targets.rs"]
mod targets;
pub(crate) use drafts::{mark, reader_get, Asked, PUBLISHED, WORKING};
pub(crate) use node_fields::{blob_url, content_fields};

/// Default cap on one `kb/query.get` body: the node size backstop
/// (`[collab.sync] max_document_size_bytes`, ADR-109 D6), so a stock daemon
/// returns every node whole — a reader renders a node, and refuses a
/// truncated one. ADR-053's "a get must not be a disguised bulk-content
/// vector" is about MANY nodes, which the scan and result caps bound; one
/// node is bounded by D6. An operator restricting live-query-only members
/// (ADR-067) can still set it lower, and `body_truncated` then says so.
/// Was 64 KiB, which truncated real notes (the largest measured: 320 KB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 10_485_760;

/// `KbQueryLimits::search_max_nodes`' default, from measurement
/// (`docs/research/kb-search-scaling.md`, #1229): 10,000 average pages search
/// in under 0.3 s (p95) on a 4-core server, and fit the page-index cache
/// (`search_index::MAX_BYTES`). Past about 20,000 average pages the cache
/// overflows on every search and time goes superlinear (10 s at 50,000), so
/// raising this needs the cache raised with it.
pub const DEFAULT_SEARCH_MAX_NODES: usize = 10_000;

/// Per-call caps (ADR-053 decision 3) — config-driven (principle #7), never
/// hardcoded; threaded in from `OAuthConfig`'s `kb_query_*` fields.
#[derive(Debug, Clone, Copy)]
pub struct KbQueryLimits {
    pub max_body_bytes: usize,
    pub max_scan_nodes: usize,
    /// Most nodes one `kb/query.search` examines (B4): a search ranks the
    /// whole KB, so it reads every node up to this bound, and says
    /// `truncated` past it. Its own bound, not `max_scan_nodes`, which also
    /// caps the link walks and the site.
    pub search_max_nodes: usize,
    /// Most results one page of `kb/query.search` returns; `offset` pages on.
    pub max_search_results: usize,
    /// Most nodes `kb/query.floor_model` reads (the map's and its tied KBs'
    /// together) before it refuses: a model is never partial.
    pub max_model_nodes: usize,
    /// Most port rows (ADR-121 Amendment 1, E3) a `kb/query.floor_model`
    /// answer gives before it refuses: never truncated either.
    pub max_model_ports: usize,
}

impl Default for KbQueryLimits {
    /// Mirrors `OAuthConfig`'s own hardcoded defaults (`daemon/src/config.rs`)
    /// — real, sane limits, never `0`/unbounded. Used by both the OAuth
    /// listener's own config-derived construction (when `[oauth]` is absent
    /// from `daemon.toml` entirely) and the many call sites across the test
    /// suite that need *some* real limits but aren't testing the limits
    /// themselves (ADR-067 Phase D2 — added when mTLS wiring introduced a
    /// second production caller, multiplying how many test call sites
    /// needed a `KbQueryLimits` value).
    fn default() -> Self {
        KbQueryLimits {
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            max_scan_nodes: 500,
            search_max_nodes: DEFAULT_SEARCH_MAX_NODES,
            max_search_results: 20,
            max_model_nodes: crate::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
            max_model_ports: crate::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
        }
    }
}

/// Every method [`dispatch`] serves. The activity record classes each one
/// (ADR-120 D1), and a test holds this list to the dispatcher's own arms.
pub const METHODS: &[&str] = &[
    "kb/query.my_kbs",
    "kb/query.capabilities",
    "kb/query.get",
    "kb/query.resolve",
    "kb/query.revisions",
    "kb/query.search",
    "kb/query.graph",
    "kb/query.my_wrapped_key",
    "kb/query.links",
    "kb/query.titles",
    "kb/query.list",
    "kb/query.neighborhood",
    "kb/query.agenda",
    "kb/query.health",
    "kb/query.floor_model",
];

/// Dispatch one `kb/query.*` method. `principal` is always `Some` in
/// practice — the caller has already validated a bearer token before
/// reaching here — but kept as `Option` to match `check_kb_read_access`'s
/// own signature exactly, so this boundary never silently reinterprets it.
pub async fn dispatch(
    method: &str,
    params: &Value,
    doc_store: &DocStore,
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let mut got = dispatch_one(method, params, doc_store, caller, limits).await?;
    if !targets::wanted(method, params) {
        return Ok(got);
    }
    // Each target is read by the caller's own `get`; its body is not wanted,
    // only whether it answers. A page asked for published has its targets read
    // published; otherwise each target's own node decides what the caller
    // reads of it (a page's working view is not its targets').
    let view = params
        .get("view")
        .filter(|v| v.as_str() == Some("published"))
        .cloned();
    let nested = KbQueryLimits {
        max_body_bytes: 0,
        ..limits
    };
    let get_one = |kb: String, id: String| {
        let mut p = json!({"kb_id": kb, "node_id": id});
        if let Some(v) = &view {
            p["view"] = v.clone();
        }
        async move {
            dispatch_one("kb/query.get", &p, doc_store, caller, nested)
                .await
                .ok()
        }
    };
    let extra = targets::resolve(doc_store, &got, limits.max_scan_nodes, get_one).await;
    if let Some(o) = got.as_object_mut() {
        o.extend(extra);
    }
    Ok(got)
}

/// [`dispatch`] without `get`'s `targets`.
async fn dispatch_one(
    method: &str,
    params: &Value,
    doc_store: &DocStore,
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    // The one method not about a single KB: answered before `kb_id` is required.
    if method == "kb/query.my_kbs" {
        return my_kbs(doc_store, principal).await;
    }
    let kb_id = required_str(params, "kb_id")?.to_string();
    // ADR-113 Amendment 5: a reader of a review-enabled KB has the published
    // view only, whatever it asks for.
    // A draft reader (Amendment 9) is a reader here, deciding per node.
    let reader =
        collab_handler::published_view::reader(doc_store, &kb_id, caller, Transport::Hub).await;
    let answer = match reader {
        Some(kind) => {
            reader_dispatch(method, params, doc_store, (&kb_id, kind), caller, limits).await
        }
        None => member_dispatch(method, params, doc_store, &kb_id, caller, limits).await,
    };
    answer.map_err(|e| no_existence_oracle(e, &kb_id, principal))
}

/// @ai-caution: [access-control] To a signed-in caller, a KB that does not
/// exist is refused exactly as one they are not a member of: the same kind,
/// code, message and data, so `kb/query.*` is no oracle for which KB ids exist.
/// The gate refuses a non-member before anything else (`role_decision`), so
/// this is the only other answer a stranger could get. The operator (`None`:
/// the `none`/loopback auth mode) keeps `kb_not_found`, and a caller asks
/// `kb/query.my_kbs` for the KBs it can read.
fn no_existence_oracle(e: McpError, kb_id: &str, principal: Option<&str>) -> McpError {
    let kind = e
        .data
        .as_deref()
        .and_then(|d| d.get("kind"))
        .and_then(Value::as_str);
    if principal.is_some() && kind == Some("kb_not_found") {
        return collab_handler::Refusal::not_member(format!("not a member of KB '{kb_id}'")).into();
    }
    e
}

/// A member's `kb/query.get`: the published revision when it asked for that
/// and there is one (ADR-113 D5), else the working copy.
async fn member_get(
    doc_store: &DocStore,
    kb_id: &str,
    params: &Value,
    caller: Caller<'_>,
    limits: KbQueryLimits,
    published: bool,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let node_id = required_node_id(params)?;
    let reading = reading_param(params)?;
    if published {
        let p = &crate::review::published::get;
        if let Some(mut v) = p(doc_store, kb_id, &node_id, principal, limits.max_body_bytes).await?
        {
            mark(&mut v, drafts::PUBLISHED);
            return Ok(v);
        }
    }
    let mut v = get(
        doc_store,
        kb_id,
        &node_id,
        principal,
        limits.max_body_bytes,
        reading,
    )
    .await?;
    mark(&mut v, drafts::WORKING);
    Ok(v)
}

/// `kb/query.*` about one KB, for anyone but a reader: every view, as the
/// KB's access gates allow.
async fn member_dispatch(
    method: &str,
    params: &Value,
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let kb_id = kb_id.to_string();
    // ADR-113 D5: `view` (`list` reads it in `dispatch_scanning`).
    let published = method == "kb/query.get" && crate::review::published::wants_published(params)?;

    match method {
        "kb/query.capabilities" => {
            let map_cap = Some(limits.max_model_nodes);
            capabilities(doc_store, &kb_id, principal, (map_cap, false)).await
        }
        // ADR-113 D5: a revision, whatever its state, by its id.
        "kb/query.get" if names_revision(params) => {
            crate::review::query_get_revision(
                doc_store,
                &kb_id,
                caller,
                params,
                limits.max_body_bytes,
            )
            .await
        }
        "kb/query.revisions" => {
            crate::review::query_revisions(doc_store, &kb_id, caller, params).await
        }
        "kb/query.get" => member_get(doc_store, &kb_id, params, caller, limits, published).await,
        "kb/query.resolve" => {
            let published = crate::review::published::wants_published(params)?;
            let got = member_get(doc_store, &kb_id, params, caller, limits, published);
            Ok(resolved(&got.await?))
        }
        "kb/query.search" => {
            let query = required_str(params, "query")?.to_string();
            let bounds = search_bounds(params, limits)?;
            if crate::review::published::wants_published(params)? {
                let found = published_search(doc_store, &kb_id, &query, bounds, (principal, false));
                if let Some(v) = found.await? {
                    return Ok(v);
                }
            }
            let mut found = search(doc_store, &kb_id, &query, bounds, principal).await?;
            drafts::mark_each(&mut found, "results", drafts::WORKING);
            Ok(found)
        }
        "kb/query.graph" => {
            let reading = reading_param(params)?;
            graph(doc_store, &kb_id, principal, limits.max_scan_nodes, reading).await
        }
        "kb/query.my_wrapped_key" => my_wrapped_key(doc_store, &kb_id, principal).await,
        other => dispatch_scanning(other, params, doc_store, &kb_id, caller, limits).await,
    }
}

/// A search's `limit`, clamped, its `offset` (default 0), and the scan cap.
fn search_bounds(
    params: &Value,
    limits: KbQueryLimits,
) -> Result<crate::review::published_search::Bounds, McpError> {
    // Clamped, not refused, below 1: the editor's hub client passes its
    // caller's limit through and documents the clamp.
    let limit = optional_u64(params, "limit")?
        .map_or(limits.max_search_results, saturating_usize)
        // `.min().max()`, NOT `.clamp(1, max)`: clamp PANICS when min > max,
        // so a config with `max_search_results = 0` would abort the daemon
        // instead of returning one result.
        .min(limits.max_search_results)
        .max(1);
    let offset = optional_u64(params, "offset")?.map_or(0, saturating_usize);
    Ok(crate::review::published_search::Bounds {
        limit,
        offset,
        max_scan_nodes: limits.search_max_nodes,
    })
}

/// Whether a `kb/query.get` names a revision (ADR-113 D5) rather than a
/// view of the node.
fn names_revision(params: &Value) -> bool {
    params.get("revision").is_some_and(|v| !v.is_null())
}

/// `kb/query.*` for a reader of a review-enabled KB (ADR-113 Amendment 5 P4).
/// Deny by default: the methods that carry no node content, and the published
/// reads, search among them; every other method, the working view included, is
/// refused. The other derived methods (graph, links, titles, neighbourhood,
/// agenda, health) are refused until a published derivation exists (the
/// owner, 2026-11-28). `kb/query.revisions` and `get {revision}` hold readers to
/// published revisions themselves (`review::reads`).
async fn reader_dispatch(
    method: &str,
    params: &Value,
    doc_store: &DocStore,
    (kb_id, kind): (&str, collab_handler::published_view::Reader),
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    use collab_handler::published_view::Reader;
    let principal = caller.principal;
    let refused = || Err(collab_handler::published_view::refusal(kb_id));
    let working = params.get("view").and_then(Value::as_str) == Some("working");
    let p = crate::review::published::wants_published(params);
    // Asked for the published view, a draft reader is answered as a reader.
    let asked_published = matches!(p, Ok(true));
    // Amendment 9 D4: a draft reader's get and resolve decide `working` per
    // node; its list and search are the published view's plus the unserved.
    let per_node = kind == Reader::Drafts && matches!(method, "kb/query.get" | "kb/query.resolve");
    let drafts = kind == Reader::Drafts && !asked_published;
    match method {
        // A reader's search is the published view's, so `searchable` stands;
        // the floor model is refused to a reader, so `floor_map` is false.
        "kb/query.capabilities" => capabilities(doc_store, kb_id, principal, (None, true)).await,
        "kb/query.my_wrapped_key" => my_wrapped_key(doc_store, kb_id, principal).await,
        "kb/query.revisions" => {
            crate::review::query_revisions(doc_store, kb_id, caller, params).await
        }
        "kb/query.get" if names_revision(params) => {
            crate::review::query_get_revision(
                doc_store,
                kb_id,
                caller,
                params,
                limits.max_body_bytes,
            )
            .await
        }
        "kb/query.get" | "kb/query.resolve" | "kb/query.list" | "kb/query.search"
            if working && !per_node =>
        {
            refused()
        }
        "kb/query.resolve" | "kb/query.get" => {
            p?;
            let id = required_node_id(params)?;
            let read = (kind, Asked::of(params)?, reading_param(params)?);
            let v = reader_get(
                doc_store,
                kb_id,
                &id,
                principal,
                limits.max_body_bytes,
                read,
            );
            let v = v.await?;
            Ok(match method {
                "kb/query.resolve" => resolved(&v),
                _ => v,
            })
        }
        "kb/query.list" => {
            p?;
            let n = limits.max_scan_nodes;
            let after = optional_str(params, "after")?;
            let limit = optional_count(params, "limit")?
                .map_or(n, |l| l.min(n))
                .max(1);
            let list = match drafts {
                true => drafts::list(doc_store, kb_id, after, limit, principal).await?,
                false => {
                    crate::review::published::list(doc_store, kb_id, after, limit, principal)
                        .await?
                }
            };
            match list {
                Some(v) => Ok(v),
                None => refused(),
            }
        }
        "kb/query.search" => {
            p?;
            let query = required_str(params, "query")?;
            let bounds = search_bounds(params, limits)?;
            let found = published_search(doc_store, kb_id, query, bounds, (principal, drafts));
            match found.await? {
                Some(v) => Ok(v),
                None => refused(),
            }
        }
        _ => refused(),
    }
}

/// The D1 methods that walk the corpus rather than answering from the manifest.
///
/// Split out of `dispatch` so that surface can keep growing — every one of these
/// is O(N) and capped, and they share that shape rather than sharing anything
/// with `get`/`search`/`capabilities`.
async fn dispatch_scanning(
    method: &str,
    params: &Value,
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let n = limits.max_scan_nodes;
    match method {
        "kb/query.links" => {
            let node_id = required_node_id(params)?;
            // Default `both`: a caller asking for "this node's links" almost
            // always means the neighbourhood, and one round trip beats two.
            let direction = optional_str(params, "direction")?
                .unwrap_or("both")
                .to_string();
            let reading = reading_param(params)?;
            links(
                doc_store, kb_id, &node_id, &direction, principal, n, reading,
            )
            .await
        }
        "kb/query.titles" => {
            let prefix = optional_str(params, "prefix")?;
            titles(doc_store, kb_id, prefix, principal, n).await
        }
        "kb/query.list" => {
            let after = optional_str(params, "after")?;
            // Over the cap is clamped, not refused: the cap is the daemon's to
            // choose and may differ between deployments, so a client cannot
            // know it in advance. `.max(1)` only guards a config of 0.
            let limit = optional_count(params, "limit")?
                .map_or(n, |l| l.min(n))
                .max(1);
            if crate::review::published::wants_published(params)? {
                let p = crate::review::published::list(doc_store, kb_id, after, limit, principal);
                if let Some(v) = p.await? {
                    return Ok(v);
                }
            }
            list(doc_store, kb_id, after, limit, principal).await
        }
        "kb/query.neighborhood" => {
            let node_id = required_node_id(params)?;
            // Clamped to 3: each hop is a full backlink scan, so depth is a
            // multiplier on the most expensive operation this surface has.
            // Clamped to 1..=3, not refused: the editor's hub client documents
            // the clamp and may pass a depth of 0.
            let depth = optional_u64(params, "depth")?.unwrap_or(1).clamp(1, 3) as u32;
            let reading = reading_param(params)?;
            neighborhood(doc_store, kb_id, &node_id, depth, principal, n, reading).await
        }
        "kb/query.agenda" => {
            let filter = optional_str(params, "filter")?.unwrap_or("todo");
            let value = optional_str(params, "value")?;
            agenda(doc_store, kb_id, filter, value, principal, n).await
        }
        "kb/query.health" => health(doc_store, kb_id, principal, n).await,
        // ADR-121 T11b: never partial, so its own cap, not the scan cap.
        "kb/query.floor_model" => {
            crate::kb_floor_model::floor_model(doc_store, kb_id, params, caller, limits).await
        }
        other => Err(McpError::method_not_found(format!(
            "unknown kb/query method '{other}'"
        ))),
    }
}

/// Gate Read access, then load a collection-doc snapshot + resolve its
/// (signed, trustworthy) encryption mode — the common prefix every method
/// needs, encryption resolved BEFORE any node content is touched. Two small
/// `DocStore` reads of `kbc:{kb_id}` (one inside the gate, one here) rather
/// than a `_with_coll` variant threaded through the public wrapper — this
/// isn't a hot path, and simplicity wins over saving one cheap read.
pub(crate) async fn load_gated(
    doc_store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
) -> Result<(KbCollectionDoc, Encryption), McpError> {
    match collab_handler::check_kb_read_access(doc_store, kb_id, principal, Transport::Hub).await {
        Ok(AccessDecision::Allow) | Ok(AccessDecision::AllowAutoJoin) => {}
        Ok(AccessDecision::Deny(refusal)) | Err(refusal) => return Err(refusal.into()),
        Ok(AccessDecision::Pending) => {
            return Err(McpError::not_member(format!("cannot read KB '{kb_id}'")))
        }
    }

    let coll = collab_handler::load_collection(doc_store, kb_id)
        .await
        .map_err(McpError::from)?;

    let encryption = trusted_encryption(doc_store, kb_id, &coll).await;
    Ok((coll, encryption))
}

/// Whether `principal`, already admitted by [`load_gated`], may have the whole
/// KB's content at once: the live site's content index, which holds every
/// page's text (ADR-119 D7, Amendment 3 G2). A query-only member (ADR-067)
/// reads pages one at a time but takes no bulk copy of the content, which is
/// what ADR-067 withholds. Titles are not covered: `kb/query.titles`,
/// `kb/query.list` and `kb/query.graph` give them to every reader on purpose,
/// so the site's explorer and tag listings do too.
///
/// A member with full replication, from the same lookup `kb_access` decides
/// on (`member_role`), so the site can never disagree with the gate about who
/// is query-only. `None` is the `none`/loopback auth mode, blanket-trusted as
/// `kb_access` trusts it. Anything else, a non-member included, is refused:
/// this answers only for readers, and fails closed for anyone else.
pub(crate) async fn may_copy_whole_kb(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    principal: Option<&str>,
) -> bool {
    let Some(principal) = principal else {
        return true;
    };
    matches!(
        collab_handler::member_role(doc_store, kb_id, coll, principal).await,
        (Some(_), membership::ReplicationPolicy::Full)
    )
}

/// Trustworthy encryption mode: derived from the SIGNED op-log, never the
/// unsigned collection-doc flag (a key-blind relay could spoof that).
/// `resolve_content_anchor` mirrors `kb_access`'s own owned-vs-joined
/// anchor resolution exactly (principle #8).
pub(crate) async fn trusted_encryption(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Encryption {
    // No anchor at all (never anchored, not owned by this daemon either)
    // means no signed genesis exists to latch E2e from.
    if doc_store.signed_e2e(kb_id, coll).await {
        Encryption::E2e
    } else {
        Encryption::None
    }
}

/// `kb/query.my_kbs`: the KBs the CALLER may read, each with the caller's own
/// role -- `{"kbs": [{kb_id, title, role, encryption}]}`, sorted by `kb_id`.
///
/// Listed exactly when `kb_access(.., Read, Hub)` allows, so the list and
/// `kb/query.capabilities` agree on every KB. A permissive KB the caller has not
/// joined is NOT listed: `Read` denies a non-member whatever the join policy
/// (`AllowAutoJoin` answers only `Join`), and listing only `Allow` keeps that
/// so should it change -- every permissive KB on a shared host enumerable
/// would leak the `kb_id`s the cross-KB paths key on (#571, #718). Nothing
/// about any OTHER principal is returned.
///
/// Enumerates the DURABLE collection set (`list_collection_ids`: memory plus
/// disk), not the in-memory `kb_metas` `kb/list` reads, which a restart empties.
/// A KB whose collection cannot be loaded or authorized is omitted, never shown:
/// denied-by-error is still denied.
///
/// `title` is the collection's name (often the `kb_id` itself), `null` when
/// empty. `role` is `null` only for an unauthenticated (loopback) caller, which
/// `kb_access` blanket-allows; the HTTPS listener always has a principal.
/// `review_enabled` says whether publication review is on (ADR-113), so a
/// client can send a reader to the published view; never for an E2E KB, which
/// review does not serve. It is a hint for routing, not the control.
/// Whether publication review is on for `kb_id`. A policy that cannot be
/// read reads as on, so a client errs towards the published view.
async fn review_enabled(doc_store: &DocStore, kb_id: &str) -> bool {
    let kb = kb_id.to_string();
    let on = doc_store
        .review_read(move |c| crate::review::store::policy(c, &kb).map(|p| p.review_enabled))
        .await;
    on.unwrap_or_else(|e| {
        tracing::warn!(kb_id, error = %e, "kb/query.my_kbs: review policy unreadable; reported as on");
        true
    })
}

async fn my_kbs(doc_store: &DocStore, principal: Option<&str>) -> Result<Value, McpError> {
    let mut kbs = Vec::new();
    for kb_id in doc_store.list_collection_ids().await {
        let coll = match collab_handler::load_collection(doc_store, &kb_id).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(kb_id, error = %e, "kb/query.my_kbs: collection unreadable, omitting KB");
                continue;
            }
        };
        let decision = collab_handler::kb_access_with_coll(
            doc_store,
            &kb_id,
            principal,
            collab_handler::KbOp::Read,
            Transport::Hub,
            Some(&coll),
        )
        .await;
        if !matches!(decision, Ok(AccessDecision::Allow)) {
            continue;
        }
        let role = match principal {
            Some(p) => {
                collab_handler::member_role(doc_store, &kb_id, &coll, p)
                    .await
                    .0
            }
            None => None,
        };
        // #1118: the newest name the owner signed, else the one it was created with.
        let name = collab_handler::listed_kb_name(doc_store, &kb_id, &coll).await;
        let encryption = trusted_encryption(doc_store, &kb_id, &coll).await;
        let review = encryption != Encryption::E2e && review_enabled(doc_store, &kb_id).await;
        kbs.push(json!({
            "kb_id": kb_id,
            "title": (!name.is_empty()).then_some(name),
            "role": role.map(|r| r.as_str()),
            "encryption": encryption.as_str(),
            "review_enabled": review,
        }));
    }
    Ok(json!({ "kbs": kbs }))
}

/// `floor_map` is true when `kb/query.floor_model` would serve this caller
/// a model of this KB (`kb_floor_model::declares_map`). `map_cap` is the
/// model's node cap, or `None` for a caller the model is refused to.
async fn capabilities(
    doc_store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
    (map_cap, published_only): (Option<usize>, bool),
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let floor_map = match map_cap {
        Some(cap) if encryption != Encryption::E2e => {
            crate::kb_floor_model::declares_map(doc_store, kb_id, &coll, cap).await
        }
        _ => false,
    };
    // G1.2: whether the KB takes no content writes. Unreadable: say so,
    // rather than answer `false` and invite a write that will be refused.
    let read_only = doc_store
        .kb_read_only(kb_id)
        .await
        .map_err(|e| McpError::internal_fault(format!("whether KB '{kb_id}' is read-only: {e}")))?;
    // The seed tracks the working copy: a caller who sees only published
    // revisions is not told it moved past them.
    let seed = match published_only {
        true => Value::Null,
        false => seed_summary(doc_store, kb_id).await?,
    };
    Ok(json!({
        "kb_id": kb_id,
        "encryption": encryption.as_str(),
        "searchable": matches!(encryption, Encryption::None),
        "floor_map": floor_map,
        "read_only": read_only,
        "seed": seed,
        // Daemon-wide, but answered here so a client that lints a KB's
        // source blocks needs one call (mae-web's pre-export check).
        "highlight_languages": crate::site_highlight::highlight_languages(),
    }))
}

/// G1.1b: what a seeded KB was last seeded from, completely: the reviewed
/// `plan_hash`, the `rev` as the operator named it, the `commit` it resolved
/// to and when the seed finished (RFC 3339). It changes only when an apply or
/// an update finishes, so a reader never sees the plan of one still running.
/// `null` for a KB no seed made, while a first seed has not finished, and to
/// a caller who sees only the published view.
/// The repository's path is the operator's and is not reported.
async fn seed_summary(doc_store: &DocStore, kb_id: &str) -> Result<Value, McpError> {
    let head = doc_store
        .seed_head(kb_id)
        .await
        .map_err(|e| McpError::internal_fault(format!("KB '{kb_id}''s seed record: {e}")))?;
    Ok(match head {
        Some(r) => match r.applied_at {
            Some(at) => json!({
                "plan_hash": r.plan_hash,
                "rev": r.rev,
                "commit": r.commit,
                "applied_at": crate::rfc3339::utc(at),
            }),
            None => Value::Null,
        },
        None => Value::Null,
    })
}

/// Truncate `s` to at most `max_bytes` bytes without splitting a multi-byte
/// UTF-8 character (QA-pass finding: `max_body_bytes` is documented and
/// configured as a byte cap, but the original implementation truncated by
/// `.chars().take(n)` — up to 4x overshoot on multi-byte content, e.g. a
/// body of all 4-byte emoji would produce up to `4 * max_body_bytes` bytes
/// on the wire, silently defeating the cap's actual purpose).
fn truncate_to_byte_boundary(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

async fn get(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    principal: Option<&str>,
    max_body_bytes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let (node_id, anchor) = through_anchor(doc_store, kb_id, node_id, &coll, encryption).await?;
    let loaded = (coll, encryption);
    let mut out = get_loaded(doc_store, kb_id, &node_id, loaded, max_body_bytes, reading).await?;
    // Present only when the id asked for named a place inside the node, so
    // every other answer keeps its shape.
    if let (Some(a), Value::Object(o)) = (anchor, &mut out) {
        o.insert("anchor".into(), Value::from(a));
    }
    Ok(out)
}

/// `kb/query.resolve` (G2.1): the node `kb/query.get` serves for the id,
/// without its content. `{node_id, anchor}`, `anchor` being the id when it
/// named a headline inside the node and null otherwise.
///
/// A projection of `get`'s own answer, in the caller's view, rather than a
/// second lookup: every gate, every check of a published revision's frozen
/// source and every refusal is `get`'s, so an id no node holds and an id the
/// caller may not see answer alike, as they do for `get`, and the two
/// methods cannot drift apart.
fn resolved(got: &Value) -> Value {
    json!({
        "node_id": got["node_id"],
        "anchor": got.get("anchor").cloned().unwrap_or(Value::Null),
        "served": got["served"],
    })
}

/// [`get`] for a KB `load_gated` already admitted the caller to.
async fn get_loaded(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    (coll, encryption): (KbCollectionDoc, Encryption),
    max_body_bytes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> Result<Value, McpError> {
    // #571: `load_gated` authorized the KB; this authorizes the DOCUMENT. When
    // written, the doc namespace was flat (`kb:{node_id}`) and this was the only
    // thing stopping a member of any KB from reading any node of any other KB
    // co-hosted here. ADR-105 Stage 2 scoped the address itself, so the
    // substitution can no longer name another KB's document — but keep this:
    // it is what still refuses a node this KB's manifest does not list, and it
    // runs before `encode_state_and_sv`, which would otherwise materialize the
    // doc via `get_or_create` and let a caller pre-squat arbitrary node ids.
    // Uses the collection `load_gated` already loaded, so it costs no extra I/O.
    //
    // Only `get` and `node_fetch` need this: `search`/`graph` iterate the
    // manifest itself and `my_wrapped_key` takes no node_id, so all three are
    // scoped by construction.
    collab_handler::require_node_in_kb(doc_store, kb_id, node_id, Some(&coll))
        .await
        .map_err(McpError::from)?;

    let node_doc = mae_sync::kb_node_doc_name(kb_id, node_id);
    let (state, _sv) = doc_store
        .encode_state_and_sv(&node_doc)
        .await
        .map_err(|e| McpError::internal_fault(format!("node fetch failed for '{node_id}': {e}")))?;

    match encryption {
        Encryption::None => {
            let doc = KbNodeDoc::from_bytes(&state)
                .map_err(|e| McpError::internal_fault(format!("bad node doc: {e}")))?;
            let body = doc.body();
            let edges = doc_edges(&doc, reading);
            let truncated = body.len() > max_body_bytes;
            let body = if truncated {
                truncate_to_byte_boundary(&body, max_body_bytes)
            } else {
                body
            };
            // ADR-093's schema-v2 fields, so a reader renders the node as an
            // editor shows it without replicating its CRDT. Tolerant of a v1
            // document: what it does not carry reads as null / empty, and
            // `schema_v` says which it is.
            let body_format = coll.body_format();
            let mut out =
                node_fields::node_fields(doc_store, kb_id, node_id, &doc, body_format.as_deref())
                    .await;
            out.extend(
                json!({
                    "kb_id": kb_id,
                    "node_id": node_id,
                    "encryption": "none",
                    "body": body,
                    "body_truncated": truncated,
                    "links": targets(&edges),
                    "edges": edges.iter().map(Edge::json).collect::<Vec<_>>(),
                })
                .as_object()
                .cloned()
                .unwrap_or_default(),
            );
            Ok(Value::Object(out))
        }
        Encryption::E2e => {
            // The daemon cannot decrypt this -- `state` IS the op-set
            // ciphertext (a yrs YMap<op_id, encrypted_blob>), not a
            // KbNodeDoc. Returned as-is for a genuine KB member to decrypt
            // client-side with a key only they hold (a non-member never
            // reaches this branch -- `load_gated` already denied them).
            Ok(json!({
                "kb_id": kb_id,
                "node_id": node_id,
                "encryption": "e2e",
                "version": opaque_version(&state),
                "ciphertext_b64": update_to_base64(&state),
            }))
        }
    }
}

async fn search(
    doc_store: &DocStore,
    kb_id: &str,
    query: &str,
    bounds: crate::review::published_search::Bounds,
    principal: Option<&str>,
) -> Result<Value, McpError> {
    use mae_kb::text_search::{Candidate, Page, Query};
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;

    if !matches!(encryption, Encryption::None) {
        // Structural refusal, checked before touching a single node -- never
        // an attempt that silently returns empty results.
        return Err(McpError::e2e_unsupported(format!(
            "server-side search is unavailable for E2E-encrypted KB '{kb_id}'; use \
             kb/query.get with member-side decryption instead"
        )));
    }

    // The search rules (`mae_kb::text_search`): words and phrases, folded
    // without case or accents, over the title and the body's rendered text,
    // ranked over every node examined. So the scan never stops at `limit`.
    let q = Query::parse(query);
    let nodes = coll.list_nodes(); // Vec<(node_id, title)>
    let total = nodes.len();
    let mut scanned = 0usize;
    let mut cands = Vec::new();
    if !q.terms.is_empty() {
        for (node_id, _manifest_title) in nodes.into_iter().take(bounds.max_scan_nodes) {
            scanned += 1;
            let node_doc = mae_sync::kb_node_doc_name(kb_id, &node_id);
            let Ok((state, _sv)) = doc_store.encode_state_and_sv(&node_doc).await else {
                continue; // a manifest entry with no materialized doc yet -- skip, not an error
            };
            let Ok(doc) = KbNodeDoc::from_bytes(&state) else {
                continue;
            };
            let (title, body, tags) = (doc.title(), doc.body(), doc.tags());
            let index = crate::search_index::indexed(kb_id, &title, &body, &tags);
            cands.extend(Candidate::of(&node_id, &index, &q, node_id.clone()));
        }
    }
    // Ranked on the index, holding ids only; the page asked for is read
    // again and rendered for its excerpts. A node edited in between answers
    // as it now reads, and drops out if it no longer matches.
    let ranked = mae_kb::text_search::page(cands, bounds.offset, bounds.limit);
    let mut hits = Vec::new();
    for id in &ranked.items {
        let node_doc = mae_sync::kb_node_doc_name(kb_id, id);
        let Ok((state, _sv)) = doc_store.encode_state_and_sv(&node_doc).await else {
            continue;
        };
        let Ok(doc) = KbNodeDoc::from_bytes(&state) else {
            continue;
        };
        let page = Page::new(id, &doc.title(), &doc.body(), &doc.tags());
        hits.extend(page.hit(&q, ()));
    }
    // ADR-111 P1: say when the CAP ended the scan with nodes unexamined: its
    // "no hits" must not read like "no hits in this KB". A query with no
    // terms examines nothing and is not truncated.
    let truncated = !q.terms.is_empty() && scanned < total;
    let results: Vec<Value> = hits
        .iter()
        .map(|h| Value::Object(search_result(h)))
        .collect();
    Ok(json!({
        "kb_id": kb_id,
        "results": results,
        "matched": ranked.matched,
        "next_offset": ranked.next_offset,
        "scanned": scanned,
        "total": total,
        "truncated": truncated,
    }))
}

/// One search result's common fields, either view: `excerpt` is plain text,
/// `highlight` splits it around the match (null when the page matched by
/// its title or a tag only).
pub(crate) fn search_result<T>(h: &mae_kb::text_search::Hit<T>) -> serde_json::Map<String, Value> {
    let highlight = h
        .highlight
        .as_ref()
        .map(|[before, m, after]| json!({"before": before, "match": m, "after": after}));
    let mut out = serde_json::Map::new();
    out.insert("id".into(), json!(h.id));
    out.insert("title".into(), json!(h.title));
    out.insert("excerpt".into(), json!(h.excerpt));
    out.insert("highlight".into(), highlight.unwrap_or(Value::Null));
    out
}

/// ADR-067 Phase C: narrow, fingerprint-scoped E2E content-key delivery for a
/// `QueryOnly`-restricted member. Gated by the SAME unmodified Read-only
/// `check_kb_read_access` every other `kb/query.*` method already uses — a
/// `QueryOnly` member already passes `KbOp::Read` under Phase B, so no new
/// access-control logic is needed here, only a new narrowly-scoped read.
/// Reuses `find_wrapped_content_key` (already pure, requires no secret key
/// material server-side, and fingerprint-scoped by construction — it returns
/// only the wrapped blob from the latest owner-authored op targeting the
/// given fingerprint) rather than adding new key-handling logic.
async fn my_wrapped_key(
    doc_store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let principal = principal.ok_or_else(|| {
        McpError::not_authenticated(
            "kb/query.my_wrapped_key requires an authenticated principal".to_string(),
        )
    })?;

    if !matches!(encryption, Encryption::E2e) {
        // Explicit "not applicable" for a genuinely unencrypted KB — never a
        // null/garbage value a naive client might mistake for "here is your
        // key, it's empty."
        return Ok(json!({
            "kb_id": kb_id,
            "applicable": false,
        }));
    }

    let anchor = collab_handler::resolve_content_anchor(doc_store, kb_id)
        .await
        .ok_or_else(|| {
            McpError::no_content_anchor(format!("KB '{kb_id}' has no signed content anchor"))
        })?;

    // Fingerprint-scoped by construction: only ever returns the blob wrapped
    // to `principal`'s own fingerprint, never another member's, and `None`
    // (not an error) for a real member with no wrapped-key op targeting them
    // yet — e.g. mid E2E setup before the owner has re-wrapped to them.
    let wrapped = membership::find_wrapped_content_key(&coll.oplog_ops(kb_id), &anchor, principal);
    Ok(json!({
        "kb_id": kb_id,
        "applicable": true,
        "wrapped_key": wrapped.map(hex::encode),
        "epoch": coll.epoch_of(principal),
    }))
}

/// Outgoing links for one node, read from that node's own document.
///
/// **O(1) in corpus size** -- edges live on the source node, so this needs one
/// document, not a scan. That asymmetry with `links_to` below is the same one
/// `links:by_dst` records on the Cozo side (#265): a link is stored under its
/// source, so following it forwards is a lookup and backwards is a search.
/// The `node_id` every per-node `kb/query.*` method requires.
fn required_node_id(params: &Value) -> Result<String, McpError> {
    Ok(required_str(params, "node_id")?.to_string())
}

// Parameter readers. A parameter of the wrong type is refused with -32602,
// never read as absent: reading it as absent turned a client bug (a numeric
// `after`) into a poller that silently re-reads the first page forever.
// `null` counts as absent, so a client may pass `next_after` back verbatim.

/// A required string parameter.
fn required_str<'a>(params: &'a Value, name: &str) -> Result<&'a str, McpError> {
    optional_str(params, name)?
        .ok_or_else(|| McpError::invalid_params(name, format!("missing '{name}'")))
}

/// An optional string parameter: absent or `null` is `None`.
fn optional_str<'a>(params: &'a Value, name: &str) -> Result<Option<&'a str>, McpError> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(McpError::invalid_params(
            name,
            format!("'{name}' must be a string"),
        )),
    }
}

/// An optional non-negative integer parameter.
fn optional_u64(params: &Value, name: &str) -> Result<Option<u64>, McpError> {
    match params.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| {
            McpError::invalid_params(name, format!("'{name}' must be a non-negative integer"))
        }),
    }
}

/// An optional count that must be at least 1 (`kb/query.list`'s `limit`).
fn optional_count(params: &Value, name: &str) -> Result<Option<usize>, McpError> {
    match optional_u64(params, name)? {
        Some(0) => Err(McpError::invalid_params(
            name,
            format!("'{name}' must be an integer of at least 1"),
        )),
        n => Ok(n.map(saturating_usize)),
    }
}

fn saturating_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

async fn links_from_node(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    reading: mae_kb::PropertyEdgeReading,
) -> Vec<Edge> {
    let node_doc = mae_sync::kb_node_doc_name(kb_id, node_id);
    match doc_store.encode_state_and_sv(&node_doc).await {
        Ok((state, _sv)) => KbNodeDoc::from_bytes(&state)
            .map(|d| doc_edges(&d, reading))
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Incoming links for one node.
///
/// **O(N), and therefore capped.** Edges are stored on the source, so finding what
/// points AT a node means reading every node. `max_scan_nodes` bounds it and the
/// response says plainly when it truncated -- a silently-short backlink list reads
/// as "nothing links here", which is a wrong answer rather than a partial one.
async fn links_to_node(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    candidates: &[String],
    max_scan_nodes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> (Vec<(String, Edge)>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    for (scanned, id) in candidates.iter().enumerate() {
        if scanned >= max_scan_nodes {
            truncated = true;
            break;
        }
        if id == node_id {
            continue;
        }
        for e in links_from_node(doc_store, kb_id, id, reading).await {
            if e.dst == node_id {
                out.push((id.clone(), e));
            }
        }
    }
    (out, truncated)
}

/// ADR-125 D2: how many other nodes link to `node_id`, counted as
/// `kb/query.links` counts `links_to` (distinct linking nodes), for a delete's
/// result and its bin row. `None` when it is not known: an E2E KB, whose links
/// the daemon cannot read, or a scan stopped at `max_scan_nodes`.
pub(crate) async fn incoming_link_count(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    coll: &KbCollectionDoc,
    max_scan_nodes: usize,
) -> Option<u64> {
    if matches!(
        trusted_encryption(doc_store, kb_id, coll).await,
        Encryption::E2e
    ) {
        return None;
    }
    let candidates: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    // kb/query.links' own default reading, so the two counts agree
    let reading = mae_kb::PropertyEdgeReading::Declared;
    let (to, truncated) = links_to_node(
        doc_store,
        kb_id,
        node_id,
        &candidates,
        max_scan_nodes,
        reading,
    )
    .await;
    if truncated {
        return None;
    }
    let sources: HashSet<&String> = to.iter().map(|(src, _)| src).collect();
    Some(sources.len() as u64)
}

/// ADR-053 / D1: `kb/query.links` -- the backlink and forward-link surface a
/// `QueryOnly` member had no way to reach.
///
/// Without this, `RemoteHubQueryLayer::links_from`/`links_to` returned an empty
/// vec, which a caller could not distinguish from "this node genuinely has no
/// links". That is the class of silent give-up C1's capability model exists to
/// make countable.
async fn links(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    direction: &str,
    principal: Option<&str>,
    max_scan_nodes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> Result<Value, McpError> {
    // Checked first, so every KB refuses it alike: an E2E KB answers before
    // reading any link, and once answered an unknown direction with empty
    // lists, which read as "no links" (ADR-125 Amendment 1).
    let want_from = matches!(direction, "from" | "both");
    let want_to = matches!(direction, "to" | "both");
    if !want_from && !want_to {
        return Err(McpError::invalid_params(
            "direction",
            format!("unknown direction '{direction}' (expected 'from', 'to' or 'both')"),
        ));
    }
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    if !coll.has_node(node_id) {
        return Err(McpError::node_not_in_kb(format!(
            "node '{node_id}' is not in KB '{kb_id}'"
        )));
    }
    if matches!(encryption, Encryption::E2e) {
        // `links` lives inside the same encrypted KbNodeDoc schema as
        // title/body, so the daemon has no plaintext link registry to read --
        // the identical structural refusal `graph` already makes. Said out loud
        // rather than returned as an empty list, so a caller can tell "the
        // server cannot answer this" from "this node has no links".
        return Ok(json!({
            "kb_id": kb_id,
            "node_id": node_id,
            "encryption": "e2e",
            "links_from": [],
            "links_to": [],
            "truncated": false,
            "unavailable_reason":
                "links are inside the encrypted node document; the daemon is key-blind (ADR-037)",
        }));
    }

    let from = if want_from {
        links_from_node(doc_store, kb_id, node_id, reading).await
    } else {
        Vec::new()
    };
    let (to, truncated) = if want_to {
        let candidates: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
        links_to_node(
            doc_store,
            kb_id,
            node_id,
            &candidates,
            max_scan_nodes,
            reading,
        )
        .await
    } else {
        (Vec::new(), false)
    };
    let mut seen = HashSet::new();
    let to_ids: Vec<&String> = to
        .iter()
        .map(|(src, _)| src)
        .filter(|s| seen.insert(*s))
        .collect();

    Ok(json!({
        "kb_id": kb_id,
        "node_id": node_id,
        "encryption": "none",
        "links_from": targets(&from),
        "links_to": to_ids,
        "edges_from": from.iter().map(Edge::json).collect::<Vec<_>>(),
        "edges_to": to.iter().map(|(src, e)| json!({"src": src, "rel": e.rel, "origin": e.origin})).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}

/// The BFS behind `kb/query.neighborhood`.
///
/// One shared `max_scan_nodes` budget across the WHOLE traversal, not per hop:
/// each hop runs a backlink scan, so a per-hop budget would multiply the most
/// expensive operation on this surface by the depth.
async fn walk_neighborhood(
    doc_store: &DocStore,
    kb_id: &str,
    root: &str,
    depth: u32,
    candidates: &[String],
    max_scan_nodes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> (std::collections::HashSet<String>, Vec<Value>, bool) {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    seen.insert(root.to_string());
    let mut frontier = vec![root.to_string()];
    let mut edges: Vec<Value> = Vec::new();
    let mut budget = max_scan_nodes;
    let mut truncated = false;

    for _ in 0..depth {
        let mut next = Vec::new();
        for id in &frontier {
            if budget == 0 {
                truncated = true;
                break;
            }
            for e in links_from_node(doc_store, kb_id, id, reading).await {
                if edges.len() >= max_scan_nodes {
                    truncated = true;
                    break;
                }
                edges.push(json!([id, e.dst, e.rel, e.origin]));
                if seen.insert(e.dst.clone()) {
                    next.push(e.dst);
                }
            }
            let (back, t) = links_to_node(doc_store, kb_id, id, candidates, budget, reading).await;
            truncated |= t;
            budget = budget.saturating_sub(candidates.len().min(budget));
            for (src, e) in back {
                if edges.len() >= max_scan_nodes {
                    truncated = true;
                    break;
                }
                edges.push(json!([src.clone(), id, e.rel, e.origin]));
                if seen.insert(src.clone()) {
                    next.push(src);
                }
            }
        }
        if next.is_empty() || truncated {
            break;
        }
        frontier = next;
    }
    (seen, edges, truncated)
}

/// ADR-053 / D1: `kb/query.titles` -- every (id, title) pair in one call.
///
/// `RemoteHubQueryLayer::id_title_pairs` refused to implement this by looping the
/// `get` endpoint, calling that "an N+1 network-call performance trap". It was
/// right, and the answer it named was a bulk endpoint. This is that endpoint: one
/// network call, with the per-node reads done here, capped by `max_scan_nodes`.
///
/// Each title is read from the node's own document, never from the collection
/// manifest. The manifest's title is written once, when a node is added, and no
/// update path refreshes it, so after a rename it is stale; serving it gave the
/// same node two names depending on which endpoint a client asked. A node whose
/// document cannot be read gets an empty title and is listed in `unavailable`.
///
/// Titles are content, so an E2E KB gets ids only, matching what `graph` already
/// discloses.
async fn titles(
    doc_store: &DocStore,
    kb_id: &str,
    prefix: Option<&str>,
    principal: Option<&str>,
    max_scan_nodes: usize,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let all = coll.list_nodes();
    let total = all.len();
    let (mut pairs, mut unavailable) = (Vec::new(), Vec::new());
    let ids = all
        .into_iter()
        .map(|(id, _manifest_title)| id)
        .filter(|id| prefix.is_none_or(|p| id.starts_with(p)))
        .take(max_scan_nodes);
    for id in ids {
        let title = match encryption {
            Encryption::E2e => String::new(),
            Encryption::None => match node_doc(doc_store, kb_id, &id).await {
                Some(doc) => doc.title(),
                None => {
                    unavailable.push(id.clone());
                    String::new()
                }
            },
        };
        pairs.push(json!([id, title]));
    }
    let (deleted, bin_truncated) =
        binned_titles(doc_store, kb_id, &coll, encryption, prefix, max_scan_nodes).await?;
    Ok(json!({
        "kb_id": kb_id,
        "encryption": match encryption { Encryption::None => "none", Encryption::E2e => "e2e" },
        "pairs": pairs,
        "deleted": deleted,
        "unavailable": unavailable,
        "truncated": total > max_scan_nodes || bin_truncated,
    }))
}

/// `titles`' `deleted` (ADR-125 D6): the KB's binned nodes matching
/// `prefix`, each with the title its bin row kept, so that a link resolver
/// tells a node in the bin from a missing id. Read from the bin rows, never
/// from the binned documents. An E2E KB's rows hold no title; it is blanked
/// here too, so no other path can put one in. An id the collection lists is
/// live and never reported here, whatever a row says. At most
/// `max_scan_nodes` rows are read, newest first, and the second value says
/// whether the bin held more.
async fn binned_titles(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    encryption: Encryption,
    prefix: Option<&str>,
    max_scan_nodes: usize,
) -> Result<(Vec<Value>, bool), McpError> {
    const PAGE: usize = 500;
    let mut out = Vec::new();
    let (mut after, mut scanned) = (None, 0usize);
    loop {
        // One row past the cap, to know whether the bin holds more. Never a
        // page of no rows: it would end no page and read the bin again from
        // its start (the cap check returns before `scanned` passes the cap).
        let want = (max_scan_nodes + 1).saturating_sub(scanned).clamp(1, PAGE);
        let rows = doc_store
            .bin_page(kb_id, after.as_ref(), want as u32, None)
            .await
            .map_err(|e| {
                McpError::internal_fault(format!("bin read for KB '{kb_id}' failed: {e}"))
            })?;
        let n = rows.len();
        for row in &rows {
            if scanned == max_scan_nodes {
                return Ok((out, true));
            }
            scanned += 1;
            let id = &row.node_id;
            if prefix.is_some_and(|p| !id.starts_with(p)) || coll.has_node(id) {
                continue;
            }
            let title = match encryption {
                Encryption::E2e => "",
                Encryption::None => row.title.as_str(),
            };
            out.push(json!([id, title]));
        }
        if n < want {
            return Ok((out, false));
        }
        after = rows.last().map(crate::node_bin::BinCursor::of);
    }
}

/// A node's document, if it exists and decodes.
/// The node `get` serves for `node_id`: the node itself, or, when the KB holds
/// no node of that id, the one node whose text holds it as an anchor (ADR-121
/// D10), with the id kept as `anchor`.
///
/// Runs only after `load_gated` admitted the caller, inside that one KB, so
/// nothing here can say anything about another KB. An id no node holds, an
/// end-to-end encrypted KB (whose text the daemon cannot read) and a lookup
/// that cannot be made all fall through to the caller's usual answer
/// (`require_node_in_kb`'s `node_not_in_kb`), except a storage failure, which
/// is a fault and never reads as absence. Two claimants are refused as an
/// ambiguity naming them, never settled by a pick.
async fn through_anchor(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    coll: &KbCollectionDoc,
    encryption: Encryption,
) -> Result<(String, Option<String>), McpError> {
    let as_is = || Ok((node_id.to_string(), None));
    if encryption != Encryption::None || coll.has_node(node_id) {
        return as_is();
    }
    match crate::node_anchors::locate(doc_store, kb_id, coll, node_id).await {
        Ok(mae_kb::AnchorLookup::Node(holder)) => Ok((holder, Some(node_id.to_string()))),
        Ok(mae_kb::AnchorLookup::Ambiguous(nodes)) => Err(McpError::ambiguous_anchor(
            format!(
                "'{node_id}' is no node of KB '{kb_id}' and {} of its nodes hold it: it names none of them",
                nodes.len()
            ),
            &nodes,
        )),
        Ok(mae_kb::AnchorLookup::NotAnchor | mae_kb::AnchorLookup::None) => as_is(),
        Err(e) => Err(McpError::internal_fault(format!(
            "anchor lookup in KB '{kb_id}' failed: {e}"
        ))),
    }
}

async fn node_doc(doc_store: &DocStore, kb_id: &str, id: &str) -> Option<KbNodeDoc> {
    let state = doc_store
        .encode_state(&mae_sync::kb_node_doc_name(kb_id, id))
        .await
        .ok()?;
    KbNodeDoc::from_bytes(&state).ok()
}

/// The version of an E2E node, whose fields the daemon cannot read: a digest
/// of its encrypted state. It changes whenever that state does; it may also
/// change without a visible edit (re-encoding), which costs a reader only a
/// re-fetch.
fn opaque_version(state: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(state)[..16])
}

/// `kb/query.list`: every node of the KB with its typed fields and a
/// `version` (see `KbNodeDoc::version`), a page at a time in node-id order,
/// so a reader can poll for what changed without one `get` per node. No
/// bodies: a body comes from `get` (ADR-053: listing is not a bulk-content
/// channel). `after` is the last id of the previous page; `next_after` is
/// null on the last page. A node the manifest lists whose document cannot be
/// read is reported as `unavailable`, never silently left out.
async fn list(
    doc_store: &DocStore,
    kb_id: &str,
    after: Option<&str>,
    limit: usize,
    principal: Option<&str>,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let body_format = coll.body_format();
    let mut ids: Vec<(String, String)> = coll.list_nodes();
    ids.sort();
    let rest: Vec<(String, String)> = ids
        .into_iter()
        .filter(|(id, _)| after.is_none_or(|a| id.as_str() > a))
        .collect();
    let more = rest.len() > limit;
    let mut nodes = Vec::with_capacity(limit.min(rest.len()));
    for (id, _manifest_title) in rest.into_iter().take(limit) {
        let shape = (encryption, body_format.as_deref());
        nodes.push(working_entry(doc_store, kb_id, &id, shape).await);
    }
    let next_after = if more {
        nodes
            .last()
            .and_then(|n| n["id"].as_str())
            .map(str::to_string)
    } else {
        None
    };
    Ok(json!({
        "kb_id": kb_id,
        "encryption": match encryption { Encryption::None => "none", Encryption::E2e => "e2e" },
        "nodes": nodes,
        "next_after": next_after,
    }))
}

/// One node of the working list: its summary fields from its working copy,
/// marked `served: "working"` (an `unavailable` entry carries no mark).
async fn working_entry(
    doc_store: &DocStore,
    kb_id: &str,
    id: &str,
    (encryption, body_format): (Encryption, Option<&str>),
) -> Value {
    let doc_name = mae_sync::kb_node_doc_name(kb_id, id);
    let Ok(state) = doc_store.encode_state(&doc_name).await else {
        return json!({"id": id, "unavailable": true});
    };
    let mut out = match encryption {
        Encryption::E2e => json!({"id": id, "version": opaque_version(&state)}),
        Encryption::None => match KbNodeDoc::from_bytes(&state) {
            Ok(doc) => {
                let mut fields =
                    node_fields::node_fields(doc_store, kb_id, id, &doc, body_format).await;
                fields.insert("id".into(), json!(id));
                Value::Object(fields)
            }
            // No manifest title here: it is a stale creation-time hint
            // (see `titles`), and a reader would show it as the node's.
            Err(_) => json!({"id": id, "unavailable": true}),
        },
    };
    // An entry with no content says nothing of which copy it is, as the
    // published list's `unavailable` entry does not.
    if out.get("unavailable").is_none() {
        mark(&mut out, drafts::WORKING);
    }
    out
}

/// ADR-053 / D1: `kb/query.neighborhood` -- the subgraph around a node, which is
/// what the graph view and `kb_related` need.
///
/// Depth is clamped by the caller (1..=3) because each hop runs a backlink scan.
/// The whole traversal shares ONE `max_scan_nodes` budget rather than spending it
/// afresh per hop, so total work is bounded by the cap regardless of depth.
async fn neighborhood(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    depth: u32,
    principal: Option<&str>,
    max_scan_nodes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    if !coll.has_node(node_id) {
        return Err(McpError::node_not_in_kb(format!(
            "node '{node_id}' is not in KB '{kb_id}'"
        )));
    }
    if matches!(encryption, Encryption::E2e) {
        return Ok(json!({
            "kb_id": kb_id,
            "root": node_id,
            "encryption": "e2e",
            "nodes": [node_id],
            "edges": [],
            "truncated": false,
            "unavailable_reason":
                "links are inside the encrypted node document; the daemon is key-blind (ADR-037)",
        }));
    }

    let candidates: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    let (seen, edges, truncated) = walk_neighborhood(
        doc_store,
        kb_id,
        node_id,
        depth,
        &candidates,
        max_scan_nodes,
        reading,
    )
    .await;

    // Titles come from the collection manifest, which is already loaded -- so the
    // subgraph carries (id, title) without the per-node fetch that would make this
    // an N+1.
    let titles: std::collections::HashMap<String, String> = coll.list_nodes().into_iter().collect();
    let mut nodes: Vec<Value> = seen
        .into_iter()
        .map(|id| {
            let title = titles.get(&id).cloned().unwrap_or_default();
            json!([id, title])
        })
        .collect();
    nodes.sort_by(|a, b| a[0].as_str().unwrap_or("").cmp(b[0].as_str().unwrap_or("")));
    Ok(json!({
        "kb_id": kb_id,
        "root": node_id,
        "encryption": "none",
        "nodes": nodes,
        "edges": edges,
        "truncated": truncated,
    }))
}

async fn graph(
    doc_store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
    max_scan_nodes: usize,
    reading: mae_kb::PropertyEdgeReading,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    let nodes = coll.list_nodes();
    let node_ids: Vec<String> = nodes
        .iter()
        .map(|(id, _)| id.clone())
        .take(max_scan_nodes)
        .collect();

    match encryption {
        Encryption::None => {
            // QA-pass finding: `node_ids` is already capped by
            // `max_scan_nodes`, but a single "hub" node can hold an
            // unbounded number of outgoing links -- without a separate cap
            // on the total edge count, a densely-linked KB could still
            // produce a full-dump-sized response through this path alone.
            // Reuses `max_scan_nodes` as the edge budget too (same "capped,
            // never unbounded" property the whole surface already commits
            // to, no new config knob needed for a v1 cap) rather than a
            // fresh magic number.
            let mut edges = Vec::new();
            let mut edges_truncated = false;
            'scan: for id in &node_ids {
                let node_doc = mae_sync::kb_node_doc_name(kb_id, id);
                if let Ok((state, _sv)) = doc_store.encode_state_and_sv(&node_doc).await {
                    if let Ok(doc) = KbNodeDoc::from_bytes(&state) {
                        // `[src, dst, rel, origin]`: a reader of the first two
                        // elements reads what it always did.
                        for e in doc_edges(&doc, reading) {
                            if edges.len() >= max_scan_nodes {
                                edges_truncated = true;
                                break 'scan;
                            }
                            edges.push(json!([id, e.dst, e.rel, e.origin]));
                        }
                    }
                }
            }
            Ok(json!({
                "kb_id": kb_id,
                "encryption": "none",
                "nodes": node_ids,
                "edges": edges,
                "edges_truncated": edges_truncated,
            }))
        }
        Encryption::E2e => {
            // Node existence only -- `links` lives inside the same encrypted
            // KbNodeDoc schema as title/body, so the daemon has no separate
            // plaintext link registry to read instead. No edges, ever, for
            // an E2E KB through this surface.
            Ok(json!({
                "kb_id": kb_id,
                "encryption": "e2e",
                "nodes": node_ids,
                "edges": [],
                "edges_truncated": false,
            }))
        }
    }
}

// ---------------------------------------------------------------------------
// D1b: the last three CLOSEABLE declared gaps — Agenda, TodoNodes, HealthReport.
// ---------------------------------------------------------------------------

/// One node's agenda-relevant fields, read from its CRDT document.
struct AgendaNode {
    id: String,
    title: String,
    kind: Option<String>,
    todo_state: Option<String>,
    priority: Option<String>,
    tags: Vec<String>,
    links: Vec<String>,
}

/// Read up to `max_scan_nodes` nodes' agenda fields.
///
/// **A capped scan, and it says so.** Every method here is O(N) in the corpus
/// because the fields live inside per-node CRDT documents — there is no index on
/// this surface. A silently-short agenda reads as "nothing is due", which is a
/// wrong answer rather than a partial one.
async fn scan_agenda_nodes(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    max_scan_nodes: usize,
) -> (Vec<AgendaNode>, bool) {
    let ids: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    let truncated = ids.len() > max_scan_nodes;
    let mut out = Vec::new();
    for id in ids.into_iter().take(max_scan_nodes) {
        let node_doc = mae_sync::kb_node_doc_name(kb_id, &id);
        let Ok((state, _sv)) = doc_store.encode_state_and_sv(&node_doc).await else {
            continue;
        };
        let Ok(doc) = KbNodeDoc::from_bytes(&state) else {
            continue;
        };
        out.push(AgendaNode {
            id,
            title: doc.title(),
            kind: doc.kind(),
            todo_state: doc.todo_state(),
            priority: doc.priority(),
            tags: doc.tags(),
            links: doc.links(),
        });
    }
    (out, truncated)
}

fn agenda_matches(
    n: &AgendaNode,
    filter: &str,
    value: Option<&str>,
    linked: &HashSet<&str>,
) -> bool {
    match filter {
        "todo" => match value {
            Some(state) => n.todo_state.as_deref() == Some(state),
            None => n.todo_state.is_some(),
        },
        // Org priority ordering is A > B > C, i.e. ASCII-ascending is
        // descending urgency — so "priority >= B" means the char is <= 'B'.
        "priority" => match (n.priority.as_deref(), value) {
            (Some(p), Some(want)) => p <= want,
            (Some(_), None) => true,
            _ => false,
        },
        "tag" => value.is_some_and(|t| n.tags.iter().any(|x| x == t)),
        "dead-end" => n.links.is_empty(),
        "orphan" => n.links.is_empty() && !linked.contains(n.id.as_str()),
        _ => false,
    }
}

fn agenda_node_json(n: &AgendaNode) -> Value {
    json!({
        "id": n.id,
        "title": n.title,
        "kind": n.kind,
        "todo_state": n.todo_state,
        "priority": n.priority,
        "tags": n.tags,
    })
}

/// ADR-053 / D1b: `kb/query.agenda` — the agenda surface a `QueryOnly` member
/// had no way to reach.
///
/// **`custom` Datalog is deliberately NOT offered here**, and that is a decision
/// rather than an omission. This surface is served from the CRDT DocStore, not
/// from Cozo, so there is no Datalog engine behind it at all — and C3 established
/// that arbitrary Datalog is a privileged capability. ADR-085's rule applies:
/// *not offered* beats *offered and denied*.
async fn agenda(
    doc_store: &DocStore,
    kb_id: &str,
    filter: &str,
    value: Option<&str>,
    principal: Option<&str>,
    max_scan_nodes: usize,
) -> Result<Value, McpError> {
    const SUPPORTED: &[&str] = &["todo", "priority", "tag", "orphan", "dead-end"];
    if !SUPPORTED.contains(&filter) {
        return Err(McpError::invalid_params(
            "filter",
            format!(
                "unsupported agenda filter '{filter}' (this surface serves {SUPPORTED:?}; \
                 'custom' Datalog is not served over the network at all — there is no \
                 Datalog engine behind this endpoint)"
            ),
        ));
    }
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    if matches!(encryption, Encryption::E2e) {
        return Ok(json!({
            "kb_id": kb_id,
            "filter": filter,
            "nodes": [],
            "truncated": false,
            "unavailable_reason":
                "todo state, tags and links live inside the encrypted node document; \
                 the daemon is key-blind (ADR-037)",
        }));
    }

    let (nodes, truncated) = scan_agenda_nodes(doc_store, kb_id, &coll, max_scan_nodes).await;
    let linked: HashSet<&str> = nodes
        .iter()
        .flat_map(|n| n.links.iter().map(|s| s.as_str()))
        .collect();
    let matched: Vec<Value> = nodes
        .iter()
        .filter(|n| agenda_matches(n, filter, value, &linked))
        .map(agenda_node_json)
        .collect();

    Ok(json!({
        "kb_id": kb_id,
        "filter": filter,
        "nodes": matched,
        "scanned": nodes.len(),
        "truncated": truncated,
    }))
}

/// ADR-053 / D1b: `kb/query.health` — a structural health report over the hub's
/// own copy.
///
/// Scoped honestly: this reports **the shape of the corpus the hub holds**, not
/// the health of the hub process. Orphan and hub-node detection needs the whole
/// link graph, so it is capped like every other scan here and reports
/// `truncated` — an orphan list computed from a partial scan would name nodes
/// that are not orphans at all, which is worse than declining.
async fn health(
    doc_store: &DocStore,
    kb_id: &str,
    principal: Option<&str>,
    max_scan_nodes: usize,
) -> Result<Value, McpError> {
    let (coll, encryption) = load_gated(doc_store, kb_id, principal).await?;
    if matches!(encryption, Encryption::E2e) {
        return Ok(json!({
            "kb_id": kb_id,
            "total_nodes": coll.list_nodes().len(),
            "truncated": false,
            "unavailable_reason":
                "link structure lives inside the encrypted node documents; the daemon \
                 is key-blind (ADR-037), so only the node count is knowable here",
        }));
    }

    let (nodes, truncated) = scan_agenda_nodes(doc_store, kb_id, &coll, max_scan_nodes).await;
    let present: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let mut in_degree: HashMap<&str, usize> = HashMap::new();
    let mut broken: Vec<Value> = Vec::new();
    let mut total_links = 0usize;
    for n in &nodes {
        for target in &n.links {
            total_links += 1;
            *in_degree.entry(target.as_str()).or_default() += 1;
            if !present.contains(target.as_str()) && !truncated {
                broken.push(json!({"from": n.id, "to": target}));
            }
        }
    }

    let mut by_kind: HashMap<String, usize> = HashMap::new();
    let mut namespaces: HashMap<String, usize> = HashMap::new();
    for n in &nodes {
        *by_kind
            .entry(n.kind.clone().unwrap_or_else(|| "unknown".to_string()))
            .or_default() += 1;
        if let Some((prefix, _)) = n.id.split_once(':') {
            *namespaces.entry(prefix.to_string()).or_default() += 1;
        }
    }

    let orphans: Vec<&str> = nodes
        .iter()
        .filter(|n| n.links.is_empty() && !in_degree.contains_key(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    let hubs: Vec<(&str, usize)> = mae_kb::top_hubs(
        in_degree
            .iter()
            .filter(|(id, _)| present.contains(*id))
            .map(|(id, d)| (*id, *d))
            .collect(),
    );

    Ok(json!({
        "kb_id": kb_id,
        "total_nodes": coll.list_nodes().len(),
        "scanned": nodes.len(),
        "total_links": total_links,
        "by_kind": by_kind,
        "namespace_counts": namespaces,
        // Orphans and broken links are only meaningful over a COMPLETE scan: a
        // node whose only backlink lives beyond the cap looks orphaned, and a
        // link into the unscanned tail looks broken. Withheld rather than
        // reported wrongly.
        "orphan_ids": if truncated { Vec::new() } else { orphans },
        "broken_links": broken,
        "hub_nodes": hubs.iter().map(|(id, d)| json!({"id": id, "in_degree": d})).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}
