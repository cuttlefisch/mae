//! Bodies that hold their own drawer, repaired in the store (#1075).
//!
//! [`crate::drawer_repair::plan`] decides each node; this pass applies the
//! plans. It runs inside open, in the version-gated pass, after the typed-link
//! repair and before the edge re-derivation (`ensure_derivation_current`), so
//! the re-derivation sees the repaired bodies. The same lock, ordering and
//! re-read-before-write rules as `typed_repair` hold (see its module doc),
//! with the same residual window: an ordinary write by another process that
//! lands between a node's re-read and its write is replaced by the repaired
//! version of the body read just before it.
//!
//! @ai-caution: [kb-truth] Which nodes it may touch:
//! - **A node whose recorded source file exists is left alone.** That file is
//!   the truth (an attached KB, or a migrating one whose archive is still
//!   read): the next full reimport re-derives the node from it, and a store
//!   copy repaired here would only be rewritten again. A native KB keeps its
//!   `source_files` rows after the cutover, so the rule is the file's
//!   existence, never the row: measured on real stores, every repairable
//!   native node still had one. Detach (the store becomes the truth while the
//!   archive is still on disk) runs it with `files_are_truth = false`.
//!   A relative recorded path counts as existing: it would resolve against
//!   the cwd, which differs between the editor and the daemon, so the two
//!   could disagree about the same node.
//! - **A CRDT-backed node is never edited** (`typed_repair`'s reasons: every
//!   peer would insert the same text under its own client id, and the op would
//!   be unsigned). Counted.
//! - **A seed node is never edited** (ADR-104: regenerated, not edited).
//! - A refused plan leaves the node exactly as it is. Counted by reason.
//!
//! Each node goes through `insert_node_with_history`, so the version replaced
//! is in the node's history. A store file gets a backup before the first
//! change. The pass is idempotent: a repaired body plans clean.

use super::*;
use crate::drawer_repair::{plan, Plan, Refusal};
use std::collections::BTreeMap;

/// The change summary history records for a repaired node.
pub const DRAWER_REPAIR_SUMMARY: &str = "own drawer removed from the body (#1075)";

/// The infix of the backup a store gets before its first repair.
const BACKUP_INFIX: &str = ".pre-drawer-repair.bak-";

/// What [`CozoKbStore::repair_own_drawers`] did. Counts only.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DrawerRepairReport {
    /// Nodes whose body was repaired.
    pub repaired: usize,
    /// Of those, nodes whose kind was restored from their drawer.
    pub kinds_restored: usize,
    /// Refused plans, by reason (the node is unchanged).
    pub refused: BTreeMap<String, usize>,
    /// Nodes left alone because their source file exists.
    pub file_backed: usize,
    /// CRDT-backed nodes the plan would have changed, left alone.
    pub crdt_skipped: usize,
    /// The copy taken before the first change, when one was taken.
    pub backup: Option<PathBuf>,
}

impl DrawerRepairReport {
    pub fn is_noop(&self) -> bool {
        self.repaired == 0
    }
}

fn refusal_key(r: &Refusal) -> String {
    match r {
        Refusal::PropertyNotInFields(_) => "property-not-in-fields".into(),
        Refusal::KeywordWithoutField(k) => format!("keyword-without-field:{k}"),
        other => format!("{other:?}"),
    }
}

impl CozoKbStore {
    /// Repair every node whose body holds its own drawer (see the module doc).
    /// `files_are_truth`: leave alone a node whose recorded source file
    /// exists. The open-time pass passes `true`; detach, the moment the store
    /// becomes the truth while its archive is still on disk, passes `false`.
    pub fn repair_own_drawers(
        &self,
        files_are_truth: bool,
    ) -> Result<DrawerRepairReport, KbStoreError> {
        let mut report = DrawerRepairReport::default();
        let files = self.source_file_by_node_id()?;
        let mut todo = Vec::new();
        for id in self.list_ids(None)? {
            let Some(node) = self.get_node(&id)? else {
                continue;
            };
            if node.source == Some(crate::NodeSource::Seed) {
                continue;
            }
            match plan(&node) {
                Plan::Clean => {}
                Plan::Refuse(r) => *report.refused.entry(refusal_key(&r)).or_default() += 1,
                Plan::Repair { .. }
                    if files_are_truth
                        && files
                            .get(&id)
                            .is_some_and(|p| p.is_relative() || p.exists()) =>
                {
                    report.file_backed += 1
                }
                Plan::Repair { .. } if node.crdt_doc.is_some() => report.crdt_skipped += 1,
                Plan::Repair { .. } => todo.push(id),
            }
        }
        if todo.is_empty() {
            return Ok(report);
        }
        report.backup = self.backup_before_repair(BACKUP_INFIX, "drawer-repair")?;
        for id in todo {
            // Re-read: another process may have written it since the plan.
            let Some(fresh) = self.get_node(&id)? else {
                continue;
            };
            if fresh.crdt_doc.is_some() {
                report.crdt_skipped += 1;
                continue;
            }
            let Plan::Repair { body, kind } = plan(&fresh) else {
                continue;
            };
            let mut updated = fresh;
            updated.body = body;
            if let Some(k) = kind {
                updated.set_kind_written(&k);
                report.kinds_restored += 1;
            }
            self.insert_node_with_history(&updated, DRAWER_REPAIR_SUMMARY)?;
            report.repaired += 1;
        }
        Ok(report)
    }
}
