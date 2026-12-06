//! #1148: the published view's anchors (ADR-121 D10 under ADR-113 Amendment
//! 5). A headline id inside a node resolves, in the published view, to the
//! published node whose in-force revision holds it, by the same rules as the
//! working view's index (`node_anchors`): one holder resolves, two or more are
//! `ambiguous_anchor`, none is a miss.
//!
//! - **Claims come from frozen sources only.** Each in-force revision's
//!   source is verified (sha256, decode, version) and read with the store's
//!   own rule ([`mae_kb::CozoKbStore::anchors_of`]). A draft never adds,
//!   removes or splits a claim, so the answer says nothing about the working
//!   copy: not that a draft holds an id, nor that an id is a draft node.
//! - **Cached per KB under its last review event** `(seq, entry_hash)`: only
//!   a review event changes which revisions are in force, and the hash keeps
//!   a re-created event log at the same `seq` from reusing an old answer.
//! - **Never a wrong node.** The holder's in-force revision is checked again
//!   when it is served; if it moved, the claims are derived again once. An
//!   in-force source that cannot be read makes a single answer or a miss a
//!   fault, since that source might hold the id; two holders are an
//!   ambiguity whatever it holds.
//!
//! @ai-caution: [kb-access] Called only after `published_gate` admitted the
//! caller to the published view of this KB. Nothing here may read a node
//! document: that is the working copy, which a reader never sees.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use mae_kb::{CozoKbStore, Node, NodeKind};
use mae_mcp::protocol::McpError;
use mae_sync::kb::MaterializedNode;

use super::storage_fault;
use super::store::{self, Revision};
use crate::doc_store::DocStore;
use crate::storage::StorageError;

/// The review event a KB's claims were derived at: `(seq, entry_hash)`, or
/// `(0, "")` for a KB with no event.
pub(crate) type Head = (u64, String);

/// A KB's cached claims, under the head they were derived at.
pub(crate) type Cached = (Head, Arc<Claims>);

/// The published view's anchor claims of one KB.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Claims {
    /// Anchor id → node → the in-force revisions of that node whose frozen
    /// source holds it.
    by_anchor: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
    /// In-force revisions whose frozen source is missing or does not verify.
    unreadable: usize,
}

/// What an id names in the published view, besides a node of its own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The one published node holding it, and the revisions that hold it.
    Node(String, BTreeSet<String>),
    /// Two or more published nodes hold it.
    Ambiguous(Vec<String>),
    /// No published node holds it.
    None,
}

/// A revision's frozen source, verified as every published read verifies it:
/// present, matching its sha256, decoding, and matching its version. `None`
/// when any of these fails.
pub(crate) fn verified(r: &Revision, src: Option<&[u8]>) -> Option<MaterializedNode> {
    use sha2::{Digest, Sha256};
    let src = src?;
    if hex::encode(Sha256::digest(src)) != r.source_sha256 {
        return None;
    }
    let node = mae_sync::kb::history::decode_content(src).ok()?;
    (hex::encode(&node.digest()[..16]) == r.version).then_some(node)
}

/// The anchors `node`'s text holds, as node `node_id`: the store's own rule,
/// on the body (a frozen source has no continuation), never its own id.
fn anchors_of(node_id: &str, node: &MaterializedNode) -> Vec<String> {
    let n = Node::new(
        node_id.to_string(),
        node.title.clone(),
        NodeKind::Note,
        node.body.clone(),
    );
    CozoKbStore::anchors_of(&n)
}

impl Claims {
    /// The claims of `revisions`, each with its frozen source.
    pub(crate) fn of(revisions: Vec<(Revision, Option<Vec<u8>>)>) -> Self {
        let mut c = Claims::default();
        for (r, src) in revisions {
            let Some(node) = verified(&r, src.as_deref()) else {
                c.unreadable += 1;
                continue;
            };
            for a in anchors_of(&r.node_id, &node) {
                c.by_anchor
                    .entry(a)
                    .or_default()
                    .entry(r.node_id.clone())
                    .or_default()
                    .insert(r.revision_id.clone());
            }
        }
        c
    }

    /// What `id` names. `Err` when the answer could depend on a source that
    /// could not be read.
    pub(crate) fn answer(&self, id: &str) -> Result<Found, usize> {
        let holders = self.by_anchor.get(id);
        let count = holders.map_or(0, BTreeMap::len);
        if count >= 2 {
            let nodes = holders.into_iter().flat_map(|h| h.keys().cloned());
            return Ok(Found::Ambiguous(nodes.collect()));
        }
        if self.unreadable > 0 {
            return Err(self.unreadable);
        }
        Ok(match holders.and_then(|h| h.iter().next()) {
            Some((node, revs)) => Found::Node(node.clone(), revs.clone()),
            None => Found::None,
        })
    }
}

/// `kb_id`'s in-force revisions with their frozen sources, and the head they
/// were read at, in one read.
fn read(conn: &sqlite::Connection, kb_id: &str) -> Result<(Head, Claims), StorageError> {
    let head = head_of(conn, kb_id)?;
    let mut revisions = Vec::new();
    for r in store::in_force_after(conn, kb_id, "", usize::MAX)? {
        let src = store::source(conn, kb_id, &r.source_sha256)?;
        revisions.push((r, src));
    }
    Ok((head, Claims::of(revisions)))
}

fn head_of(conn: &sqlite::Connection, kb_id: &str) -> Result<Head, StorageError> {
    Ok(store::last_event(conn, kb_id)?.map_or((0, String::new()), |e| (e.seq, e.entry_hash)))
}

/// `kb_id`'s claims, from the cache while its head has not moved.
async fn claims(store: &DocStore, kb_id: &str) -> Result<Arc<Claims>, McpError> {
    let kb = kb_id.to_string();
    let head = store
        .review_read(move |c| head_of(c, &kb))
        .await
        .map_err(storage_fault)?;
    let cached = store
        .published_anchors
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(kb_id)
        .cloned();
    if let Some((_, c)) = cached.filter(|(h, _)| *h == head) {
        return Ok(c);
    }
    let kb = kb_id.to_string();
    let (head, c) = store
        .review_read(move |conn| read(conn, &kb))
        .await
        .map_err(storage_fault)?;
    let c = Arc::new(c);
    store
        .published_anchors
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(kb_id.to_string(), (head, Arc::clone(&c)));
    Ok(c)
}

/// Drop `kb_id`'s cached claims.
fn forget(store: &DocStore, kb_id: &str) {
    store
        .published_anchors
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(kb_id);
}

/// What `id`, which is no published node of `kb_id`, names in its published
/// view: the holder and the in-force revision to serve, an ambiguity, or
/// nothing. `Err` is a refusal or a fault, never an absence.
pub(crate) async fn locate(
    store: &DocStore,
    kb_id: &str,
    id: &str,
) -> Result<Option<(String, String)>, McpError> {
    for _ in 0..2 {
        let found = claims(store, kb_id).await?.answer(id).map_err(|n| {
            McpError::internal_fault(format!(
                "{n} published revision(s) of KB '{kb_id}' could not be read for anchors"
            ))
        })?;
        let (holder, revs) = match found {
            Found::None => return Ok(None),
            Found::Ambiguous(nodes) => {
                return Err(McpError::ambiguous_anchor(
                    format!(
                        "'{id}' is no published node of KB '{kb_id}' and {} of its published \
                         nodes hold it: it names none of them",
                        nodes.len()
                    ),
                    &nodes,
                ))
            }
            Found::Node(holder, revs) => (holder, revs),
        };
        // The holder's in-force revision now, as `published::get` serves it.
        let (kb, node) = (kb_id.to_string(), holder.clone());
        let now = store
            .review_read(move |c| store::node_revisions_in(c, &kb, &node, &["in_force"]))
            .await
            .map_err(storage_fault)?;
        if let Some(r) = now.last().filter(|r| revs.contains(&r.revision_id)) {
            return Ok(Some((holder, r.revision_id.clone())));
        }
        // What is in force moved after the claims were read: derive again.
        forget(store, kb_id);
    }
    Err(McpError::internal_fault(format!(
        "the published view of KB '{kb_id}' changed during an anchor lookup; try again"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claims where each `(anchor, node)` is held by one revision `r-<node>`,
    /// and `unreadable` sources could not be read.
    fn claims(held: &[(&str, &str)], unreadable: usize) -> Claims {
        let mut c = Claims {
            unreadable,
            ..Claims::default()
        };
        for (a, n) in held {
            c.by_anchor
                .entry(a.to_string())
                .or_default()
                .entry(n.to_string())
                .or_default()
                .insert(format!("r-{n}"));
        }
        c
    }

    /// An unreadable in-force source might hold the id, so neither one
    /// holder nor none is an answer; two holders are an ambiguity whatever it
    /// holds. Kills: ignoring unreadable sources (`unreadable-ignored`).
    #[test]
    fn an_unreadable_source_makes_one_holder_or_none_a_fault() {
        let one = claims(&[("a", "n1")], 1);
        assert_eq!(one.answer("a"), Err(1));
        assert_eq!(one.answer("zz"), Err(1));
        let two = claims(&[("a", "n1"), ("a", "n2")], 1);
        assert_eq!(
            two.answer("a"),
            Ok(Found::Ambiguous(vec!["n1".into(), "n2".into()]))
        );
        let clean = claims(&[("a", "n1")], 0);
        assert_eq!(
            clean.answer("a"),
            Ok(Found::Node(
                "n1".into(),
                BTreeSet::from(["r-n1".to_string()])
            ))
        );
        assert_eq!(clean.answer("zz"), Ok(Found::None));
    }
}
