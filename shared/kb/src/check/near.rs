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

/// The nodes a write to `changed` puts in scope: those that still exist,
/// and every node with a link to one of them or to an anchor one of them
/// holds (an anchor resolves to its holder, so a change to the holder can
/// break or resolve it). Deleted ones' linkers are found by id only: a
/// deleted node's anchors are no longer known.
pub fn scope(kb: &KnowledgeBase, changed: &[String]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in changed {
        let mut names = vec![id.clone()];
        if let Some(node) = kb.get(id) {
            out.insert(id.clone());
            names.extend(crate::CozoKbStore::anchors_of(node));
        }
        for name in &names {
            out.extend(kb.links_to(name).into_iter().filter(|s| kb.contains(s)));
        }
    }
    out
}

/// Every broken link written in a node of `scope`, sorted.
///
/// The links are read from the node as the KB holds it now (its body), which
/// is what every write changes. The node's file, when it has one, is read
/// only to place a finding's line, and only for a node with a finding: a
/// file can lag the store (an archive, a write not yet flushed), so it never
/// decides what is broken.
pub fn link_findings(kb: &KnowledgeBase, scope: &BTreeSet<String>) -> Vec<NearFinding> {
    let mut holders_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for id in scope {
        let Some(node) = kb.get(id) else { continue };
        let mut broken: Vec<(String, Vec<String>)> = Vec::new();
        // The body and the continuation (the text after the node's subtree in
        // its file): both are the node's, as its edges are (`Node::edges`).
        let links = crate::org_ingest::edge_links(&node.body)
            .into_iter()
            .chain(crate::org_ingest::edge_links(node.continuation_text()));
        for l in links {
            // A qualified link (`?kb=`) resolves in another KB (ADR-121 D10),
            // and a fragment-only link stays inside its own node.
            if l.target.is_empty() || qualified(&l.attrs) || kb.contains(&l.target) {
                continue;
            }
            let holders = holders_of
                .entry(l.target.clone())
                .or_insert_with(|| anchor_holders(kb, &l.target))
                .clone();
            if holders.len() != 1 {
                broken.push((l.target.clone(), holders));
            }
        }
        if broken.is_empty() {
            continue;
        }
        let lines = node
            .source_file
            .as_ref()
            .and_then(|p| Some((p.clone(), std::fs::read_to_string(p).ok()?)))
            .map(|(p, text)| (p, link_lines(&text, id)));
        for (target, holders) in broken {
            let line = lines.as_ref().and_then(|(_, l)| l.get(&target).copied());
            out.insert(NearFinding {
                node_id: id.clone(),
                class: if holders.is_empty() {
                    "dangling"
                } else {
                    "ambiguous-target"
                }
                .to_string(),
                target,
                file: line.and(lines.as_ref().map(|(p, _)| p.clone())),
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

/// Each target `id` links to in its file `text`, and the 1-based line of
/// its first such link.
fn link_lines(text: &str, id: &str) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for l in crate::org_ingest::edge_links(text) {
        if l.from.as_deref() == Some(id) {
            let line = text[..l.span.range().start].matches('\n').count() + 1;
            m.entry(l.target.clone()).or_insert(line);
        }
    }
    m
}

/// The nodes holding `target` as an anchor, sorted. An anchor is an `:ID:`
/// value written in its holder's text, so only nodes whose text contains it
/// are parsed: a byte scan of the KB, not a parse of every node.
fn anchor_holders(kb: &KnowledgeBase, target: &str) -> Vec<String> {
    let mut v: Vec<String> = kb
        .iter()
        .filter(|(_, n)| n.body.contains(target) || n.continuation_text().contains(target))
        .filter(|(_, n)| {
            crate::CozoKbStore::anchors_of(n)
                .iter()
                .any(|a| a == target)
        })
        .map(|(id, _)| id.clone())
        .collect();
    v.sort();
    v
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
