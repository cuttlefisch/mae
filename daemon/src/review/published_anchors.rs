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
//! - **Rebuilt incrementally, one at a time.** Most review events (a comment,
//!   an act) change nothing in force, so a rebuild lists the in-force
//!   revisions and decodes only those it has not read before: a frozen source
//!   never changes, so a revision's reading is kept while its sha is the same.
//!   Rebuilds are serialised, so a burst of lookups after an event builds once.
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
use super::store;
use crate::doc_store::DocStore;
use crate::storage::StorageError;

/// The review event a KB's claims were derived at: `(seq, entry_hash)`, or
/// `(0, "")` for a KB with no event.
pub(crate) type Head = (u64, String);

/// A KB's cached claims, under the head they were derived at.
pub(crate) type Cached = (Head, Arc<Claims>);

/// What a rebuild needs of an in-force revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InForce {
    pub revision_id: String,
    pub node_id: String,
    pub source_sha256: String,
    pub version: String,
}

/// One in-force revision as read: its node, its source's sha, and the
/// anchors its source holds (`None`: the source is missing or does not
/// verify).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Read {
    node_id: String,
    source_sha256: String,
    version: String,
    anchors: Option<Vec<String>>,
}

/// The published view's anchor claims of one KB.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Claims {
    /// Each in-force revision read, by revision id.
    revs: BTreeMap<String, Read>,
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

/// A frozen source, verified as every published read verifies it: present,
/// matching its sha256, decoding, and matching its version. `None` when any
/// of these fails.
pub(crate) fn verified(
    sha256: &str,
    version: &str,
    src: Option<&[u8]>,
) -> Option<MaterializedNode> {
    use sha2::{Digest, Sha256};
    let src = src?;
    if hex::encode(Sha256::digest(src)) != sha256 {
        return None;
    }
    let node = mae_sync::kb::history::decode_content(src).ok()?;
    (hex::encode(&node.digest()[..16]) == version).then_some(node)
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
    /// The claims of `in_force`. A revision `old` already read from the same
    /// source keeps that reading; `load` reads the source of every other one.
    pub(crate) fn derive(
        in_force: Vec<InForce>,
        old: Option<&Claims>,
        mut load: impl FnMut(&InForce) -> Result<Option<Vec<u8>>, StorageError>,
    ) -> Result<Self, StorageError> {
        let mut revs = BTreeMap::new();
        for r in in_force {
            let kept = old.and_then(|o| o.revs.get(&r.revision_id)).filter(|k| {
                (&k.source_sha256, &k.node_id, &k.version)
                    == (&r.source_sha256, &r.node_id, &r.version)
            });
            let read = match kept {
                Some(k) => k.clone(),
                None => {
                    let src = load(&r)?;
                    let node = verified(&r.source_sha256, &r.version, src.as_deref());
                    Read {
                        anchors: node.map(|n| anchors_of(&r.node_id, &n)),
                        node_id: r.node_id,
                        source_sha256: r.source_sha256,
                        version: r.version,
                    }
                }
            };
            revs.insert(r.revision_id, read);
        }
        Ok(Self::index(revs))
    }

    fn index(revs: BTreeMap<String, Read>) -> Self {
        let mut c = Claims::default();
        for (rev, read) in &revs {
            let Some(anchors) = &read.anchors else {
                c.unreadable += 1;
                continue;
            };
            for a in anchors {
                c.by_anchor
                    .entry(a.clone())
                    .or_default()
                    .entry(read.node_id.clone())
                    .or_default()
                    .insert(rev.clone());
            }
        }
        c.revs = revs;
        c
    }

    /// What `id` names. `Err` (with how many sources) when the answer could
    /// depend on a source that could not be read.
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

/// `kb_id`'s claims at its current head, built from `old` (one read: the head,
/// the in-force list and every new source together).
fn read(
    conn: &sqlite::Connection,
    kb_id: &str,
    old: Option<&Claims>,
) -> Result<(Head, Claims), StorageError> {
    let head = head_of(conn, kb_id)?;
    let in_force = store::in_force_after(conn, kb_id, "", usize::MAX)?
        .into_iter()
        .map(|r| InForce {
            revision_id: r.revision_id,
            node_id: r.node_id,
            source_sha256: r.source_sha256,
            version: r.version,
        })
        .collect();
    let claims = Claims::derive(in_force, old, |r| {
        store::source(conn, kb_id, &r.source_sha256)
    })?;
    Ok((head, claims))
}

fn head_of(conn: &sqlite::Connection, kb_id: &str) -> Result<Head, StorageError> {
    Ok(store::last_event(conn, kb_id)?.map_or((0, String::new()), |e| (e.seq, e.entry_hash)))
}

fn cached(store: &DocStore, kb_id: &str) -> Option<Cached> {
    store
        .published_anchors
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(kb_id)
        .cloned()
}

/// `kb_id`'s claims, from the cache while its head has not moved.
async fn claims(store: &DocStore, kb_id: &str) -> Result<Arc<Claims>, McpError> {
    let current = || async {
        let kb = kb_id.to_string();
        store
            .review_read(move |c| head_of(c, &kb))
            .await
            .map_err(storage_fault)
    };
    let head = current().await?;
    let hit = |head: &Head| cached(store, kb_id).filter(|(h, _)| h == head);
    if let Some((_, c)) = hit(&head) {
        return Ok(c);
    }
    // One rebuild at a time: whoever waited finds the claims built.
    let _build = store.published_anchor_builds.lock().await;
    let head = current().await?;
    if let Some((_, c)) = hit(&head) {
        return Ok(c);
    }
    let old = cached(store, kb_id).map(|(_, c)| c);
    let kb = kb_id.to_string();
    let (head, c) = store
        .review_read(move |conn| read(conn, &kb, old.as_deref()))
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

/// Drop `kb_id`'s cached head, keeping nothing that could match it.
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
            tracing::warn!(
                kb_id,
                unreadable = n,
                "published anchors: in-force source unreadable"
            );
            McpError::internal_fault(format!(
                "a published revision of KB '{kb_id}' could not be read for anchors"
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
            .review_read(move |c| store::node_revisions_in(c, &kb, &node, super::SERVED_STATES))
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
    use mae_sync::kb::KbNodeDoc;
    use sha2::{Digest, Sha256};

    /// An in-force revision `rev` of `node` whose frozen source holds the
    /// headline ids `ids`, and that source's bytes.
    fn revision(rev: &str, node: &str, ids: &[&str]) -> (InForce, Vec<u8>) {
        let mut body = String::from("Intro.\n");
        for id in ids {
            body.push_str(&format!("* P\n:PROPERTIES:\n:ID: {id}\n:END:\n"));
        }
        let m = KbNodeDoc::new(node, "T", &body, &[]).materialize();
        let src = mae_sync::kb::history::encode_content(&m);
        let r = InForce {
            revision_id: rev.into(),
            node_id: node.into(),
            source_sha256: hex::encode(Sha256::digest(&src)),
            version: hex::encode(&m.digest()[..16]),
        };
        (r, src)
    }

    fn derive_from(
        set: &[(InForce, Vec<u8>)],
        old: Option<&Claims>,
        loads: &mut Vec<String>,
    ) -> Claims {
        let srcs: BTreeMap<String, Vec<u8>> = set
            .iter()
            .map(|(r, s)| (r.revision_id.clone(), s.clone()))
            .collect();
        let in_force = set.iter().map(|(r, _)| r.clone()).collect();
        Claims::derive(in_force, old, |r| {
            loads.push(r.revision_id.clone());
            Ok(srcs.get(&r.revision_id).cloned())
        })
        .unwrap()
    }

    /// An unreadable in-force source might hold the id, so neither one
    /// holder nor none is an answer; two holders are an ambiguity whatever it
    /// holds. Kills: ignoring unreadable sources (`unreadable-ignored`).
    #[test]
    fn an_unreadable_source_makes_one_holder_or_none_a_fault() {
        let (a1, s1) = revision("r1", "n1", &["a"]);
        let (a2, s2) = revision("r2", "n2", &["a"]);
        let (bad, _) = revision("r3", "n3", &["zz"]);
        let corrupt = (bad, b"not the frozen bytes".to_vec());
        let one = derive_from(
            &[(a1.clone(), s1.clone()), corrupt.clone()],
            None,
            &mut vec![],
        );
        assert_eq!(one.answer("a"), Err(1));
        assert_eq!(one.answer("zz"), Err(1), "the corrupt source might hold it");
        let two = derive_from(
            &[(a1.clone(), s1.clone()), (a2, s2), corrupt],
            None,
            &mut vec![],
        );
        assert_eq!(
            two.answer("a"),
            Ok(Found::Ambiguous(vec!["n1".into(), "n2".into()]))
        );
        let clean = derive_from(&[(a1, s1)], None, &mut vec![]);
        assert_eq!(
            clean.answer("a"),
            Ok(Found::Node("n1".into(), BTreeSet::from(["r1".to_string()])))
        );
        assert_eq!(clean.answer("zz"), Ok(Found::None));
    }

    /// A rebuild decodes only the revisions it has not read from the same
    /// source, and drops those no longer in force. Kills: a rebuild that
    /// re-reads every source (`no-reuse`) and one that keeps a reading after
    /// its revision left force (`kept-after-force`).
    #[test]
    fn a_rebuild_reads_only_what_it_has_not_read() {
        let (r1, s1) = revision("r1", "n1", &["a"]);
        let (r2, s2) = revision("r2", "n2", &["b"]);
        let (r3, s3) = revision("r3", "n1", &["c"]);
        let mut loads = vec![];
        let first = derive_from(
            &[(r1.clone(), s1), (r2.clone(), s2.clone())],
            None,
            &mut loads,
        );
        assert_eq!(loads, ["r1", "r2"]);

        // r1 superseded by r3; r2 unchanged.
        let mut loads = vec![];
        let next = derive_from(&[(r2, s2), (r3, s3)], Some(&first), &mut loads);
        assert_eq!(loads, ["r3"], "r2 was read before, from the same source");
        assert_eq!(
            next.answer("a"),
            Ok(Found::None),
            "r1 is no longer in force"
        );
        assert!(matches!(next.answer("c"), Ok(Found::Node(n, _)) if n == "n1"));
        assert!(matches!(next.answer("b"), Ok(Found::Node(n, _)) if n == "n2"));

        // The same revision id over another source is read again, never kept.
        let (mut other, s4) = revision("r2", "n2", &["d"]);
        other.revision_id = "r2".into();
        let mut loads = vec![];
        let again = derive_from(&[(other, s4)], Some(&next), &mut loads);
        assert_eq!(loads, ["r2"], "a reading is kept only for the same source");
        assert_eq!(again.answer("b"), Ok(Found::None));
    }
}
