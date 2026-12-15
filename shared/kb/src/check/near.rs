//! Link checks after a write (ADR-121 Amendment 4, E3): the links written in
//! the changed nodes and in the nodes linking to them (`over * inverse depth
//! 1`), checked against the whole KB.
//!
//! The scope is both directions of a change on purpose. A node's own edit
//! can break its own links; deleting or renaming it breaks the links written
//! in every node that pointed at it. Reading the in-memory mirror keeps this
//! cheap enough to run on every write: the changed nodes, their backlinks,
//! and one file read per node in scope.
//!
//! A link is read exactly as the body derivation reads it
//! ([`crate::org_ingest::edge_links`]). Its target is fine when the KB holds
//! that node, or exactly one node holds it as an anchor; otherwise it is
//! `dangling` (nothing holds it) or `ambiguous-target` (several do), the same
//! classes `mae check` reports.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::Serialize;

use crate::KnowledgeBase;

/// One broken link near a write.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct NearFinding {
    /// The node the link is written in.
    pub node_id: String,
    pub target: String,
    /// `dangling` or `ambiguous-target`.
    pub class: String,
    /// The node's file, when it has one, and the link's 1-based line in it.
    /// A node with no file (a native KB) reports no line.
    pub file: Option<PathBuf>,
    pub line: Option<usize>,
    /// The nodes holding an ambiguous target; empty for `dangling`.
    pub holders: Vec<String>,
}

impl NearFinding {
    /// What identifies the finding across runs: where it is written and what
    /// it names, not the line (an edit above it moves the line).
    pub fn identity(&self) -> (String, String, String) {
        (
            self.node_id.clone(),
            self.target.clone(),
            self.class.clone(),
        )
    }
}

/// The nodes a write to `changed` puts in scope: those that still exist, and
/// every node with a link to one of them (deleted ones included).
pub fn scope(kb: &KnowledgeBase, changed: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in changed {
        if kb.contains(id) {
            out.insert(id.clone());
        }
        out.extend(kb.links_to(id).into_iter().filter(|s| kb.contains(s)));
    }
    out
}

/// Every broken link written in a node of `scope`, sorted.
pub fn link_findings(kb: &KnowledgeBase, scope: &BTreeSet<String>) -> Vec<NearFinding> {
    let mut anchors: Option<BTreeMap<String, Vec<String>>> = None;
    let mut files: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for id in scope {
        let Some(node) = kb.get(id) else { continue };
        // The node's file when it can be read, so the finding names the line;
        // else its body (a native KB), where only the link itself is known.
        let file_text = node.source_file.as_ref().and_then(|p| {
            files
                .entry(p.clone())
                .or_insert_with(|| std::fs::read_to_string(p).ok())
                .clone()
                .map(|t| (p.clone(), t))
        });
        let links: Vec<(String, bool, Option<usize>)> = match &file_text {
            Some((_, text)) => crate::org_ingest::edge_links(text)
                .into_iter()
                .filter(|l| l.from.as_deref() == Some(id.as_str()))
                .map(|l| {
                    let line = text[..l.span.range().start].matches('\n').count() + 1;
                    (l.target.clone(), qualified(&l.attrs), Some(line))
                })
                .collect(),
            None => crate::org_ingest::edge_links(&node.body)
                .into_iter()
                .map(|l| (l.target.clone(), qualified(&l.attrs), None))
                .collect(),
        };
        for (target, is_qualified, line) in links {
            // A qualified link (`?kb=`) resolves in another KB (ADR-121 D10),
            // and a fragment-only link stays inside its own node.
            if target.is_empty() || is_qualified || kb.contains(&target) {
                continue;
            }
            let held = anchors.get_or_insert_with(|| anchor_map(kb));
            let holders = held.get(&target).cloned().unwrap_or_default();
            if holders.len() == 1 {
                continue;
            }
            out.insert(NearFinding {
                node_id: id.clone(),
                class: if holders.is_empty() {
                    "dangling"
                } else {
                    "ambiguous-target"
                }
                .to_string(),
                target,
                file: file_text.as_ref().map(|(p, _)| p.clone()),
                line,
                holders,
            });
        }
    }
    out.into_iter().collect()
}

fn qualified(attrs: &[(String, String)]) -> bool {
    attrs.iter().any(|(k, _)| k == "kb")
}

/// Each anchor in the KB and the nodes holding it.
fn anchor_map(kb: &KnowledgeBase) -> BTreeMap<String, Vec<String>> {
    let mut m: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, node) in kb.iter() {
        for a in crate::CozoKbStore::anchors_of(node) {
            m.entry(a).or_default().push(id.clone());
        }
    }
    for v in m.values_mut() {
        v.sort();
    }
    m
}

/// The findings in `after` that `before` did not have: what a write
/// introduced. Compared by [`NearFinding::identity`], so a line that moved
/// is not new.
pub fn introduced(before: &[NearFinding], after: &[NearFinding]) -> Vec<NearFinding> {
    let seen: BTreeSet<_> = before.iter().map(NearFinding::identity).collect();
    after
        .iter()
        .filter(|f| !seen.contains(&f.identity()))
        .cloned()
        .collect()
}

#[cfg(test)]
#[path = "near_tests.rs"]
mod tests;
