//! The anchor index: which node holds an id that is not a node of its own.
//!
//! A seeded file is one node (ADR-112, the seed contract), so a headline or
//! list-item `:ID:` inside it is an anchor: an id that names a place in a
//! node. Without an index nothing resolves one, and a link to it dangles.
//! Each node's anchors are what mae-org's semantics read in its body and its
//! continuation (`org_ingest::anchors_of_text`), stored as
//! `(node_id, anchor_id)` claims with the body's fingerprint.
//!
//! - **One node, one answer.** An id that is a node is that node; the index
//!   is consulted only for an id that is none. An anchor one node claims
//!   resolves to it.
//! - **Conflicts resolve to nothing, and are reported** (ADR-121 D10's
//!   no-pick rule): an anchor two nodes claim, and an anchor that is also a
//!   node's id (the node wins, and the claim is reported as shadowed).
//! - **Freshness.** A row is trusted only when its `body_sha` is its node's
//!   current body's, as `link_meta` and continuations are: an older binary
//!   rewrites a body without touching this relation.
//!
//! Written with every node write, in the same transaction
//! (`write_node_atomically`), by bulk import and node removal, and backfilled
//! once per store at open under its own stamp ([`ANCHOR_INDEX_VERSION`]), not
//! the edge derivation's: measured on a 9,808-node store, the backfill takes
//! 4.2 s, where bumping the edge derivation would re-run every derivation pass
//! (26 s), and a later change to one never re-runs the other.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::util::{btree_params, cozo_err, dv_str};
use super::*;

/// `instance_meta` key of the anchor index's version.
pub(super) const ANCHOR_INDEX_VERSION_KEY: &str = "anchor_index_version";
/// Bump to rebuild every store's anchor index at its next open.
pub(super) const ANCHOR_INDEX_VERSION: &str = "1";

impl CozoKbStore {
    /// Build the index for a store made before it (or by an older version
    /// of it), once. Never blocks open: a failure is logged, the stamp is
    /// left stale, and the next open retries. Runs under the derivation lock.
    pub(super) fn ensure_anchor_index_current(&self) -> Result<(), KbStoreError> {
        if self.get_meta(ANCHOR_INDEX_VERSION_KEY)?.as_deref() == Some(ANCHOR_INDEX_VERSION) {
            return Ok(());
        }
        match self.rederive_anchors() {
            Ok(claims) => tracing::info!(claims, "KB store: anchor index built"),
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "KB store: could not build the anchor index; anchors resolve to nothing \
                     until this succeeds on a later open"
                );
                return Ok(());
            }
        }
        self.set_meta(ANCHOR_INDEX_VERSION_KEY, ANCHOR_INDEX_VERSION)
    }

    /// `(node_id, anchor_id) => body_sha`: one row per claim.
    pub(super) const ANCHORS_DDL: &'static str = r#":create anchors {
                node_id: String,
                anchor_id: String
                =>
                body_sha: String
            }"#;
    /// Lookup by anchor (the relation's key leads with the node).
    pub(super) const ANCHORS_INDEX_DDL: &'static str =
        "::index create anchors:by_anchor {anchor_id, node_id}";
    /// Remove node `$id`'s claims (a prefix seek).
    pub(super) const ANCHORS_RM_SCRIPT: &'static str = r#"?[node_id, anchor_id] := node_id = $id, *anchors{node_id, anchor_id}
            :rm anchors {node_id, anchor_id}"#;
    /// Put `$anchor_rows`, `[node_id, anchor_id, body_sha]` each.
    pub(super) const ANCHORS_PUT_SCRIPT: &'static str = r#"?[node_id, anchor_id, body_sha] <- $anchor_rows
            :put anchors {node_id, anchor_id => body_sha}"#;

    /// The anchors `node` claims: its body's and its continuation's, never
    /// its own id (a body that still holds its own drawer, #1075).
    pub fn anchors_of(node: &Node) -> Vec<String> {
        let mut out: BTreeSet<String> = crate::org_ingest::anchors_of_text(&node.body)
            .into_iter()
            .collect();
        if !node.continuation_text().is_empty() {
            out.extend(crate::org_ingest::anchors_of_text(node.continuation_text()));
        }
        out.remove(&node.id);
        out.into_iter().collect()
    }

    /// `node`'s anchor rows, `[node_id, anchor_id, body_sha]`.
    pub(super) fn anchor_rows(node: &Node) -> Vec<DataValue> {
        let sha = Self::body_sha(&node.body);
        Self::anchors_of(node)
            .into_iter()
            .map(|a| DataValue::List(vec![dv_str(&node.id), dv_str(&a), dv_str(&sha)]))
            .collect()
    }

    /// What `id` names, through the index: the node that alone holds it as an
    /// anchor. An id that is a node is `NotAnchor` (the node wins).
    pub fn node_of_anchor(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        let p = || btree_params([("id", dv_str(id))]);
        let is_node = !self
            .run_immut_params("?[x] := x = $id, *nodes{id: x}", p())
            .map_err(cozo_err)?
            .rows
            .is_empty();
        if is_node {
            return Ok(AnchorLookup::NotAnchor);
        }
        let rows = self
            .run_immut_params(
                "?[node_id, body_sha, body] := a = $id, *anchors:by_anchor{anchor_id: a, node_id}, \
                 *anchors{node_id, anchor_id: a, body_sha}, *nodes{id: node_id, body}",
                p(),
            )
            .map_err(cozo_err)?
            .rows;
        let s = |r: &Vec<DataValue>, i: usize| r[i].get_str().unwrap_or("").to_string();
        let mut holders: Vec<String> = rows
            .iter()
            .filter(|r| Self::body_sha(&s(r, 2)) == s(r, 1))
            .map(|r| s(r, 0))
            .collect();
        holders.sort();
        holders.dedup();
        Ok(match holders.len() {
            0 => AnchorLookup::None,
            1 => AnchorLookup::Node(holders.remove(0)),
            _ => AnchorLookup::Ambiguous(holders),
        })
    }

    /// Every fresh claim, and what is wrong with any: counts and the ids in
    /// conflict (for the measurement on copies and for `kb health`).
    pub fn anchor_report(&self) -> Result<AnchorReport, KbStoreError> {
        let rows = self
            .run_immut(
                "?[node_id, anchor_id, body_sha, body] := \
                 *anchors{node_id, anchor_id, body_sha}, *nodes{id: node_id, body}",
            )
            .map_err(cozo_err)?
            .rows;
        let s = |r: &Vec<DataValue>, i: usize| r[i].get_str().unwrap_or("").to_string();
        let mut sha_of: HashMap<String, String> = HashMap::new();
        let mut by_anchor: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut report = AnchorReport::default();
        for r in &rows {
            let current = sha_of
                .entry(s(r, 0))
                .or_insert_with(|| Self::body_sha(&s(r, 3)));
            if *current != s(r, 2) {
                report.stale += 1;
                continue;
            }
            report.claims += 1;
            by_anchor.entry(s(r, 1)).or_default().push(s(r, 0));
        }
        let node_ids: BTreeSet<String> = self
            .run_immut("?[id] := *nodes{id}")
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|r| r.first()?.get_str().map(str::to_string))
            .collect();
        for (anchor, holders) in by_anchor {
            if node_ids.contains(&anchor) {
                report.shadowed.push(anchor);
            } else if holders.len() > 1 {
                report.ambiguous.push(anchor);
            } else {
                report.resolvable += 1;
            }
        }
        Ok(report)
    }

    /// Backfill: make every node's claims what its stored text says today,
    /// in batches, one transaction each; then drop the claims of nodes that
    /// no longer exist. Idempotent. Node rows are only read.
    pub(super) fn rederive_anchors(&self) -> Result<usize, KbStoreError> {
        let ids: Vec<String> = self
            .run_immut("?[id] := *nodes{id}")
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|r| r.first()?.get_str().map(str::to_string))
            .collect();
        let mut claims = 0;
        for batch in ids.chunks(super::rederive::REDERIVE_BATCH) {
            claims += self.rederive_anchor_batch(batch)?;
        }
        self.run_mut(
            "?[node_id, anchor_id] := *anchors{node_id, anchor_id}, not *nodes{id: node_id} \
             :rm anchors {node_id, anchor_id}",
        )
        .map_err(cozo_err)?;
        Ok(claims)
    }

    fn rederive_anchor_batch(&self, ids: &[String]) -> Result<usize, KbStoreError> {
        let mut rows = Vec::new();
        for id in ids {
            if let Some(node) = self.get_node(id)? {
                rows.extend(Self::anchor_rows(&node));
            }
        }
        let n = rows.len();
        let id_rows: Vec<DataValue> = ids
            .iter()
            .map(|i| DataValue::List(vec![dv_str(i)]))
            .collect();
        self.run_mut_params(
            "{ ids[x] <- $ids\n\
               ?[node_id, anchor_id] := ids[node_id], *anchors{node_id, anchor_id}\n\
               :rm anchors {node_id, anchor_id} }\n\
             { ?[node_id, anchor_id, body_sha] <- $anchor_rows\n\
               :put anchors {node_id, anchor_id => body_sha} }",
            BTreeMap::from([
                ("ids".to_string(), DataValue::List(id_rows)),
                ("anchor_rows".to_string(), DataValue::List(rows)),
            ]),
        )
        .map_err(cozo_err)?;
        Ok(n)
    }
}

/// What [`CozoKbStore::node_of_anchor`] finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorLookup {
    /// The id is a node's own: no anchor lookup applies.
    NotAnchor,
    /// The one node that holds it.
    Node(String),
    /// No node holds it.
    None,
    /// Two or more nodes claim it: it resolves to nothing (their ids, sorted).
    Ambiguous(Vec<String>),
}

/// The index's state, counts only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnchorReport {
    /// Fresh claims.
    pub claims: usize,
    /// Anchors exactly one node holds, and no node is.
    pub resolvable: usize,
    /// Anchors two or more nodes claim.
    pub ambiguous: Vec<String>,
    /// Anchors that are also a node's id (the node wins).
    pub shadowed: Vec<String>,
    /// Claims an older binary's rewrite left stale (ignored).
    pub stale: usize,
}
