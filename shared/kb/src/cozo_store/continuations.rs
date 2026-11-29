//! Each node's continuation (`Node::continuation`, mae-org's): stored in its
//! own relation, `node_continuations`, read back with the node row.
//!
//! A sibling of `nodes` rather than a column, as `prop_links` is of `links`:
//! an older binary never reads or writes it, so a rollback leaves its rows
//! unread and its `nodes` untouched. Written in the node write's transaction
//! (`write_node_atomically`), removed with the node (`delete_node`).

use super::util::{btree_params, cozo_err, dv_str};
use super::*;
use std::collections::HashMap;

impl CozoKbStore {
    /// The continuation of node `id`: `Some("")` when it has none (known).
    pub(super) fn continuation_of(&self, id: &str) -> Result<Option<String>, KbStoreError> {
        let rows = self
            .run_immut_params(
                "?[text] := *node_continuations{id: $id, text}",
                btree_params([("id", dv_str(id))]),
            )
            .map_err(cozo_err)?
            .rows;
        Ok(Some(
            rows.first()
                .and_then(|r| r.first())
                .and_then(|v| v.get_str())
                .unwrap_or("")
                .to_string(),
        ))
    }

    /// Set each node's continuation from the relation, in one query.
    pub(super) fn load_continuations_into(&self, nodes: &mut [Node]) -> Result<(), KbStoreError> {
        let rows = self
            .run_immut("?[id, text] := *node_continuations{id, text}")
            .map_err(cozo_err)?
            .rows;
        let mut by_id: HashMap<String, String> = rows
            .into_iter()
            .filter_map(|r| {
                Some((
                    r.first()?.get_str()?.to_string(),
                    r.get(1)?.get_str()?.to_string(),
                ))
            })
            .collect();
        for node in nodes {
            node.continuation = Some(by_id.remove(&node.id).unwrap_or_default());
        }
        Ok(())
    }
}

/// The change summary history records for a node whose continuation was
/// folded into its body.
pub const CONTINUATION_FOLD_SUMMARY: &str =
    "continuation folded into the body (store became the truth)";

/// What [`CozoKbStore::fold_continuations`] did. Counts only.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FoldReport {
    /// Nodes whose continuation is now part of their body.
    pub folded: usize,
    /// CRDT-backed nodes left with their continuation (never edited by a
    /// store pass; see `drawer_pass`).
    pub crdt_skipped: usize,
}

impl CozoKbStore {
    /// Fold each node's continuation into its body, for the moment the store
    /// becomes the truth (detach, ADR-110): while a file is the truth the
    /// continuation is read-only, because no node's write may reach it; once
    /// the store is the truth, the node is the only place it lives, so it
    /// must become editable. Appended after the body, which is where it sits
    /// in the node's text once the nested nodes are their own nodes.
    pub fn fold_continuations(&self) -> Result<FoldReport, KbStoreError> {
        let mut report = FoldReport::default();
        let ids: Vec<String> = self
            .run_immut("?[id] := *node_continuations{id}")
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|r| r.first()?.get_str().map(str::to_string))
            .collect();
        for id in ids {
            let Some(mut node) = self.get_node(&id)? else {
                continue;
            };
            let cont = node.continuation_text().to_string();
            if cont.is_empty() {
                continue;
            }
            if node.crdt_doc.is_some() {
                report.crdt_skipped += 1;
                continue;
            }
            if !node.body.is_empty() && !node.body.ends_with('\n') {
                node.body.push('\n');
            }
            node.body.push_str(&cont);
            node.continuation = Some(String::new());
            self.insert_node_with_history(&node, CONTINUATION_FOLD_SUMMARY)?;
            report.folded += 1;
        }
        Ok(report)
    }
}
