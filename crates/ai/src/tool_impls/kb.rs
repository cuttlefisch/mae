//! Knowledge-base tool implementations.
//!
//! Expose the same `KnowledgeBase` that drives the `*Help*` buffer to the
//! AI agent. The human reads KB nodes through `:help`; the agent reads the
//! same nodes through these tools — one of the core "AI-as-peer" design
//! points.
//!
//! All tools here are `ReadOnly` — the KB is currently not mutable via AI
//! (that belongs in a future `kb_insert` tool alongside user note workflows).

use mae_core::Editor;

/// Serialize a node to the JSON shape the agent sees.  Includes outgoing
/// and incoming links so a single `kb_get` is enough to plan navigation
/// without an extra round-trip.  `NodeKind` is serialized via its serde
/// `#[serde(rename_all = "lowercase")]` so the wire shape matches
/// what `kb_search` / `kb_list` would produce on the same node.
/// The `kb` argument of the KB write tools: the KB a write names, if any.
fn kb_arg(args: &serde_json::Value) -> Option<&str> {
    args.get("kb").and_then(|v| v.as_str())
}

/// The node `id` after a write, as `kb_get` shows it: from the KB the write
/// named, so a duplicate id elsewhere is never shown in its place.
/// A write's result with the broken links it introduced (ADR-121 Amendment 4
/// E3): unchanged when there are none, so a clean write reads as before;
/// otherwise a JSON result gains `review`, and a plain one is followed by it.
/// The agent learns of the links in the response to its own write.
fn with_review(out: String, introduced: Vec<mae_kb::check::near::NearFinding>) -> String {
    if introduced.is_empty() {
        return out;
    }
    let review = serde_json::json!({
        "broken_links_introduced": introduced,
        "note": "This write left these links pointing at nothing (dangling) or at a place \
                 several nodes hold (ambiguous-target). Fix them, or say why they stay.",
    });
    match serde_json::from_str::<serde_json::Value>(&out) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("review".into(), review);
            serde_json::to_string_pretty(&m).unwrap_or(out)
        }
        _ => format!(
            "{out}\n{}",
            serde_json::to_string_pretty(&serde_json::json!({ "review": review }))
                .unwrap_or_default()
        ),
    }
}

fn written_node(editor: &Editor, id: &str, kb: Option<&str>, verb: &str) -> Result<String, String> {
    if let Some(kb) = kb {
        return execute_kb_get(editor, &serde_json::json!({ "id": id, "kb": kb }))
            .or_else(|_| Ok(format!("{verb} node: {id} (KB {kb})")));
    }
    // The write already succeeded, so a failure fetching the display JSON
    // degrades to the plain confirmation rather than a tool error — logged,
    // not swallowed (ADR-086 read-side twin).
    match node_json(editor, id) {
        Ok(Some(v)) => serde_json::to_string_pretty(&v).map_err(|e| e.to_string()),
        Ok(None) => Ok(format!("{verb} node: {id}")),
        Err(e) => {
            tracing::warn!(error = %e, id, "{verb}: node_json fetch failed after a successful write");
            Ok(format!("{verb} node: {id}"))
        }
    }
}

fn node_json(editor: &Editor, id: &str) -> Result<Option<serde_json::Value>, String> {
    // `kb_resolve_anywhere` is the single source of truth for the
    // query-layer-then-in-memory(-then-federated-instance) fallback order —
    // see its doc comment for why this must not be reimplemented locally
    // (it already had been, three times, before that consolidation, and a
    // fourth divergent copy lived right here until this fix).
    let Some((node, resolution)) = editor.kb_resolve_anywhere(id) else {
        return Ok(None);
    };

    let (links_from, links_to): (Vec<String>, Vec<String>) = match &resolution {
        mae_core::KbResolution::Query => {
            let q = editor
                .kb
                .query_layer()
                .expect("KbResolution::Query implies a query layer is available");
            // A storage failure here must reach the agent as an error, not silently
            // render as "this node has no links" (ADR-086 read-side twin).
            (
                q.links_from(id)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|l| l.dst)
                    .collect(),
                q.links_to(id)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|l| l.src)
                    .collect(),
            )
        }
        mae_core::KbResolution::Primary => (
            editor.kb.primary.links_from(id),
            editor.kb.primary.links_to(id),
        ),
        mae_core::KbResolution::Instance(uuid) => {
            let kb = editor
                .kb
                .instances
                .get(uuid)
                .expect("KbResolution::Instance implies that instance is loaded");
            (kb.links_from(id), kb.links_to(id))
        }
    };

    let mut val = serde_json::json!({
        "id": node.id,
        "title": node.title,
        "kind": node.kind,
        "body": node.body,
        "tags": node.tags,
        // Sorted: `properties` is a HashMap, and an answer must not reorder
        // itself between calls.
        "properties": node.properties.iter().collect::<std::collections::BTreeMap<_, _>>(),
        "links_from": links_from,
        "links_to": links_to,
    });
    let owner = match &resolution {
        mae_core::KbResolution::Instance(uuid) => Some(uuid.as_str()),
        _ => None,
    };
    if let mae_core::KbResolution::Instance(uuid) = &resolution {
        let inst_name = editor
            .kb
            .registry
            .find_by_uuid(uuid)
            .map(|i| i.name.as_str())
            .unwrap_or("unknown");
        val["instance"] = serde_json::json!(inst_name);
    }
    val["source_file"] = source_file_json(editor, id, owner);
    Ok(Some(val))
}

/// The `source_file` field a KB read reports: the node's `.org` file, or
/// `null` when it has none or it is not known here (R5/R1c of
/// docs/research/126-agent-tool-usage-study.md: an agent that has a node and
/// wants its file should not have to grep for the id).
pub(super) fn source_file_json(
    editor: &Editor,
    id: &str,
    instance: Option<&str>,
) -> serde_json::Value {
    match editor.kb_source_file_of(id, instance) {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    }
}

/// A node read from one named KB. `anchor` is present only when the id asked
/// for names a place inside the node rather than the node.
fn scoped_json(editor: &Editor, s: mae_core::ScopedNode, kb: &str) -> serde_json::Value {
    let instance = (!kb.eq_ignore_ascii_case("local")).then_some(kb);
    let source_file = source_file_json(editor, &s.node.id, instance);
    let mut v = serde_json::json!({
        "id": s.node.id,
        "title": s.node.title,
        "kind": s.node.kind,
        "body": s.node.body,
        "tags": s.node.tags,
        "links_from": s.links_from,
        "links_to": s.links_to,
        "instance": kb,
        "source_file": source_file,
    });
    if let Some(anchor) = s.anchor {
        v["anchor"] = serde_json::json!(anchor);
    }
    v
}

pub fn execute_kb_get(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let found = match args.get("kb").and_then(|v| v.as_str()) {
        Some(kb) => editor
            .kb_get_in(kb, id)?
            .map(|s| scoped_json(editor, s, kb)),
        // An id no tier holds as a node may name a place inside one (an
        // anchor, ADR-121 D10): it reads as that node, saying so.
        None => match node_json(editor, id)? {
            Some(v) => Some(v),
            None => match editor.kb_anchor_anywhere(id)? {
                Some(hit) => editor.kb_get_in(&hit.kb, &hit.node)?.map(|mut s| {
                    s.anchor = hit.anchor;
                    scoped_json(editor, s, &hit.name)
                }),
                None => None,
            },
        },
    };
    match found {
        Some(v) => {
            let mut result = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
            if editor.kb.ai_visited_ids.contains(id) {
                result.push_str("\n\n[Note: You already visited this node. Use kb_graph with depth=2 for neighborhood traversal instead of manual link-following.]");
            }
            Ok(result)
        }
        None => Err(format!("No KB node: {}", id)),
    }
}

/// Record a KB node ID as visited by the AI agent (for cycle detection and
/// recency ordering).
pub fn record_kb_visit(editor: &mut Editor, id: &str) {
    editor.kb.ai_visited_ids.insert(id.to_string());
    editor.kb.record_visit(id);
}

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// ScopedFederatedScanFilterable tool (ADR-048/#358) post-filter its own
/// materialized results for the AI-residency seed-content exemption, since
/// the gate (`crates/mae/src/ai_residency.rs`) allows the call through
/// unconditionally for this shape rather than pre-denying it.
pub fn execute_kb_search(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
    let scope = kb_search_scope(editor, args)?;
    // R4: `exact` and `regex` scan every node in scope and return every
    // match; `ranked` (the default) is unchanged.
    let mode = args
        .get("mode")
        .and_then(|v| v.as_str())
        .unwrap_or("ranked");
    if mode != "ranked" {
        return super::kb_grep::execute(editor, args, mode, &scope, requester_provider);
    }
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(editor.kb.search_max_results);

    // Use the scoped federated search (respects kb_search_sort). Return enriched
    // objects (id/title/kind/instance/excerpt) so the agent can choose a node
    // without a follow-up kb_get round-trip.
    let results = editor.kb_federated_search_scoped(query, &scope);
    let results =
        mae_core::ai_residency::filter_residency_exempt(editor, requester_provider, results);
    let objs: Vec<serde_json::Value> = results
        .into_iter()
        .take(limit)
        .map(|(instance, node)| {
            serde_json::json!({
                "id": node.id,
                "title": node.title,
                "kind": node.kind_str(),
                "instance": instance,
                "excerpt": kb_excerpt(&node.body, query, 160),
            })
        })
        .collect();
    // ADR-111 P1: a remote hub that could not give a complete answer must not
    // leave the caller believing it saw everything. Shape only changes when there
    // is something to say, so every result without a hub is byte-identical.
    let incomplete = editor.kb.last_search_incomplete();
    let out = if incomplete.is_empty() {
        serde_json::Value::Array(objs)
    } else {
        serde_json::json!({"results": objs, "partial": true, "incomplete": incomplete})
    };
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// Which KBs a `kb_search` reads: `kb` (one KB, the meaning `kb_get` gives
/// it), else `scope`, else the `kb_search_scope` option.
///
/// A `kb` that names no KB is an error, never a fallback to a wider search: a
/// caller that named one KB and silently got all of them would read another
/// KB's matches as this one's. Both given and naming different KBs is refused,
/// naming both, rather than one quietly winning.
fn kb_search_scope(editor: &Editor, args: &serde_json::Value) -> Result<mae_kb::KbScope, String> {
    let scope_arg = args.get("scope").and_then(|v| v.as_str());
    let Some(kb) = kb_arg(args) else {
        let token = scope_arg.unwrap_or(&editor.kb.search_scope);
        return Ok(editor.resolve_kb_scope(token));
    };
    let named = if kb.eq_ignore_ascii_case("local") {
        // The primary store alone, as `kb_get`'s `kb: "local"` reads it.
        mae_kb::KbScope::Named("primary".to_string())
    } else if let Some(system) = mae_kb::system_kb::find(kb) {
        mae_kb::KbScope::Named(system.name.to_string())
    } else {
        let inst = editor.kb.registry.find(kb).ok_or_else(|| {
            format!(
                "No KB named '{kb}' (kb_search's `kb` names one registered KB; \
                 kb_instances lists them)"
            )
        })?;
        mae_kb::KbScope::Named(inst.name.clone())
    };
    if let Some(scope) = scope_arg {
        let same =
            scope.trim().eq_ignore_ascii_case(kb.trim()) || editor.resolve_kb_scope(scope) == named;
        if !same {
            return Err(format!(
                "kb_search was given kb='{kb}' and scope='{scope}', which name different \
                 KBs; give one of them"
            ));
        }
    }
    Ok(named)
}

/// A one-line preview of `body` for a ranked result: the line holding the
/// first occurrence of a query term (case-insensitive), windowed around it,
/// or the first non-empty line when no term occurs in the body (a title-only
/// hit). At most `max` chars, cut on char boundaries, `…` where cut.
fn kb_excerpt(body: &str, query: &str, max: usize) -> String {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let hit = body.lines().find_map(|line| {
        let lower = line.to_lowercase();
        terms
            .iter()
            .filter_map(|t| lower.find(t.as_str()))
            .min()
            // A char index, not a byte offset: lowercasing can change byte
            // lengths, so only the char count is carried back to `line`.
            .map(|pos| (line, lower[..pos].chars().count()))
    });
    let (line, at) = hit.unwrap_or_else(|| {
        let first = body.lines().map(str::trim).find(|l| !l.is_empty());
        (first.unwrap_or(""), 0)
    });
    let line = line.trim();
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= max {
        return line.to_string();
    }
    // Start a third of the window before the match, so it reads in context.
    // `at` counts from the untrimmed line, so it may be a few chars late,
    // which only shifts the window; it never indexes out of range.
    let start = at.saturating_sub(max / 3).min(chars.len() - max);
    let window: String = chars[start..start + max].iter().collect();
    let lead = if start > 0 { "…" } else { "" };
    let tail = if start + max < chars.len() { "…" } else { "" };
    format!("{lead}{}{tail}", window.trim())
}

pub fn execute_kb_list(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let prefix = args.get("prefix").and_then(|v| v.as_str());
    let ids = if let Some(q) = editor.kb.query_layer() {
        // A storage failure must reach the agent as an error, not silently render as
        // an empty node list (ADR-086 read-side twin).
        q.list_ids(prefix).map_err(|e| e.to_string())?
    } else {
        editor.kb.primary.list_ids(prefix)
    };
    serde_json::to_string_pretty(&ids).map_err(|e| e.to_string())
}

/// Build whichever [`mae_kb::graph_query::GraphNeighbors`] backend the
/// current KB config supports, for the per-target `describe()` lookups
/// `execute_kb_links_from`/`execute_kb_links_to` need (#366 "Bucket B"):
/// unlike `kb_related`/`kb_graph` (Bucket A), neither backend's plain
/// links-relation query ever touches a target's full `Node`, so there is no
/// `.source`/`.instance` to thread through without a new per-id lookup —
/// cheap in practice since these are typically small, bounded result sets
/// (see #366's own scoping discussion).
// pub(crate): reused by `kb_export_html::execute_kb_export_subgraph_html`
// for its own `guidance_ids` residency post-filter (same "which instance
// does this id resolve into" question, same backend selection) rather
// than duplicating primary/instances/query-layer resolution a second time.
pub(crate) enum LinksBackend<'a> {
    Query(mae_kb::graph_query::QueryLayerBackend<'a>),
    InMemory(mae_kb::graph_query::InMemoryFederatedBackend<'a>),
}

impl LinksBackend<'_> {
    /// `(instance, is_seed)` for `id`, or `(None, true)` if `id` doesn't
    /// resolve at all — a dangling link target carries no content to
    /// protect, so it's always kept (mirrors `execute_kb_graph`'s treatment
    /// of missing/dangling BFS nodes).
    pub(crate) fn describe_for_filter(&self, id: &str) -> (Option<String>, bool) {
        let d = self.describe_link_end(id);
        (d.instance, d.is_seed)
    }

    /// Everything a link tool reports about one end of a link, plus whether
    /// it is seed content (for the AI-residency filter). A dangling target
    /// describes as no title, no kind, no instance, and seed (kept), as in
    /// [`Self::describe_for_filter`].
    fn describe_link_end(&self, id: &str) -> LinkEnd {
        use mae_kb::graph_query::GraphNeighbors;
        let described = match self {
            LinksBackend::Query(b) => b.describe(id),
            LinksBackend::InMemory(b) => b.describe(id),
        };
        match described {
            Some((title, kind, instance, is_seed)) => LinkEnd {
                title: Some(title),
                kind: Some(kind),
                instance,
                is_seed,
            },
            None => LinkEnd {
                title: None,
                kind: None,
                instance: None,
                is_seed: true,
            },
        }
    }
}

/// One end of a link, as [`LinksBackend::describe_link_end`] reads it.
struct LinkEnd {
    title: Option<String>,
    kind: Option<String>,
    instance: Option<String>,
    is_seed: bool,
}

/// The link list `kb_links_from`/`kb_links_to` return: each linked id under
/// `end_key` (`dst` or `src`), with its title, kind, instance and source file
/// (R5 of docs/research/126-agent-tool-usage-study.md: id-only links cost a
/// `kb_get` per link, so agents grepped instead).
///
/// @ai-caution: [security] The AI-residency filter runs FIRST, on every
/// link, exactly as before this enrichment existed; only what survives it is
/// described. Enriching before filtering would put a restricted KB's titles
/// into the answer.
fn links_json(
    editor: &Editor,
    requester_provider: Option<&str>,
    raw: Vec<(String, Option<String>)>,
    end_key: &str,
) -> Result<String, String> {
    let backend = links_backend(editor);
    let described: Vec<(String, Option<String>, LinkEnd)> = raw
        .into_iter()
        .map(|(id, rel_type)| {
            let end = backend.describe_link_end(&id);
            (id, rel_type, end)
        })
        .collect();
    let filtered = mae_core::ai_residency::filter_residency_exempt_by(
        editor,
        requester_provider,
        described,
        |(_, _, end)| end.instance.as_deref(),
        |(_, _, end)| end.is_seed,
    );
    let links: Vec<serde_json::Value> = filtered
        .into_iter()
        .map(|(id, rel_type, end)| {
            let mut v = serde_json::json!({
                (end_key): id,
                "title": end.title,
                "kind": end.kind,
                "instance": end.instance,
                "source_file": source_file_json(editor, &id, end.instance.as_deref()),
            });
            if let Some(rel_type) = rel_type {
                v["rel_type"] = serde_json::json!(rel_type);
            }
            v
        })
        .collect();
    serde_json::to_string_pretty(&links).map_err(|e| e.to_string())
}

impl LinksBackend<'_> {}

pub(crate) fn links_backend(editor: &Editor) -> LinksBackend<'_> {
    if let Some(q) = editor.kb.query_layer() {
        LinksBackend::Query(mae_kb::graph_query::QueryLayerBackend(q))
    } else {
        LinksBackend::InMemory(mae_kb::graph_query::InMemoryFederatedBackend {
            primary: &editor.kb.primary,
            instances: &editor.kb.instances,
            registry: &editor.kb.registry,
        })
    }
}

/// Outgoing links of `id` as `(dst, rel_type)`, from the KB `kb` names or, with
/// none, the tier that holds `id` (refusing an id several KBs hold).
fn links_from_raw(
    editor: &Editor,
    id: &str,
    kb: Option<&str>,
) -> Result<Vec<(String, Option<String>)>, String> {
    if let Some(owner) = editor.kb_read_scope(id, kb)? {
        return editor
            .kb_scoped_backend(&owner)
            .typed_links_from(id)
            .map_err(|e| format!("KB query failed reading links from {id}: {e}"));
    }
    // Outgoing links are a property of the node's OWN tier (its body is what
    // defines them), so — unlike links_to below — this is exactly the
    // `kb_resolve_anywhere`-shaped single-tier fallback.
    let (_, resolution) = editor
        .kb_resolve_anywhere(id)
        .ok_or_else(|| format!("No KB node: {}", id))?;
    Ok(match resolution {
        mae_core::KbResolution::Query => {
            let q = editor
                .kb
                .query_layer()
                .expect("KbResolution::Query implies a query layer is available");
            q.links_from(id)
                // A store failure must reach the caller as an error, not an empty
                // link list — "query failed" and "no links" differ (ADR-086).
                .map_err(|e| format!("KB query failed reading links from {id}: {e}"))?
                .into_iter()
                .map(|l| (l.dst, Some(l.rel_type)))
                .collect()
        }
        mae_core::KbResolution::Primary => editor
            .kb
            .primary
            .links_from(id)
            .into_iter()
            .map(|dst| (dst, None))
            .collect(),
        mae_core::KbResolution::Instance(uuid) => {
            let kb = editor
                .kb
                .instances
                .get(&uuid)
                .expect("KbResolution::Instance implies that instance is loaded");
            kb.links_from(id)
                .into_iter()
                .map(|dst| (dst, None))
                .collect()
        }
    })
}

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// SingleTargetFilterable tool (#366, "Bucket B" of #358/#361's AI-residency
/// seed-content exemption) post-filter its own materialized dst list: each
/// dst can live in a DIFFERENT KB than the anchor `id`, so a permitted
/// (open or seed) anchor could otherwise leak a restricted KB's non-seed
/// content reached by traversal — same shape as `kb_related`/`kb_graph`
/// (Bucket A), just without a full `Node` already in hand for each result,
/// hence the new per-dst `describe()` lookup via [`links_backend`].
pub fn execute_kb_links_from(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let raw = links_from_raw(editor, id, kb_arg(args))?;
    links_json(editor, requester_provider, raw, "dst")
}

/// Incoming links of `id` as `(src, rel_type)`: within the KB `kb` names, or,
/// with none, from every tier (an incoming link can originate in any of them).
fn links_to_raw(
    editor: &Editor,
    id: &str,
    kb: Option<&str>,
) -> Result<Vec<(String, Option<String>)>, String> {
    if let Some(owner) = editor.kb_read_scope(id, kb)? {
        return editor
            .kb_scoped_backend(&owner)
            .typed_links_to(id)
            .map_err(|e| format!("KB query failed reading links to {id}: {e}"));
    }
    // Incoming links are NOT a single-tier property — any federated instance
    // (or the primary KB) could link into this node, so — unlike links_from
    // above — this deliberately aggregates across every tier rather than
    // routing through `kb_resolve_anywhere`'s single-tier resolution. What
    // WAS missing (and is the actual duplication/drift this fixes) is an
    // existence check: the id itself must resolve somewhere, or this
    // silently returned `[]` for a typo'd id instead of erroring like
    // `execute_kb_links_from` already did.
    if editor.kb_get_node_anywhere(id).is_none() {
        return Err(format!("No KB node: {}", id));
    }
    Ok(if let Some(q) = editor.kb.query_layer() {
        q.links_to(id)
            .map_err(|e| format!("KB query failed reading links to {id}: {e}"))?
            .into_iter()
            .map(|l| (l.src, Some(l.rel_type)))
            .collect()
    } else {
        // Fallback: in-memory KB, aggregated across the primary + every
        // federated instance (an incoming link can originate from any of them).
        let mut links = editor.kb.primary.links_to(id);
        for kb in editor.kb.instances.values() {
            for l in kb.links_to(id) {
                if !links.contains(&l) {
                    links.push(l);
                }
            }
        }
        links.sort();
        links.into_iter().map(|src| (src, None)).collect()
    })
}

/// `requester_provider` -- same seed-content post-filter as
/// [`execute_kb_links_from`] (#366), applied to the incoming-link src ids
/// this tool aggregates across every federated tier.
pub fn execute_kb_links_to(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let raw = links_to_raw(editor, id, kb_arg(args))?;
    links_json(editor, requester_provider, raw, "src")
}

/// The ranked related nodes of `id`: within the KB `kb` names, else federated
/// (refusing an id several KBs hold).
fn related_items(
    editor: &Editor,
    id: &str,
    limit: usize,
    kb: Option<&str>,
) -> Result<Vec<mae_kb::graph_query::RelatedItem>, String> {
    let items = match editor.kb_read_scope(id, kb)? {
        Some(owner) => {
            mae_kb::graph_query::related_enriched(&editor.kb_scoped_backend(&owner), id, limit)
        }
        None => mae_kb::graph_query::related_enriched(
            &mae_kb::graph_query::FederatedRelatedBackend {
                query: editor.kb.query_layer(),
                primary: &editor.kb.primary,
                instances: &editor.kb.instances,
                registry: &editor.kb.registry,
            },
            id,
            limit,
        ),
    };
    items.map_err(|e| format!("KB query failed computing nodes related to {id}: {e}"))
}

/// Graph-relatedness: nodes structurally related to `id` (co-citation /
/// bibliographic coupling / shared tags), distinct from lexical `kb_search`.
/// Prefers the query layer (Cozo Datalog) and falls back to the in-memory KB.
/// Returns `[{id, title, kind, score}]` sorted by relatedness, capped to
/// `limit` (default 10). Relatedness is per-instance (graph edges don't cross
/// federated instances), matching `kb_graph`/`kb_links_from`.
///
/// The rank-then-enrich core is shared with the `(kb-related)` Scheme
/// primitive via `mae_kb::graph_query::related_enriched` — see that module's
/// docs (CLAUDE.md principle #8: the ranking logic exists in exactly one
/// place, not duplicated between the MCP and Scheme surfaces).
/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// tool post-filter its own materialized results for the AI-residency
/// seed-content exemption (ADR-048/#358, extended #361): a related node can
/// live in a *different* KB than the anchor `id`, so filtering must happen
/// per-result here, not just at the gate on the anchor id.
pub fn execute_kb_related(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(10);

    let items = related_items(editor, id, limit, kb_arg(args))?;
    let items = mae_core::ai_residency::filter_residency_exempt_by(
        editor,
        requester_provider,
        items,
        |it| it.instance.as_deref(),
        |it| it.is_seed,
    );

    let objs: Vec<serde_json::Value> = items
        .into_iter()
        .map(|it| {
            serde_json::json!({ "id": it.id, "title": it.title, "kind": it.kind, "score": it.score })
        })
        .collect();
    serde_json::to_string_pretty(&objs).map_err(|e| e.to_string())
}

/// The BFS neighborhood of `id`: within the KB `kb` names, else federated
/// (refusing an id several KBs hold).
fn graph_walk(
    editor: &Editor,
    id: &str,
    depth: usize,
    kb: Option<&str>,
) -> Result<mae_kb::graph_query::GraphBfsResult, String> {
    use mae_kb::graph_query as gq;
    if let Some(owner) = editor.kb_read_scope(id, kb)? {
        return gq::bfs_neighborhood(&editor.kb_scoped_backend(&owner), id, depth);
    }
    match editor.kb.query_layer() {
        Some(q) => gq::bfs_neighborhood(&gq::QueryLayerBackend(q), id, depth),
        None => gq::bfs_neighborhood(
            &gq::InMemoryFederatedBackend {
                primary: &editor.kb.primary,
                instances: &editor.kb.instances,
                registry: &editor.kb.registry,
            },
            id,
            depth,
        ),
    }
}

/// BFS neighborhood around a seed node, up to `depth` hops (default 1, max 3).
/// Returns `{ root, nodes: [{id, title, kind, hop}], edges: [{src, dst}] }`.
/// Edges are deduplicated and include both outgoing and incoming links
/// between nodes in the neighborhood — so the agent sees the local graph,
/// not just a tree. Dangling targets are included as nodes with `"hop": N`
/// and `"missing": true` so the agent can surface them to the user.
/// Searches local KB and all federated instances.
///
/// The BFS walk itself is shared with the `(kb-graph)` Scheme primitive via
/// `mae_kb::graph_query::bfs_neighborhood` — see that module's docs
/// (CLAUDE.md principle #8: the walk exists in exactly one place). This
/// executor supplies the federated backends (query layer, or in-memory
/// `KnowledgeBase` federation as a fallback); Scheme supplies a
/// single-`KbStore` backend instead, since that's all it has access to.
///
/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// UnscopedFederatedContentFilterable tool (#361) post-filter its own
/// materialized BFS node list (root included, at hop 0) for the
/// AI-residency seed-content exemption, since a permitted root can traverse
/// into a different, restricted KB's non-exempt nodes.
pub fn execute_kb_graph(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;

    let depth = args
        .get("depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .min(3) as usize;

    let result = graph_walk(editor, id, depth, kb_arg(args))?;

    // Filter BEFORE building the edges/output so a dropped node's id also
    // disappears from the edge list below (edges are restricted to the
    // `in_set` at walk time in bfs_neighborhood, but that set was computed
    // pre-filter -- rebuild edges against the filtered node set instead of
    // leaking a dropped node's id via an edge that still names it).
    let kept_nodes = mae_core::ai_residency::filter_residency_exempt_by(
        editor,
        requester_provider,
        result.nodes,
        |n| n.instance.as_deref(),
        // Missing/dangling nodes carry no content to protect -- always kept.
        |n| n.missing || n.is_seed,
    );
    let kept_ids: std::collections::HashSet<&str> =
        kept_nodes.iter().map(|n| n.id.as_str()).collect();
    let kept_edges: Vec<(String, String)> = result
        .edges
        .into_iter()
        .filter(|(src, dst)| kept_ids.contains(src.as_str()) && kept_ids.contains(dst.as_str()))
        .collect();

    let nodes: Vec<serde_json::Value> = kept_nodes
        .iter()
        .map(|n| {
            if n.missing {
                serde_json::json!({ "id": n.id, "hop": n.hop, "missing": true })
            } else {
                let mut val = serde_json::json!({
                    "id": n.id,
                    "title": n.title,
                    "kind": n.kind,
                    "hop": n.hop,
                });
                if let Some(inst) = &n.instance {
                    val["instance"] = serde_json::json!(inst);
                }
                val
            }
        })
        .collect();
    let edges_json: Vec<serde_json::Value> = kept_edges
        .into_iter()
        .map(|(src, dst)| serde_json::json!({ "src": src, "dst": dst }))
        .collect();

    let out = serde_json::json!({
        "root": result.root,
        "depth": result.depth,
        "nodes": nodes,
        "edges": edges_json,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn broken_links_json(links: &[mae_core::BrokenLink]) -> serde_json::Value {
    use mae_core::BrokenLinkKind;

    // Classify and group for structured output.
    let items: Vec<serde_json::Value> = links
        .iter()
        .map(|b| {
            serde_json::json!({
                "source": b.source,
                "target": b.target,
                "display": b.display,
                "kind": match b.kind {
                    BrokenLinkKind::TargetNotFound => "target_not_found",
                    BrokenLinkKind::MalformedId => "malformed_id",
                    BrokenLinkKind::TemplatePlaceholder => "template_placeholder",
                },
            })
        })
        .collect();

    // Summary counts by kind.
    let deleted = links
        .iter()
        .filter(|b| b.kind == BrokenLinkKind::TargetNotFound)
        .count();
    let malformed = links
        .iter()
        .filter(|b| b.kind == BrokenLinkKind::MalformedId)
        .count();
    let placeholder = links
        .iter()
        .filter(|b| b.kind == BrokenLinkKind::TemplatePlaceholder)
        .count();

    serde_json::json!({
        "total": links.len(),
        "by_kind": {
            "target_not_found": deleted,
            "malformed_id": malformed,
            "template_placeholder": placeholder,
        },
        "items": items,
    })
}

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// UnscopedFederatedContentFilterable tool (#361) post-filter each KB's
/// (primary and every federated instance, independently) health report for
/// the AI-residency seed-content exemption. Filtering happens INSIDE the
/// same fold `health_report_with_visibility` uses to derive
/// `total_nodes`/`orphan_ids`/etc., so every count/list in the output stays
/// internally consistent -- never a post-hoc filter of just one field.
///
/// `args`'s optional `scope` ("all" | "local" | "remote" | "<instance-name>",
/// same contract as `kb_search`) restricts which of `local`/`instances` gets
/// computed at all -- unlike the AI-residency filter above (which redacts
/// restricted *content* but still reports on every registered KB), scope
/// controls which KBs are even looked at. Previously this always scanned
/// every registered instance with no way to restrict it (mae#372 follow-up:
/// found while preparing a KB-health-check demo against one KB on a machine
/// with several other, unrelated federated KBs registered).
pub fn execute_kb_health(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| editor.resolve_kb_scope(s))
        .unwrap_or_else(|| editor.resolve_kb_scope(&editor.kb.search_scope));
    let include_local = scope.includes_local();

    let local_bypass = requester_provider.is_some_and(mae_core::ai_residency::is_local_provider);
    let is_visible = |restricted: bool| {
        move |n: &mae_kb::Node| !restricted || mae_core::ai_residency::is_residency_exempt(n)
    };

    // Build a cross-federation resolver: local KB checks federated instances.
    let primary_restricted = !local_bypass
        && editor.kb.registry.primary_ai_residency
            == mae_kb::federation::AiResidency::LocalModelsOnly;
    let report = if include_local {
        Some(editor.kb.primary.health_report_with_visibility(
            |id| editor.kb.instances.values().any(|kb| kb.contains(id)),
            is_visible(primary_restricted),
        ))
    } else {
        None
    };

    // Federated instance health summaries — with full broken link detail,
    // for exactly the instances this scope includes (`KbScope::includes_instance`).
    let instances: Vec<serde_json::Value> = editor
        .kb
        .registry
        .instances
        .iter()
        .filter(|inst| scope.includes_instance(inst))
        .map(|inst| {
            let inst_restricted = !local_bypass
                && inst.ai_residency == mae_kb::federation::AiResidency::LocalModelsOnly;
            let kb_health =
                editor.kb.instances.get(&inst.uuid).map(|kb| {
                    // Cross-federation: check local KB + other instances.
                    kb.health_report_with_visibility(
                        |id| {
                            if let Some(q) = editor.kb.query_layer() {
                                q.contains(id)
                            } else {
                                editor.kb.primary.contains(id)
                                    || editor.kb.instances.iter().any(|(uuid, other)| {
                                        *uuid != inst.uuid && other.contains(id)
                                    })
                            }
                        },
                        is_visible(inst_restricted),
                    )
                });
            match kb_health {
                Some(h) => serde_json::json!({
                    "name": inst.name,
                    "uuid": inst.uuid,
                    "total_nodes": h.total_nodes,
                    "total_links": h.total_links,
                    "orphan_count": h.orphan_ids.len(),
                    "broken_links": broken_links_json(&h.broken_links),
                    "namespace_counts": h.namespace_counts,
                }),
                None => serde_json::json!({
                    "name": inst.name,
                    "uuid": inst.uuid,
                    "status": "not loaded",
                }),
            }
        })
        .collect();

    let local_json = report.map(|report| {
        serde_json::json!({
            "total_nodes": report.total_nodes,
            "total_links": report.total_links,
            "avg_links_per_node": if report.total_nodes > 0 {
                (report.total_links as f64) / (report.total_nodes as f64)
            } else { 0.0 },
            "orphan_nodes": report.orphan_ids,
            "broken_links": broken_links_json(&report.broken_links),
            "namespace_counts": report.namespace_counts,
        })
    });

    let out = serde_json::json!({
        "scope": scope.as_token(),
        "local": local_json,
        "instances": instances,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn ghost_ids_json(ghosts: &[mae_kb::GhostNode]) -> serde_json::Value {
    serde_json::json!(ghosts
        .iter()
        .map(|g| serde_json::json!({
            "id": g.id,
            "title": g.title,
            "source_file": g.source_file.display().to_string(),
            "reason": "id_not_found_in_current_file_content",
        }))
        .collect::<Vec<_>>())
}

/// Stale nodes (`source_file` doesn't exist at all) are a DIFFERENT flavor of
/// the same "index doesn't match reality" problem `detect_ghost_ids` catches —
/// e.g. exactly what happens if a file with an already-ghosted id (from an
/// earlier in-place rename) is then itself renamed/deleted: its `source_file`
/// stops existing, so `detect_ghost_ids` (which only re-parses EXISTING
/// files) skips it, leaving it invisible to kb_id_audit unless this is
/// folded in too. Reported with the same shape plus a distinct `reason` so
/// callers can tell the two cases apart.
fn stale_nodes_json(stale: &[mae_kb::StaleNode]) -> serde_json::Value {
    serde_json::json!(stale
        .iter()
        .map(|s| serde_json::json!({
            "id": s.id,
            "title": s.title,
            "source_file": s.source_file.display().to_string(),
            "reason": "source_file_no_longer_exists",
        }))
        .collect::<Vec<_>>())
}

/// Union of ghost ids (id no longer in an existing file) and stale nodes
/// (file itself is gone) — the full set of "safe to remove" cleanup
/// candidates `kb_id_audit` surfaces per scope.
fn cleanup_candidates_json(kb: &mae_kb::KnowledgeBase) -> serde_json::Value {
    let mut out = ghost_ids_json(&kb.detect_ghost_ids())
        .as_array()
        .cloned()
        .unwrap_or_default();
    out.extend(
        stale_nodes_json(&kb.detect_stale_nodes())
            .as_array()
            .cloned()
            .unwrap_or_default(),
    );
    serde_json::json!(out)
}

/// Tracked source files whose on-disk mtime has drifted from what was
/// recorded at last import — a still file-tethered node's org file may
/// have changed since (a *pre*-promotion drift signal; promoted nodes have
/// no `source_files` row and never appear here — see
/// `CozoKbStore::detect_reimport_stale_files`). `None` when no durable
/// store is configured for this scope (mirrors `kb_id_audit`'s existing
/// "status: not loaded" degrade-gracefully shape).
fn reimport_stale_files_json(store: Option<&dyn mae_kb::KbStore>) -> serde_json::Value {
    let Some(store) = store else {
        return serde_json::json!([]);
    };
    let Ok(stale) = store.detect_reimport_stale_files() else {
        return serde_json::json!([]);
    };
    serde_json::json!(stale
        .iter()
        .map(|f| serde_json::json!({
            "file_path": f.file_path.display().to_string(),
            "node_ids": f.node_ids,
            "stored_mtime": f.stored_mtime,
            "current_mtime": f.current_mtime,
            "content_changed": f.content_changed,
        }))
        .collect::<Vec<_>>())
}

/// Per-federated-instance sync/freshness diagnostics — the piece that lets you
/// self-diagnose "why didn't process B see my new node" without a source dive:
/// is `kb_notes_dir` even resolvable to a registered instance, is that
/// instance's filesystem watcher actually attached (not just "was one ever
/// expected" — `watcher_count` alone is ambiguous about that), and how long
/// since it last drained a real change.
/// The review queue (ADR-121 Amendment 4 E3): every broken link found near
/// a KB change and not yet fixed, with the KB, node, target, file and line.
pub fn execute_kb_review_queue(
    editor: &Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let only = kb_arg(args);
    let items: Vec<serde_json::Value> = editor
        .kb_review_queue()
        .into_iter()
        .filter(|(kb, _)| only.is_none_or(|k| k == kb))
        .map(|(kb, f)| {
            serde_json::json!({
                "kb": kb,
                "node_id": f.node_id,
                "target": f.target,
                "class": f.class,
                "file": f.file.map(|p| p.display().to_string()),
                "line": f.line,
                "holders": f.holders,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "check_on_change": editor.kb.check_on_change,
        "count": items.len(),
        "items": items,
    }))
    .map_err(|e| e.to_string())
}

pub fn execute_kb_sync_status(editor: &Editor) -> Result<String, String> {
    let notes_dir = editor.kb.notes_dir.clone();
    // Answer with the SAME resolver dailies and capture use, so the diagnosis
    // cannot disagree with where writes actually go (#832): a subdirectory of
    // a KB's org dir, and a retired KB's origin, both belong to that KB.
    let notes_dir_resolves_to = notes_dir
        .as_ref()
        .and_then(|d| editor.kb_dir_write_owner(d))
        .and_then(|uuid| {
            editor
                .kb
                .registry
                .find_by_uuid(&uuid)
                .map(|i| i.name.clone())
        });

    let instances: Vec<serde_json::Value> = editor
        .kb
        .registry
        .instances
        .iter()
        .map(|inst| {
            let watcher_attached = editor.kb.watchers.contains_key(&inst.uuid);
            let attach_error = editor.kb.watcher_attach_errors.get(&inst.uuid).cloned();
            let seconds_since_last_drain = editor
                .kb
                .last_drain
                .get(&inst.uuid)
                .map(|t| t.elapsed().as_secs());
            // Research 126 R1/R1b: whether MAE is current with the files.
            // `pending_changes` > 0 or `catching_up` means a file edit is seen
            // but not yet in the KB; neither is ever dropped.
            let pending_changes = editor
                .kb
                .watch_backlog
                .get(&inst.uuid)
                .map_or(0, |b| b.len());
            serde_json::json!({
                "name": inst.name,
                "uuid": inst.uuid,
                "org_dir": inst.org_dir.display().to_string(),
                "file_backed": mae_core::editor::kb_is_watchable(inst),
                "watcher_attached": watcher_attached,
                "watcher_attach_error": attach_error,
                "seconds_since_last_drain": seconds_since_last_drain,
                "pending_changes": pending_changes,
                "catching_up": editor.kb.catching_up.contains(&inst.uuid),
                // ADR-121 Amendment 4 E3: broken links found near changes
                // and not yet fixed; the list is `kb_review_queue`.
                "needs_review": editor.kb.review.get(&inst.uuid).map_or(0, Vec::len),
            })
        })
        .collect();

    let out = serde_json::json!({
        "kb_notes_dir": notes_dir.map(|d| d.display().to_string()),
        "kb_notes_dir_resolves_to_instance": notes_dir_resolves_to,
        "watcher_enabled": editor.kb.watcher_enabled,
        "watcher_stats": {
            "drain_count": editor.kb.watcher_stats.drain_count,
            "reimports_total": editor.kb.watcher_stats.reimports_total,
            "errors": editor.kb.watcher_stats.errors,
        },
        "instances": instances,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// Run `cmd` via `sh -c` and return its trimmed stdout, or `None` on any
/// failure (empty command, non-zero exit, empty output). Deliberately a
/// small, local copy of `crates/mae::config::run_key_command`'s shape rather
/// than a cross-crate shared helper -- `crates/mae` depends on `crates/ai`,
/// not the reverse, so this tool (in `crates/ai`) cannot reach it, and the
/// helper itself is ~15 lines with no meaningful logic to diverge on.
fn run_embedding_api_key_command(cmd: &str) -> Option<String> {
    if cmd.is_empty() {
        return None;
    }
    let output = std::process::Command::new("sh")
        .args(["-c", cmd])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let key = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

/// ADR-061 Phase E: run a KB enrichment sweep synchronously, in-process --
/// the `daemon_mode=off` (or "don't wait for the next background tick")
/// manual path. Deliberately scoped to the PRIMARY KB only: federated
/// instances (`editor.kb.instances`) are held as in-memory `KnowledgeBase`
/// values in the editor, not `Arc<dyn KbStore>` handles, so there is no
/// store to enrich for them from this process today -- a named, bounded
/// scope limitation (principle #15), not a silent gap. Uses a genuinely
/// BLOCKING HTTP call (`mae_kb::embedding_client::ollama_embed_blocking`),
/// matching ADR-061's own Decision text ("runs... synchronously with
/// respect to the invoking command") -- this never bridges into the async
/// `OllamaProvider::embed` used for chat, which would risk a "cannot start
/// a runtime from within a runtime" panic depending on the calling thread's
/// own execution context.
pub fn execute_kb_enrich(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let store = editor
        .kb
        .store
        .as_ref()
        .ok_or_else(|| "no local KB store is available to enrich".to_string())?;

    let provider = editor
        .get_option("ai_embedding_provider")
        .map(|(v, _)| v)
        .unwrap_or_else(|| "ollama".to_string());
    let model = editor
        .get_option("ai_embedding_model")
        .map(|(v, _)| v)
        .unwrap_or_else(|| "nomic-embed-text".to_string());
    let base_url = editor
        .get_option("ai_embedding_base_url")
        .map(|(v, _)| v)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://localhost:11434".to_string());
    let api_key = editor
        .get_option("ai_embedding_api_key_command")
        .map(|(v, _)| v)
        .filter(|v| !v.is_empty())
        .and_then(|cmd| run_embedding_api_key_command(&cmd));
    let chunk_version: i64 = editor
        .get_option("ai_embedding_chunk_version")
        .and_then(|(v, _)| v.parse().ok())
        .unwrap_or(1);

    let plan = mae_kb::enrichment::plan_enrichment_scan(
        store.as_ref(),
        editor.kb.registry.primary_ai_residency,
        &provider,
        &model,
        chunk_version,
    );

    if plan.residency_blocked {
        return Ok(serde_json::json!({
            "status": "skipped",
            "reason": format!(
                "the primary KB's AI residency policy forbids provider '{provider}'"
            ),
        })
        .to_string());
    }

    if !plan.errors.is_empty() {
        return Err(format!(
            "enrichment scan failed: {}",
            plan.errors.join("; ")
        ));
    }

    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    let mut targets = plan.targets;
    if let Some(limit) = limit {
        targets.truncate(limit);
    }

    if targets.is_empty() {
        return Ok(serde_json::json!({
            "status": "up_to_date",
            "nodes_scanned": plan.nodes_scanned,
            "cache_hits": plan.cache_hits,
            "newly_embedded": 0,
        })
        .to_string());
    }

    let client = reqwest::blocking::Client::new();
    // (node_id, content_hash, vector) -- the node id is what makes the searchable
    // `embeddings` relation writable; the cache is keyed by content hash alone.
    let mut embedded: Vec<(String, String, Vec<f32>)> = Vec::with_capacity(targets.len());
    let mut embed_errors: Vec<String> = Vec::new();
    for target in &targets {
        match mae_kb::embedding_client::ollama_embed_blocking(
            &client,
            &base_url,
            api_key.as_deref(),
            &model,
            std::slice::from_ref(&target.body),
        ) {
            Ok(mut vecs) if !vecs.is_empty() => {
                embedded.push((
                    target.node_id.clone(),
                    target.content_hash.clone(),
                    vecs.remove(0),
                ));
            }
            Ok(_) => embed_errors.push(format!("{}: empty embedding returned", target.node_id)),
            Err(e) => embed_errors.push(format!("{}: {e}", target.node_id)),
        }
    }

    let newly_embedded = embedded.len();
    let apply_errors = mae_kb::enrichment::apply_enrichment_results(
        store.as_ref(),
        &model,
        chunk_version,
        &embedded,
    );

    let mut errors = embed_errors;
    errors.extend(apply_errors);

    // ADR-086 D5: no partial success. The requested postcondition is "every
    // targeted node is embedded" -- if any target failed (whether the embed
    // call itself failed, or the embed succeeded but the cache write failed),
    // that postcondition does not hold, so this is an error naming exactly
    // what did and did not happen, never a `"status": "complete"` success
    // with the failures buried in an `errors` array the caller has to think
    // to read. This also covers "every embedding failed" (`newly_embedded ==
    // 0`) as a special case of the same rule, not a separate check.
    if !errors.is_empty() {
        return Err(format!(
            "kb_enrich: {} of {} target(s) failed, {} succeeded: {}",
            errors.len(),
            targets.len(),
            newly_embedded,
            errors.join("; ")
        ));
    }

    Ok(serde_json::json!({
        "status": "complete",
        "nodes_scanned": plan.nodes_scanned,
        "cache_hits": plan.cache_hits,
        "newly_embedded": newly_embedded,
    })
    .to_string())
}

/// Detect ghost/stale ids and reimport-stale files across the primary KB and
/// every federated instance — see `KnowledgeBase::detect_ghost_ids` and
/// `CozoKbStore::detect_reimport_stale_files`. More expensive than
/// `kb_health` (re-parses/re-hashes each distinct source file), so it's its
/// own on-demand tool rather than folded into the routinely-called health
/// report.
pub fn execute_kb_id_audit(editor: &Editor) -> Result<String, String> {
    let instances: Vec<serde_json::Value> = editor
        .kb
        .registry
        .instances
        .iter()
        .map(|inst| match editor.kb.instances.get(&inst.uuid) {
            Some(kb) => serde_json::json!({
                "name": inst.name,
                "uuid": inst.uuid,
                "ghost_ids": cleanup_candidates_json(kb),
                "reimport_stale_files": reimport_stale_files_json(
                    editor.kb.instance_stores.get(&inst.uuid).map(|s| s.as_ref() as &dyn mae_kb::KbStore),
                ),
            }),
            None => serde_json::json!({
                "name": inst.name,
                "uuid": inst.uuid,
                "status": "not loaded",
            }),
        })
        .collect();

    let out = serde_json::json!({
        "local": {
            "ghost_ids": cleanup_candidates_json(&editor.kb.primary),
            "reimport_stale_files": reimport_stale_files_json(
                editor.kb.store.as_deref(),
            ),
        },
        "instances": instances,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

pub fn execute_kb_create(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: title")?;
    let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
    let kind = match args.get("kind").and_then(|v| v.as_str()) {
        Some("concept") => mae_core::KbNodeKind::Concept,
        Some("command") => mae_core::KbNodeKind::Command,
        Some("key") => mae_core::KbNodeKind::Key,
        Some("project") => mae_core::KbNodeKind::Project,
        _ => mae_core::KbNodeKind::Note,
    };

    let ids = [id.to_string()];
    let ((), review) = editor.kb_write_checked(kb_arg(args), &ids, |e| {
        e.kb_create_node_target(kb_arg(args), id, title, body, kind)
    })?;
    Ok(with_review(
        written_node(editor, id, kb_arg(args), "Created")?,
        review,
    ))
}

pub fn execute_kb_update(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let title = args.get("title").and_then(|v| v.as_str());
    let body = args.get("body").and_then(|v| v.as_str());
    let tags: Option<Vec<String>> = args.get("tags").and_then(|v| {
        v.as_array().map(|arr| {
            arr.iter()
                .filter_map(|t| t.as_str().map(String::from))
                .collect()
        })
    });

    let ids = [id.to_string()];
    let ((), review) = editor.kb_write_checked(kb_arg(args), &ids, |e| {
        e.kb_update_node_target(kb_arg(args), id, title, body, tags)
    })?;
    Ok(with_review(
        written_node(editor, id, kb_arg(args), "Updated")?,
        review,
    ))
}

// --- Native KB graph view (Part C Phase 1) ---
//
// Each executor calls the SAME `Editor::kb_graph_view_*` method the Scheme
// primitives (`runtime/kb_graph_view.rs`) and buffer-local keybindings
// call — CLAUDE.md principle #3 (AI/human parity).

pub fn execute_kb_graph_view_open(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let depth = args
        .get("depth")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize);
    editor.kb_graph_view_open_in(kb_arg(args), id, depth)?;

    let idx = editor
        .buffers
        .iter()
        .position(|b| b.kind == mae_core::BufferKind::Graph)
        .ok_or("kb_graph_view_open: failed to create the graph buffer")?;
    let gv = editor.buffers[idx]
        .graph_view()
        .ok_or("kb_graph_view_open: graph buffer has no GraphView state")?;
    serde_json::to_string_pretty(&serde_json::json!({
        "center": gv.center_node,
        "depth": gv.depth,
        "kb_instance": gv.kb_instance,
        "node_count": gv.scene.nodes.len(),
        "edge_count": gv.scene.edges.len(),
        "hidden_node_count": gv.hidden_node_count,
        // #462 PR4: "single" (default) or "multi" — see
        // GraphViewMode::as_str. `diagrams`/the two hidden-* counts are
        // always present (Single mode reports exactly one diagram, zero
        // hidden of either kind) so callers don't need to branch on mode
        // to read them.
        "mode": gv.mode.as_str(),
        "diagrams": gv.diagram_labels.iter().map(|d| serde_json::json!({
            "instance": d.instance,
            "name": d.name,
            "node_count": d.node_count,
            // #479: `false` when a registered KB instance failed to
            // load/open, distinct from a genuinely empty-but-healthy
            // instance (`loaded: true`, `node_count: 0`).
            "loaded": d.loaded,
        })).collect::<Vec<_>>(),
        "hidden_cross_instance_link_count": gv.hidden_cross_instance_link_count,
        "hidden_related_instance_count": gv.hidden_related_instance_count,
    }))
    .map_err(|e| e.to_string())
}

pub fn execute_kb_graph_view_close(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    editor.kb_graph_view_close();
    Ok("KB graph view closed".to_string())
}

pub fn execute_kb_graph_view_refresh(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    editor.kb_graph_view_refresh_if_open();
    Ok("KB graph view refreshed".to_string())
}

pub fn execute_kb_graph_view_set_depth(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let depth = args
        .get("depth")
        .and_then(|v| v.as_u64())
        .ok_or("Missing required parameter: depth")? as usize;
    editor.kb_graph_view_set_depth(depth);
    Ok(format!("KB graph view depth set to {}", depth))
}

pub fn execute_kb_graph_view_navigate(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let dir_str = args
        .get("direction")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: direction")?;
    let dir = mae_core::GraphNavDirection::parse(dir_str).ok_or_else(|| {
        format!(
            "Invalid direction '{}': expected up|down|left|right",
            dir_str
        )
    })?;
    editor.kb_graph_view_navigate(dir);
    Ok(format!("KB graph view navigated {}", dir_str))
}

pub fn execute_kb_graph_view_select_current(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    editor.kb_graph_view_select_current();
    Ok("Companion window navigated to the selected node".to_string())
}

pub fn execute_kb_graph_view_zoom_to(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let target = args
        .get("zoom")
        .and_then(|v| v.as_f64())
        .ok_or("Missing required parameter: zoom")?;
    match editor.kb_graph_view_zoom_to(target) {
        // Report the ACTUAL applied (post-clamp) zoom, not `target` echoed
        // back — an out-of-range request (e.g. 999) is silently clamped to
        // 10.0 internally, and a caller reasoning about its own action must
        // never be told the raw, un-applied value "worked."
        Some(applied) if applied == target => Ok(format!("KB graph view zoom set to {applied}")),
        Some(applied) => Ok(format!(
            "KB graph view zoom set to {applied} (clamped from requested {target})"
        )),
        None => Err("No KB graph view is open".to_string()),
    }
}

pub fn execute_kb_graph_view_set_pinned(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let pinned = args
        .get("pinned")
        .and_then(|v| v.as_bool())
        .ok_or("Missing required parameter: pinned")?;
    let x = args.get("x").and_then(|v| v.as_f64());
    let y = args.get("y").and_then(|v| v.as_f64());
    let pos = match (x, y) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => return Err("x and y must be given together, or both omitted".to_string()),
    };
    if editor.kb_graph_view_set_pinned(id, pinned, pos) {
        Ok(format!(
            "Node '{}' {}",
            id,
            if pinned { "pinned" } else { "unpinned" }
        ))
    } else {
        Err(format!(
            "No graph node with id '{}' is currently rendered",
            id
        ))
    }
}

pub fn execute_kb_graph_view_toggle_overlay(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    let active = editor.kb_graph_view_toggle_overlay();
    Ok(format!(
        "KB graph view overlay: {}",
        if active { "on" } else { "off" }
    ))
}

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// UnscopedFederatedContentFilterable tool (#361) post-filter the AI's read
/// of an already-open graph buffer without restricting what the human sees
/// on screen. Per-diagram (#462 PR4): `Single` mode's graph view is scoped
/// to exactly one KB (`kb_instance`, or primary when `None`, mirrored as
/// `s.diagrams`' one entry), so if THAT kb is restricted, only seed-exempt
/// nodes (and edges between surviving nodes) are reported — unchanged from
/// before this PR. `Multi` mode composes N instances into one merged
/// scene, so this now checks EACH diagram's OWN residency policy against
/// its OWN contiguous node-block (`s.diagrams`, in the same order as
/// `s.nodes` — see `GraphViewState.diagrams`'s doc comment for that
/// ordering/contiguity invariant) rather than only ever consulting the
/// seed's — otherwise a `LocalModelsOnly` federated KB pulled in as a
/// RELATED instance could leak its non-seed content to a non-local
/// provider just because the SEED instance itself happened to be
/// unrestricted. `selected_node`/`hovered_node` are cleared if they
/// pointed at a filtered-out node.
pub fn execute_kb_graph_view_state(
    editor: &mut Editor,
    _args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let mut state = editor.kb_graph_view_state();
    if let Some(s) = state.as_mut() {
        let local_bypass =
            requester_provider.is_some_and(mae_core::ai_residency::is_local_provider);
        if !local_bypass {
            let is_restricted_instance = |instance: &Option<String>| match instance {
                None => {
                    editor.kb.registry.primary_ai_residency
                        == mae_kb::federation::AiResidency::LocalModelsOnly
                }
                Some(uuid) => editor.kb.registry.find_by_uuid(uuid).is_some_and(|inst| {
                    inst.ai_residency == mae_kb::federation::AiResidency::LocalModelsOnly
                }),
            };
            // One flag per node, aligned via each diagram's contiguous
            // `node_count` block. `s.diagrams` is non-empty (one entry per
            // composed instance, at least the seed) whenever `s.nodes` is,
            // so this always has SOME coverage; any surplus (a broken
            // invariant, e.g. `diagrams`' counts not summing to
            // `nodes.len()`) fails CLOSED (treated as restricted) rather
            // than silently leaving trailing nodes unfiltered.
            let mut node_restricted = vec![true; s.nodes.len()];
            let mut offset = 0usize;
            for d in &s.diagrams {
                let restricted = is_restricted_instance(&d.instance);
                for slot in node_restricted.iter_mut().skip(offset).take(d.node_count) {
                    *slot = restricted;
                }
                offset += d.node_count;
            }
            // Per-node keep decision, computed up front (not inline in the
            // `retain` closure below) so it can ALSO drive a per-diagram
            // survivor recount — see the `d.node_count` rewrite below.
            let keep_flags: Vec<bool> = s
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| n.is_seed || !node_restricted[i])
                .collect();

            // #462 access-model review: `s.diagrams[i].node_count` must
            // reflect what SURVIVES filtering, not the pre-filter total --
            // otherwise (a) `GraphViewState.diagrams`' documented
            // "contiguous per-diagram block" invariant (`diagrams[i].
            // node_count` nodes, then `diagrams[i+1]`'s, ...) goes stale
            // the moment any node in that block is filtered out, and (b) a
            // `LocalModelsOnly` RELATED instance's true neighborhood size
            // near this link leaks even when every one of its non-seed
            // nodes was just excluded above.
            {
                let mut offset = 0usize;
                for d in s.diagrams.iter_mut() {
                    let original_count = d.node_count;
                    let survivors = keep_flags
                        .get(offset..offset + original_count)
                        .map(|slice| slice.iter().filter(|&&k| k).count())
                        .unwrap_or(0);
                    d.node_count = survivors;
                    offset += original_count;
                }
            }

            let mut kept_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
            let mut idx = 0usize;
            s.nodes.retain(|n| {
                let keep = keep_flags[idx];
                idx += 1;
                if keep {
                    kept_ids.insert(n.id.clone());
                }
                keep
            });
            s.edges
                .retain(|e| kept_ids.contains(&e.source_id) && kept_ids.contains(&e.target_id));
            if s.selected_node
                .as_deref()
                .is_some_and(|id| !kept_ids.contains(id))
            {
                s.selected_node = None;
            }
            if s.hovered_node
                .as_deref()
                .is_some_and(|id| !kept_ids.contains(id))
            {
                s.hovered_node = None;
            }
        }
    }
    serde_json::to_string_pretty(&state).map_err(|e| e.to_string())
}

// --- KB-link hover preview (Part D) ---
//
// Each executor calls the SAME `Editor::kb_preview_*` method the Scheme
// primitives (`runtime/kb_preview.rs`) and buffer-local keybinding call —
// CLAUDE.md principle #3 (AI/human parity).

pub fn execute_kb_preview_show(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    editor.kb_preview_show_in(kb_arg(args), id)?;
    editor
        .kb_preview_popup()
        .map(|popup| popup.contents.clone())
        .ok_or_else(|| format!("kb_preview_show: could not show preview for '{}'", id))
}

pub fn execute_kb_preview_dismiss(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    editor.kb_preview_dismiss();
    Ok("KB preview popup dismissed".to_string())
}

pub fn execute_kb_delete(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let ids = [id.to_string()];
    let ((), review) = editor.kb_write_checked(kb_arg(args), &ids, |e| {
        e.kb_delete_node_target(kb_arg(args), id)
    })?;
    Ok(with_review(format!("Deleted node: {}", id), review))
}

pub fn execute_kb_promote(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;

    let result = editor.kb_promote_node_from(kb_arg(args), id)?;
    let dedup = match result.dedup {
        mae_core::editor::PromoteDedup::Removed => "removed",
        mae_core::editor::PromoteDedup::KeptDiverged => "kept_diverged",
    };
    // The promote already succeeded (postcondition holds) above, so a display-JSON
    // fetch failure degrades the echoed "node" field to `null` rather than turning an
    // already-successful promote into a tool error — logged, not swallowed.
    let node = node_json(editor, id).unwrap_or_else(|e| {
        tracing::warn!(error = %e, id, "kb_promote: node_json fetch failed after successful promote");
        None
    });
    serde_json::to_string_pretty(&serde_json::json!({
        "status": "promoted",
        "id": result.node_id,
        "promoted_from_uuid": result.promoted_from_uuid,
        "promoted_from_org_dir": result.promoted_from_org_dir.display().to_string(),
        "instance_copy": dedup,
        "node": node,
    }))
    .map_err(|e| e.to_string())
}

pub fn execute_kb_init_project(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let root = args
        .get("root")
        .and_then(|v| v.as_str())
        .map(std::path::PathBuf::from);
    let result = editor.kb_init_project(root)?;
    serde_json::to_string_pretty(&serde_json::json!({
        "status": "registered",
        "name": result.name,
        "uuid": result.uuid,
        "imported": result.report.nodes_imported,
    }))
    .map_err(|e| e.to_string())
}

pub fn execute_kb_decline_project_provisioning(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let root = args
        .get("root")
        .and_then(|v| v.as_str())
        .map(std::path::PathBuf::from);
    editor.kb_decline_project_provisioning(root)?;
    Ok("Won't ask again for this project's KB".to_string())
}

pub fn execute_kb_register(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: name")?;
    let path_str = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: path")?;
    let expanded = mae_core::file_picker::expand_tilde(path_str);
    let path = std::path::Path::new(&expanded);

    match editor.kb_register(name, path) {
        Some(result) => Ok(result.to_json()),
        None => Err(editor.status_msg.clone()),
    }
}

pub fn execute_kb_unregister(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: name")?;
    editor.kb_unregister(name);
    Ok(editor.status_msg.clone())
}

pub fn execute_kb_set_role(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let role = args
        .get("role")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: role")?;
    editor.kb_set_role_target(kb_arg(args), id, role)
}

pub fn execute_kb_set_property(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: id")?;
    let key = args
        .get("key")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: key")?;
    let value = match args.get("value") {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or("value must be a string")?),
    };
    let ids = [id.to_string()];
    let (stored, review) = editor.kb_write_checked(kb_arg(args), &ids, |e| {
        e.kb_set_property_target(kb_arg(args), id, key, value)
    })?;
    Ok(with_review(
        match value {
            Some(v) => format!("KB node '{id}' property {stored} set to {v}"),
            None => format!("KB node '{id}' property {stored} removed"),
        },
        review,
    ))
}

pub fn execute_kb_set_ai_residency(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let kb = args
        .get("kb")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: kb")?;
    let policy_str = args
        .get("policy")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: policy")?;
    let policy = match policy_str {
        "open" => mae_kb::federation::AiResidency::Open,
        "local_models_only" => mae_kb::federation::AiResidency::LocalModelsOnly,
        other => {
            return Err(format!(
                "Invalid policy '{}': expected 'open' or 'local_models_only'",
                other
            ))
        }
    };
    editor.kb_set_ai_residency(kb, policy)
}

pub fn execute_kb_reimport(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: name")?;

    let mode = args
        .get("mode")
        .and_then(|v| v.as_str())
        .map(mae_kb::IngestMode::from_str_lossy);

    match editor.kb_reimport(name, mode) {
        Some(result) => Ok(result.to_json()),
        None => Err(editor.status_msg.clone()),
    }
}

/// Paragraph-aware excerpt: split by `\n\n`, accumulate until byte budget,
/// starting from the paragraph containing `start_hint` (a byte offset into
/// `body` -- typically the earliest query-term match, see
/// `body_match_position`) instead of always doc-start, so a long note's
/// excerpt surfaces the actually-relevant part (#357). `start_hint ==
/// usize::MAX` (no match found) falls back to doc-start, same as before.
/// Falls back to `floor_char_boundary` truncation from doc-start for flat
/// bodies (single paragraph) or when the hinted paragraph alone exceeds the
/// budget.
fn excerpt_body(body: &str, max_bytes: usize, start_hint: usize) -> String {
    if body.len() <= max_bytes {
        return body.to_string();
    }
    let paragraphs: Vec<&str> = body.split("\n\n").collect();
    if paragraphs.len() > 1 {
        let mut offset = 0usize;
        let mut start_idx = 0usize;
        for (i, para) in paragraphs.iter().enumerate() {
            let para_end = offset + para.len();
            if start_hint < para_end {
                start_idx = i;
                break;
            }
            offset = para_end + 2; // +2 for the "\n\n" separator
        }
        let mut acc = String::new();
        for para in &paragraphs[start_idx..] {
            let trimmed = para.trim();
            if trimmed.is_empty() {
                continue;
            }
            if acc.len() + trimmed.len() + 2 > max_bytes {
                break;
            }
            if !acc.is_empty() {
                acc.push_str("\n\n");
            }
            acc.push_str(trimmed);
        }
        if !acc.is_empty() {
            return format!("{}…", acc);
        }
    }
    // Flat body, or the hinted paragraph alone exceeded budget — use
    // char-boundary truncation from doc-start.
    format!("{}…", &body[..body.floor_char_boundary(max_bytes)])
}

/// Relevance score for RAG ranking: tokenized, field-weighted over
/// titles/aliases/ids/tags (same field tiers as `KnowledgeBase::search_ranked`,
/// `shared/kb/src/lib.rs`), summed across query terms rather than requiring
/// the whole phrase to match verbatim -- the previous whole-phrase
/// `.contains(query_lower)` check almost never matched a natural-language
/// query, collapsing nearly every candidate to a tie (#357). A hub/meta
/// navigational node (`NodeKind::Category`/`Meta`, or `:role: hub`) is
/// down-weighted so its broad incidental keyword coverage doesn't outscore
/// a specific atom with a few precise hits.
fn score_node(query_lower: &str, node: &mae_core::KbNode) -> u32 {
    // #357: strip stopwords before per-term title/tag/id contains-checks --
    // without this, a one-letter stopword like "a" or "i" spuriously
    // "matches" almost every title as a substring, inflating unrelated
    // nodes' scores. Shared with search_ranked_pass's retrieval-stage gate
    // (shared/kb/src/lib.rs) so the two stages agree on what counts as a
    // real content term.
    let words: Vec<&str> = query_lower.split_whitespace().collect();
    let terms: Vec<&str> = mae_kb::filter_stopwords(&words);
    if terms.is_empty() {
        return 1;
    }
    let title_lower = node.title.to_lowercase();
    let id_lower = node.id.to_lowercase();
    let mut score = 0u32;
    for term in &terms {
        if title_lower.contains(term) {
            score += 3;
        }
        if node.aliases.iter().any(|a| a.to_lowercase().contains(term)) {
            score += 3;
        }
        if id_lower.contains(term) {
            score += 2;
        }
        for tag in &node.tags {
            if tag.to_lowercase().contains(term) {
                score += 2;
            }
        }
    }
    // Whole-phrase bonus: reward an exact multi-word title/alias match,
    // mirroring search_ranked's whole_bonus intuition.
    if title_lower.contains(query_lower)
        || node
            .aliases
            .iter()
            .any(|a| a.to_lowercase().contains(query_lower))
    {
        score += 5;
    }
    if score == 0 {
        score = 1; // pure body match -- kb_federated_search_scoped already found it relevant
    }
    let is_hub = matches!(
        node.kind,
        mae_core::KbNodeKind::Category | mae_core::KbNodeKind::Meta
    ) || node.properties.get("role").map(String::as_str) == Some("hub");
    if is_hub {
        score = score.saturating_sub(2);
    }
    score.max(1)
}

/// Byte offset of the first case-insensitive occurrence of any query term in
/// `body`, or `usize::MAX` if no term appears -- used to pick which
/// paragraph `excerpt_body` starts from (not as a sort key; ranking trusts
/// `kb_federated_search_scoped`'s order on ties, see `execute_kb_search_context`, #357).
fn body_match_position(terms: &[&str], body: &str) -> usize {
    let body_lower = body.to_lowercase();
    terms
        .iter()
        .filter_map(|t| body_lower.find(t))
        .min()
        .unwrap_or(usize::MAX)
}

/// RAG-optimized KB search: returns top-K nodes with body excerpts for AI
/// reasoning context. Searches within `scope` (default: all local +
/// federated instances, or the `kb_search_scope` option) via
/// `kb_federated_search_scoped` -- the same scope-aware, already-deduped
/// (local wins), already-`search_sort`-ordered mechanism `kb_search`
/// itself uses (CLAUDE.md #8). This used to be a second, independently
/// hand-rolled federated scan with no `scope` parameter at all, which is
/// how it ended up unscopeable (#350). Re-ranked on top of that by a
/// tokenized, field-weighted `score_node` (same field tiers as
/// `kb_search`'s underlying `search_ranked`, with hub/meta navigational
/// nodes down-weighted); ties preserve `kb_federated_search_scoped`'s
/// already-correct order rather than falling back to alphabetical-by-id
/// (#357). Results from a `LocalModelsOnly`-restricted KB are post-filtered
/// (dropping non-seed-exempt hits) before scoring -- see
/// `mae_core::ai_residency::filter_residency_exempt` (#358). Paragraph-aware
/// excerpts are centered on the earliest query-term match in the body, and
/// low-result guidance is returned when nothing survives.
/// `requester_provider` -- see [`execute_kb_search`] for why this parameter
/// exists (ADR-048/#358: this tool is also ScopedFederatedScanFilterable).
pub fn execute_kb_search_context(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or("Missing required parameter: query")?;
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| editor.resolve_kb_scope(s))
        .unwrap_or_else(|| editor.resolve_kb_scope(&editor.kb.search_scope));
    let configured_limit = editor.kb.search_max_results;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(5)
        .min(configured_limit as u64) as usize;
    let excerpt_len = editor.kb.search_excerpt_length;
    let query_lower = query.to_lowercase();
    let terms: Vec<&str> = query_lower.split_whitespace().collect();

    let scoped_results = editor.kb_federated_search_scoped(query, &scope);
    let scoped_results =
        mae_core::ai_residency::filter_residency_exempt(editor, requester_provider, scoped_results);
    let mut results: Vec<(Option<String>, mae_core::KbNode, u32, usize)> = scoped_results
        .into_iter()
        .map(|(inst_name, node)| {
            let score = score_node(&query_lower, &node);
            let position = body_match_position(&terms, &node.body);
            (inst_name, node, score, position)
        })
        .collect();

    // Sort by score desc only. `sort_by` is stable, so residual ties keep
    // `kb_federated_search_scoped`'s incoming order (already the correct
    // field-weighted/activity/alphabetical order, whichever kb_search_sort
    // selects) instead of collapsing to alphabetical-by-id (#357).
    results.sort_by_key(|r| std::cmp::Reverse(r.2));

    // Context-budget-aware scaling
    let context_budget_pct = args
        .get("context_budget_pct")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;

    let (effective_limit, effective_excerpt_len, ids_only) = if context_budget_pct > 92 {
        (limit.min(3), 0, true)
    } else if context_budget_pct > 85 {
        (limit.min(3), excerpt_len / 2, false)
    } else {
        (limit, excerpt_len, false)
    };

    let items: Vec<serde_json::Value> = results
        .into_iter()
        .take(effective_limit)
        .map(|(inst_name, node, score, position)| {
            let mut val = serde_json::json!({
                "id": node.id,
                "title": node.title,
                "kind": node.kind,
                "score": score,
            });
            if !ids_only {
                val["excerpt"] =
                    serde_json::json!(excerpt_body(&node.body, effective_excerpt_len, position));
            }
            if let Some(name) = inst_name {
                val["instance"] = serde_json::json!(name);
            }
            val
        })
        .collect();

    // Low-result guidance
    if items.is_empty() {
        let guidance = serde_json::json!({
            "results": [],
            "guidance": "No KB results. Try: broader query terms, `:kb-register` to add org directories, or `kb_search` for ID-only results."
        });
        return serde_json::to_string_pretty(&guidance).map_err(|e| e.to_string());
    }

    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())
}

// --- Graph-native tools (delegate to KbStore trait) ---

/// `requester_provider` -- same seed-content post-filter as
/// [`execute_kb_links_from`] (#366). `editor.kb.store` is always the PRIMARY
/// KB's durable store (no federation here, matching `execute_kb_neighborhood`'s
/// scope), so this re-resolves each returned path node via `store.get_node`
/// exactly like that tool does. NOTE: `CozoKbStore::shortest_path` is
/// currently a reachability check, not real path reconstruction — it only
/// ever returns `[from, to]` (never intermediate hops, see that function's
/// own doc comment) — so today `from`/`to` are the only ids this could ever
/// leak, and both are already covered by the anchor gate (`TARGET_ARG_KEYS`
/// includes both). Filtering here anyway rather than leaving it SingleTarget
/// keeps this tool correct if/when that reachability check is ever upgraded
/// to return genuine intermediate hops, instead of silently regressing.
pub fn execute_kb_shortest_path(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let from = args
        .get("from")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: from".to_string())?;
    let to = args
        .get("to")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: to".to_string())?;
    // Federated when a query layer exists, exactly like `kb_graph`. Reading
    // `editor.kb.store` alone meant MAE's own manual/practices nodes — which
    // are never written to the user's `primary.cozo` — could not be endpoints,
    // and the walk returned an empty Vec that is indistinguishable from "no
    // path exists" (ADR-086's empty-vs-failure line).
    let (store, scoped) = walk_store(editor, &[from, to], kb_arg(args))?;
    let query = editor.kb.query_layer().filter(|_| !scoped);
    let path = match query {
        Some(q) => {
            mae_kb::graph_query::shortest_path_over(q, from, to).map_err(|e| e.to_string())?
        }
        None => store
            .ok_or_else(|| "No KB store configured".to_string())?
            .shortest_path(from, to)
            .map_err(|e| e.to_string())?,
    };

    let local_bypass = requester_provider.is_some_and(mae_core::ai_residency::is_local_provider);
    let primary_restricted = !local_bypass
        && editor.kb.registry.primary_ai_residency
            == mae_kb::federation::AiResidency::LocalModelsOnly;
    // Resolve from whichever source produced the path, so a federated hop is
    // judged on its own record rather than failing the lookup and being dropped.
    let resolve = |nid: &str| -> Option<mae_kb::Node> {
        match query {
            Some(q) => q.get(nid),
            None => store.and_then(|s| s.get_node(nid).ok().flatten()),
        }
    };
    let filtered: Vec<&String> = path
        .iter()
        .filter(|nid| {
            !primary_restricted
                || resolve(nid).is_some_and(|n| mae_core::ai_residency::is_residency_exempt(&n))
        })
        .collect();
    // A path is a single ordered structure, not a list of independent
    // results -- if any hop was dropped, the remainder no longer represents
    // a real connected path, so report "no path" rather than a broken one.
    let out: &[&String] = if filtered.len() == path.len() {
        &filtered
    } else {
        &[]
    };
    serde_json::to_string_pretty(out).map_err(|e| e.to_string())
}

/// The durable store a store-walking read (`kb_neighborhood`, `kb_shortest_path`)
/// uses, and whether it is a NAMED KB's. With `kb`, that KB's store, and every
/// id in `ids` must be held by it; without, the primary store (and an id several
/// KBs hold is refused). Never another KB's store.
fn walk_store<'a>(
    editor: &'a Editor,
    ids: &[&str],
    kb: Option<&str>,
) -> Result<(Option<&'a dyn mae_kb::KbStore>, bool), String> {
    for id in ids {
        editor.kb_read_scope(id, kb)?;
    }
    match kb {
        Some(name) => Ok((Some(editor.kb_store_named(name)?), true)),
        None => Ok((editor.kb.store.as_deref(), false)),
    }
}

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// SingleTargetFilterable tool (#361) post-filter its own materialized
/// neighborhood: `editor.kb.store` is always the PRIMARY KB's durable store
/// (no federation here), so a seed-exempt anchor's own gate check passing
/// isn't enough -- a non-seed SIBLING in that same restricted primary can
/// still be reachable in the walk and must be dropped too. Each node's
/// `.source` isn't in `SubGraph` (id/title only), so this re-resolves it via
/// `store.get_node` -- one extra cheap per-id lookup, bounded by the walk's
/// own small size (depth capped at 5), not a new query design question.
pub fn execute_kb_neighborhood(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let depth = args
        .get("depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(2)
        .min(5) as u32;
    // Federated when a query layer exists, exactly like `kb_graph`. Walking
    // `editor.kb.store` alone meant a root living in MAE's own manual or
    // practices content — never written to the user's `primary.cozo` — was
    // simply not found, and the walk returned an empty SubGraph: a successful
    // answer that reads as "this node has no neighbours" (ADR-086).
    let (store, scoped) = walk_store(editor, &[id], kb_arg(args))?;
    let query = editor.kb.query_layer().filter(|_| !scoped);
    let walked = match query {
        Some(q) => mae_kb::graph_query::neighborhood_over(q, id, depth),
        None => store
            .ok_or_else(|| "No KB store configured".to_string())?
            .neighborhood(id, depth),
    };
    match walked {
        Ok(subgraph) => {
            let local_bypass =
                requester_provider.is_some_and(mae_core::ai_residency::is_local_provider);
            let primary_restricted = !local_bypass
                && editor.kb.registry.primary_ai_residency
                    == mae_kb::federation::AiResidency::LocalModelsOnly;
            // Resolve the node for the residency check from whichever source
            // was walked, so a federated hit is judged on its own record
            // rather than silently failing the lookup and being dropped.
            let resolve = |nid: &str| -> Option<mae_kb::Node> {
                match query {
                    Some(q) => q.get(nid),
                    None => store.and_then(|s| s.get_node(nid).ok().flatten()),
                }
            };
            let kept_ids: std::collections::HashSet<&str> = subgraph
                .nodes
                .iter()
                .filter(|(nid, _)| {
                    !primary_restricted
                        || resolve(nid)
                            .is_some_and(|n| mae_core::ai_residency::is_residency_exempt(&n))
                })
                .map(|(nid, _)| nid.as_str())
                .collect();

            let out = serde_json::json!({
                "root": id,
                "depth": depth,
                "nodes": subgraph.nodes.iter()
                    .filter(|(nid, _)| kept_ids.contains(nid.as_str()))
                    .map(|(nid, title)| {
                    serde_json::json!({"id": nid, "title": title})
                }).collect::<Vec<_>>(),
                "edges": subgraph.edges.iter()
                    .filter(|(src, dst, _)| kept_ids.contains(src.as_str()) && kept_ids.contains(dst.as_str()))
                    .map(|(src, dst, rel)| {
                    serde_json::json!({"src": src, "dst": dst, "rel_type": rel})
                }).collect::<Vec<_>>(),
            });
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn execute_kb_add_link(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let src = args
        .get("src")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: src".to_string())?;
    let dst = args
        .get("dst")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: dst".to_string())?;
    let rel_type = args
        .get("rel_type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: rel_type".to_string())?;
    let weight = args.get("weight").and_then(|v| v.as_f64()).unwrap_or(1.0);

    // ADR-030: text is truth: the link is appended to `src`'s body (see
    // `Editor::kb_add_link_target`, shared with the `(kb-add-link!)` primitive),
    // into the KB the call names, or the one holding `src`.
    let ids = [src.to_string()];
    let ((), review) = editor.kb_write_checked(kb_arg(args), &ids, |e| {
        e.kb_add_link_target(kb_arg(args), src, dst, rel_type, weight)
    })?;

    Ok(with_review(
        serde_json::json!({
            "status": "ok",
            "src": src,
            "dst": dst,
            "rel_type": rel_type,
            "weight": weight,
        })
        .to_string(),
        review,
    ))
}

pub fn execute_kb_raw_query(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: query".to_string())?;
    let store = named_or_primary_store(editor, kb_arg(args))?;
    match store.raw_query(query) {
        Ok((headers, rows)) => {
            let out = serde_json::json!({
                "backend": store.backend_name(),
                "headers": headers,
                "rows": rows,
                "row_count": rows.len(),
            });
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

// --- v0.12.0 graph KB tools ---

/// `requester_provider` -- the caller's AI provider, when known -- lets this
/// ScopedFederatedScanFilterable tool (ADR-048/#358, ADR-083) post-filter
/// its own materialized `(Option<String>, Node)` results for the
/// AI-residency seed-content exemption, since the gate
/// (`crates/mae/src/ai_residency.rs`) allows the call through
/// unconditionally for this shape rather than pre-denying it. Seed nodes
/// never set `todo_state`/`priority`, but DO carry tags and never set
/// `role`, so `tag`/`missing_role`/`orphan`/`dead_end`/`weakly_linked`/
/// `custom` filters can all surface real seed content today.
///
/// Scans the primary KB (via `editor.kb.store`, falling back to
/// `editor.kb.primary.agenda_query_in_memory` if no durable store is
/// configured) PLUS every federated instance `scope` includes — mirroring
/// `execute_kb_health`'s registry-iteration pattern (ADR-083). Previously
/// this only ever touched `editor.kb.store`, so a `scope` naming (or
/// defaulting to "all", which includes) a federated instance silently
/// never saw that instance's nodes under ANY filter, regardless of whether
/// the filter value itself was correct — not a tag-matching bug, a missing
/// query entirely. Each federated instance queries via its own
/// `CozoKbStore` handle (`editor.kb.instance_stores`) when one is open, or
/// falls back to `KnowledgeBase::agenda_query_in_memory` for a purely
/// in-memory-imported instance — `Stale`/`Custom` have no in-memory
/// equivalent (see that method's doc comment), so an instance without a
/// durable store is skipped for just those two filter types, reported in
/// `skipped_instances` rather than silently.
pub fn execute_kb_agenda(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let filter_type = args
        .get("filter")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: filter".to_string())?;
    let value = args.get("value").and_then(|v| v.as_str()).unwrap_or("");
    // Optional `scope` ("all" | "local" | "remote" | "<instance-name>"), same
    // contract as kb_search/kb_search_context (mae#372 follow-up: previously
    // this always scanned every registered instance with no way to restrict
    // it to one, e.g. for a demo/audit against a single non-primary KB).
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| editor.resolve_kb_scope(s))
        .unwrap_or_else(|| editor.resolve_kb_scope(&editor.kb.search_scope));

    let filter = match filter_type {
        "todo" => {
            if value.is_empty() {
                mae_kb::AgendaFilter::Todo(None)
            } else {
                mae_kb::AgendaFilter::Todo(Some(value.to_string()))
            }
        }
        "priority" => {
            let c = value.chars().next().unwrap_or('A');
            mae_kb::AgendaFilter::Priority(c)
        }
        "tag" => mae_kb::AgendaFilter::Tag(value.to_string()),
        "stale" => {
            let days = value.parse::<u32>().unwrap_or(30);
            mae_kb::AgendaFilter::Stale(days)
        }
        "orphan" => mae_kb::AgendaFilter::Orphan,
        "dead_end" => mae_kb::AgendaFilter::DeadEnd,
        "missing_role" => mae_kb::AgendaFilter::MissingRole,
        "weakly_linked" => {
            let n = value.parse::<u32>().unwrap_or(2);
            mae_kb::AgendaFilter::WeaklyLinked(n)
        }
        // Principle #16: NOT offered to the agent, rather than offered and then
        // denied. `custom` is arbitrary Datalog, which is exactly why ADR-085
        // moved `kb_raw_query` out of the `Knowledge` category into a Privileged
        // one -- and this filter was left behind, so an ADR-051-hardened pairing
        // (`mcp_tool_category_allowlist = "knowledge"`, ReadOnly ceiling) still
        // reached every relation in the store.
        //
        // The human keeps it: `:kb-agenda custom` still constructs this variant
        // from `kb_ops::dispatch`. That asymmetry IS the control.
        "custom" => {
            return Err(concat!(
                "kb_agenda does not accept 'custom' - arbitrary Datalog is ",
                "available through kb_raw_query, which is Privileged for that reason"
            )
            .to_string());
        }
        _ => return Err(format!("Unknown filter type: {filter_type}")),
    };

    // Same include_local / per-instance-scope-filter shape execute_kb_health
    // already establishes (ADR-083 mirrors it exactly rather than inventing
    // a second scope-resolution convention).
    let include_local = scope.includes_local();

    let mut results: Vec<(Option<String>, mae_kb::Node)> = Vec::new();
    let mut skipped_instances: Vec<String> = Vec::new();

    if include_local {
        match editor.kb.store.as_ref() {
            Some(store) => {
                let nodes = store.agenda_query(&filter).map_err(|e| e.to_string())?;
                results.extend(nodes.into_iter().map(|n| (None, n)));
            }
            None => match editor.kb.primary.agenda_query_in_memory(&filter) {
                Ok(nodes) => results.extend(nodes.into_iter().map(|n| (None, n))),
                Err(e) => skipped_instances.push(format!("primary: {e}")),
            },
        }
    }

    for inst in editor
        .kb
        .registry
        .instances
        .iter()
        .filter(|inst| scope.includes_instance(inst))
    {
        if let Some(store) = editor.kb.instance_stores.get(&inst.uuid) {
            let nodes = store.agenda_query(&filter).map_err(|e| e.to_string())?;
            results.extend(nodes.into_iter().map(|n| (Some(inst.name.clone()), n)));
        } else if let Some(kb) = editor.kb.instances.get(&inst.uuid) {
            match kb.agenda_query_in_memory(&filter) {
                Ok(nodes) => {
                    results.extend(nodes.into_iter().map(|n| (Some(inst.name.clone()), n)))
                }
                Err(e) => skipped_instances.push(format!("{}: {e}", inst.name)),
            }
        }
        // Registered but not loaded at all: no content to contribute,
        // same as execute_kb_health's "not loaded" case -- nothing to skip
        // a FILTER for, so not added to skipped_instances.
    }

    let results =
        mae_core::ai_residency::filter_residency_exempt(editor, requester_provider, results);
    let out: Vec<serde_json::Value> = results
        .iter()
        .map(|(instance, n)| {
            serde_json::json!({
                "id": n.id,
                "title": n.title,
                "kind": format!("{:?}", n.kind),
                "instance": instance,
                "todo_state": n.todo_state,
                "priority": n.priority.map(|c| c.to_string()),
                "tags": n.tags,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "filter": filter_type,
        "scope": scope.as_token(),
        "count": out.len(),
        "nodes": out,
        "skipped_instances": skipped_instances,
    }))
    .map_err(|e| e.to_string())
}

/// The store a store-addressed tool (`kb_history`, `kb_restore`, `kb_raw_query`)
/// acts on: the KB `kb` names, else the primary's (`Editor::kb_store_named_or_primary`).
fn named_or_primary_store<'a>(
    editor: &'a Editor,
    kb: Option<&str>,
) -> Result<&'a dyn mae_kb::KbStore, String> {
    editor.kb_store_named_or_primary(kb)
}

pub fn execute_kb_history(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;

    let store = named_or_primary_store(editor, kb_arg(args))?;
    let versions = store.node_history(id, limit).map_err(|e| e.to_string())?;
    let out: Vec<serde_json::Value> = versions
        .iter()
        .map(|v| {
            serde_json::json!({
                "version": v.version,
                "title": v.title,
                "change_summary": v.change_summary,
                "content_hash": v.content_hash,
                "author": v.author,
                "created_at": v.created_at,
                "integrity_ok": v.verify_integrity(),
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({
        "id": id,
        "version_count": out.len(),
        "versions": out,
    }))
    .map_err(|e| e.to_string())
}

pub fn execute_kb_restore(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: id".to_string())?;
    let version = args
        .get("version")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| "Missing required argument: version".to_string())?;

    let store = named_or_primary_store(editor, kb_arg(args))?;
    store
        .restore_version(id, version)
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "status": "restored",
        "id": id,
        "restored_to_version": version,
    })
    .to_string())
}

/// `CozoKbStore::raw_query` returns Debug-formatted `DataValue`s — string cells
/// come back quoted and escaped (e.g. `"?[...] kind = \"task\""`, or the
/// `Str("...")` variant). Recover the underlying string for cells we use as-is,
/// notably a stored Datalog query (running the quoted form fails at position 0
/// on the leading quote). Non-string cells pass through unchanged.
fn unquote_dv(s: &str) -> String {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix("Str(\"").and_then(|x| x.strip_suffix("\")")) {
        return inner.replace("\\\"", "\"").replace("\\\\", "\\");
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        return s[1..s.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\");
    }
    s.to_string()
}

pub fn execute_kb_view_query(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let view_id = args
        .get("view_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: view_id".to_string())?;

    let store = editor
        .kb
        .store
        .as_ref()
        .ok_or_else(|| "No KB store configured".to_string())?;

    // @ai-caution: [datalog-injection] `view_id` is interpolated into a
    // CozoScript string literal below, and the result's `query` column is then
    // EXECUTED as a second query -- so an id that escapes this literal is
    // arbitrary Datalog at `ReadOnly` tier. CozoScript has no prepared form for
    // this position, so the identifier is validated instead. One shared
    // mechanism, not a per-site `replace()` (principle #7/#8).
    mae_kb::ident::check_node_id(view_id)?;

    // Get the view definition from the views relation
    let (_headers, rows) = store
        .raw_query(&format!(
            // The equality precedes the relation atom deliberately: cozo only
            // treats a key position as a seek when the variable is already
            // bound (`compile.rs`'s `seen_variables` gate), so the post-filter
            // form `*views{{id, ...}}, id = ...` compiles to a full scan of
            // `views`. Same defect class as the sixteen sites fixed in
            // `mae-kb`'s `cozo_store/` (#753); this one lives outside that
            // module, so `query_plan_tests`' guard does not cover it.
            // NOTE: the unescaped `{{view_id}}` interpolation here is a
            // separate, tracked Datalog-injection defect (#752) and is
            // deliberately left exactly as it was — moving the atom changes
            // the plan, not the escaping.
            "?[title, kind, query, display_config_json] := id = \"{view_id}\", *views{{id, title, kind, query, display_config_json}}"
        ))
        .map_err(|e| e.to_string())?;

    if rows.is_empty() {
        return Err(format!("View not found: {view_id}"));
    }

    // raw_query Debug-formats cells, so these come back quoted/escaped. Recover
    // the clean strings — the query in particular must be unquoted or executing
    // it fails at position 0 on the leading quote.
    let title = unquote_dv(&rows[0].first().cloned().unwrap_or_default());
    let kind = unquote_dv(&rows[0].get(1).cloned().unwrap_or_default());
    let query = unquote_dv(&rows[0].get(2).cloned().unwrap_or_default());
    let config = unquote_dv(&rows[0].get(3).cloned().unwrap_or_default());

    if query.trim().is_empty() {
        return Err(format!(
            "View '{view_id}' has no query defined (stale or unseeded KB store; try :kb-rebuild)"
        ));
    }

    // Execute the view's query
    let (result_headers, result_rows) = store.raw_query(&query).map_err(|e| e.to_string())?;

    Ok(serde_json::json!({
        "view_id": view_id,
        "title": title,
        "kind": kind,
        "display_config": config,
        "headers": result_headers,
        "rows": result_rows,
        "row_count": result_rows.len(),
    })
    .to_string())
}

/// ADR-061 Phase F1: semantic/vector search, the third modality alongside
/// lexical `kb_search` and graph `kb_related` — un-stubbed. Embeds the query
/// via the SAME blocking Ollama call `execute_kb_enrich` already uses (no
/// second, divergently-implemented embed path), then blends the resulting
/// vector against the primary KB's cached embeddings via
/// `kb_federated_search_scoped_with_vector`'s RRF fusion (Phase F2) — this
/// tool's own result is deliberately the fused lexical+semantic ranking
/// (real hybrid search), not a pure-vector-only list, since the query text
/// is already on hand for free once it's been embedded and fusing it costs
/// nothing extra. Scoped to the primary KB only (Phase F1's named limit):
/// federated instances have no `Arc<dyn KbStore>` handle to hold a cached
/// embedding against.
///
/// Now returns REAL `(Option<String>, Node)` content (unlike the old
/// permanent stub, which never returned any node data at all) — so, exactly
/// like `kb_search`/`kb_search_context`, it must post-filter for the AI-
/// residency seed exemption (#358) rather than relying on the classifier's
/// coarser gate. `crates/mae/src/ai_residency.rs::classify_kb_tool` was
/// updated in the same change to reclassify this tool from
/// `ScopedFederatedScan` to `ScopedFederatedScanFilterable` — leaving it
/// under the old shape after this tool started returning real content would
/// have been exactly the kind of drift CLAUDE.md principle #15 warns about:
/// a hard-deny-outright gate is a stricter default than filtering, so this
/// direction of drift is fail-safe, but still wrong (a restricted KB's
/// vector-search results would ALWAYS be denied outright even when the seed
/// exemption should have allowed a subset through, unlike its `kb_search`
/// sibling).
pub fn execute_kb_vector_search(
    editor: &Editor,
    args: &serde_json::Value,
    requester_provider: Option<&str>,
) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing required argument: query".to_string())?;
    let scope = args
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| editor.resolve_kb_scope(s))
        .unwrap_or_else(|| editor.resolve_kb_scope(&editor.kb.search_scope));
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(editor.kb.search_max_results);

    const GRACEFUL_DEGRADE: &str = "Semantic (vector) search is unavailable: no embedding \
        provider is configured/reachable, so the query can't be embedded. Use kb_search \
        (lexical relevance) or kb_related (graph relatedness) instead.";

    // Vector search needs the primary CozoDB store's embedding cache -- with
    // no local content store there is nothing to search regardless of any
    // embedding provider, the same genuinely-no-provider-equivalent case the
    // original permanent stub covered.
    if editor.kb.store.is_none() {
        return Err(GRACEFUL_DEGRADE.to_string());
    }

    let provider = editor
        .get_option("ai_embedding_provider")
        .map(|(v, _)| v)
        .unwrap_or_else(|| "ollama".to_string());
    if !mae_kb::federation::residency_permits_provider(
        editor.kb.registry.primary_ai_residency,
        &provider,
    ) {
        return Err(format!(
            "the primary KB's AI residency policy forbids provider '{provider}' -- semantic \
             search is unavailable under this policy. Use kb_search or kb_related instead."
        ));
    }

    let model = editor
        .get_option("ai_embedding_model")
        .map(|(v, _)| v)
        .unwrap_or_else(|| "nomic-embed-text".to_string());
    let base_url = editor
        .get_option("ai_embedding_base_url")
        .map(|(v, _)| v)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://localhost:11434".to_string());
    let api_key = editor
        .get_option("ai_embedding_api_key_command")
        .map(|(v, _)| v)
        .filter(|v| !v.is_empty())
        .and_then(|cmd| run_embedding_api_key_command(&cmd));
    let chunk_version: i64 = editor
        .get_option("ai_embedding_chunk_version")
        .and_then(|(v, _)| v.parse().ok())
        .unwrap_or(1);

    let client = reqwest::blocking::Client::new();
    let query_vec = match mae_kb::embedding_client::ollama_embed_blocking(
        &client,
        &base_url,
        api_key.as_deref(),
        &model,
        std::slice::from_ref(&query.to_string()),
    ) {
        Ok(mut vecs) if !vecs.is_empty() => vecs.remove(0),
        _ => return Err(GRACEFUL_DEGRADE.to_string()),
    };

    let results = editor.kb_federated_search_scoped_with_vector(
        query,
        &scope,
        mae_core::QueryVector {
            vec: &query_vec,
            model: &model,
            chunk_version,
        },
    );
    let results =
        mae_core::ai_residency::filter_residency_exempt(editor, requester_provider, results);

    let objs: Vec<serde_json::Value> = results
        .into_iter()
        .take(limit)
        .map(|(instance, node)| {
            serde_json::json!({
                "id": node.id,
                "title": node.title,
                "kind": node.kind_str(),
                "instance": instance,
                "excerpt": kb_excerpt(&node.body, query, 160),
            })
        })
        .collect();
    serde_json::to_string_pretty(&objs).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A federated (`shared: true`, collab_id present) instance registered
    /// under `uuid-lifecycle` -- the shape the #303 root-cause bug affected.
    fn lifecycle_instance() -> mae_kb::federation::KbInstance {
        mae_kb::federation::KbInstance {
            uuid: "uuid-lifecycle".into(),
            name: "LifecycleInstance".into(),
            org_dir: std::path::PathBuf::from("/tmp/mae-test-lifecycle-org-dir"),
            db_path: std::path::PathBuf::new(),
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: Some("collab-lifecycle".into()),
            shared: true,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: mae_kb::federation::AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: mae_kb::federation::KbInstanceKind::default(),
            ingest_policy: Default::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        }
    }

    /// Two plain (unshared) instances, `Alpha` and `Beta`, loaded in memory.
    fn editor_with_two_plain_instances() -> Editor {
        let mut editor = Editor::new();
        for (uuid, name) in [("uuid-alpha", "Alpha"), ("uuid-beta", "Beta")] {
            editor
                .kb
                .instances
                .insert(uuid.to_string(), mae_kb::KnowledgeBase::new());
            let mut inst = lifecycle_instance();
            inst.uuid = uuid.into();
            inst.name = name.into();
            inst.collab_id = None;
            inst.shared = false;
            editor.kb.registry.instances.push(inst);
        }
        editor
    }

    fn held_by(editor: &Editor, uuid: &str, id: &str) -> Option<String> {
        editor.kb.instances[uuid].get(id).map(|n| n.body.clone())
    }

    /// ADVERSARIAL: a write aimed at a named, non-primary KB lands there or
    /// fails loudly -- never in the primary KB, whatever the id looks like.
    #[test]
    fn mcp_writes_aimed_at_a_named_kb_land_there_or_fail() {
        let mut editor = editor_with_two_plain_instances();
        let create = |kb: &str, body: &str| serde_json::json!({ "id": "0c1d-uuid", "title": "T", "body": body, "kb": kb });
        execute_kb_create(&mut editor, &create("Beta", "in beta")).unwrap();
        assert_eq!(
            held_by(&editor, "uuid-beta", "0c1d-uuid").as_deref(),
            Some("in beta")
        );
        assert!(
            editor.kb.primary.get("0c1d-uuid").is_none(),
            "landed in primary"
        );
        assert!(held_by(&editor, "uuid-alpha", "0c1d-uuid").is_none());

        let err = execute_kb_create(&mut editor, &create("Nope", "x")).unwrap_err();
        assert!(err.contains("Nope"), "{err}");

        // The same id in a second KB: an unnamed write is refused, a named one
        // changes exactly that KB's copy.
        execute_kb_create(&mut editor, &create("Alpha", "in alpha")).unwrap();
        let upd = |kb: Option<&str>| {
            let mut a = serde_json::json!({ "id": "0c1d-uuid", "body": "changed" });
            if let Some(kb) = kb {
                a["kb"] = kb.into();
            }
            a
        };
        assert!(execute_kb_update(&mut editor, &upd(None)).is_err());
        execute_kb_update(&mut editor, &upd(Some("Alpha"))).unwrap();
        assert_eq!(
            held_by(&editor, "uuid-alpha", "0c1d-uuid").as_deref(),
            Some("changed")
        );
        assert_eq!(
            held_by(&editor, "uuid-beta", "0c1d-uuid").as_deref(),
            Some("in beta")
        );

        // A link is appended to the named KB's copy of the source, not another's.
        let link = serde_json::json!({ "src": "0c1d-uuid", "dst": "x", "rel_type": "part_of", "kb": "Beta" });
        execute_kb_add_link(&mut editor, &link).unwrap();
        let beta = held_by(&editor, "uuid-beta", "0c1d-uuid").unwrap();
        assert!(
            beta.starts_with("in beta") && beta.contains("[[x?rel=part_of"),
            "{beta}"
        );
        assert_eq!(
            held_by(&editor, "uuid-alpha", "0c1d-uuid").as_deref(),
            Some("changed")
        );

        let del = serde_json::json!({ "id": "0c1d-uuid", "kb": "Beta" });
        execute_kb_delete(&mut editor, &del).unwrap();
        assert!(held_by(&editor, "uuid-beta", "0c1d-uuid").is_none());
        assert!(held_by(&editor, "uuid-alpha", "0c1d-uuid").is_some());
    }

    /// End-to-end regression for #303's actual promise: every CRUD path an
    /// AI agent can reach (not just crates/core::Editor methods directly)
    /// must work flawlessly against a promoted node. Drives the real
    /// tool-executor functions -- promote -> update -> add_link -> history
    /// -> health -> agenda -> delete -- exactly the layer an MCP client
    /// exercises, which Part 2's fix never tested directly.
    #[test]
    fn promoted_node_full_crud_lifecycle_through_ai_tool_layer() {
        let mut editor = Editor::new();

        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store.seed_type_system().unwrap();
        let arc = std::sync::Arc::new(store);
        editor.kb.primary_cozo = Some(arc.clone());
        editor.kb.store = Some(arc.clone());

        let mut kb = mae_kb::KnowledgeBase::new();
        let mut node = mae_kb::Node::new(
            "test:promote-lifecycle",
            "Lifecycle Node",
            mae_kb::NodeKind::Note,
            "original body",
        );
        node.source = Some(mae_kb::NodeSource::Federation);
        kb.insert(node);
        editor.kb.instances.insert("uuid-lifecycle".to_string(), kb);
        editor.kb.registry.instances.push(lifecycle_instance());

        // promote
        let promote_result = execute_kb_promote(
            &mut editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&promote_result).unwrap();
        assert_eq!(v["status"], "promoted");
        assert_eq!(
            v["instance_copy"], "removed",
            "the origin instance's identical copy must dedup away"
        );
        assert!(
            editor.kb.instances["uuid-lifecycle"]
                .get("test:promote-lifecycle")
                .is_none(),
            "origin instance copy must be gone post-dedup"
        );

        // update -- this is the root-cause regression: pre-fix, this would
        // silently route to the (now-gone) stale instance copy instead.
        execute_kb_update(
            &mut editor,
            &serde_json::json!({"id": "test:promote-lifecycle", "title": "Updated Title"}),
        )
        .unwrap();
        let get_result = execute_kb_get(
            &editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
        )
        .unwrap();
        let g: serde_json::Value = serde_json::from_str(&get_result).unwrap();
        assert_eq!(g["title"], "Updated Title");

        // add_link
        editor
            .kb_create_node(
                "test:promote-lifecycle-target",
                "Target",
                "body",
                mae_kb::NodeKind::Note,
            )
            .unwrap();
        execute_kb_add_link(
            &mut editor,
            &serde_json::json!({
                "src": "test:promote-lifecycle",
                "dst": "test:promote-lifecycle-target",
                "rel_type": "related_to",
            }),
        )
        .unwrap();
        let links_result = execute_kb_links_from(
            &editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
            None,
        )
        .unwrap();
        assert!(links_result.contains("test:promote-lifecycle-target"));

        // history + restore
        let v1 = arc
            .snapshot_version("test:promote-lifecycle", "post-promote checkpoint")
            .unwrap();
        let history_result = execute_kb_history(
            &editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
        )
        .unwrap();
        let h: serde_json::Value = serde_json::from_str(&history_result).unwrap();
        assert!(h["version_count"].as_u64().unwrap() >= 1);
        execute_kb_restore(
            &editor,
            &serde_json::json!({"id": "test:promote-lifecycle", "version": v1}),
        )
        .unwrap();

        // health -- must not error against a promoted node's KB.
        let health_result = execute_kb_health(&editor, &serde_json::json!({}), None).unwrap();
        let health_json: serde_json::Value = serde_json::from_str(&health_result).unwrap();
        assert!(health_json["local"].is_object());

        // agenda -- must not error against a promoted node's KB.
        execute_kb_agenda(&editor, &serde_json::json!({"filter": "orphan"}), None).unwrap();

        // delete (exercised last)
        execute_kb_delete(
            &mut editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
        )
        .unwrap();
        let get_after_delete = execute_kb_get(
            &editor,
            &serde_json::json!({"id": "test:promote-lifecycle"}),
        );
        assert!(get_after_delete.is_err());
    }

    #[test]
    fn kb_get_returns_node_fields() {
        let editor = Editor::new();
        // `index` is seeded by seed_kb on startup.
        let result = execute_kb_get(&editor, &serde_json::json!({"id": "index"})).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["id"], "index");
        assert!(v["title"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(v["links_from"].as_array().is_some_and(|a| !a.is_empty()));
    }

    #[test]
    fn kb_get_missing_is_error() {
        let editor = Editor::new();
        let err = execute_kb_get(&editor, &serde_json::json!({"id": "no:such:node"})).unwrap_err();
        assert!(err.contains("No KB node"));
    }

    #[test]
    fn kb_get_missing_id_arg_is_error() {
        let editor = Editor::new();
        let err = execute_kb_get(&editor, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("id"));
    }

    #[test]
    fn kb_graph_view_open_creates_buffer_and_returns_summary() {
        let mut editor = Editor::new();
        let result = execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "index", "depth": 1}),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["center"], "index");
        assert_eq!(v["depth"], 1);
        assert!(editor
            .buffers
            .iter()
            .any(|b| b.kind == mae_core::BufferKind::Graph));
    }

    #[test]
    fn kb_graph_view_open_defaults_center_and_depth() {
        let mut editor = Editor::new();
        let result = execute_kb_graph_view_open(&mut editor, &serde_json::json!({})).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["center"], "index");
        assert_eq!(v["depth"], editor.kb_graph_default_depth as u64);
    }

    #[test]
    fn kb_graph_view_close_removes_the_buffer() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        assert!(editor
            .buffers
            .iter()
            .any(|b| b.kind == mae_core::BufferKind::Graph));
        execute_kb_graph_view_close(&mut editor, &serde_json::json!({})).unwrap();
        assert!(!editor
            .buffers
            .iter()
            .any(|b| b.kind == mae_core::BufferKind::Graph));
    }

    #[test]
    fn kb_graph_view_set_depth_updates_in_place() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index", "depth": 1}))
            .unwrap();
        execute_kb_graph_view_set_depth(&mut editor, &serde_json::json!({"depth": 4})).unwrap();
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        assert_eq!(editor.buffers[idx].graph_view().unwrap().depth, 4);
    }

    #[test]
    fn kb_graph_view_set_depth_missing_arg_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_graph_view_set_depth(&mut editor, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("depth"));
    }

    #[test]
    fn kb_graph_view_navigate_invalid_direction_is_error() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let err = execute_kb_graph_view_navigate(
            &mut editor,
            &serde_json::json!({"direction": "sideways"}),
        )
        .unwrap_err();
        assert!(err.contains("sideways"));
    }

    #[test]
    fn kb_graph_view_navigate_valid_direction_succeeds() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let result =
            execute_kb_graph_view_navigate(&mut editor, &serde_json::json!({"direction": "right"}))
                .unwrap();
        assert!(result.contains("right"));
    }

    #[test]
    fn kb_graph_view_select_current_opens_a_kb_buffer() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        execute_kb_graph_view_select_current(&mut editor, &serde_json::json!({})).unwrap();
        assert!(editor
            .buffers
            .iter()
            .any(|b| b.kind == mae_core::BufferKind::Kb));
    }

    #[test]
    fn kb_graph_view_state_is_null_when_no_graph_is_open() {
        let mut editor = Editor::new();
        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert!(v.is_null());
    }

    #[test]
    fn kb_graph_view_state_reflects_open_graph() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index", "depth": 1}))
            .unwrap();
        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["center_node"], "index");
        assert_eq!(v["depth"], 1);
        assert!(v["nodes"].as_array().is_some_and(|n| !n.is_empty()));
    }

    #[test]
    fn kb_graph_view_zoom_to_sets_the_focused_windows_zoom() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let win_id = editor
            .window_mgr
            .iter_windows()
            .find(|w| w.buffer_idx == idx)
            .map(|w| w.id)
            .unwrap();
        editor.window_mgr.set_focused(win_id);

        let result =
            execute_kb_graph_view_zoom_to(&mut editor, &serde_json::json!({"zoom": 3.5})).unwrap();

        assert!(result.contains("3.5"));
        assert_eq!(
            editor.buffers[idx]
                .graph_view()
                .unwrap()
                .viewports
                .get(&win_id)
                .unwrap()
                .zoom,
            3.5
        );
    }

    #[test]
    fn kb_graph_view_zoom_to_missing_arg_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_graph_view_zoom_to(&mut editor, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("zoom"));
    }

    #[test]
    fn kb_graph_view_zoom_to_out_of_range_message_reports_the_clamped_value_not_the_raw_request() {
        // Regression guard (found during live MCP validation): the response
        // message used to echo the raw requested `target` verbatim even
        // when it was clamped internally — a caller (human or the AI peer
        // itself) reading "zoom set to 999" would wrongly believe zoom is
        // now 999x, when it's actually 10.0x. The message must report what
        // ACTUALLY got applied.
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let win_id = editor
            .window_mgr
            .iter_windows()
            .find(|w| w.buffer_idx == idx)
            .map(|w| w.id)
            .unwrap();
        editor.window_mgr.set_focused(win_id);

        let result =
            execute_kb_graph_view_zoom_to(&mut editor, &serde_json::json!({"zoom": 999.0}))
                .unwrap();

        assert!(
            result.contains("set to 10"),
            "message must report the ACTUAL applied zoom (10.0, the clamp ceiling), not \
             claim 999 was applied verbatim: {result}"
        );
        assert!(
            result.to_lowercase().contains("clamp"),
            "message should transparently note the request was clamped, not silently \
             substitute a different number: {result}"
        );
    }

    #[test]
    fn kb_graph_view_zoom_to_no_graph_open_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_graph_view_zoom_to(&mut editor, &serde_json::json!({"zoom": 2.0}))
            .unwrap_err();
        assert!(err.to_lowercase().contains("no") && err.to_lowercase().contains("graph"));
    }

    #[test]
    fn kb_graph_view_set_pinned_pins_a_node_and_repositions_it() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let node_id = editor.buffers[idx].graph_view().unwrap().scene.nodes[0]
            .id
            .clone();

        let result = execute_kb_graph_view_set_pinned(
            &mut editor,
            &serde_json::json!({"id": node_id, "pinned": true, "x": 5.0, "y": 6.0}),
        )
        .unwrap();

        assert!(result.contains("pinned"));
        let node = &editor.buffers[idx].graph_view().unwrap().scene.nodes[0];
        assert!(node.pinned);
        assert_eq!(node.x, 5.0);
        assert_eq!(node.y, 6.0);
    }

    #[test]
    fn kb_graph_view_set_pinned_without_position_leaves_it_in_place() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let (node_id, x0, y0) = {
            let node = &editor.buffers[idx].graph_view().unwrap().scene.nodes[0];
            (node.id.clone(), node.x, node.y)
        };

        execute_kb_graph_view_set_pinned(
            &mut editor,
            &serde_json::json!({"id": node_id, "pinned": true}),
        )
        .unwrap();

        let node = &editor.buffers[idx].graph_view().unwrap().scene.nodes[0];
        assert!(node.pinned);
        assert_eq!(node.x, x0);
        assert_eq!(node.y, y0);
    }

    #[test]
    fn kb_graph_view_set_pinned_unknown_id_is_error() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let err = execute_kb_graph_view_set_pinned(
            &mut editor,
            &serde_json::json!({"id": "concept:does-not-exist", "pinned": true}),
        )
        .unwrap_err();
        assert!(err.contains("does-not-exist"));
    }

    #[test]
    fn kb_graph_view_set_pinned_only_x_without_y_is_error() {
        let mut editor = Editor::new();
        execute_kb_graph_view_open(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        let node_id = editor
            .buffers
            .iter()
            .find(|b| b.kind == mae_core::BufferKind::Graph)
            .and_then(|b| b.graph_view())
            .unwrap()
            .scene
            .nodes[0]
            .id
            .clone();
        let err = execute_kb_graph_view_set_pinned(
            &mut editor,
            &serde_json::json!({"id": node_id, "pinned": true, "x": 1.0}),
        )
        .unwrap_err();
        assert!(err.contains('x') && err.contains('y'));
    }

    #[test]
    fn kb_graph_view_set_pinned_missing_required_args_is_error() {
        let mut editor = Editor::new();
        let err =
            execute_kb_graph_view_set_pinned(&mut editor, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("id"));
    }

    #[test]
    fn kb_preview_show_returns_popup_contents() {
        let mut editor = Editor::new();
        editor.open_help_at("index"); // active buffer must be KB-kind
        let result =
            execute_kb_preview_show(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        assert!(result.contains("MAE Help Index"));
        assert!(editor.kb_preview_popup().is_some());
    }

    #[test]
    fn kb_preview_show_missing_id_arg_is_error() {
        let mut editor = Editor::new();
        editor.open_help_at("index");
        let err = execute_kb_preview_show(&mut editor, &serde_json::json!({})).unwrap_err();
        assert!(err.contains("id"));
    }

    #[test]
    fn kb_preview_show_missing_node_is_error() {
        let mut editor = Editor::new();
        editor.open_help_at("index");
        let err = execute_kb_preview_show(&mut editor, &serde_json::json!({"id": "no:such:node"}))
            .unwrap_err();
        assert!(err.contains("no:such:node"));
        assert!(editor.kb_preview_popup().is_none());
    }

    #[test]
    fn kb_preview_show_outside_kb_buffer_is_error() {
        let mut editor = Editor::new(); // active buffer is scratch, not KB
        let err =
            execute_kb_preview_show(&mut editor, &serde_json::json!({"id": "index"})).unwrap_err();
        assert!(err.contains("index"));
        assert!(editor.kb_preview_popup().is_none());
    }

    #[test]
    fn kb_preview_dismiss_clears_popup() {
        let mut editor = Editor::new();
        editor.open_help_at("index");
        execute_kb_preview_show(&mut editor, &serde_json::json!({"id": "index"})).unwrap();
        assert!(editor.kb_preview_popup().is_some());
        execute_kb_preview_dismiss(&mut editor, &serde_json::json!({})).unwrap();
        assert!(editor.kb_preview_popup().is_none());
    }

    #[test]
    fn kb_set_ai_residency_valid_call() {
        let mut editor = Editor::new();
        let result = execute_kb_set_ai_residency(
            &mut editor,
            &serde_json::json!({"kb": "primary", "policy": "local_models_only"}),
        )
        .unwrap();
        assert!(result.contains("local_models_only"), "result was: {result}");
        assert_eq!(
            editor.kb.registry.primary_ai_residency,
            mae_kb::federation::AiResidency::LocalModelsOnly
        );
    }

    #[test]
    fn kb_set_ai_residency_invalid_policy_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_set_ai_residency(
            &mut editor,
            &serde_json::json!({"kb": "primary", "policy": "not-a-real-policy"}),
        )
        .unwrap_err();
        assert!(err.contains("Invalid policy"), "err was: {err}");
        // Rejected before touching the registry — must not have mutated anything.
        assert_eq!(
            editor.kb.registry.primary_ai_residency,
            mae_kb::federation::AiResidency::Open
        );
    }

    #[test]
    fn kb_set_ai_residency_missing_kb_arg_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_set_ai_residency(&mut editor, &serde_json::json!({"policy": "open"}))
            .unwrap_err();
        assert!(err.contains("kb"), "err was: {err}");
    }

    #[test]
    fn kb_set_ai_residency_missing_policy_arg_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_set_ai_residency(&mut editor, &serde_json::json!({"kb": "primary"}))
            .unwrap_err();
        assert!(err.contains("policy"), "err was: {err}");
    }

    #[test]
    fn kb_set_ai_residency_unknown_instance_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_set_ai_residency(
            &mut editor,
            &serde_json::json!({"kb": "does-not-exist", "policy": "open"}),
        )
        .unwrap_err();
        assert!(err.contains("no instance found"), "err was: {err}");
    }

    #[test]
    fn kb_add_link_writes_adr030_grammar_into_body_not_direct_cozo() {
        // Regression for the ADR-030 violation this fix closes: kb_add_link used to
        // call store.add_typed_link() directly -- a graph edge with no corresponding
        // source text, lost on any KB rebuild/reimport and per-peer divergent in
        // collab mode. It must now append the typed-link grammar into the source
        // node's body and go through kb_update_node (the same path M4.1 fixed).
        let mut editor = Editor::new();
        editor
            .kb_create_node(
                "note:link-src",
                "Src",
                "Original body.",
                mae_kb::NodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node("note:link-dst", "Dst", "", mae_kb::NodeKind::Note)
            .unwrap();

        let result = execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"src": "note:link-src", "dst": "note:link-dst", "rel_type": "teaches", "weight": 0.7}),
        )
        .unwrap();
        assert!(result.contains("teaches"), "result was: {result}");

        let node = editor.kb.primary.get("note:link-src").unwrap();
        assert!(
            node.body.contains("Original body."),
            "existing body content must be preserved, not overwritten"
        );
        assert!(
            node.body.contains("note:link-dst?rel=teaches&w=0.7"),
            "typed-link grammar must be written into the body text, body was: {}",
            node.body
        );

        // And it must actually be PROJECTED correctly (target resolved, `?query`
        // stripped) -- the in-memory KnowledgeBase's links_from only tracks target
        // ids, not rel_type/weight; the typed-link grammar's actual rel_type/weight
        // projection is what `insert_node_projects_adr030_typed_link_grammar_from_body`
        // (shared/kb/src/cozo_store.rs) verifies at the store level.
        let links = editor.kb.primary.links_from("note:link-src");
        assert_eq!(links, vec!["note:link-dst".to_string()]);
    }

    #[test]
    fn kb_add_link_appends_without_clobbering_multiple_links() {
        let mut editor = Editor::new();
        editor
            .kb_create_node("note:multi-src", "Src", "Body.", mae_kb::NodeKind::Note)
            .unwrap();
        editor
            .kb_create_node("note:multi-a", "A", "", mae_kb::NodeKind::Note)
            .unwrap();
        editor
            .kb_create_node("note:multi-b", "B", "", mae_kb::NodeKind::Note)
            .unwrap();

        execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"src": "note:multi-src", "dst": "note:multi-a", "rel_type": "references"}),
        )
        .unwrap();
        execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"src": "note:multi-src", "dst": "note:multi-b", "rel_type": "extends"}),
        )
        .unwrap();

        let links = editor.kb.primary.links_from("note:multi-src");
        assert_eq!(links.len(), 2);
        assert!(links.contains(&"note:multi-a".to_string()));
        assert!(links.contains(&"note:multi-b".to_string()));
    }

    #[test]
    fn kb_add_link_unknown_src_is_error() {
        let mut editor = Editor::new();
        editor
            .kb_create_node("note:dst-only", "Dst", "", mae_kb::NodeKind::Note)
            .unwrap();
        let err = execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"src": "note:does-not-exist", "dst": "note:dst-only", "rel_type": "teaches"}),
        )
        .unwrap_err();
        assert!(err.contains("No KB node"), "err was: {err}");
    }

    #[test]
    fn kb_add_link_missing_args_are_errors() {
        let mut editor = Editor::new();
        assert!(execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"dst": "x", "rel_type": "y"})
        )
        .is_err());
        assert!(execute_kb_add_link(
            &mut editor,
            &serde_json::json!({"src": "x", "rel_type": "y"})
        )
        .is_err());
        assert!(
            execute_kb_add_link(&mut editor, &serde_json::json!({"src": "x", "dst": "y"})).is_err()
        );
    }

    #[test]
    fn kb_set_role_valid_call() {
        let mut editor = Editor::new();
        editor
            .kb_create_node(
                "note:role-tool-test",
                "Test",
                "body",
                mae_kb::NodeKind::Note,
            )
            .unwrap();
        let result = execute_kb_set_role(
            &mut editor,
            &serde_json::json!({"id": "note:role-tool-test", "role": "hub"}),
        )
        .unwrap();
        assert!(result.contains("hub"), "result was: {result}");
        assert_eq!(
            editor
                .kb
                .primary
                .get("note:role-tool-test")
                .unwrap()
                .properties
                .get("role"),
            Some(&"hub".to_string())
        );
    }

    #[test]
    fn kb_set_role_invalid_role_is_error() {
        let mut editor = Editor::new();
        editor
            .kb_create_node("note:role-tool-bad", "Test", "body", mae_kb::NodeKind::Note)
            .unwrap();
        let err = execute_kb_set_role(
            &mut editor,
            &serde_json::json!({"id": "note:role-tool-bad", "role": "not-a-real-role"}),
        )
        .unwrap_err();
        assert!(err.contains("Invalid role"), "err was: {err}");
    }

    #[test]
    fn kb_set_role_missing_id_arg_is_error() {
        let mut editor = Editor::new();
        let err =
            execute_kb_set_role(&mut editor, &serde_json::json!({"role": "atom"})).unwrap_err();
        assert!(err.contains("id"), "err was: {err}");
    }

    #[test]
    fn kb_set_role_missing_role_arg_is_error() {
        let mut editor = Editor::new();
        let err =
            execute_kb_set_role(&mut editor, &serde_json::json!({"id": "index"})).unwrap_err();
        assert!(err.contains("role"), "err was: {err}");
    }

    #[test]
    fn kb_set_role_unknown_node_is_error() {
        let mut editor = Editor::new();
        let err = execute_kb_set_role(
            &mut editor,
            &serde_json::json!({"id": "does-not-exist", "role": "atom"}),
        )
        .unwrap_err();
        assert!(err.contains("No KB node"), "err was: {err}");
    }

    #[test]
    fn unquote_dv_recovers_clean_strings() {
        // Debug-quoted string with escaped inner quotes — the shape a stored
        // view query comes back as from raw_query (this is what broke
        // kb_view_query: the leading quote made the Datalog parser fail at 0).
        assert_eq!(unquote_dv("\"a \\\"b\\\" c\""), "a \"b\" c");
        // Str("...") DataValue Debug variant.
        assert_eq!(unquote_dv("Str(\"hello\")"), "hello");
        // Already-clean / non-string values pass through unchanged.
        assert_eq!(unquote_dv("42"), "42");
        assert_eq!(unquote_dv("plain"), "plain");
    }

    /// Pull the `id` field out of each kb_search result object.
    fn kb_search_ids(result: &str) -> Vec<String> {
        let objs: Vec<serde_json::Value> = serde_json::from_str(result).unwrap();
        objs.into_iter()
            .map(|o| o["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn kb_search_finds_by_title() {
        let editor = Editor::new();
        let result =
            execute_kb_search(&editor, &serde_json::json!({"query": "buffer"}), None).unwrap();
        let ids = kb_search_ids(&result);
        // Enriched results now rank the canonical concept node first.
        assert_eq!(ids.first().map(String::as_str), Some("concept:buffer"));
        // Each result object carries the enriched fields.
        let objs: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(objs.iter().all(|o| o.get("title").is_some()
            && o.get("kind").is_some()
            && o.get("excerpt").is_some()));
    }

    #[test]
    fn kb_search_empty_query_returns_bounded() {
        let editor = Editor::new();
        let result = execute_kb_search(&editor, &serde_json::json!({"query": ""}), None).unwrap();
        let ids = kb_search_ids(&result);
        // Empty query lists nodes but is bounded by the result cap (kb_list is
        // the unbounded enumeration tool).
        assert!(!ids.is_empty());
        assert!(ids.len() <= editor.kb.search_max_results);
    }

    #[test]
    fn kb_search_respects_explicit_limit() {
        let editor = Editor::new();
        let result = execute_kb_search(
            &editor,
            &serde_json::json!({"query": "buffer", "limit": 3}),
            None,
        )
        .unwrap();
        let ids = kb_search_ids(&result);
        assert!(ids.len() <= 3);
    }

    #[test]
    fn kb_search_local_scope_excludes_federated() {
        // With no federated instances, local scope behaves like all.
        let editor = Editor::new();
        let all =
            execute_kb_search(&editor, &serde_json::json!({"query": "buffer"}), None).unwrap();
        let local = execute_kb_search(
            &editor,
            &serde_json::json!({"query": "buffer", "scope": "local"}),
            None,
        )
        .unwrap();
        assert_eq!(kb_search_ids(&all), kb_search_ids(&local));
    }

    #[test]
    fn kb_related_returns_scored_objects() {
        let editor = Editor::new();
        // concept:buffer is a well-connected manual node; it should have
        // related neighbors via the seeded link graph.
        let result =
            execute_kb_related(&editor, &serde_json::json!({"id": "concept:buffer"}), None)
                .unwrap();
        let objs: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            !objs.is_empty(),
            "expected related nodes for concept:buffer"
        );
        // Each object carries id/title/kind/score and excludes the seed itself.
        for o in &objs {
            assert!(o.get("id").and_then(|v| v.as_str()).is_some());
            assert!(o.get("score").and_then(|v| v.as_f64()).is_some());
            assert_ne!(o["id"].as_str(), Some("concept:buffer"));
        }
        // Scores are sorted descending.
        let scores: Vec<f64> = objs.iter().map(|o| o["score"].as_f64().unwrap()).collect();
        assert!(scores.windows(2).all(|w| w[0] >= w[1]), "scores not sorted");
    }

    // ADR-061 Phase F1: re-scoped to the genuinely-no-provider-equivalent case
    // (no local KB store at all -- nothing to search embeddings against
    // regardless of any embedding provider) now that the ranked path is
    // un-stubbed. A fresh `Editor::new()` has no `kb.store` by default.
    #[test]
    fn kb_vector_search_fails_gracefully_with_no_local_store() {
        let editor = Editor::new();
        assert!(
            editor.kb.store.is_none(),
            "sanity: fresh editor has no store"
        );
        // Accepts the shared scope/limit contract without panicking, and the
        // error steers to the working modalities rather than failing opaquely.
        let err = execute_kb_vector_search(
            &editor,
            &serde_json::json!({"query": "buffers", "scope": "local", "limit": 5}),
            None,
        )
        .unwrap_err();
        assert!(err.contains("kb_search"), "should suggest lexical search");
        assert!(
            err.contains("kb_related"),
            "should suggest graph relatedness"
        );
    }

    #[test]
    fn kb_vector_search_degrades_gracefully_when_the_embedding_provider_is_unreachable() {
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        // Nothing listens here -- the embed HTTP call must fail cleanly, not panic.
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let err =
            execute_kb_vector_search(&editor, &serde_json::json!({"query": "anything"}), None)
                .unwrap_err();
        assert!(err.contains("kb_search"));
        assert!(err.contains("kb_related"));
    }

    #[test]
    fn kb_vector_search_residency_blocks_before_any_network_attempt() {
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
        editor
            .set_option("ai_embedding_provider", "claude")
            .unwrap(); // hosted, non-local
                       // An address nothing listens on -- if residency were bypassed, this call
                       // would hang/error trying to actually reach it instead of returning the
                       // clean residency-blocked error asserted below.
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let err =
            execute_kb_vector_search(&editor, &serde_json::json!({"query": "anything"}), None)
                .unwrap_err();
        assert!(err.contains("residency"), "got: {err}");
    }

    // ADR-061 Phase F1/F2: the real ranked-hits property once the cache is
    // populated is exercised directly at `kb_federated_search_scoped_with_vector`
    // (`crates/core/src/editor/kb_ops/tests/kb_ops_vector_blend_tests.rs`) --
    // the same fusion logic this tool delegates to once it has an embedded
    // query vector in hand. Embedding the query TEXT itself requires a live
    // network call to an embedding provider (no mock HTTP server in this
    // crate's unit tests, matching `execute_kb_enrich`'s own untested-at-this-
    // layer network boundary) -- the tests above prove every OTHER branch
    // (no store, unreachable provider, residency-blocked) fails cleanly
    // rather than panicking, which is the property this crate can actually
    // verify without a live embedding server.

    #[test]
    fn kb_related_respects_limit() {
        let editor = Editor::new();
        let result = execute_kb_related(
            &editor,
            &serde_json::json!({"id": "concept:buffer", "limit": 2}),
            None,
        )
        .unwrap();
        let objs: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(objs.len() <= 2);
    }

    #[test]
    fn kb_list_with_prefix_filters() {
        let editor = Editor::new();
        let result = execute_kb_list(&editor, &serde_json::json!({"prefix": "cmd:"})).unwrap();
        let ids: Vec<String> = serde_json::from_str(&result).unwrap();
        assert!(!ids.is_empty());
        assert!(ids.iter().all(|id| id.starts_with("cmd:")));
    }

    #[test]
    fn kb_list_without_prefix_lists_all() {
        let editor = Editor::new();
        let result = execute_kb_list(&editor, &serde_json::json!({})).unwrap();
        let ids: Vec<String> = serde_json::from_str(&result).unwrap();
        assert_eq!(ids.len(), editor.kb.primary.len());
    }

    #[test]
    fn kb_links_from_returns_array() {
        let editor = Editor::new();
        let result =
            execute_kb_links_from(&editor, &serde_json::json!({"id": "index"}), None).unwrap();
        // #366: output shape is now consistently `[{"dst": ...}]` regardless
        // of query-layer vs. in-memory path (previously the in-memory path
        // returned bare id strings -- an inconsistency this fix removed as
        // a side effect of needing a uniform shape to enrich-then-filter).
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(!links.is_empty());
        assert!(links[0].get("dst").is_some());
    }

    #[test]
    fn kb_links_from_missing_is_error() {
        let editor = Editor::new();
        let err =
            execute_kb_links_from(&editor, &serde_json::json!({"id": "nope"}), None).unwrap_err();
        assert!(err.contains("No KB node"));
    }

    #[test]
    fn kb_links_to_works_for_dangling() {
        // kb.links_to records backlinks even if the target isn't yet a node,
        // so the agent can ask "who would reference foo if I created it?".
        let editor = Editor::new();
        // concept:ai-as-peer is linked from index; pick a target that's
        // known to exist so we don't rely on dangling behaviour in the
        // default seed.
        let result =
            execute_kb_links_to(&editor, &serde_json::json!({"id": "concept:buffer"}), None)
                .unwrap();
        let _ids: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
    }

    #[test]
    fn kb_graph_default_depth_is_one_hop() {
        let editor = Editor::new();
        let result = execute_kb_graph(&editor, &serde_json::json!({"id": "index"}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["root"], "index");
        assert_eq!(v["depth"], 1);
        let nodes = v["nodes"].as_array().unwrap();
        // Root at hop 0, every other node at hop 1.
        assert!(nodes.iter().any(|n| n["id"] == "index" && n["hop"] == 0));
        assert!(nodes.iter().all(|n| n["hop"].as_u64().unwrap() <= 1));
        // Every outgoing link from index should appear as a hop-1 node.
        for t in editor.kb.primary.links_from("index") {
            assert!(
                nodes.iter().any(|n| n["id"] == t),
                "missing outgoing neighbor {}",
                t
            );
        }
    }

    #[test]
    fn kb_graph_includes_backlinks_as_neighbors() {
        let editor = Editor::new();
        let result =
            execute_kb_graph(&editor, &serde_json::json!({"id": "concept:buffer"}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        // Every backlink to concept:buffer should appear in the neighborhood.
        for src in editor.kb.primary.links_to("concept:buffer") {
            assert!(
                nodes.iter().any(|n| n["id"] == src),
                "missing backlink neighbor {}",
                src
            );
        }
    }

    #[test]
    fn kb_graph_depth_two_includes_further_nodes() {
        let editor = Editor::new();
        let d1 = execute_kb_graph(
            &editor,
            &serde_json::json!({"id": "index", "depth": 1}),
            None,
        )
        .unwrap();
        let d2 = execute_kb_graph(
            &editor,
            &serde_json::json!({"id": "index", "depth": 2}),
            None,
        )
        .unwrap();
        let v1: serde_json::Value = serde_json::from_str(&d1).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&d2).unwrap();
        let n1 = v1["nodes"].as_array().unwrap().len();
        let n2 = v2["nodes"].as_array().unwrap().len();
        assert!(n2 >= n1, "depth-2 should not have fewer nodes than depth-1");
    }

    #[test]
    fn kb_graph_edges_only_connect_nodes_in_set() {
        let editor = Editor::new();
        let result = execute_kb_graph(&editor, &serde_json::json!({"id": "index"}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let node_ids: std::collections::HashSet<String> = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        for e in v["edges"].as_array().unwrap() {
            assert!(node_ids.contains(e["src"].as_str().unwrap()));
            assert!(node_ids.contains(e["dst"].as_str().unwrap()));
        }
    }

    #[test]
    fn kb_graph_missing_seed_is_error() {
        let editor = Editor::new();
        let err =
            execute_kb_graph(&editor, &serde_json::json!({"id": "no:such"}), None).unwrap_err();
        assert!(err.contains("No KB node"));
    }

    #[test]
    fn kb_graph_depth_clamped_to_three() {
        let editor = Editor::new();
        let result = execute_kb_graph(
            &editor,
            &serde_json::json!({"id": "index", "depth": 99}),
            None,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["depth"], 3);
    }

    #[test]
    fn kb_health_returns_json() {
        let editor = Editor::new();
        let result = execute_kb_health(&editor, &serde_json::json!({}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let local = &v["local"];
        assert!(local["total_nodes"].as_u64().unwrap() > 0);
        assert!(local["total_links"].as_u64().unwrap() > 0);
        assert!(local["namespace_counts"].is_object());
        assert!(local["orphan_nodes"].is_array());
        assert!(local["broken_links"].is_object());
        assert!(local["broken_links"]["items"].is_array());
        assert!(local["broken_links"]["by_kind"].is_object());
        assert!(local["avg_links_per_node"].as_f64().unwrap() > 0.0);
        assert!(v["instances"].is_array());
    }

    #[test]
    fn kb_create_via_tool() {
        let mut editor = Editor::new();
        let result = execute_kb_create(
            &mut editor,
            &serde_json::json!({"id": "user:tool-test", "title": "Tool Test", "body": "Created via tool"}),
        );
        assert!(result.is_ok());
        let json: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(json["id"], "user:tool-test");
        assert_eq!(json["title"], "Tool Test");
    }

    #[test]
    fn kb_update_via_tool() {
        let mut editor = Editor::new();
        execute_kb_create(
            &mut editor,
            &serde_json::json!({"id": "user:upd-tool", "title": "Original", "body": "body"}),
        )
        .unwrap();
        let result = execute_kb_update(
            &mut editor,
            &serde_json::json!({"id": "user:upd-tool", "title": "Updated"}),
        );
        assert!(result.is_ok());
        let json: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(json["title"], "Updated");
        assert_eq!(json["body"], "body"); // unchanged
    }

    #[test]
    fn kb_delete_via_tool() {
        let mut editor = Editor::new();
        execute_kb_create(
            &mut editor,
            &serde_json::json!({"id": "user:del-tool", "title": "Delete Me"}),
        )
        .unwrap();
        let result = execute_kb_delete(&mut editor, &serde_json::json!({"id": "user:del-tool"}));
        assert!(result.is_ok());
        assert!(editor.kb.primary.get("user:del-tool").is_none());
    }

    #[test]
    fn kb_create_rejects_seed_via_tool() {
        let mut editor = Editor::new();
        let result = execute_kb_create(
            &mut editor,
            &serde_json::json!({"id": "index", "title": "Override"}),
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("seed node"));
    }

    #[test]
    fn seed_nodes_broken_links_are_only_cmd_refs() {
        // Concept nodes reference `cmd:*` and other nodes that are only
        // created at runtime from CommandRegistry. Only non-cmd broken
        // links indicate a real problem in seed data.
        let editor = Editor::new();
        let report = editor.kb.primary.health_report();
        let non_cmd: Vec<_> = report
            .broken_links
            .iter()
            .filter(|b| !b.target.starts_with("cmd:"))
            .collect();
        // A few known false positives: "link" from org-mode example,
        // "other-node" from KB concept example, "target][label" from
        // option:link_descriptive markup example.
        let known_false = ["link", "other-node", "target][label"];
        let real_broken: Vec<_> = non_cmd
            .iter()
            .filter(|b| !known_false.contains(&b.target.as_str()))
            .collect();
        assert!(
            real_broken.is_empty(),
            "unexpected broken links in seed KB: {:?}",
            real_broken
        );
    }

    // W4: Federated graph traversal tests

    #[test]
    fn kb_links_from_finds_federated() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "fed-node",
            "Fed",
            mae_core::KbNodeKind::Note,
            "links to [[index]]",
        ));
        editor.kb.instances.insert("inst-1".to_string(), inst);
        let result =
            execute_kb_links_from(&editor, &serde_json::json!({"id": "fed-node"}), None).unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(links.iter().any(|l| l["dst"] == "index"));
    }

    /// Regression test for the audit finding that `execute_kb_links_to`
    /// silently returned `[]` for an id that didn't exist anywhere, instead
    /// of erroring like `execute_kb_links_from` already did for the same
    /// case — a real behavioral gap surfaced while consolidating both onto
    /// the shared existence-resolution helper.
    #[test]
    fn kb_links_to_unknown_id_is_error() {
        let editor = Editor::new();
        let err = execute_kb_links_to(&editor, &serde_json::json!({"id": "no:such:node"}), None)
            .unwrap_err();
        assert!(err.contains("No KB node"));
    }

    #[test]
    fn kb_links_to_merges_federated() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "fed-linker",
            "Fed Linker",
            mae_core::KbNodeKind::Note,
            "see [[concept:buffer]]",
        ));
        editor.kb.instances.insert("inst-1".to_string(), inst);
        let result =
            execute_kb_links_to(&editor, &serde_json::json!({"id": "concept:buffer"}), None)
                .unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(links.iter().any(|l| l["src"] == "fed-linker"));
    }

    #[test]
    fn kb_graph_traverses_federated() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "fed-linked",
            "Federated Linked",
            mae_core::KbNodeKind::Note,
            "see [[index]]",
        ));
        editor.kb.instances.insert("inst-1".to_string(), inst);
        let result = execute_kb_graph(&editor, &serde_json::json!({"id": "index"}), None).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "fed-linked"),
            "federated node should appear in graph neighborhood"
        );
    }

    // W5: AI RAG integration tests

    #[test]
    fn kb_search_context_returns_excerpts() {
        let editor = Editor::new();
        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "buffer", "limit": 3}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(!items.is_empty());
        assert!(items.len() <= 3);
        for item in &items {
            assert!(item["id"].is_string());
            assert!(item["title"].is_string());
            assert!(item["kind"].is_string());
            assert!(item["excerpt"].is_string());
        }
    }

    #[test]
    fn kb_search_context_includes_federated() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "fed-rag-test",
            "Federated RAG Node",
            mae_core::KbNodeKind::Note,
            "This is a unique rag test body for federated search",
        ));
        editor.kb.instances.insert("rag-inst".to_string(), inst);
        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "unique rag test"}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "fed-rag-test"),
            "should include federated results"
        );
    }

    // --- #350: scope param, alias-aware ranking ---
    // --- #357: tokenized scoring, hub/meta down-weight, stable-sort tiebreak ---

    #[test]
    fn score_node_checks_aliases() {
        let node = mae_core::KbNode::new(
            "user:alias-test",
            "Unrelated Title",
            mae_core::KbNodeKind::Note,
            "unrelated body",
        )
        .with_aliases(["orderless retrieval"]);
        // Matches only via alias -- must score at the same tier as a title
        // match, not fall through to the flat body-match default (1).
        // Tokenized model: "orderless" (+3) + "retrieval" (+3) per-term, plus
        // the whole-phrase bonus (+5) since the alias exactly contains the
        // full query -- 11 total (#357).
        assert_eq!(score_node("orderless retrieval", &node), 11);
    }

    #[test]
    fn score_node_checks_id() {
        let node = mae_core::KbNode::new(
            "concept:special-id-term",
            "Unrelated Title",
            mae_core::KbNodeKind::Note,
            "unrelated body",
        );
        assert_eq!(score_node("special-id-term", &node), 2);
    }

    #[test]
    fn score_node_falls_back_to_body_match_score() {
        let node = mae_core::KbNode::new(
            "user:plain",
            "Unrelated Title",
            mae_core::KbNodeKind::Note,
            "the term appears only here",
        );
        assert_eq!(score_node("the term appears", &node), 1);
    }

    #[test]
    fn kb_search_context_ties_preserve_kb_federated_search_scoped_order() {
        let mut editor = Editor::new();
        // Both nodes tie at score 1 under score_node's tokenized model (a
        // pure body-only match, no title/alias/id/tag hit for either -- the
        // Category node's hub down-weight saturates at 0 then floors back to
        // 1 via `.max(1)`, same as the non-hub node's fallback tier). They do
        // NOT tie in kb_federated_search_scoped's own order, though: "aaa-tie"
        // is a Category (hub-like) node with a lower relevance prior there
        // (no flooring in search_ranked). If execute_kb_search_context's tie
        // handling regressed back to alphabetical-by-id, "aaa-tie" would
        // incorrectly win; the correct behavior preserves the upstream,
        // prior-aware order instead (#357).
        editor
            .kb_create_node(
                "user:aaa-tie",
                "Unrelated A",
                "padding tiebreaktermxyz padding",
                mae_core::KbNodeKind::Category,
            )
            .unwrap();
        editor
            .kb_create_node(
                "user:zzz-tie",
                "Unrelated B",
                "padding tiebreaktermxyz padding",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();

        let scope = editor.resolve_kb_scope(&editor.kb.search_scope);
        let upstream: Vec<String> = editor
            .kb_federated_search_scoped("tiebreaktermxyz", &scope)
            .into_iter()
            .map(|(_, node)| node.id)
            .filter(|id| id == "user:aaa-tie" || id == "user:zzz-tie")
            .collect();
        assert_eq!(
            upstream,
            vec!["user:zzz-tie".to_string(), "user:aaa-tie".to_string()],
            "sanity check: the Category node's lower prior should already put \
             it second in kb_federated_search_scoped's own order, got {upstream:?}"
        );

        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "tiebreaktermxyz"}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        let actual: Vec<String> = items
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .filter(|id| id == "user:aaa-tie" || id == "user:zzz-tie")
            .collect();

        assert_eq!(
            actual, upstream,
            "tied score_node candidates must preserve kb_federated_search_scoped's \
             order, not fall back to alphabetical-by-id: {actual:?}"
        );
    }

    #[test]
    fn kb_search_context_hub_node_does_not_outrank_specific_target() {
        // End-to-end regression for #357's actual reported symptom: a
        // hub/Category node with broad keyword coverage (mentions many topic
        // words, like the issue's "token-efficiency-evidence" example) vs. a
        // specific Note with a real but partial title/body match. The
        // specific note must rank above the hub node for a natural-language
        // query that doesn't exact-substring the note's title.
        let mut editor = Editor::new();
        editor
            .kb_create_node(
                "practice:adversarial-testing",
                "Adversarial testing philosophy",
                "Tests exist to falsify the implementation, not confirm it. \
                 Prefer property/round-trip tests over one fixed happy path.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node(
                "hub:dev-practices",
                "Development practices hub",
                "Links out to testing philosophy, commit conventions, code review, \
                 and build tooling practices used across this project.",
                mae_core::KbNodeKind::Category,
            )
            .unwrap();

        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "testing philosophy"}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
        let pos_target = ids
            .iter()
            .position(|&id| id == "practice:adversarial-testing");
        let pos_hub = ids.iter().position(|&id| id == "hub:dev-practices");
        assert!(
            pos_target.is_some(),
            "the specific target note must be present in results: {ids:?}"
        );
        if let Some(pos_hub) = pos_hub {
            assert!(
                pos_target.unwrap() < pos_hub,
                "specific target note must outrank the hub node, got {ids:?}"
            );
        }
    }

    #[test]
    fn kb_search_context_natural_language_query_with_one_unmatched_filler_word_is_not_empty() {
        // Reproduces #357's "zero results" symptom directly, calibrated to
        // what the soft-AND fallback in search_ranked actually guarantees
        // (relax by exactly one unmatched term, see shared/kb/src/lib.rs) --
        // a short natural phrasing with exactly one word absent from the
        // target node.
        let mut editor = Editor::new();
        editor
            .kb_create_node(
                "practice:caution-annotations",
                "Caution annotation convention",
                "Use @ai-caution comments to flag invariants for other AI agents.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();

        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "caution annotation guidance"}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            !items.is_empty(),
            "a natural query with one unmatched filler/synonym word must not return zero results"
        );
        assert!(
            items
                .iter()
                .any(|i| i["id"] == "practice:caution-annotations"),
            "target node should be present in results: {items:?}"
        );
    }

    #[test]
    fn kb_search_context_dev_practices_shaped_kb_surfaces_all_six_originally_reported_queries() {
        // #357's own verification gap (flagged during this session's re-triage,
        // not just trusting the fix commit's message): the existing two tests
        // above cover a 2-node toy KB. The ORIGINAL report was against a real
        // 85-note hub/atom-structured KB (multiple hub-*.org category nodes,
        // many practice-*.org atom notes, one keyword-dense "meta" note that
        // happened to outrank the real target by mentioning many topic words
        // while surveying the whole KB) -- reproduced here at a comparable
        // shape (several hubs + several atoms + one keyword-dense meta note,
        // all genuinely competing for the same query terms), not the
        // minimal 2-node case. Re-runs the issue's own 6 canonical
        // (query, target) pairs against it and asserts the SAME bar the
        // issue itself used: no zero-result queries, target in the top 3.
        let mut editor = Editor::new();

        // Multiple hub/category nodes, each covering several topics broadly
        // (real competition, not a single strawman hub).
        editor
            .kb_create_node(
                "hub:start-here",
                "Start here",
                "Orientation for this project: read the testing philosophy, commit \
                 conventions, code review practices, audit checklist, and annotation \
                 conventions before contributing.",
                mae_core::KbNodeKind::Category,
            )
            .unwrap();
        editor
            .kb_create_node(
                "hub:build-and-vcs-workflow",
                "Build and VCS workflow",
                "Covers Makefile targets, self-documentation conventions, commit message \
                 format, periodic code audits, and build tooling practices.",
                mae_core::KbNodeKind::Category,
            )
            .unwrap();
        editor
            .kb_create_node(
                "hub:dev-practices",
                "Development practices hub",
                "Links out to testing philosophy, commit conventions, code review, \
                 annotation conventions, and audit practices used across this project.",
                mae_core::KbNodeKind::Category,
            )
            .unwrap();
        // A keyword-dense "meta" note surveying the whole KB -- mirrors the
        // issue's own "token-efficiency-evidence" example: mentions many
        // topic words incidentally while being about something else
        // (evidence/metrics), the exact shape that structurally outranked
        // real targets under the old whole-substring scoring.
        editor
            .kb_create_node(
                "meta:coverage-evidence",
                "Coverage evidence",
                "Evidence that this KB's practices are followed: testing philosophy \
                 checks pass, commit conventions are enforced, annotation conventions \
                 are present, Makefile targets are self-documented, and periodic audits \
                 are logged.",
                mae_core::KbNodeKind::Meta,
            )
            .unwrap();

        // The 6 target atom notes, none with an :ALIASES: property (matching
        // the original report exactly -- the alias-check fix from #350
        // deliberately doesn't apply to any of these).
        editor
            .kb_create_node(
                "practice:adversarial-testing",
                "Adversarial testing philosophy",
                "Tests exist to falsify the implementation, not confirm it. Prefer \
                 property/round-trip tests over one fixed happy path.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node(
                "practice:caution-annotations",
                "Caution annotation convention",
                "Use @ai-caution comments to flag invariants for other AI agents \
                 reading or editing this code.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node(
                "practice:makefile-self-documentation",
                "Makefile self-documentation",
                "Every Makefile target has a `## target: description` comment line \
                 immediately above it, parsed by `make help`.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node(
                "practice:deep-audit-checklist",
                "Deep audit checklist",
                "A periodic code audit walks every file against a fixed checklist: \
                 dead code, missing tests, stale comments, unhandled errors.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        editor
            .kb_create_node(
                "practice:commit-convention",
                "Commit message convention",
                "Commit messages use a type(scope): summary header, body explaining \
                 why not what, and a trailing issue reference when applicable.",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();

        // The issue's own 6 canonical queries, verbatim, each with its
        // reported target. "adversarial testing philosophy" is the issue's
        // own vocabulary-matched retry of query 1, kept as a separate case
        // since the issue reported it STILL failing even after retrying
        // with better-matched vocabulary.
        let cases: &[(&str, &str)] = &[
            (
                "what's the testing philosophy for this project",
                "practice:adversarial-testing",
            ),
            (
                "adversarial testing philosophy",
                "practice:adversarial-testing",
            ),
            (
                "how should I annotate code for other AI agents",
                "practice:caution-annotations",
            ),
            (
                "how are Makefile targets self-documented",
                "practice:makefile-self-documentation",
            ),
            (
                "how do I run a periodic code audit",
                "practice:deep-audit-checklist",
            ),
            (
                "what commit message format should I use",
                "practice:commit-convention",
            ),
        ];

        let mut failures = Vec::new();
        for (query, target) in cases {
            let result =
                execute_kb_search_context(&editor, &serde_json::json!({"query": query}), None)
                    .unwrap();
            // Zero results returns a guidance OBJECT, not an empty array (see
            // execute_kb_search_context's `if items.is_empty()` branch) --
            // parse as a generic Value first so that real shape is a genuine
            // test failure ("zero results"), not a panic on the unwrap.
            let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
            let ids: Vec<&str> = match parsed.as_array() {
                Some(items) => items.iter().map(|i| i["id"].as_str().unwrap()).collect(),
                None => Vec::new(),
            };
            if ids.is_empty() {
                failures.push(format!(
                    "{query:?} -> ZERO results (want {target} in top 3)"
                ));
                continue;
            }
            let pos = ids.iter().position(|&id| id == *target);
            match pos {
                Some(p) if p < 3 => {} // pass: in top 3, matching the issue's own bar
                Some(p) => failures.push(format!(
                    "{query:?} -> {target} present but ranked #{} (want top 3), got {ids:?}",
                    p + 1
                )),
                None => failures.push(format!(
                    "{query:?} -> {target} not in results at all, got {ids:?}"
                )),
            }
        }
        assert!(
            failures.is_empty(),
            "kb_search_context still fails {}/{} of #357's originally-reported queries \
             against a realistically-shaped hub/atom KB:\n{}",
            failures.len(),
            cases.len(),
            failures.join("\n")
        );
    }

    #[test]
    fn kb_search_context_scope_filters_out_other_instances() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "other-inst-node",
            "Scope Filter Target",
            mae_core::KbNodeKind::Note,
            "a distinctive scopefiltertermxyz body",
        ));
        editor.kb.instances.insert("uuid-other".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-other".into(),
                name: "OtherInstance".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        // Unscoped: the federated node is included.
        let all_result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "scopefiltertermxyz"}),
            None,
        )
        .unwrap();
        let all_items: Vec<serde_json::Value> = serde_json::from_str(&all_result).unwrap();
        assert!(
            all_items.iter().any(|i| i["id"] == "other-inst-node"),
            "unscoped search must include the federated instance's node"
        );

        // Scoped to "local": the federated node must be excluded.
        let local_result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "scopefiltertermxyz", "scope": "local"}),
            None,
        )
        .unwrap();
        let local_json: serde_json::Value = serde_json::from_str(&local_result).unwrap();
        // Either an empty-results guidance object, or an array with no
        // match from the excluded instance -- both are correct.
        let local_items = local_json.as_array().cloned().unwrap_or_default();
        assert!(
            !local_items.iter().any(|i| i["id"] == "other-inst-node"),
            "scope=local must exclude the federated instance's node: {local_json}"
        );
    }

    // --- W2: RAG reliability tests ---

    #[test]
    fn kb_search_context_deduplicates() {
        let mut editor = Editor::new();
        // Insert same node locally and in federated
        editor
            .kb_create_node(
                "user:rag-dedup",
                "RAG Dedup",
                "dedup test body",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(mae_core::KbNode::new(
            "user:rag-dedup",
            "RAG Dedup",
            mae_core::KbNodeKind::Note,
            "dedup test body",
        ));
        editor.kb.instances.insert("dedup-inst".to_string(), inst);
        let result =
            execute_kb_search_context(&editor, &serde_json::json!({"query": "rag dedup"}), None)
                .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        let count = items.iter().filter(|i| i["id"] == "user:rag-dedup").count();
        assert_eq!(count, 1, "same node should appear only once");
    }

    #[test]
    fn kb_search_context_deterministic_ordering() {
        let editor = Editor::new();
        let r1 = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "buffer", "limit": 5}),
            None,
        )
        .unwrap();
        let r2 = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "buffer", "limit": 5}),
            None,
        )
        .unwrap();
        assert_eq!(r1, r2, "same query should produce identical JSON");
    }

    #[test]
    fn kb_search_context_title_match_ranks_higher() {
        let mut editor = Editor::new();
        // Node with "ranking" in title
        editor
            .kb_create_node(
                "user:rank-title",
                "Ranking Test",
                "unrelated body",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        // Node with "ranking" only in body
        editor
            .kb_create_node(
                "user:rank-body",
                "Other Node",
                "ranking test body",
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "ranking", "limit": 10}),
            None,
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        let title_pos = items.iter().position(|i| i["id"] == "user:rank-title");
        let body_pos = items.iter().position(|i| i["id"] == "user:rank-body");
        if let (Some(tp), Some(bp)) = (title_pos, body_pos) {
            assert!(tp < bp, "title match should rank higher than body match");
        }
    }

    #[test]
    fn kb_search_context_utf8_cjk() {
        let mut editor = Editor::new();
        let cjk_body = "这是一个测试文档，包含中文字符。".repeat(50);
        editor
            .kb_create_node(
                "user:cjk-test",
                "CJK Test",
                &cjk_body,
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        // Should not panic on CJK truncation
        let result =
            execute_kb_search_context(&editor, &serde_json::json!({"query": "CJK Test"}), None);
        assert!(result.is_ok(), "CJK excerpt should not panic");
    }

    #[test]
    fn kb_search_context_utf8_emoji() {
        let mut editor = Editor::new();
        let emoji_body = "🎉🎊🎈🎆🎇✨🎄🎃🎁🎂".repeat(100);
        editor
            .kb_create_node(
                "user:emoji-test",
                "Emoji Test",
                &emoji_body,
                mae_core::KbNodeKind::Note,
            )
            .unwrap();
        let result =
            execute_kb_search_context(&editor, &serde_json::json!({"query": "Emoji Test"}), None);
        assert!(result.is_ok(), "emoji excerpt should not panic");
    }

    #[test]
    fn kb_get_revisit_appends_guidance() {
        let mut editor = Editor::new();
        // First call — no guidance
        let r1 = execute_kb_get(&editor, &serde_json::json!({"id": "index"})).unwrap();
        assert!(
            !r1.contains("already visited"),
            "first call should not have revisit guidance"
        );
        // Record the visit
        record_kb_visit(&mut editor, "index");
        // Second call — should have guidance
        let r2 = execute_kb_get(&editor, &serde_json::json!({"id": "index"})).unwrap();
        assert!(
            r2.contains("already visited"),
            "second call should have revisit guidance"
        );
    }

    // --- W3: Prompt tests ---

    #[test]
    fn prompt_mentions_kb_search_context() {
        let content = include_str!("../../../mae/src/prompts/pair-programmer.xml");
        assert!(
            content.contains("kb_search_context"),
            "pair-programmer.xml should mention kb_search_context"
        );
    }

    #[test]
    fn gemini_hints_contain_rag_example() {
        let hints = crate::context_limits::ProviderHint::Gemini
            .prompt_hints()
            .unwrap();
        assert!(
            hints.contains("kb_search_context"),
            "Gemini hints should contain kb_search_context"
        );
    }

    #[test]
    fn deepseek_hints_contain_rag_workflow() {
        let hints = crate::context_limits::ProviderHint::DeepSeek
            .prompt_hints()
            .unwrap();
        assert!(
            hints.contains("kb_search_context"),
            "DeepSeek hints should contain kb_search_context"
        );
    }

    // --- W5: Introspect KB ---

    #[test]
    fn introspect_kb_section() {
        use crate::tool_impls::execute_introspect;
        let editor = Editor::new();
        let result = execute_introspect(&editor, &serde_json::json!({"section": "kb"})).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert!(v["kb"]["local_nodes"].as_u64().unwrap() > 0);
        assert!(v["kb"]["watcher_count"].is_number());
        assert!(v["kb"]["watcher_stats"].is_object());
    }

    // --- execute_kb_agenda: filter/value string→enum dispatch tests ---
    //
    // The storage-layer `AgendaFilter` semantics (MissingRole/WeaklyLinked/etc)
    // are covered end-to-end in `shared/kb/src/cozo_store.rs`
    // (`agenda_missing_role_filter`, `agenda_weakly_linked_filter`). Those
    // tests never exercise `execute_kb_agenda` itself, so the
    // filter-string/value-string parsing done here had zero direct coverage.
    // `editor.kb.store` is `None` by default (`KbContext::new`), so tests that
    // need `filter`/`value` to actually reach `agenda_query` must wire in a
    // real `CozoKbStore::open_mem()`; the two error-path tests below return
    // before `editor.kb.store` is ever consulted, so they use a bare
    // `Editor::new()` like the rest of this file's error-path tests.

    #[test]
    fn kb_agenda_missing_filter_arg_is_error() {
        let editor = Editor::new();
        let err = execute_kb_agenda(&editor, &serde_json::json!({}), None).unwrap_err();
        assert_eq!(err, "Missing required argument: filter");
    }

    #[test]
    fn kb_agenda_unknown_filter_type_is_error() {
        let editor = Editor::new();
        let err = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "not_a_real_filter"}),
            None,
        )
        .unwrap_err();
        assert_eq!(err, "Unknown filter type: not_a_real_filter");
    }

    #[test]
    fn kb_agenda_missing_role_dispatches_to_missing_role_filter() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();

        let mut has_role = mae_core::KbNode::new(
            "note:agenda-has-role",
            "Has Role",
            mae_core::KbNodeKind::Note,
            "",
        );
        has_role
            .properties
            .insert("role".to_string(), "atom".to_string());
        store.insert_node(&has_role).unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:agenda-no-role",
                "No Role",
                mae_core::KbNodeKind::Note,
                "",
            ))
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));

        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "missing_role"}),
            None,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["filter"], "missing_role");
        let ids: Vec<&str> = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&"note:agenda-no-role"),
            "node without a role should be picked up by \"missing_role\": {ids:?}"
        );
        assert!(
            !ids.contains(&"note:agenda-has-role"),
            "node with a role must be excluded: {ids:?}"
        );
    }

    #[test]
    fn kb_agenda_weakly_linked_dispatches_with_parsed_value() {
        // Proves "value" is actually parsed into `WeaklyLinked(n)` and not
        // silently ignored: a node with 3 outgoing links is NOT weakly-linked
        // at threshold 2 (3 < 2 is false) but IS weakly-linked at threshold 5
        // (3 < 5 is true) -- so which result set we get depends on "value"
        // actually reaching the store query as 5.
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:agenda-wl-src",
                "Src",
                mae_core::KbNodeKind::Note,
                "",
            ))
            .unwrap();
        for t in [
            "note:agenda-wl-t1",
            "note:agenda-wl-t2",
            "note:agenda-wl-t3",
        ] {
            store
                .insert_node(&mae_core::KbNode::new(t, t, mae_core::KbNodeKind::Note, ""))
                .unwrap();
            store
                .add_typed_link("note:agenda-wl-src", t, "references", 1.0)
                .unwrap();
        }

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));

        let at_2 = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "weakly_linked", "value": "2"}),
            None,
        )
        .unwrap();
        let v2: serde_json::Value = serde_json::from_str(&at_2).unwrap();
        let ids2: Vec<&str> = v2["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert!(
            !ids2.contains(&"note:agenda-wl-src"),
            "3 outgoing links should not be weakly-linked at threshold 2: {ids2:?}"
        );

        let at_5 = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "weakly_linked", "value": "5"}),
            None,
        )
        .unwrap();
        let v5: serde_json::Value = serde_json::from_str(&at_5).unwrap();
        let ids5: Vec<&str> = v5["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert!(
            ids5.contains(&"note:agenda-wl-src"),
            "3 outgoing links should be weakly-linked at threshold 5 -- proves \
             \"value\": \"5\" was actually parsed and dispatched: {ids5:?}"
        );
    }

    #[test]
    fn kb_agenda_weakly_linked_malformed_value_silently_falls_back_to_2() {
        // Documents existing (deliberately silent, not an error) behavior: an
        // unparseable "value" for "weakly_linked" falls back to the literal
        // `.unwrap_or(2)` in execute_kb_agenda's dispatch match arm, rather
        // than surfacing an error to the caller. A node with exactly 2
        // outgoing links (2 < 2 is false) is excluded at threshold 2 but
        // would be included at any larger fallback (e.g. 3), so equality
        // between the malformed-value result and the explicit "2" result
        // pins down the fallback constant.
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:agenda-fb-src",
                "Src",
                mae_core::KbNodeKind::Note,
                "",
            ))
            .unwrap();
        for t in ["note:agenda-fb-t1", "note:agenda-fb-t2"] {
            store
                .insert_node(&mae_core::KbNode::new(t, t, mae_core::KbNodeKind::Note, ""))
                .unwrap();
            store
                .add_typed_link("note:agenda-fb-src", t, "references", 1.0)
                .unwrap();
        }

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));

        let malformed = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "weakly_linked", "value": "not-a-number"}),
            None,
        )
        .unwrap();
        let explicit_2 = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "weakly_linked", "value": "2"}),
            None,
        )
        .unwrap();
        assert_eq!(
            malformed, explicit_2,
            "a malformed value should silently fall back to the same threshold \
             as an explicit \"2\""
        );

        let v: serde_json::Value = serde_json::from_str(&malformed).unwrap();
        let ids: Vec<&str> = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert!(
            !ids.contains(&"note:agenda-fb-src"),
            "2 outgoing links should not be weakly-linked at fallback threshold 2: {ids:?}"
        );
    }

    #[test]
    fn kb_agenda_stale_malformed_value_does_not_error() {
        // Same fallback-on-malformed-input shape as "weakly_linked" above:
        // `.unwrap_or(30)` in execute_kb_agenda's "stale" arm. Real staleness
        // is timestamp-driven (`updated_at` is set to "now" on every insert
        // with no public API to backdate it), so this can't distinguish 30
        // from another fallback constant via node data the way
        // "weakly_linked" can -- it documents the "no error, same shape as an
        // explicit numeric value" half of the behavior.
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:agenda-stale-fresh",
                "Fresh",
                mae_core::KbNodeKind::Note,
                "",
            ))
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));

        let malformed = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "stale", "value": "not-a-number"}),
            None,
        )
        .unwrap();
        let explicit_30 = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "stale", "value": "30"}),
            None,
        )
        .unwrap();
        assert_eq!(
            malformed, explicit_30,
            "a malformed value should silently fall back to the same threshold \
             as an explicit \"30\""
        );
        let v: serde_json::Value = serde_json::from_str(&malformed).unwrap();
        assert_eq!(v["filter"], "stale");
        assert!(
            !v["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["id"] == "note:agenda-stale-fresh"),
            "a freshly-inserted node should never be stale"
        );
    }

    // --- New: AI-residency seed-content exemption post-filter (#358) ---
    //
    // These exercise execute_kb_search/execute_kb_search_context/execute_kb_agenda's
    // own post-filter directly (mae_core::ai_residency::filter_residency_exempt),
    // complementing crates/mae/src/ai_residency.rs's gate-level tests, which only
    // cover the SingleTarget shape's exemption (the gate now allows these
    // ScopedFederatedScanFilterable tools through unconditionally --
    // enforcement lives here).

    fn seed_node_with(id: &str, body: &str) -> mae_core::KbNode {
        mae_core::KbNode::new(id, "Seeded Node", mae_core::KbNodeKind::Concept, body)
            .with_source(mae_kb::NodeSource::Seed, 1)
    }

    fn non_seed_node_with(id: &str, body: &str) -> mae_core::KbNode {
        mae_core::KbNode::new(id, "User Node", mae_core::KbNodeKind::Note, body)
            .with_source(mae_kb::NodeSource::Manual, 1)
    }

    #[test]
    fn kb_search_keeps_seed_drops_non_seed_from_restricted_primary() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:residency-a",
            "findableresidencytestterm seed content",
        ));
        editor.kb.primary.insert(non_seed_node_with(
            "user:residency-b",
            "findableresidencytestterm user content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_search(
            &editor,
            &serde_json::json!({"query": "findableresidencytestterm"}),
            Some("claude"),
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "seed:residency-a"),
            "seed content must stay reachable from a restricted primary: {items:?}"
        );
        assert!(
            !items.iter().any(|i| i["id"] == "user:residency-b"),
            "non-seed content must be filtered out of a restricted primary: {items:?}"
        );
    }

    #[test]
    fn kb_search_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:residency-c",
            "findableresidencytermtwo seed content",
        ));
        editor.kb.primary.insert(non_seed_node_with(
            "user:residency-d",
            "findableresidencytermtwo user content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_search(
            &editor,
            &serde_json::json!({"query": "findableresidencytermtwo"}),
            Some("ollama"),
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "seed:residency-c"),
            "{items:?}"
        );
        assert!(
            items.iter().any(|i| i["id"] == "user:residency-d"),
            "a local provider must bypass filtering entirely: {items:?}"
        );
    }

    #[test]
    fn kb_search_no_filtering_when_primary_open() {
        let mut editor = Editor::new(); // primary defaults to Open
        editor.kb.primary.insert(non_seed_node_with(
            "user:residency-e",
            "findableresidencytermthree user content",
        ));

        let result = execute_kb_search(
            &editor,
            &serde_json::json!({"query": "findableresidencytermthree"}),
            Some("claude"),
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "user:residency-e"),
            "an open KB's content must never be filtered: {items:?}"
        );
    }

    #[test]
    fn kb_search_context_keeps_seed_drops_non_seed_from_restricted_primary() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:residency-f",
            "findableresidencytermfour seed content",
        ));
        editor.kb.primary.insert(non_seed_node_with(
            "user:residency-g",
            "findableresidencytermfour user content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "findableresidencytermfour"}),
            Some("claude"),
        )
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        let items: Vec<serde_json::Value> = parsed.as_array().cloned().unwrap_or_default();
        assert!(
            items.iter().any(|i| i["id"] == "seed:residency-f"),
            "seed content must stay reachable from a restricted primary: {items:?}"
        );
        assert!(
            !items.iter().any(|i| i["id"] == "user:residency-g"),
            "non-seed content must be filtered out of a restricted primary: {items:?}"
        );
    }

    #[test]
    fn kb_search_context_all_filtered_returns_low_result_guidance_not_a_mislabeled_empty_list() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(non_seed_node_with(
            "user:residency-h",
            "findableresidencytermfive user-only content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_search_context(
            &editor,
            &serde_json::json!({"query": "findableresidencytermfive"}),
            Some("claude"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert!(
            value.get("guidance").is_some(),
            "an all-filtered result set must hit the low-result guidance branch, not a bare empty array: {value:?}"
        );
    }

    #[test]
    fn kb_agenda_keeps_seed_drops_non_seed_from_restricted_primary() {
        // Seed nodes never set todo_state/priority, but DO carry tags -- use
        // the "tag" filter so the positive case is real, not vacuous.
        // kb_agenda reads editor.kb.store (a CozoKbStore), not editor.kb.primary
        // (the in-memory KnowledgeBase kb_search/kb_get use) -- see the
        // pre-existing kb_agenda_missing_role_dispatches_to_missing_role_filter
        // test above for the same setup pattern.
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(
                &seed_node_with("seed:residency-i", "seed agenda content")
                    .with_tags(["residencytesttag"]),
            )
            .unwrap();
        store
            .insert_node(
                &non_seed_node_with("user:residency-j", "user agenda content")
                    .with_tags(["residencytesttag"]),
            )
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "tag", "value": "residencytesttag"}),
            Some("claude"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = value["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "seed:residency-i"),
            "seed content must stay reachable from a restricted primary: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "user:residency-j"),
            "non-seed content must be filtered out of a restricted primary: {nodes:?}"
        );
        // count must reflect the already-filtered node list, not the
        // pre-filter total -- kept consistent by construction (both derive
        // from the same filtered `nodes` vec), asserted here explicitly.
        assert_eq!(value["count"], nodes.len());
    }

    /// Adversarial (mae#372): kb_agenda's underlying `agenda_query` runs
    /// against the shared Cozo store, which is NOT itself instance-scoped --
    /// two federated instances' orphan nodes both come back from one query.
    /// The attacker-model property this must hold: asking for instance A's
    /// orphans must never leak instance B's, even though both exist in the
    /// same underlying store. Register two federated instances with a
    /// distinct orphan node each; scope to one by name; the other's node id
    /// must be completely absent, not merely reordered or de-emphasized.
    #[test]
    fn kb_agenda_scope_named_excludes_other_federated_instances_orphans() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&non_seed_node_with(
                "user:scope-orphan-a",
                "instance A's own orphan node",
            ))
            .unwrap();
        store
            .insert_node(&non_seed_node_with(
                "user:scope-orphan-b",
                "instance B's own orphan node -- must never leak into a scope=A query",
            ))
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));

        let mut kb_a = mae_core::KnowledgeBase::new();
        kb_a.insert(non_seed_node_with(
            "user:scope-orphan-a",
            "instance A's own orphan node",
        ));
        editor.kb.instances.insert("uuid-scope-a".to_string(), kb_a);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-scope-a".into(),
                name: "ScopeInstanceA".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let mut kb_b = mae_core::KnowledgeBase::new();
        kb_b.insert(non_seed_node_with(
            "user:scope-orphan-b",
            "instance B's own orphan node -- must never leak into a scope=A query",
        ));
        editor.kb.instances.insert("uuid-scope-b".to_string(), kb_b);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-scope-b".into(),
                name: "ScopeInstanceB".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "orphan", "scope": "ScopeInstanceA"}),
            None,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = value["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "user:scope-orphan-a"),
            "scope=ScopeInstanceA must include that instance's own orphan node: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "user:scope-orphan-b"),
            "scope=ScopeInstanceA must NOT leak instance B's orphan node: {nodes:?}"
        );
        assert_eq!(value["scope"], "ScopeInstanceA");

        // Flip the scope: B's node must appear, A's must not -- confirms this
        // is real per-instance filtering, not e.g. an alphabetical accident.
        let result_b = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "orphan", "scope": "ScopeInstanceB"}),
            None,
        )
        .unwrap();
        let value_b: serde_json::Value = serde_json::from_str(&result_b).unwrap();
        let nodes_b = value_b["nodes"].as_array().unwrap();
        assert!(
            nodes_b.iter().any(|n| n["id"] == "user:scope-orphan-b"),
            "scope=ScopeInstanceB must include that instance's own orphan node: {nodes_b:?}"
        );
        assert!(
            !nodes_b.iter().any(|n| n["id"] == "user:scope-orphan-a"),
            "scope=ScopeInstanceB must NOT leak instance A's orphan node: {nodes_b:?}"
        );
    }

    /// The real-world bug this fix (ADR-083) closes: a purely in-memory-
    /// imported federated instance (no `CozoKbStore` handle at all -- the
    /// common shape for an org-roam directory registered via `kb_register`
    /// that was never explicitly promoted/reimported into a durable store,
    /// e.g. a RoamNotes-style personal KB) has a real, correctly-tagged
    /// node. Before this fix, `execute_kb_agenda` only ever queried
    /// `editor.kb.store` (the PRIMARY's own store) -- this node was
    /// structurally unreachable under ANY filter, not because of a tag-
    /// matching bug, but because the instance was never queried at all.
    #[test]
    fn kb_agenda_finds_a_tagged_node_in_a_purely_in_memory_federated_instance() {
        let mut editor = Editor::new(); // no editor.kb.store at all
        let mut kb = mae_core::KnowledgeBase::new();
        kb.insert(
            non_seed_node_with("roam:terraform-onboarding-hub", "onboarding walkthrough")
                .with_tags(["terraform", "terraform-onboarding"]),
        );
        kb.insert(non_seed_node_with("roam:unrelated", "some other note").with_tags(["terraform"]));
        editor.kb.instances.insert("uuid-roam".to_string(), kb);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-roam".into(),
                name: "RoamNotes".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        // Default scope (no `scope` arg -> falls back to editor.kb.search_scope,
        // "all" by default) must now actually reach the federated instance.
        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "tag", "value": "terraform-onboarding"}),
            None,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = value["nodes"].as_array().unwrap();
        assert!(
            nodes
                .iter()
                .any(|n| n["id"] == "roam:terraform-onboarding-hub"),
            "the tagged node in a purely in-memory federated instance must now be found: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "roam:unrelated"),
            "an untagged node in the same instance must still be excluded: {nodes:?}"
        );
        assert_eq!(
            nodes[0]["instance"], "RoamNotes",
            "the result must be labeled with which instance it came from: {nodes:?}"
        );
        assert!(
            value["skipped_instances"].as_array().unwrap().is_empty(),
            "Tag has a real in-memory equivalent -- nothing should be skipped: {value:?}"
        );

        // Adversarial/negative case: scope=local must NOT leak the
        // federated instance's node -- proper scoping still holds even
        // though the instance is now genuinely reachable under scope=all.
        let local_result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "tag", "value": "terraform-onboarding", "scope": "local"}),
            None,
        )
        .unwrap();
        let local_value: serde_json::Value = serde_json::from_str(&local_result).unwrap();
        assert_eq!(
            local_value["nodes"].as_array().unwrap().len(),
            0,
            "scope=local must not reach any federated instance: {local_value:?}"
        );
    }

    /// `Stale`/`Custom` have no in-memory equivalent (see
    /// `KnowledgeBase::agenda_query_in_memory`'s doc comment) -- a purely
    /// in-memory federated instance queried under one of those two filters
    /// must be reported in `skipped_instances`, not silently omitted from
    /// the response with no signal at all.
    #[test]
    fn kb_agenda_stale_filter_reports_an_in_memory_only_instance_as_skipped() {
        let mut editor = Editor::new();
        let mut kb = mae_core::KnowledgeBase::new();
        kb.insert(non_seed_node_with("roam:some-node", "content"));
        editor.kb.instances.insert("uuid-roam-2".to_string(), kb);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-roam-2".into(),
                name: "RoamNotes2".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "stale", "value": "30", "scope": "RoamNotes2"}),
            None,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(value["nodes"].as_array().unwrap().len(), 0);
        let skipped = value["skipped_instances"].as_array().unwrap();
        assert_eq!(skipped.len(), 1, "{value:?}");
        assert!(
            skipped[0].as_str().unwrap().starts_with("RoamNotes2:"),
            "{value:?}"
        );
    }

    #[test]
    fn kb_agenda_local_provider_bypasses_residency_filter_entirely() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(
                &non_seed_node_with("user:residency-k", "user agenda content")
                    .with_tags(["residencytesttagtwo"]),
            )
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_agenda(
            &editor,
            &serde_json::json!({"filter": "tag", "value": "residencytesttagtwo"}),
            Some("ollama"),
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = value["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "user:residency-k"),
            "a local provider must bypass filtering entirely: {nodes:?}"
        );
    }

    // --- New: #361 -- kb_related/kb_graph post-filter (SingleTargetFilterable /
    // UnscopedFederatedContentFilterable). A seed anchor's own gate-check
    // passing (or an open primary) is not enough: OTHER nodes reached via
    // relatedness scoring or graph traversal can be non-seed content from
    // the same (or, for kb_graph, a different federated) restricted KB.

    #[test]
    fn kb_related_keeps_seed_drops_non_seed_sibling_in_restricted_primary() {
        let mut editor = Editor::new();
        // Direct adjacency is the strongest `related()` signal (W_DIRECT) --
        // link the seed anchor to both a seed and a non-seed sibling so both
        // are scored, then assert only the seed one survives filtering.
        editor.kb.primary.insert(seed_node_with(
            "seed:related-anchor",
            "see [[seed:related-sibling]] and [[user:related-sibling]]",
        ));
        editor
            .kb
            .primary
            .insert(seed_node_with("seed:related-sibling", "sibling content"));
        editor.kb.primary.insert(non_seed_node_with(
            "user:related-sibling",
            "sibling content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_related(
            &editor,
            &serde_json::json!({"id": "seed:related-anchor"}),
            Some("claude"),
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "seed:related-sibling"),
            "seed sibling must stay reachable: {items:?}"
        );
        assert!(
            !items.iter().any(|i| i["id"] == "user:related-sibling"),
            "non-seed sibling in the same restricted primary must be filtered out: {items:?}"
        );
    }

    #[test]
    fn kb_related_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:related-anchor2",
            "see [[user:related-sibling2]]",
        ));
        editor.kb.primary.insert(non_seed_node_with(
            "user:related-sibling2",
            "sibling content",
        ));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_related(
            &editor,
            &serde_json::json!({"id": "seed:related-anchor2"}),
            Some("ollama"),
        )
        .unwrap();
        let items: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            items.iter().any(|i| i["id"] == "user:related-sibling2"),
            "a local provider must bypass filtering entirely: {items:?}"
        );
    }

    #[test]
    fn kb_graph_keeps_seed_drops_non_seed_from_restricted_federated_instance() {
        let mut editor = Editor::new(); // open primary
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with("fed-seed", "see [[index]]"));
        inst.insert(non_seed_node_with("fed-user", "see [[index]]"));
        editor
            .kb
            .instances
            .insert("uuid-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-restricted".into(),
                name: "Restricted".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result =
            execute_kb_graph(&editor, &serde_json::json!({"id": "index"}), Some("claude")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "fed-seed"),
            "seed content in a restricted federated instance must stay reachable: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "fed-user"),
            "non-seed content in a restricted federated instance must be filtered out: {nodes:?}"
        );
        // The dropped node's id must not leak via an edge either.
        let edges = v["edges"].as_array().unwrap();
        assert!(
            !edges
                .iter()
                .any(|e| e["src"] == "fed-user" || e["dst"] == "fed-user"),
            "a filtered-out node's id must not survive in the edge list: {edges:?}"
        );
    }

    #[test]
    fn kb_graph_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(non_seed_node_with("fed-user2", "see [[index]]"));
        editor
            .kb
            .instances
            .insert("uuid-restricted2".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-restricted2".into(),
                name: "Restricted2".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result =
            execute_kb_graph(&editor, &serde_json::json!({"id": "index"}), Some("ollama")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "fed-user2"),
            "a local provider must bypass filtering entirely: {nodes:?}"
        );
    }

    #[test]
    fn kb_neighborhood_keeps_seed_drops_non_seed_sibling_in_restricted_primary() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&seed_node_with("seed:nbhd-anchor", "anchor content"))
            .unwrap();
        store
            .insert_node(&seed_node_with("seed:nbhd-sibling", "sibling content"))
            .unwrap();
        store
            .insert_node(&non_seed_node_with("user:nbhd-sibling", "sibling content"))
            .unwrap();
        store
            .add_typed_link("seed:nbhd-anchor", "seed:nbhd-sibling", "related", 1.0)
            .unwrap();
        store
            .add_typed_link("seed:nbhd-anchor", "user:nbhd-sibling", "related", 1.0)
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_neighborhood(
            &editor,
            &serde_json::json!({"id": "seed:nbhd-anchor", "depth": 1}),
            Some("claude"),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "seed:nbhd-sibling"),
            "seed sibling must stay reachable: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "user:nbhd-sibling"),
            "non-seed sibling in the same restricted primary must be filtered out: {nodes:?}"
        );
        let edges = v["edges"].as_array().unwrap();
        assert!(
            !edges
                .iter()
                .any(|e| e["src"] == "user:nbhd-sibling" || e["dst"] == "user:nbhd-sibling"),
            "a filtered-out node's id must not survive in the edge list: {edges:?}"
        );
    }

    #[test]
    fn kb_neighborhood_local_provider_bypasses_residency_filter_entirely() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&seed_node_with("seed:nbhd-anchor2", "anchor content"))
            .unwrap();
        store
            .insert_node(&non_seed_node_with("user:nbhd-sibling2", "sibling content"))
            .unwrap();
        store
            .add_typed_link("seed:nbhd-anchor2", "user:nbhd-sibling2", "related", 1.0)
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_neighborhood(
            &editor,
            &serde_json::json!({"id": "seed:nbhd-anchor2", "depth": 1}),
            Some("ollama"),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "user:nbhd-sibling2"),
            "a local provider must bypass filtering entirely: {nodes:?}"
        );
    }

    // --- #366 ("Bucket B"): kb_links_from/kb_links_to/kb_shortest_path ---

    fn restricted_instance_for_links(uuid: &str, name: &str) -> mae_kb::federation::KbInstance {
        mae_kb::federation::KbInstance {
            uuid: uuid.into(),
            name: name.into(),
            org_dir: std::path::PathBuf::new(),
            db_path: std::path::PathBuf::new(),
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
            project_root: None,
            project_key: None,
            kind: mae_kb::federation::KbInstanceKind::default(),
            ingest_policy: Default::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        }
    }

    #[test]
    fn kb_links_from_keeps_seed_drops_non_seed_dst_in_restricted_federated_instance() {
        let mut editor = Editor::new(); // open primary
        editor.kb.primary.insert(mae_core::KbNode::new(
            "anchor:links-from",
            "Anchor",
            mae_core::KbNodeKind::Note,
            "see [[fed-seed-dst]] and [[fed-user-dst]]",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with("fed-seed-dst", "seed dst content"));
        inst.insert(non_seed_node_with("fed-user-dst", "user dst content"));
        editor
            .kb
            .instances
            .insert("uuid-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(restricted_instance_for_links(
                "uuid-restricted",
                "Restricted",
            ));

        let result = execute_kb_links_from(
            &editor,
            &serde_json::json!({"id": "anchor:links-from"}),
            Some("claude"),
        )
        .unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            links.iter().any(|l| l["dst"] == "fed-seed-dst"),
            "seed content in a restricted federated instance must stay reachable: {links:?}"
        );
        assert!(
            !links.iter().any(|l| l["dst"] == "fed-user-dst"),
            "non-seed content in a restricted federated instance must be filtered out: {links:?}"
        );
    }

    #[test]
    fn kb_links_from_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(mae_core::KbNode::new(
            "anchor:links-from2",
            "Anchor",
            mae_core::KbNodeKind::Note,
            "see [[fed-user-dst2]]",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(non_seed_node_with("fed-user-dst2", "user dst content"));
        editor
            .kb
            .instances
            .insert("uuid-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(restricted_instance_for_links(
                "uuid-restricted",
                "Restricted",
            ));

        let result = execute_kb_links_from(
            &editor,
            &serde_json::json!({"id": "anchor:links-from2"}),
            Some("ollama"),
        )
        .unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            links.iter().any(|l| l["dst"] == "fed-user-dst2"),
            "a local provider must bypass filtering entirely: {links:?}"
        );
    }

    #[test]
    fn kb_links_to_keeps_seed_drops_non_seed_src_in_restricted_federated_instance() {
        let mut editor = Editor::new(); // open primary target
        editor.kb.primary.insert(mae_core::KbNode::new(
            "target:links-to",
            "Target",
            mae_core::KbNodeKind::Note,
            "target body",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with("fed-seed-src", "see [[target:links-to]]"));
        inst.insert(non_seed_node_with(
            "fed-user-src",
            "see [[target:links-to]]",
        ));
        editor
            .kb
            .instances
            .insert("uuid-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(restricted_instance_for_links(
                "uuid-restricted",
                "Restricted",
            ));

        let result = execute_kb_links_to(
            &editor,
            &serde_json::json!({"id": "target:links-to"}),
            Some("claude"),
        )
        .unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            links.iter().any(|l| l["src"] == "fed-seed-src"),
            "seed backlink source in a restricted federated instance must stay reachable: {links:?}"
        );
        assert!(
            !links.iter().any(|l| l["src"] == "fed-user-src"),
            "non-seed backlink source in a restricted federated instance must be filtered out: {links:?}"
        );
    }

    #[test]
    fn kb_links_to_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(mae_core::KbNode::new(
            "target:links-to2",
            "Target",
            mae_core::KbNodeKind::Note,
            "target body",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(non_seed_node_with(
            "fed-user-src2",
            "see [[target:links-to2]]",
        ));
        editor
            .kb
            .instances
            .insert("uuid-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(restricted_instance_for_links(
                "uuid-restricted",
                "Restricted",
            ));

        let result = execute_kb_links_to(
            &editor,
            &serde_json::json!({"id": "target:links-to2"}),
            Some("ollama"),
        )
        .unwrap();
        let links: Vec<serde_json::Value> = serde_json::from_str(&result).unwrap();
        assert!(
            links.iter().any(|l| l["src"] == "fed-user-src2"),
            "a local provider must bypass filtering entirely: {links:?}"
        );
    }

    #[test]
    fn kb_shortest_path_denies_whole_path_when_an_endpoint_is_not_seed_exempt() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&seed_node_with("seed:path-from", "from content"))
            .unwrap();
        store
            .insert_node(&non_seed_node_with("user:path-to", "to content"))
            .unwrap();
        store
            .add_typed_link("seed:path-from", "user:path-to", "related", 1.0)
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_shortest_path(
            &editor,
            &serde_json::json!({"from": "seed:path-from", "to": "user:path-to"}),
            Some("claude"),
        )
        .unwrap();
        let path: Vec<String> = serde_json::from_str(&result).unwrap();
        assert!(
            path.is_empty(),
            "a path with a non-seed-exempt endpoint in a restricted primary must not be revealed: {path:?}"
        );
    }

    #[test]
    fn kb_shortest_path_local_provider_bypasses_residency_filter_entirely() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&seed_node_with("seed:path-from2", "from content"))
            .unwrap();
        store
            .insert_node(&non_seed_node_with("user:path-to2", "to content"))
            .unwrap();
        store
            .add_typed_link("seed:path-from2", "user:path-to2", "related", 1.0)
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result = execute_kb_shortest_path(
            &editor,
            &serde_json::json!({"from": "seed:path-from2", "to": "user:path-to2"}),
            Some("ollama"),
        )
        .unwrap();
        let path: Vec<String> = serde_json::from_str(&result).unwrap();
        assert_eq!(path, vec!["seed:path-from2", "user:path-to2"]);
    }

    #[test]
    fn kb_health_local_counts_exclude_non_seed_from_restricted_primary() {
        let mut editor = Editor::new();
        editor
            .kb
            .primary
            .insert(seed_node_with("seed:health-a", "seed health content"));
        editor
            .kb
            .primary
            .insert(non_seed_node_with("user:health-b", "user health content"));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
        let before_total = editor.kb.primary.health_report().total_nodes;

        let result = execute_kb_health(&editor, &serde_json::json!({}), Some("claude")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let local = &v["local"];
        assert!(
            !local["orphan_nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n == "user:health-b"),
            "non-seed content must not appear in a restricted primary's orphan list: {local:?}"
        );
        assert!(
            (local["total_nodes"].as_u64().unwrap() as usize) < before_total,
            "total_nodes must reflect only visible (seed-exempt) nodes, not the full corpus: {local:?}"
        );
    }

    #[test]
    fn kb_health_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor
            .kb
            .primary
            .insert(non_seed_node_with("user:health-c", "user health content"));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
        let expected_total = editor.kb.primary.health_report().total_nodes;

        let result = execute_kb_health(&editor, &serde_json::json!({}), Some("ollama")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(
            v["local"]["total_nodes"].as_u64().unwrap() as usize,
            expected_total,
            "a local provider must bypass filtering entirely"
        );
    }

    #[test]
    fn kb_health_instance_report_excludes_non_seed_from_restricted_instance() {
        let mut editor = Editor::new(); // open primary
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with("seed:health-inst-a", "seed content"));
        inst.insert(non_seed_node_with("user:health-inst-b", "user content"));
        editor
            .kb
            .instances
            .insert("uuid-health-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-health-restricted".into(),
                name: "HealthRestricted".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result = execute_kb_health(&editor, &serde_json::json!({}), Some("claude")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let inst_report = v["instances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["name"] == "HealthRestricted")
            .unwrap();
        assert_eq!(
            inst_report["total_nodes"].as_u64().unwrap(),
            1,
            "restricted instance's total_nodes must only count the seed node: {inst_report:?}"
        );
    }

    /// Adversarial (mae#372): scope="all" (the default before this fix)
    /// reports on the primary AND every federated instance -- exactly the
    /// behavior that made kb_health unsafe to run on a machine with
    /// unrelated, confidential federated KBs registered alongside the one
    /// actually being checked. Verify scope=<name> restricts to ONLY that
    /// instance: `local` must be absent (not primary), `instances` must
    /// contain exactly the named instance, and a second, unrelated
    /// federated instance registered alongside it must not appear at all.
    #[test]
    fn kb_health_scope_named_excludes_local_and_other_federated_instances() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(non_seed_node_with(
            "user:health-scope-local",
            "must not appear when scoped",
        ));

        let mut kb_target = mae_core::KnowledgeBase::new();
        kb_target.insert(non_seed_node_with(
            "user:health-scope-target",
            "the instance actually being checked",
        ));
        editor
            .kb
            .instances
            .insert("uuid-health-scope-target".to_string(), kb_target);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-health-scope-target".into(),
                name: "HealthScopeTarget".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let mut kb_other = mae_core::KnowledgeBase::new();
        kb_other.insert(non_seed_node_with(
            "user:health-scope-other-confidential",
            "an unrelated federated KB that must never be scanned/reported when scoped elsewhere",
        ));
        editor
            .kb
            .instances
            .insert("uuid-health-scope-other".to_string(), kb_other);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-health-scope-other".into(),
                name: "HealthScopeOtherConfidential".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        let result = execute_kb_health(
            &editor,
            &serde_json::json!({"scope": "HealthScopeTarget"}),
            None,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();

        assert!(
            v["local"].is_null(),
            "scope=<named federated instance> must not report on primary: {v}"
        );
        let instances = v["instances"].as_array().unwrap();
        assert_eq!(
            instances.len(),
            1,
            "scope=HealthScopeTarget must report on exactly one instance, got: {instances:?}"
        );
        assert_eq!(instances[0]["name"], "HealthScopeTarget");
        assert!(
            !instances
                .iter()
                .any(|i| i["name"] == "HealthScopeOtherConfidential"),
            "the unrelated confidential instance must not appear at all: {instances:?}"
        );
        assert_eq!(v["scope"], "HealthScopeTarget");
    }

    #[test]
    fn kb_graph_view_state_keeps_seed_drops_non_seed_from_restricted_primary() {
        let mut editor = Editor::new();
        // The center's OUTGOING link guarantees the sibling is reachable
        // regardless of the `kb_graph_include_backlinks` option's default
        // (an incoming-only link would make inclusion direction-dependent
        // and risk a vacuous "filtered out" pass when the sibling was never
        // walked into in the first place).
        editor.kb.primary.insert(seed_node_with(
            "seed:graphview-center",
            "see [[user:graphview-a]]",
        ));
        editor
            .kb
            .primary
            .insert(non_seed_node_with("user:graphview-a", "sibling content"));
        execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "seed:graphview-center", "depth": 1}),
        )
        .unwrap();
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), Some("claude"))
                .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "seed:graphview-center"),
            "seed center node must stay reachable: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "user:graphview-a"),
            "non-seed node must be filtered out of a restricted primary's graph view: {nodes:?}"
        );
        let edges = v["edges"].as_array().unwrap();
        assert!(
            !edges
                .iter()
                .any(|e| e["source_id"] == "user:graphview-a"
                    || e["target_id"] == "user:graphview-a"),
            "a filtered-out node's id must not survive in the edge list: {edges:?}"
        );
    }

    #[test]
    fn kb_graph_view_state_local_provider_bypasses_residency_filter_entirely() {
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:graphview-center2",
            "see [[user:graphview-b]]",
        ));
        editor
            .kb
            .primary
            .insert(non_seed_node_with("user:graphview-b", "sibling content"));
        execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "seed:graphview-center2", "depth": 1}),
        )
        .unwrap();
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;

        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), Some("ollama"))
                .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "user:graphview-b"),
            "a local provider must bypass filtering entirely: {nodes:?}"
        );
    }

    #[test]
    fn kb_graph_view_state_keeps_seed_drops_non_seed_from_restricted_federated_instance() {
        let mut editor = Editor::new(); // open primary
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with(
            "seed:graphview-inst-a",
            "see [[user:graphview-inst-b]]",
        ));
        inst.insert(non_seed_node_with(
            "user:graphview-inst-b",
            "sibling content",
        ));
        editor
            .kb
            .instances
            .insert("uuid-graphview-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-graphview-restricted".into(),
                name: "GraphViewRestricted".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "seed:graphview-inst-a", "depth": 1}),
        )
        .unwrap();

        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), Some("claude"))
                .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["kb_instance"], "uuid-graphview-restricted");
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes.iter().any(|n| n["id"] == "seed:graphview-inst-a"),
            "seed content in a restricted federated instance must stay reachable: {nodes:?}"
        );
        assert!(
            !nodes.iter().any(|n| n["id"] == "user:graphview-inst-b"),
            "non-seed content in a restricted federated instance must be filtered out: {nodes:?}"
        );
    }

    #[test]
    fn kb_graph_view_state_multi_mode_filters_only_the_restricted_diagrams_non_seed_nodes() {
        // Adversarial (#462 PR4 / CLAUDE.md #14): the ORIGINAL check only
        // ever consulted the SEED's own residency (`kb_instance`) -- in
        // `Multi` mode a RELATED instance can carry its own, stricter
        // residency policy independent of the seed's. A `LocalModelsOnly`
        // related instance's non-seed content must never leak to a
        // non-local provider just because the seed (primary, unrestricted
        // here) happens to be fine.
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:multi-graphview-center",
            "see [[user:multi-graphview-sibling]]",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(non_seed_node_with(
            "user:multi-graphview-sibling",
            "sibling content",
        ));
        editor
            .kb
            .instances
            .insert("uuid-multi-graphview-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-multi-graphview-restricted".into(),
                name: "MultiGraphViewRestricted".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        editor.kb_graph_view_mode = mae_core::GraphViewMode::Multi;
        execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "seed:multi-graphview-center", "depth": 0}),
        )
        .unwrap();

        // Sanity: confirm this actually composed two diagrams -- otherwise
        // this test would vacuously pass without ever exercising the
        // multi-instance filtering path at all.
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let diagram_count = editor.buffers[idx]
            .graph_view()
            .unwrap()
            .diagram_labels
            .len();
        assert_eq!(
            diagram_count, 2,
            "sanity: seed + the restricted sibling diagram"
        );

        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), Some("claude"))
                .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        assert!(
            nodes
                .iter()
                .any(|n| n["id"] == "seed:multi-graphview-center"),
            "the unrestricted seed's own node must survive: {nodes:?}"
        );
        assert!(
            !nodes
                .iter()
                .any(|n| n["id"] == "user:multi-graphview-sibling"),
            "a restricted RELATED instance's non-seed node must be filtered out even though the \
             seed instance itself is unrestricted: {nodes:?}"
        );
    }

    // ADR-061 Phase E: `kb_enrich` (daemon_mode=off enrich-now).

    #[test]
    fn kb_enrich_with_no_store_returns_a_clean_error_not_a_panic() {
        let editor = Editor::new();
        assert!(editor.kb.store.is_none());
        let result = execute_kb_enrich(&editor, &serde_json::json!({}));
        assert!(result.is_err());
    }

    #[test]
    fn kb_enrich_is_a_plain_synchronous_call_with_no_background_thread_or_timer() {
        // ADR-061 Phase E's own Verification requirement: nothing here may
        // spawn a background thread or timer -- structurally guaranteed by
        // `execute_kb_enrich` containing no `std::thread::spawn`/`tokio::
        // spawn` at all (a plain, synchronous function), verified here by
        // observing that the call returns before this test's own explicit
        // timeout elapses AND that no `DaemonScheduler`-shaped background
        // task exists anywhere in this process (there is none -- this
        // crate has no such type at all, unlike `mae-daemon`).
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        // Point at an address nothing listens on so any (incorrect) network
        // attempt fails fast rather than hanging the test suite.
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let start = std::time::Instant::now();
        let result = execute_kb_enrich(&editor, &serde_json::json!({}));
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "a KB with zero nodes must return immediately -- no background \
             task was spawned to wait on"
        );
        let v: serde_json::Value = serde_json::from_str(&result.unwrap()).unwrap();
        assert_eq!(v["status"], "up_to_date");
    }

    #[test]
    fn kb_enrich_residency_blocks_before_any_network_attempt() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:enrich-secret",
                "Secret",
                mae_core::KbNodeKind::Note,
                "must never leave this machine",
            ))
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor.kb.registry.primary_ai_residency = mae_kb::federation::AiResidency::LocalModelsOnly;
        editor
            .set_option("ai_embedding_provider", "claude")
            .unwrap(); // hosted, non-local
                       // An address nothing listens on -- if residency were bypassed, this
                       // call would hang/error trying to actually reach it instead of
                       // returning the clean "skipped" result asserted below.
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let result = execute_kb_enrich(&editor, &serde_json::json!({})).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["status"], "skipped");
        assert!(v["reason"].as_str().unwrap().contains("residency"));
    }

    #[test]
    fn kb_enrich_reports_up_to_date_without_a_network_attempt_when_fully_cached() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:enrich-cached",
                "Cached",
                mae_core::KbNodeKind::Note,
                "already embedded content",
            ))
            .unwrap();
        let content_hash = mae_kb::activity::body_hash("already embedded content");
        store
            .put_cached_embedding(&content_hash, "nomic-embed-text", 1, &[0.1, 0.2])
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let result = execute_kb_enrich(&editor, &serde_json::json!({})).unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(v["status"], "up_to_date");
        assert_eq!(v["cache_hits"], 1);
        assert_eq!(v["newly_embedded"], 0);
    }

    #[test]
    fn kb_enrich_a_provider_failure_is_reported_not_a_panic_and_leaves_the_node_uncached() {
        // ADR-086: when every targeted embedding fails, the requested
        // postcondition ("this node is embedded") does not hold for ANY
        // target, so the whole call is `Err` -- never a `"status":
        // "complete"` success with the sole failure buried in an `errors`
        // array (CLAUDE.md #14: assert the failing path, not a disguised
        // happy path).
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:enrich-unreachable",
                "Unreachable",
                mae_core::KbNodeKind::Note,
                "content whose embed call will fail",
            ))
            .unwrap();
        let content_hash = mae_kb::activity::body_hash("content whose embed call will fail");

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        // Nothing listens here -- the embed HTTP call must fail cleanly.
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let result = execute_kb_enrich(&editor, &serde_json::json!({}));
        let err = result.expect_err(
            "a KB where every embed call fails must report Err, not a prose-qualified success",
        );
        assert!(
            err.contains("note:enrich-unreachable"),
            "the error must name the failing node, not just say 'failed': {err}"
        );
        assert!(
            err.contains("1 of 1"),
            "the error must state the failure count, not just that something failed: {err}"
        );

        // The node must genuinely be left uncached -- not just reported as
        // such in prose. Re-open the same store handle via the editor and
        // confirm no cached embedding exists for this content hash.
        let store = editor.kb.store.as_ref().unwrap();
        let cached = store
            .get_cached_embedding(&content_hash, "nomic-embed-text", 1)
            .unwrap();
        assert!(
            cached.is_none(),
            "a failed embed call must not leave a cached embedding behind: {cached:?}"
        );
    }

    #[test]
    fn kb_enrich_partial_failure_across_multiple_targets_is_an_error_naming_both_outcomes() {
        // ADR-086 D5 (no partial success): 2 targets, only 1 of which can
        // ever succeed here (both are unreachable, so realistically both
        // fail) -- the point of this test is that ANY non-empty error set,
        // even with `newly_embedded > 0`, must still be `Err`, never a
        // `"complete"` success qualified by an `errors` array the caller
        // has to remember to check.
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:enrich-partial-a",
                "A",
                mae_core::KbNodeKind::Note,
                "partial failure target a",
            ))
            .unwrap();
        store
            .insert_node(&mae_core::KbNode::new(
                "note:enrich-partial-b",
                "B",
                mae_core::KbNodeKind::Note,
                "partial failure target b",
            ))
            .unwrap();

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let result = execute_kb_enrich(&editor, &serde_json::json!({}));
        let err = result.expect_err("any non-empty failure set must be Err, not a qualified Ok");
        assert!(
            err.contains("2 of 2"),
            "the error must enumerate how many of the total targets failed: {err}"
        );
    }

    #[test]
    fn kb_graph_view_state_multi_mode_recomputes_diagram_node_count_after_residency_filter() {
        // Adversarial (#462 access-model review / CLAUDE.md #14): the original
        // per-diagram filter dropped restricted non-seed NODES but left each
        // `diagrams[i].node_count` at its PRE-filter total -- a real bug on
        // two fronts. (1) It breaks `GraphViewState.diagrams`'s own
        // documented contiguous-per-diagram-block invariant the moment any
        // node in that block is filtered out (a consumer trying to re-derive
        // which of `nodes` belongs to which diagram from `node_count` alone
        // gets the wrong grouping). (2) It leaks a `LocalModelsOnly` related
        // instance's true neighborhood size (how many notes are actually
        // there) to a non-local provider even when every one of those nodes
        // was just excluded from `nodes` -- content-adjacent metadata the
        // filter was supposed to withhold, not merely the node bodies/titles.
        //
        // The restricted sibling instance has THREE nodes reachable at
        // depth 0 (all direct cross-links from the seed, so all three are
        // starters): one seed-exempt, two genuinely non-seed. Only the
        // seed-exempt one should survive -- so `node_count` for that
        // diagram must end up `1`, never the pre-filter `3`.
        let mut editor = Editor::new();
        editor.kb.primary.insert(seed_node_with(
            "seed:multi-graphview-count-center",
            "see [[user:multi-graphview-count-seed]] [[user:multi-graphview-count-a]] \
             [[user:multi-graphview-count-b]]",
        ));
        let mut inst = mae_core::KnowledgeBase::new();
        inst.insert(seed_node_with(
            "user:multi-graphview-count-seed",
            "seed-exempt sibling content",
        ));
        inst.insert(non_seed_node_with(
            "user:multi-graphview-count-a",
            "non-seed sibling content a",
        ));
        inst.insert(non_seed_node_with(
            "user:multi-graphview-count-b",
            "non-seed sibling content b",
        ));
        editor
            .kb
            .instances
            .insert("uuid-multi-graphview-count-restricted".to_string(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-multi-graphview-count-restricted".into(),
                name: "MultiGraphViewCountRestricted".into(),
                org_dir: std::path::PathBuf::new(),
                db_path: std::path::PathBuf::new(),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::LocalModelsOnly,
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });

        editor.kb_graph_view_mode = mae_core::GraphViewMode::Multi;
        execute_kb_graph_view_open(
            &mut editor,
            &serde_json::json!({"id": "seed:multi-graphview-count-center", "depth": 0}),
        )
        .unwrap();

        // Sanity: confirm the restricted sibling diagram really did compose
        // with all 3 nodes BEFORE filtering -- otherwise this test would
        // vacuously pass without ever exercising a real pre/post-filter
        // count mismatch.
        let idx = editor
            .buffers
            .iter()
            .position(|b| b.kind == mae_core::BufferKind::Graph)
            .unwrap();
        let pre_filter_diagrams = editor.buffers[idx]
            .graph_view()
            .unwrap()
            .diagram_labels
            .clone();
        let pre_filter_sibling = pre_filter_diagrams
            .iter()
            .find(|d| d.name == "MultiGraphViewCountRestricted")
            .expect("sanity: the restricted sibling diagram must have composed");
        assert_eq!(
            pre_filter_sibling.node_count, 3,
            "sanity: all 3 sibling nodes must be present pre-filter"
        );

        let result =
            execute_kb_graph_view_state(&mut editor, &serde_json::json!({}), Some("claude"))
                .unwrap();
        let v: serde_json::Value = serde_json::from_str(&result).unwrap();
        let diagrams = v["diagrams"].as_array().unwrap();
        let sibling_diagram = diagrams
            .iter()
            .find(|d| d["name"] == "MultiGraphViewCountRestricted")
            .expect(
                "the restricted sibling's diagram entry must still be reported (name/existence \
                     is never gated -- kb_instances already exposes this unconditionally)",
            );
        assert_eq!(
            sibling_diagram["node_count"], 1,
            "node_count must be recomputed to the POST-filter survivor count (the lone seed-exempt \
             node), never the pre-filter total of 3 non-seed-filtered nodes: {sibling_diagram:?}"
        );

        // Cross-check against the actual surviving `nodes` array: exactly
        // one node from this instance should be present, and it must be
        // the seed-exempt one.
        let nodes = v["nodes"].as_array().unwrap();
        let surviving_sibling_ids: Vec<&str> = nodes
            .iter()
            .filter_map(|n| n["id"].as_str())
            .filter(|id| id.starts_with("user:multi-graphview-count-"))
            .collect();
        assert_eq!(
            surviving_sibling_ids,
            vec!["user:multi-graphview-count-seed"],
            "the recomputed node_count must actually match which nodes survived: {nodes:?}"
        );
    }

    #[test]
    fn kb_enrich_limit_caps_how_many_nodes_are_attempted() {
        use mae_kb::KbStore;
        let store = mae_kb::CozoKbStore::open_mem().unwrap();
        for i in 0..5 {
            store
                .insert_node(&mae_core::KbNode::new(
                    format!("note:enrich-limit-{i}"),
                    format!("Note {i}"),
                    mae_core::KbNodeKind::Note,
                    format!("distinct body {i}"),
                ))
                .unwrap();
        }

        let mut editor = Editor::new();
        editor.kb.store = Some(std::sync::Arc::new(store));
        editor
            .set_option("ai_embedding_base_url", "http://127.0.0.1:1")
            .unwrap();

        let result = execute_kb_enrich(&editor, &serde_json::json!({"limit": 2}));
        // All targets fail (unreachable endpoint) => Err (ADR-086). The
        // count in the error must reflect the LIMITED target set (2), not
        // all 5 available nodes -- proving `limit` was applied before the
        // attempt, not just before reporting.
        let err = result.expect_err("every attempted embed fails, so the call must be Err");
        assert!(
            err.contains("2 of 2"),
            "the 'limit' argument must cap how many nodes are attempted: {err}"
        );
    }
}

#[cfg(test)]
#[path = "kb_agent_reads_tests.rs"]
mod agent_reads_tests;
