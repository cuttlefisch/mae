//! The ADR KB's build and its content digest (ADR-059, amended by its Amendment 1).
//!
//! The store's bytes are not reproducible, and are not made to be. Measured
//! 2026-12-15: two builds from the same ADRs differed in 1,107 of 91,265 rows.
//! The causes are a property map serialised in hash order, a random UUID per
//! node, and the build time stamped on every node. Even without those, a
//! SQLite or Cozo upgrade would change the file's layout. So what is pinned is
//! the store's **content**: each node's canonical record, hashed. A build from
//! the same ADRs gives the same digest anywhere, and an ADR edited without a
//! rebuild shows as that ADR's line changing.
//!
//! The canonical record is what a reader of the KB gets from a node: its id,
//! title, kind, body, tags, state, aliases, properties (sorted), attachments
//! and links (sorted). It leaves out what records the build rather than the
//! ADRs: timestamps, the CRDT document, the source file and the version
//! counter.

use crate::adr_kb::generate_corpus_nodes;
use crate::adr_parse::{body_after_header, discover_adr_corpus, validate_corpus};
use crate::kb_build;
use crate::store::Link;
use crate::{CozoKbStore, KbStore, Node, NodeSource};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// The digest's format, first line of the manifest. A change to what the
/// canonical record holds is a new version.
pub const MANIFEST_HEADER: &str =
    "# mae-adr content digest v1: sha256 of each node's canonical record";

/// The committed manifest, relative to the repository root.
pub const DIGEST_FILE: &str = "assets/mae-adr.digest";

/// What to tell someone whose ADRs and committed digest disagree: which
/// ADRs, and the one command that fixes it.
pub fn stale_report(diff: &[String]) -> String {
    let mut out = format!("{DIGEST_FILE} does not match the ADRs in docs/adr:\n");
    for line in diff {
        out.push_str(&format!("  {line}\n"));
    }
    out.push_str(&format!("Run `make adr-kb` and commit {DIGEST_FILE}.\n"));
    out
}

/// Builds the ADR KB from the ADRs in `adr_dir` into a fresh store at
/// `output`, which is removed and recreated.
pub fn build_store(adr_dir: &Path, output: &Path) -> Result<CozoKbStore, String> {
    let corpus = discover_adr_corpus(adr_dir).map_err(|e| format!("parsing the ADRs: {e}"))?;
    validate_corpus(&corpus).map_err(|e| {
        format!("the ADRs fail validation (a dangling reference or an Extends cycle): {e}")
    })?;
    let bodies_by_number = bodies(adr_dir)?;
    let bodies: Vec<(u32, String)> = corpus
        .iter()
        .map(|m| {
            let body = bodies_by_number.get(&m.number).cloned().unwrap_or_default();
            (m.number, body)
        })
        .collect();
    let nodes = generate_corpus_nodes(&corpus, &bodies);
    let store = kb_build::open_fresh_store(output, kb_build::RELEASE_ASSET_ENGINE)
        .map_err(|e| format!("opening {}: {e:?}", output.display()))?;
    // Through `KbStore::insert_node` (the CRDT-safe write path), stamped
    // Seed: that stamp is what makes the nodes read-only once installed. A
    // local insert loop once left `source == None`, so an edit to an installed
    // ADR node succeeded and was then destroyed by the next `make adr-kb`.
    let inserted = kb_build::insert_nodes(&store, &nodes, NodeSource::Seed);
    if inserted == 0 || inserted != nodes.len() {
        return Err(format!("inserted {inserted} of {} ADR nodes", nodes.len()));
    }
    store
        .seed_views()
        .map_err(|e| format!("seeding views: {e}"))?;
    Ok(store)
}

/// Each ADR's body prose, by number, read once from the directory. The
/// file names do not always match the slug the parser derives, so the
/// number comes from each file's first line.
fn bodies(adr_dir: &Path) -> Result<HashMap<u32, String>, String> {
    let mut out = HashMap::new();
    let entries = std::fs::read_dir(adr_dir).map_err(|e| format!("{}: {e}", adr_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let number = content
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("# ADR-"))
            .and_then(|rest| rest.split(':').next())
            .and_then(|n| n.trim().parse::<u32>().ok());
        if let Some(n) = number {
            out.insert(n, body_after_header(&content).to_string());
        }
    }
    Ok(out)
}

/// A node's canonical record: what a reader gets from it, in a fixed order.
pub fn canonical_record(node: &Node, links: &[Link]) -> Value {
    let properties: BTreeMap<&String, &String> = node.properties.iter().collect();
    let mut links: Vec<Value> = links
        .iter()
        .map(|l| {
            json!({
                "src": l.src,
                "dst": l.dst,
                "rel_type": l.rel_type,
                "display": l.display,
                "weight": l.weight,
                "confidence": l.confidence,
            })
        })
        .collect();
    links.sort_by_key(|l| l.to_string());
    json!({
        "id": node.id,
        "title": node.title,
        "kind": node.kind,
        "kind_written": node.kind_written,
        "body": node.body,
        "tags": node.tags,
        "todo_state": node.todo_state,
        "priority": node.priority,
        "source": node.source,
        "aliases": node.aliases,
        "properties": properties,
        "continuation": node.continuation,
        "attachments": node.attachments,
        "links": links,
    })
}

/// The manifest: [`MANIFEST_HEADER`], then `<sha256>  <node id>` for every
/// node, sorted by id.
pub fn content_manifest(store: &impl KbStore) -> Result<String, String> {
    let mut nodes = store
        .load_all()
        .map_err(|e| format!("reading nodes: {e}"))?;
    // `load_all` degrades to an empty list on a malformed store; a digest of
    // nothing would read as "every ADR removed", so refuse it here instead.
    if nodes.is_empty() {
        return Err("the store holds no nodes".into());
    }
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    let mut out = format!("{MANIFEST_HEADER}\n");
    for node in &nodes {
        let links = store
            .links_from(&node.id)
            .map_err(|e| format!("reading the links of {}: {e}", node.id))?;
        let record = canonical_record(node, &links).to_string();
        let hash = hex::encode(Sha256::digest(record.as_bytes()));
        out.push_str(&format!("{hash}  {}\n", node.id));
    }
    Ok(out)
}

/// Where two manifests disagree, as lines naming each node: `changed`,
/// `added` (in `fresh` only) or `removed` (in `committed` only). Empty when
/// they agree.
pub fn manifest_diff(committed: &str, fresh: &str) -> Vec<String> {
    let parse = |m: &str| -> BTreeMap<String, String> {
        m.lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| l.split_once("  "))
            .map(|(h, id)| (id.to_string(), h.to_string()))
            .collect()
    };
    let (a, b) = (parse(committed), parse(fresh));
    let ids: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let mut out: Vec<String> = ids
        .into_iter()
        .filter_map(|id| match (a.get(id), b.get(id)) {
            (Some(x), Some(y)) if x != y => Some(format!("changed: {id}")),
            (None, Some(_)) => Some(format!("added: {id}")),
            (Some(_), None) => Some(format!("removed: {id}")),
            _ => None,
        })
        .collect();
    let header = |m: &str| m.lines().next().unwrap_or("").to_string();
    if header(committed) != header(fresh) {
        out.insert(0, "the digest's format changed".to_string());
    }
    out
}

#[cfg(test)]
#[path = "adr_digest_tests.rs"]
mod tests;
