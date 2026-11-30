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
//! - **Healing.** What an older binary wrote without claims is found by its
//!   marker and re-derived at the next open. Known limit: `updated_at` is in
//!   seconds, so an older binary's write in the same second as this one's,
//!   to the same node, keeps a matching marker; its claims stay what they
//!   were (stale claims are still never read, so the anchor answers nothing
//!   rather than wrongly) until the node is next written.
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
    /// Keep the index whole, at every open, under the derivation lock:
    /// - a store made before the index (or by an older version of it, see
    ///   [`ANCHOR_INDEX_VERSION`]) is backfilled whole, once;
    /// - otherwise, only the nodes whose marker (`anchors_derived`, the
    ///   `updated_at` their claims were derived at) is missing or differs are
    ///   derived again: what an older binary created or rewrote, a rollback
    ///   round trip included. The comparison is of integers, but the scan reads
    ///   each `nodes` row whole: measured 106 ms on a 9,808-node, 861 MB store
    ///   (65 ms for an id-only scan). An `updated_at` index is the lever if a
    ///   far larger KB makes that matter;
    /// - the claims and markers of nodes that no longer exist are dropped.
    ///
    /// Never fails an open: an error is logged, and the next open retries.
    pub(super) fn ensure_anchor_index_current(&self) -> Result<(), KbStoreError> {
        if let Err(e) = self.keep_anchor_index() {
            tracing::warn!(
                error = %e,
                "KB store: could not bring the anchor index up to date; an anchor \
                 resolves to nothing until a later open succeeds"
            );
        }
        Ok(())
    }

    fn keep_anchor_index(&self) -> Result<(), KbStoreError> {
        if self.get_meta(ANCHOR_INDEX_VERSION_KEY)?.as_deref() != Some(ANCHOR_INDEX_VERSION) {
            let claims = self.rederive_anchors()?;
            tracing::info!(claims, "KB store: anchor index built");
            return self.set_meta(ANCHOR_INDEX_VERSION_KEY, ANCHOR_INDEX_VERSION);
        }
        let stale = self.nodes_without_current_anchors()?;
        for batch in stale.chunks(super::rederive::REDERIVE_BATCH) {
            self.rederive_anchor_batch(batch)?;
        }
        if !stale.is_empty() {
            tracing::info!(
                nodes = stale.len(),
                "KB store: anchor claims re-derived for nodes written without them"
            );
        }
        self.drop_orphan_anchors()
    }

    /// Nodes whose row moved on without their claims (no marker, or one of
    /// another `updated_at`): what the next open re-derives.
    pub(super) fn nodes_without_current_anchors(&self) -> Result<Vec<String>, KbStoreError> {
        self.ids_of(
            "?[id] := *nodes{id, updated_at}, not *anchors_derived{node_id: id, updated_at}",
        )
    }

    fn ids_of(&self, query: &str) -> Result<Vec<String>, KbStoreError> {
        Ok(self
            .run_immut(query)
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|r| r.first()?.get_str().map(str::to_string))
            .collect())
    }

    /// Claims and markers of nodes that no longer exist (an older binary's
    /// `delete_node` knows neither relation).
    fn drop_orphan_anchors(&self) -> Result<(), KbStoreError> {
        self.run_mut(
            "{ ?[node_id, anchor_id] := *anchors{node_id, anchor_id}, not *nodes{id: node_id} \
               :rm anchors {node_id, anchor_id} }\n\
             { ?[node_id] := *anchors_derived{node_id}, not *nodes{id: node_id} \
               :rm anchors_derived {node_id} }",
        )
        .map_err(cozo_err)?;
        Ok(())
    }

    /// `(node_id, anchor_id) => body_sha`: one row per claim.
    pub(super) const ANCHORS_DDL: &'static str = r#":create anchors {
                node_id: String,
                anchor_id: String
                =>
                body_sha: String
            }"#;
    /// `node_id => updated_at`: the node row's `updated_at` its claims were
    /// derived at. A node whose row moved on without its claims (an older
    /// binary's write) is found by comparing integers, not bodies.
    pub(super) const ANCHORS_DERIVED_DDL: &'static str = r#":create anchors_derived {
                node_id: String
                =>
                updated_at: Int
            }"#;
    /// The claims on anchor `$id`, each with its node's body: three prefix
    /// seeks (the index, `anchors`, `nodes`), pinned by a plan test.
    pub(super) const ANCHOR_LOOKUP_SCRIPT: &'static str = "?[node_id, body_sha, body] := a = $id, \
         *anchors:by_anchor{anchor_id: a, node_id}, \
         *anchors{node_id, anchor_id: a, body_sha}, *nodes{id: node_id, body}";
    /// Lookup by anchor (the relation's key leads with the node).
    pub(super) const ANCHORS_INDEX_DDL: &'static str =
        "::index create anchors:by_anchor {anchor_id, node_id}";
    /// Remove node `$id`'s claims (a prefix seek).
    pub(super) const ANCHORS_RM_SCRIPT: &'static str = r#"?[node_id, anchor_id] := node_id = $id, *anchors{node_id, anchor_id}
            :rm anchors {node_id, anchor_id}"#;
    /// Mark node `$id` derived at the `$now` its row was written with.
    pub(super) const ANCHORS_DERIVED_PUT_SCRIPT: &'static str = r#"?[node_id, updated_at] <- [[$id, $now]]
            :put anchors_derived {node_id => updated_at}"#;
    /// Remove node `$id`'s marker.
    pub(super) const ANCHORS_DERIVED_RM_SCRIPT: &'static str = r#"?[node_id] <- [[$id]]
            :rm anchors_derived {node_id}"#;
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
            .run_immut_params(Self::ANCHOR_LOOKUP_SCRIPT, p())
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
                report.resolvable_ids.push((anchor, holders[0].clone()));
            }
        }
        Ok(report)
    }

    /// Backfill: make every node's claims what its stored text says today,
    /// in batches, one transaction each; then drop the claims of nodes that
    /// no longer exist. Idempotent. Node rows are only read.
    pub(super) fn rederive_anchors(&self) -> Result<usize, KbStoreError> {
        let ids = self.ids_of("?[id] := *nodes{id}")?;
        let mut claims = 0;
        for batch in ids.chunks(super::rederive::REDERIVE_BATCH) {
            claims += self.rederive_anchor_batch(batch)?;
        }
        self.drop_orphan_anchors()?;
        Ok(claims)
    }

    /// Re-derive `ids`' claims and markers in one transaction; also used by
    /// bulk import, so a node imported over an older one keeps no stale claim.
    ///
    /// Each node's `updated_at` is read BEFORE its text, and its marker is
    /// that value, never the row's at commit: a writer that lands between the
    /// read and the write (the daemon on the same store) leaves a marker of
    /// an older `updated_at`, which the next open sees and re-derives. Never
    /// a newer marker over older claims.
    pub(super) fn rederive_anchor_batch(&self, ids: &[String]) -> Result<usize, KbStoreError> {
        let markers = self.marker_rows(ids)?;
        #[cfg(test)]
        super::test_hooks::run_after_anchor_read();
        let mut rows = Vec::new();
        for id in ids {
            if let Some(node) = self.get_node(id)? {
                rows.extend(Self::anchor_rows(&node));
            }
        }
        self.write_anchor_batch(ids, rows, markers)
    }

    /// `[node_id, updated_at]` of each of `ids` that is a node, as stored now.
    pub(super) fn marker_rows(&self, ids: &[String]) -> Result<Vec<DataValue>, KbStoreError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let id_rows: Vec<DataValue> = ids
            .iter()
            .map(|i| DataValue::List(vec![dv_str(i)]))
            .collect();
        Ok(self
            .run_immut_params(
                "ids[x] <- $ids\n?[id, updated_at] := ids[id], *nodes{id, updated_at}",
                BTreeMap::from([("ids".to_string(), DataValue::List(id_rows))]),
            )
            .map_err(cozo_err)?
            .rows
            .into_iter()
            .map(DataValue::List)
            .collect())
    }

    /// Replace `ids`' claims with `rows` and their markers with `markers`
    /// (`[node_id, updated_at]`), in one transaction.
    pub(super) fn write_anchor_batch(
        &self,
        ids: &[String],
        rows: Vec<DataValue>,
        markers: Vec<DataValue>,
    ) -> Result<usize, KbStoreError> {
        if ids.is_empty() {
            return Ok(0);
        }
        let n = rows.len();
        self.run_mut_params(
            // Only nodes whose row is still the one read (`same`): a node a
            // writer changed meanwhile keeps what that writer left.
            "{ m[n, u] <- $markers\n\
               same[n] := m[n, u], *nodes{id: n, updated_at: u}\n\
               ?[node_id, anchor_id] := same[node_id], *anchors{node_id, anchor_id}\n\
               :rm anchors {node_id, anchor_id} }\n\
             { m[n, u] <- $markers\n\
               r[n, a, h] <- $anchor_rows\n\
               ?[node_id, anchor_id, body_sha] := r[node_id, anchor_id, body_sha], \
                   m[node_id, u], *nodes{id: node_id, updated_at: u}\n\
               :put anchors {node_id, anchor_id => body_sha} }\n\
             { m[n, u] <- $markers\n\
               ?[node_id, updated_at] := m[node_id, updated_at], \
                   *nodes{id: node_id, updated_at}\n\
               :put anchors_derived {node_id => updated_at} }",
            BTreeMap::from([
                ("anchor_rows".to_string(), DataValue::List(rows)),
                ("markers".to_string(), DataValue::List(markers)),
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
    /// Those anchors with the node that holds each, sorted: what a link may
    /// name and resolve.
    pub resolvable_ids: Vec<(String, String)>,
    /// Anchors two or more nodes claim.
    pub ambiguous: Vec<String>,
    /// Anchors that are also a node's id (the node wins).
    pub shadowed: Vec<String>,
    /// Claims an older binary's rewrite left stale (ignored).
    pub stale: usize,
}
