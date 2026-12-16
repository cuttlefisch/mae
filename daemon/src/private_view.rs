//! Private notes are withheld from every reader the daemon serves (design
//! D4a/D5a: a private note never leaves the machine that holds its file, and
//! a daemon that holds one anyway, from its own ingest or a seed, answers for
//! it exactly as for a node that does not exist).
//!
//! The rule is `mae_kb::privacy::fields_private`, the editor's own: a
//! `mae_visibility` mark other than `public`, or a `private` tag, the node's
//! or its file's. The daemon needs no stamp to apply it, since a node
//! document carries its tags.
//!
//! **Where it applies.** `kb_query::load_gated`, the read gate every
//! `kb/query.*` method, the live site and the floor model pass through,
//! removes the withheld ids from its own decoded copy of the collection. The
//! readers behind it list nodes from that manifest, take titles from it, and
//! read a node by id only after `require_node_in_kb` finds it there, so a
//! private node is absent from all of them at once, like one never added.
//!
//! **What it costs.** One read of every node of a KB per content generation
//! (`DocStore::kb_generation`), cached per KB: a write to the KB moves the
//! generation, so the next read sees the change.
//!
//! @ai-caution: [security] Fails closed: a node whose document cannot be read
//! or decoded is withheld. An end-to-end-encrypted KB is not inspected (the
//! daemon is key-blind): keeping its private notes out is the sharing
//! editor's job (design C1), and it never sends one.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};

use crate::doc_store::DocStore;
use crate::storage::StorageError;

/// The most KBs whose withheld set is held; past it the cache starts over.
const CAPACITY: usize = 256;

/// A KB's withheld ids.
type Ids = Arc<BTreeSet<String>>;

/// A KB's withheld ids, and what is known of the attachments they reference.
#[derive(Clone, Default)]
struct Judged {
    ids: Ids,
    /// Hashes withheld nodes reference and no listed public node does.
    blobs: Ids,
    /// Hashes a listed public node references.
    public_refs: Ids,
    /// A withheld node's attachments could not be walked (undecodable, or a
    /// map past `MAX_REFERENCE_DEPTH`): any hash may be one of its.
    refs_unknown: bool,
}

/// Each KB's judgement at a content generation.
#[derive(Default)]
pub struct PrivateView {
    cache: Mutex<HashMap<String, (u64, Judged)>>,
}

impl PrivateView {
    fn cached(&self, kb_id: &str, generation: u64) -> Option<Judged> {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .get(kb_id)
            .filter(|(g, _)| *g == generation)
            .map(|(_, j)| j.clone())
    }

    fn keep(&self, kb_id: &str, generation: u64, ids: Judged) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CAPACITY && !cache.contains_key(kb_id) {
            cache.clear();
        }
        cache.insert(kb_id.to_string(), (generation, ids));
    }
}

/// The ids of `coll`'s nodes that no reader may be served.
pub async fn withheld(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Arc<BTreeSet<String>> {
    judge(doc_store, kb_id, coll).await.ids
}

/// Whether the blob `sha` must answer as absent: withheld nodes reference it
/// and no listed public node does. A hash a public node also references is
/// served, since that node shows it. Fails closed: when a withheld node's
/// attachments cannot be walked, every hash no public node references is
/// withheld.
///
/// Limit, stated: judged on each node's current document. A hash only a
/// private node's earlier version held contributes nothing here.
pub async fn blob_withheld(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    sha: &str,
) -> bool {
    let j = judge(doc_store, kb_id, coll).await;
    j.blobs.contains(sha) || (j.refs_unknown && !j.public_refs.contains(sha))
}

async fn judge(doc_store: &DocStore, kb_id: &str, coll: &KbCollectionDoc) -> Judged {
    // Taken before reading, so a write racing the scan only makes the cached
    // set older than its key, and the next read scans again.
    let generation = doc_store.kb_generation(kb_id);
    let view = doc_store.private_view();
    if let Some(j) = view.cached(kb_id, generation) {
        return j;
    }
    // Key-blind: an E2E KB's node documents are ciphertext the daemon cannot
    // judge, and must not refuse wholesale. Its editor never sends a private
    // note (design C1).
    if crate::collab_handler::kb_is_e2e(doc_store, kb_id, coll).await {
        let none = Judged::default();
        view.keep(kb_id, generation, none.clone());
        return none;
    }
    let mut ids = BTreeSet::new();
    let (mut private_refs, mut public_refs) = (BTreeSet::new(), BTreeSet::new());
    let mut refs_unknown = false;
    for (node_id, _) in coll.list_nodes() {
        let name = mae_sync::kb_node_doc_name(kb_id, &node_id);
        let private = match doc_store.encode_state_and_sv(&name).await {
            Ok((state, _)) => match KbNodeDoc::from_bytes(&state) {
                Ok(doc) => {
                    let private = mae_kb::privacy::fields_private(&doc.properties(), &doc.tags());
                    match (doc.referenced_hashes(), private) {
                        (Ok(refs), true) => private_refs.extend(refs),
                        (Ok(refs), false) => public_refs.extend(refs),
                        (Err(_), true) => refs_unknown = true,
                        // A public node's unwalkable map shows nothing.
                        (Err(_), false) => {}
                    }
                    private
                }
                Err(_) => {
                    refs_unknown = true;
                    true
                }
            },
            // No document: no content to withhold, and every reader answers
            // for it as missing already.
            Err(StorageError::DurableDocMissing(_)) => false,
            Err(e) => {
                tracing::warn!(kb_id, node_id = %node_id, error = %e, "private view: a node could not be read; withheld");
                refs_unknown = true;
                true
            }
        };
        if private {
            ids.insert(node_id);
        }
    }
    let judged = Judged {
        ids: Arc::new(ids),
        blobs: Arc::new(private_refs.difference(&public_refs).cloned().collect()),
        public_refs: Arc::new(public_refs),
        refs_unknown,
    };
    view.keep(kb_id, generation, judged.clone());
    judged
}

/// `coll` as a reader of a plaintext KB may see it: its manifest without the
/// withheld nodes. A local copy, never written or sent.
pub async fn hide_withheld(doc_store: &DocStore, kb_id: &str, coll: &mut KbCollectionDoc) {
    for id in withheld(doc_store, kb_id, coll).await.iter() {
        let _ = coll.remove_node(id);
    }
}

/// `kb_id`'s withheld ids now: `Some` set, empty when the KB does not exist
/// (nothing is listed, so nothing is withheld); `None` when its collection
/// exists but cannot be read, which every caller treats as withholding.
async fn withheld_in(doc_store: &DocStore, kb_id: &str) -> Option<Ids> {
    match crate::collab_handler::load_collection(doc_store, kb_id).await {
        Ok(coll) => Some(withheld(doc_store, kb_id, &coll).await),
        Err(r) if r.kind == crate::collab_handler::RefusalKind::KbNotFound => Some(Ids::default()),
        Err(r) => {
            tracing::warn!(kb_id, error = %r.message, "private view: collection unreadable; withheld");
            None
        }
    }
}

/// Whether `node_id` of `kb_id` is withheld: listed and private now. Fails
/// closed: a KB whose collection cannot be read withholds every node.
pub async fn is_withheld(doc_store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    withheld_in(doc_store, kb_id)
        .await
        .is_none_or(|ids| ids.contains(node_id))
}

/// Whether a node's history must be withheld: the node is withheld now, or
/// any version still holding content recorded it private. A version cannot
/// be served without the private text it held, and a node that was private
/// once and deleted since is no longer listed, so its versions decide.
/// A version whose content cannot be decoded counts as private.
pub async fn history_withheld(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    versions: &[mae_sync::kb::history::HistoryEntry],
) -> bool {
    versions_private(versions) || is_withheld(doc_store, kb_id, node_id).await
}

/// Whether any version still holding content recorded the node private. A
/// version whose content cannot be decoded counts as private.
fn versions_private(versions: &[mae_sync::kb::history::HistoryEntry]) -> bool {
    versions.iter().any(|v| match v.node() {
        None => false,
        Some(Ok(n)) => mae_kb::privacy::fields_private(&n.properties, &n.tags),
        Some(Err(_)) => true,
    })
}

/// Whether a binned note (removed from the listing, its document kept until
/// purged) must be left out of the bin's reads: its document is private, or
/// any version recorded it so. Fails closed on a document or history that
/// cannot be read. An E2E KB's bin rows carry no cleartext title.
pub async fn binned_withheld(doc_store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    if node_kb_is_e2e(doc_store, kb_id).await {
        return false;
    }
    let doc = mae_sync::kb_node_doc_name(kb_id, node_id);
    if doc_store.has_durable_doc(&doc).await && node_doc_private(doc_store, &doc).await {
        return true;
    }
    purged_withheld(doc_store, kb_id, node_id).await
}

/// Whether a purged note's record must be left out: any version recorded it
/// private. Fails closed on a history that cannot be read. Limit, stated: a
/// purged note none of whose versions still holds content is judged public.
pub async fn purged_withheld(doc_store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    match doc_store.history_list(kb_id, node_id).await {
        Ok(versions) => versions_private(&versions),
        Err(e) => {
            tracing::warn!(kb_id, node_id, error = %e, "private view: history unreadable; withheld");
            true
        }
    }
}

/// Whether a write by `writer` to node `node_id` of `kb_id` must be refused:
/// the note is private (withheld if listed; its stored document says so if
/// not, since a write could untag it and a manifest add then list it), and
/// `writer` did not write its latest update.
///
/// While a note is private only its latest writer may write it, so that is
/// whoever made it private: the editor releasing it (its held updates,
/// design C1, which may end by removing the tag), or the person who marked it
/// in a browser. Anyone else's write is refused: it would subscribe them to
/// the note, and one that removed the mark would make it readable to them.
/// Fails closed: a record that cannot say who wrote last refuses.
pub async fn write_refused(
    doc_store: &DocStore,
    kb_id: &str,
    node_id: &str,
    writer: &crate::doc_editors::Writer<'_>,
) -> bool {
    let doc = mae_sync::kb_node_doc_name(kb_id, node_id);
    let private = is_withheld(doc_store, kb_id, node_id).await
        || (doc_store.has_durable_doc(&doc).await
            && !node_kb_is_e2e(doc_store, kb_id).await
            && node_doc_private(doc_store, &doc).await);
    private && !wrote_last(doc_store, &doc, writer).await
}

/// Whether `writer` is among those who wrote `doc`'s latest update, by the
/// daemon's editor record (ADR-113 D3), which outlives a restart.
async fn wrote_last(
    doc_store: &DocStore,
    doc: &str,
    writer: &crate::doc_editors::Writer<'_>,
) -> bool {
    let high = match doc_store.wal_high_water(doc).await {
        Ok(h) if h > 0 => h,
        _ => return false,
    };
    match doc_store.editors_since_wal(doc, high - 1).await {
        Ok(crate::doc_editors::EditorsSince::Known(rows)) => {
            let keys = writer.keys();
            rows.iter()
                .any(|r| keys.iter().any(|(k, e)| *k == r.kind && *e == r.editor))
        }
        _ => false,
    }
}

/// Whether `kb/join`, which hands the joiner a replica of the whole KB, must
/// be refused: a replica carries every node's id and title in its manifest
/// and every node's document, and cannot leave a private one out. A KB that
/// holds one is not replicated to anyone; its readers still read it through
/// `kb/query` and the live site, which withhold the note.
///
/// The same holds for every other replica: the collection's raw reads
/// (`deny_kb_doc_read`), its live updates ([`withdraw_if_withheld`]) and the
/// mesh. Fails closed: a collection that cannot be read is replicated to no
/// one.
pub async fn replica_refused(doc_store: &DocStore, kb_id: &str) -> bool {
    withheld_in(doc_store, kb_id)
        .await
        .is_none_or(|ids| !ids.is_empty())
}

/// Whether an update to KB document `doc` may not be sent to anyone, and if
/// so, every session's subscription to it dropped: the one gate every
/// broadcast of a KB document's update passes through.
///
/// - A node document: the note is private now (the update may be the one
///   that made it so, and carry new text with the tag). Not judged for an
///   end-to-end-encrypted KB, whose fields the daemon cannot read.
/// - A collection document: the KB holds a private note, so a manifest
///   change could name it ([`replica_refused`]).
/// - Any other document: never withheld here.
///
/// @ai-caution: [security] Every `EditorEvent::SyncUpdate` broadcast of a KB
/// document calls this first, and sends nothing when it answers true; a new
/// broadcast site that skips it serves a private note live.
pub async fn withdraw_if_withheld(
    doc_store: &DocStore,
    broadcaster: &mae_mcp::broadcast::SharedBroadcaster,
    doc: &str,
) -> bool {
    let withheld = match mae_sync::DocAddress::parse(doc) {
        Some(mae_sync::DocAddress::KbNode { kb_id, .. }) => {
            !node_kb_is_e2e(doc_store, &kb_id).await && node_doc_private(doc_store, doc).await
        }
        Some(mae_sync::DocAddress::KbCollection { kb_id }) => {
            replica_refused(doc_store, &kb_id).await
        }
        _ => false,
    };
    if withheld {
        broadcaster
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unsubscribe_doc_all(doc);
    }
    withheld
}

/// Whether a node's KB is end-to-end encrypted. A collection that cannot be
/// read is not taken as E2E, so its node is judged (and, if undecodable,
/// withheld).
async fn node_kb_is_e2e(doc_store: &DocStore, kb_id: &str) -> bool {
    match crate::collab_handler::load_collection(doc_store, kb_id).await {
        Ok(coll) => crate::collab_handler::kb_is_e2e(doc_store, kb_id, &coll).await,
        Err(_) => false,
    }
}

/// Whether `node_doc`, as stored now, is a private note: what a write path
/// asks before broadcasting the update it just applied. Fail closed: a
/// document that cannot be read or decoded counts as private. Not for an E2E
/// KB, whose fields the daemon cannot read; its caller skips it.
pub async fn node_doc_private(doc_store: &DocStore, node_doc: &str) -> bool {
    let Ok(state) = doc_store.encode_state(node_doc).await else {
        return true;
    };
    match KbNodeDoc::from_bytes(&state) {
        Ok(doc) => mae_kb::privacy::fields_private(&doc.properties(), &doc.tags()),
        Err(_) => true,
    }
}
