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

/// A KB's withheld ids, and the attachment hashes only they reference.
#[derive(Clone, Default)]
struct Judged {
    ids: Ids,
    blobs: Ids,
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

/// The attachment hashes that withheld nodes reference and no other listed
/// node does: a download of one answers as for an absent blob. A hash a
/// public node also references is served, since that node shows it.
///
/// Limit, stated: judged on each node's current document. A hash only a
/// private node's earlier version held, or a node that does not decode,
/// contributes nothing here.
pub async fn private_blobs(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Arc<BTreeSet<String>> {
    judge(doc_store, kb_id, coll).await.blobs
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
    for (node_id, _) in coll.list_nodes() {
        let name = mae_sync::kb_node_doc_name(kb_id, &node_id);
        let private = match doc_store.encode_state_and_sv(&name).await {
            Ok((state, _)) => match KbNodeDoc::from_bytes(&state) {
                Ok(doc) => {
                    let private = mae_kb::privacy::fields_private(&doc.properties(), &doc.tags());
                    let refs = if private {
                        &mut private_refs
                    } else {
                        &mut public_refs
                    };
                    refs.extend(doc.referenced_hashes().unwrap_or_default());
                    private
                }
                Err(_) => true,
            },
            // No document: no content to withhold, and every reader answers
            // for it as missing already.
            Err(StorageError::DurableDocMissing(_)) => false,
            Err(e) => {
                tracing::warn!(kb_id, node_id = %node_id, error = %e, "private view: a node could not be read; withheld");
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

/// Whether `node_id` of `kb_id` is withheld: listed and private now. A KB
/// that cannot be loaded withholds nothing here, since every reader refuses
/// it first.
pub async fn is_withheld(doc_store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    match crate::collab_handler::load_collection(doc_store, kb_id).await {
        Ok(coll) => withheld(doc_store, kb_id, &coll).await.contains(node_id),
        Err(_) => false,
    }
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
    versions.iter().any(|v| match v.node() {
        None => false,
        Some(Ok(n)) => mae_kb::privacy::fields_private(&n.properties, &n.tags),
        Some(Err(_)) => true,
    }) || is_withheld(doc_store, kb_id, node_id).await
}

/// Whether `kb/join`, which hands the joiner a replica of the whole KB, must
/// be refused: a replica carries every node's id and title in its manifest
/// and every node's document, and cannot leave a private one out. A KB that
/// holds one is not replicated to anyone; its readers still read it through
/// `kb/query` and the live site, which withhold the note.
pub async fn replica_refused(doc_store: &DocStore, kb_id: &str) -> bool {
    match crate::collab_handler::load_collection(doc_store, kb_id).await {
        Ok(coll) => !withheld(doc_store, kb_id, &coll).await.is_empty(),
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
