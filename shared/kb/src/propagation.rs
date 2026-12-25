//! ADR-127 M1: the reads a script needs to keep related notes true, with one
//! JSON shape each, shared by the MCP tools (`kb_impact`, `kb_claim_hash`,
//! `kb_suggestions`) and the Scheme primitives (`kb-impact`, `kb-claim-hash`,
//! `kb-suggestions`), which convert the same payload (principle #3: one data
//! model, two surfaces).
//!
//! - **impact**: who rests on this node, the bounded reverse closure over
//!   named relations ([`crate::traverse::impact_kb_store`]);
//! - **claim hash**: what a dependent compares against ([`crate::claim`]);
//! - **suggestions**: what is marked, the suggestion queue as stored.
//!
//! All three are reads. Nothing here writes a node, a stamp or a suggestion
//! (that is M2).

use serde_json::{json, Value};

use crate::traverse::{impact_kb_store, Limits, PathSpec, TypedEdge, Walk};
use crate::KbStore;

/// The most rows `kb_suggestions` returns in one call, and its default. A
/// queue can hold a row per node per rule; a surface that returned all of
/// them would put an unbounded answer into an agent's context. The total is
/// always reported, and `truncated` says when rows were left out.
pub const MAX_SUGGESTIONS: usize = 1_000;
pub const DEFAULT_SUGGESTIONS: usize = 100;

/// Create the file `--dump-inputs` of the `propagation_m1` example writes.
/// It holds notes' titles and text, so it is a NEW file (never one that
/// exists: a symlink or hard link to a note would be truncated through) and
/// not inside `notes`, the directory the example reads, by any spelling.
pub fn create_dump_file(
    notes: &std::path::Path,
    out: &std::path::Path,
) -> std::io::Result<std::fs::File> {
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    if parent.canonicalize()?.starts_with(notes.canonicalize()?) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the output is inside the notes directory",
        ));
    }
    std::fs::File::create_new(out)
}

/// An impact query, parsed and bounded.
#[derive(Debug, Clone)]
pub struct ImpactQuery {
    pub id: String,
    pub spec: PathSpec,
    pub spec_text: String,
    pub limits: Limits,
}

impl ImpactQuery {
    /// Parse `spec` (ADR-121 D6.1: `over REL {, REL} [inverse] [depth N]`)
    /// and bound the walk: `max_nodes` is clamped to `1..=` the default
    /// budget, never raised above it.
    pub fn new(id: &str, spec: &str, max_nodes: Option<usize>) -> Result<Self, String> {
        let parsed = PathSpec::parse(spec).map_err(|e| {
            format!(
                "path spec {spec:?}: {} (bytes {}..{})",
                e.message, e.start, e.end
            )
        })?;
        let mut limits = Limits::default();
        if let Some(n) = max_nodes {
            limits.max_nodes = n.clamp(1, limits.max_nodes);
        }
        Ok(ImpactQuery {
            id: id.to_string(),
            spec: parsed,
            spec_text: spec.to_string(),
            limits,
        })
    }

    /// Walk it over `store`. A missing node is an error, never an empty
    /// impact (ADR-086: an empty answer must mean "nothing rests on it").
    pub fn run(&self, store: &dyn KbStore) -> Result<Walk, String> {
        if store
            .get_node_light(&self.id)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err(format!("No KB node '{}'", self.id));
        }
        impact_kb_store(store, &self.spec, &self.id, self.limits).map_err(|e| e.to_string())
    }

    /// The payload: the query, then what the walk found.
    /// `links_kept_as_written` names those of the anchor and the reached
    /// nodes whose stored links are as written (ADR-127 D1a). `w` is what may
    /// be shown: withhold ([`retain_nodes`]) before calling this.
    pub fn to_json(&self, store: &dyn KbStore, w: &Walk) -> Result<Value, String> {
        let edge =
            |e: &TypedEdge| json!({"src": e.src, "dst": e.dst, "rel": e.rel, "origin": e.origin});
        let kept = kept_rows(
            store,
            std::iter::once(self.id.as_str()).chain(w.reached.iter().map(|(id, _)| id.as_str())),
        )?;
        Ok(json!({
            "links_kept_as_written": kept,
            "id": self.id,
            "spec": self.spec_text,
            "relations": self.spec.rels,
            "depth": self.spec.depth,
            "max_nodes": self.limits.max_nodes,
            "max_paths": self.limits.max_paths,
            "reached": w.reached.iter().map(|(id, hops)| json!({"id": id, "hops": hops})).collect::<Vec<_>>(),
            "paths": w.paths.iter().map(|p| p.iter().map(edge).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "cycles": w.cycles,
            "truncated": w.truncated,
        }))
    }
}

/// Keep only what `keep` admits: reached nodes, paths every node of which it
/// admits, and cycle members. How a surface withholds nodes it may not show
/// (ADR-048 residency) without leaving a path that names them. Returns how
/// many reached nodes were withheld.
pub fn retain_nodes(w: &mut Walk, keep: impl Fn(&str) -> bool) -> usize {
    let before = w.reached.len();
    w.reached.retain(|(id, _)| keep(id));
    w.paths
        .retain(|p| p.iter().all(|e| keep(&e.src) && keep(&e.dst)));
    for c in &mut w.cycles {
        c.retain(|id| keep(id));
    }
    w.cycles.retain(|c| !c.is_empty());
    before - w.reached.len()
}

/// The fields of `node` that its two hashes were computed over, as the
/// `input` object of
/// `docs/verification/fixtures/claim-hash/vectors.json`, so that an
/// implementation outside MAE can hash exactly the same inputs. `claim` is
/// [`crate::claim::claim_hash_in`]'s answer for the same node. It carries the
/// node's title and text.
pub fn claim_input_json(node: &crate::Node, claim: &crate::claim::Claim) -> Value {
    let properties: serde_json::Map<String, Value> = node
        .properties
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    json!({
        "title": node.title,
        "todo_state": node.todo_state,
        "tags": node.tags,
        "properties": properties,
        "claim_keys": claim.claim_keys,
        "state_key": claim.state_key,
        "body": node.body,
        "continuation": node.continuation_text(),
    })
}

/// The `kb_claim_hash` payload: both hashes (ADR-127 D1) and what they
/// were computed over.
pub fn claim_json(c: &crate::claim::Claim) -> Value {
    json!({
        "id": c.id,
        "claim_hash": c.hash,
        "scheme": crate::claim::CLAIM_SCHEME,
        "state_hash": c.state_hash,
        "state_scheme": crate::claim::STATE_SCHEME,
        "kind": c.kind,
        "claim_keys": c.claim_keys,
        "state_key": c.state_key,
    })
}

/// The texts of `node` whose links are stored as written because the whole
/// rewrite was refused (ADR-127 D1a): `(text, reason)`, `text` being `body`
/// or `continuation`, `reason` the check that failed
/// ([`crate::org_ingest::store_form_refusal`]).
pub fn links_kept_as_written(node: &crate::Node) -> Vec<(&'static str, &'static str)> {
    [
        ("body", node.body.as_str()),
        ("continuation", node.continuation_text()),
    ]
    .into_iter()
    .filter_map(|(name, text)| {
        crate::org_ingest::store_form_refusal(text).map(|reason| (name, reason))
    })
    .collect()
}

/// The `links_kept_as_written` rows of a report over `ids`: one
/// `{id, text, reason}` for each refused text of each node
/// ([`links_kept_as_written`]).
fn kept_rows<'a>(
    store: &dyn KbStore,
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<Value>, String> {
    let ids: std::collections::BTreeSet<&str> = ids.into_iter().collect();
    let mut out = Vec::new();
    for id in ids {
        let Some(node) = store.get_node(id).map_err(|e| e.to_string())? else {
            continue;
        };
        out.extend(
            links_kept_as_written(&node)
                .into_iter()
                .map(|(text, reason)| json!({"id": id, "text": text, "reason": reason})),
        );
    }
    Ok(out)
}

/// The `kb_suggestions` payload: rows by `status` (default `pending`) and
/// optionally `category`, at most `limit` (default [`DEFAULT_SUGGESTIONS`],
/// clamped to [`MAX_SUGGESTIONS`]), with the total and whether rows were left
/// out. `keep` withholds rows by node id (residency); withheld rows are
/// counted, never silently dropped.
pub fn suggestions_json(
    store: &dyn KbStore,
    category: Option<&str>,
    status: Option<&str>,
    limit: Option<usize>,
    keep: impl Fn(&str) -> bool,
) -> Result<Value, String> {
    let rows = store
        .list_suggestions(category, status)
        .map_err(|e| e.to_string())?;
    let limit = limit
        .unwrap_or(DEFAULT_SUGGESTIONS)
        .clamp(1, MAX_SUGGESTIONS);
    let total = rows.len();
    let (shown, withheld): (Vec<_>, Vec<_>) = rows.iter().partition(|s| keep(&s.node_id));
    let items: Vec<Value> = shown.iter().take(limit).map(|s| s.to_json()).collect();
    let kept = kept_rows(store, shown.iter().take(limit).map(|s| s.node_id.as_str()))?;
    Ok(json!({
        "status": status.unwrap_or(crate::hygiene::STATUS_PENDING),
        "category": category,
        "total": total,
        "withheld": withheld.len(),
        "truncated": shown.len() > limit,
        "suggestions": items,
        "links_kept_as_written": kept,
    }))
}

#[cfg(test)]
#[path = "propagation_tests.rs"]
mod tests;
