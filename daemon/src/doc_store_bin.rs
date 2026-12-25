//! ADR-125 D1, D4: the bin's hook on every write to a KB's collection.
//!
//! **Where it runs.** In `DocStore::apply_locked` and `replace_doc`, beside the
//! delete guard (`doc_store_delete_guard`), which already sees every write that
//! changes a KB's node list: the hub's `kb/collection_node_add`/`_remove`, a
//! client's raw sync of the collection, `sync/share`, and a mesh relay.
//!
//! **What it does.** It compares the node list before and after the write:
//! - each node the write unlists gets a bin row (who, from the verified writer;
//!   when, from the daemon clock; its title and version as its stored
//!   document holds them, and the link count a hub delete counted);
//! - each binned node the write re-lists is a restore, allowed only to the KB's
//!   owner, or to the principal that deleted it until its undo window ends. Any
//!   other re-listing refuses the whole write (`StorageError::InBin`), which the
//!   caller turns back like any refused write: nothing is logged.
//!
//! The rows go into the write's own WAL transaction (`EditStamp::bin`), so a
//! node is never unlisted without a row, nor restored with one left behind.
//!
//! **What it reads.** Only storage: the collection as stored is the state before
//! this write (nothing reaches the WAL unacknowledged), and a removed node's
//! title and version are read from its stored document. It takes no other document's lock,
//! so it adds no lock ordering. A failed read refuses (fail closed): a delete
//! whose row cannot be filled, or a restore whose right cannot be checked.
//!
//! @ai-caution: [security] Decide the owner from the collection as it was
//! BEFORE the write, never after: a raw sync could otherwise grant itself the
//! role in the same write that re-lists the node.

use std::collections::{BTreeMap, BTreeSet};

use mae_sync::kb::{KbCollectionDoc, Role};
use mae_sync::text::TextSync;

use super::DocStore;
use crate::doc_editors::{Attribution, Writer};
use crate::node_bin::{
    self, BinChange, BinRow, HashOf, PurgeCursor, PurgeOutcome, PurgeRecord, Restorer,
};
use crate::storage::StorageError;

/// A collection's node list (id → listing title) before a write.
pub(super) struct BinBaseline {
    kb: String,
    before: BTreeMap<String, String>,
}

impl DocStore {
    /// Before a write to KB `kb`'s collection (`None`: not a collection).
    pub(super) fn bin_baseline(&self, kb: Option<&str>, sync: &TextSync) -> Option<BinBaseline> {
        Some(BinBaseline {
            kb: kb?.to_string(),
            before: KbCollectionDoc::nodes_in(sync.doc()),
        })
    }

    /// What the write that left the collection as `after` does to the bin, or
    /// the refusal of a re-listing `by` may not make. `now` is the write's own
    /// time (its stamp, unix seconds): a row's `deleted_at` is the time its
    /// WAL record carries.
    pub(super) async fn bin_change(
        &self,
        base: Option<BinBaseline>,
        after: &TextSync,
        by: &Writer<'_>,
        now: u64,
    ) -> Result<BinChange, StorageError> {
        let Some(base) = base else {
            return Ok(BinChange::default());
        };
        let now_ids = KbCollectionDoc::node_ids_in(after.doc());
        let before: BTreeSet<&String> = base.before.keys().collect();
        let added: Vec<String> = now_ids
            .iter()
            .filter(|id| !before.contains(id))
            .cloned()
            .collect();
        let removed: Vec<&String> = before
            .into_iter()
            .filter(|id| !now_ids.contains(*id))
            .collect();
        let mut change = BinChange {
            kb_id: base.kb.clone(),
            ..BinChange::default()
        };
        if !added.is_empty() {
            change.restored = self.restores(&base.kb, &added, by, now).await?;
        }
        // Read only when the write unlists something: most writes do not.
        let e2e = !removed.is_empty() && self.state_is_e2e(&base.kb, &after.encode_state()).await;
        for id in removed {
            let doc = self.stored_node(&base.kb, id).await?;
            change.binned.push(BinRow {
                kb_id: base.kb.clone(),
                node_id: id.clone(),
                title: bin_title(e2e, doc.as_ref(), base.before.get(id)),
                version: doc.as_ref().map(|n| n.version()),
                deleted_by: node_bin::deleted_by(by),
                deleted_at: now,
                incoming_links: removal_links(by, id),
            });
        }
        Ok(change)
    }

    /// The binned ids among `added`, each one a restore `by` may make; else
    /// the refusal of the first it may not.
    async fn restores(
        &self,
        kb: &str,
        added: &[String],
        by: &Writer<'_>,
        now: u64,
    ) -> Result<Vec<String>, StorageError> {
        let rows = self.storage.bin_rows(kb, added).await?;
        let maintainer = matches!(by.by, Attribution::Internal(w) if maintains_binned_documents(w));
        if !maintainer {
            let unbinned: Vec<String> = added
                .iter()
                .filter(|id| !rows.iter().any(|r| &r.node_id == *id))
                .cloned()
                .collect();
            self.refuse_purged(kb, &unbinned).await?;
        }
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let policy = self.bin_policy;
        let restorer = self.restorer(kb, by).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            if !policy.may_restore(&row, &restorer, now) {
                tracing::warn!(kb_id = %kb, node_id = %row.node_id,
                    "refused a write re-listing a node in the bin");
                return Err(StorageError::InBin {
                    undo_until: Some(policy.undo_until(&row)),
                    kb_id: row.kb_id,
                    node_id: row.node_id,
                    deleted_at: row.deleted_at,
                });
            }
            out.push(row.node_id);
        }
        Ok(out)
    }

    /// The bin rows of KB `kb` among `node_ids` (ADR-125), as storage holds them.
    pub async fn bin_rows(
        &self,
        kb: &str,
        node_ids: &[String],
    ) -> Result<Vec<BinRow>, StorageError> {
        self.storage.bin_rows(kb, node_ids).await
    }

    /// A page of KB `kb`'s bin (ADR-125 D6), only `deleted_by`'s when given.
    pub async fn bin_page(
        &self,
        kb: &str,
        after: Option<&crate::node_bin::BinCursor>,
        limit: u32,
        deleted_by: Option<&str>,
    ) -> Result<Vec<BinRow>, StorageError> {
        self.storage.bin_page(kb, after, limit, deleted_by).await
    }

    /// ADR-125 D5: purge `row`'s node, if `row` is still its bin row, recording
    /// `purged_by` at `now`. The node's document is hashed for the record
    /// (canonically, unless `e2e`, or unless it does not read as the node), then
    /// dropped from memory and storage with its history content, in one
    /// transaction with the record. The caller has decided who may purge.
    ///
    /// @ai-caution: [data-loss] Held under the document's replace gate, written:
    /// an apply and a compaction take it read, so none is in flight, and none
    /// can write a snapshot of the old content back after the purge.
    pub async fn purge_binned(
        &self,
        row: &BinRow,
        e2e: bool,
        purged_by: &str,
        now: u64,
    ) -> Result<(PurgeOutcome, PurgeRecord), StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(&row.kb_id, &row.node_id);
        let _gate = self.replace_gate(&doc_name).write().await;
        // G1.2: a purge destroys content, which nobody does on a read-only KB.
        self.refuse_if_read_only(&doc_name).await?;
        // A failed lookup stops the purge: the record would hash the node's
        // content as empty.
        let state = match self.try_has_durable_doc(&doc_name).await? {
            false => Vec::new(),
            true => {
                let entry = self.get_or_create(&doc_name).await?;
                let doc = entry.lock().await;
                doc.sync.encode_state()
            }
        };
        let hash = content_hash(&state, &row.node_id, e2e);
        let record = PurgeRecord::of(row, purged_by, now, hash);
        // Out of memory before and after: the gate keeps writers and
        // compaction out, but not a reader, which may load the old state again
        // until the purge commits. A failed purge only means the next reader
        // loads it from storage again.
        self.docs.write().await.remove(&doc_name);
        #[cfg(test)]
        Self::pause_at(&self.pauses.purge).await;
        let outcome = self.storage.bin_purge(row, &doc_name, &record).await?;
        if outcome == PurgeOutcome::Purged {
            self.docs.write().await.remove(&doc_name);
            self.note_kb_write(&doc_name);
            self.forget_ephemeral_editors(&doc_name).await;
        }
        Ok((outcome, record))
    }

    /// A page of KB `kb`'s purge records (ADR-125 D6), newest first.
    pub async fn bin_purges_page(
        &self,
        kb: &str,
        after: Option<PurgeCursor>,
        limit: u32,
    ) -> Result<Vec<(PurgeCursor, PurgeRecord)>, StorageError> {
        self.storage.bin_purges_page(kb, after, limit).await
    }

    /// ADR-125 D3: refuse a write to the document of a node in the bin, by
    /// anyone but the daemon itself (a migration moves binned nodes too). A
    /// failed read refuses.
    pub(super) async fn refuse_binned_edit(
        &self,
        doc_name: &str,
        by: &Writer<'_>,
    ) -> Result<(), StorageError> {
        if let Attribution::Internal(w) = by.by {
            if maintains_binned_documents(w) {
                return Ok(());
            }
        }
        let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
            mae_sync::DocAddress::parse(doc_name)
        else {
            return Ok(());
        };
        let rows = self
            .storage
            .bin_rows(&kb_id, std::slice::from_ref(&node_id))
            .await?;
        match rows.into_iter().next() {
            Some(row) => Err(StorageError::InBin {
                kb_id,
                node_id,
                deleted_at: row.deleted_at,
                undo_until: None,
            }),
            None => self.refuse_purged(&kb_id, &[node_id]).await,
        }
    }

    /// ADR-125 Amendment 2: refuse a write naming a purged node among `ids`
    /// (an edit of its document, or a re-listing). The caller has already let
    /// the daemon's own maintainers through. Decided by the purge record
    /// alone, never by whether the document exists: a refused write can leave
    /// an empty document in memory that a later compaction would store.
    async fn refuse_purged(&self, kb: &str, ids: &[String]) -> Result<(), StorageError> {
        match self.storage.purged_nodes(kb, ids).await?.into_iter().next() {
            None => Ok(()),
            Some((node_id, purged_at)) => {
                tracing::warn!(kb_id = %kb, node_id = %node_id,
                    "refused a write to a purged node");
                Err(StorageError::Purged {
                    kb_id: kb.to_string(),
                    node_id,
                    purged_at,
                })
            }
        }
    }

    /// [`Self::bin_change`] for a replace of KB `kb`'s collection (`None`:
    /// not a collection) from the stored `before` (`None`: none yet) by `probe`.
    pub(super) async fn replacing_bin_change(
        &self,
        kb: Option<&str>,
        before: Option<&[u8]>,
        probe: &TextSync,
        by: &Writer<'_>,
        now: u64,
    ) -> Result<BinChange, StorageError> {
        let (Some(_), Some(before)) = (kb, before) else {
            return Ok(BinChange::default());
        };
        let mut old = TextSync::empty_relay();
        old.apply_update(before)
            .map_err(|e| StorageError::Sqlite(format!("bin: stored state: {e}")))?;
        let base = self.bin_baseline(kb, &old);
        self.bin_change(base, probe, by, now).await
    }

    /// Who `by` is to the restore rule: the owner is decided on the
    /// collection as stored, i.e. before this write (see the module's caution).
    async fn restorer<'w>(&self, kb: &str, by: &Writer<'w>) -> Result<Restorer<'w>, StorageError> {
        let Some(principal) = node_bin::writer_principal(by) else {
            return Ok(match by.by {
                Attribution::Internal(_) | Attribution::Unauthenticated => Restorer::Trusted,
                // writer_principal names every other writer
                Attribution::Principal(_) | Attribution::MeshPeer(_) => Restorer::Member {
                    principal: "",
                    owner: false,
                },
            });
        };
        let doc_name = format!("kbc:{kb}");
        let Some((stored, _)) = self.load_from_storage(&doc_name).await? else {
            return Ok(Restorer::Member {
                principal,
                owner: false,
            });
        };
        let coll = KbCollectionDoc::from_bytes(&stored.encode_state())
            .map_err(|e| StorageError::Sqlite(format!("bin: stored collection: {e}")))?;
        let (role, _) = crate::collab_handler::member_role(self, kb, &coll, principal).await;
        Ok(Restorer::Member {
            principal,
            owner: role == Some(Role::Owner),
        })
    }

    /// A node's version as stored, `None` when there is none to read (no
    /// document, or one the daemon cannot read as a node: E2E ciphertext).
    async fn stored_node(
        &self,
        kb: &str,
        node: &str,
    ) -> Result<Option<mae_sync::kb::KbNodeDoc>, StorageError> {
        let doc_name = mae_sync::DocAddress::KbNode {
            kb_id: kb.to_string(),
            node_id: node.to_string(),
        }
        .to_doc_name();
        let Some((sync, _)) = self.load_from_storage(&doc_name).await? else {
            return Ok(None);
        };
        Ok(mae_sync::kb::KbNodeDoc::from_bytes(&sync.encode_state()).ok())
    }
}

/// A bin row's title (ADR-125 D1): the title the node's document held at
/// deletion. The listing's title is written once, when a node is added, and
/// no rename refreshes it, so it is only the fallback for a node with no
/// readable document. Always empty on an E2E KB, whose document title is
/// ciphertext and whose listing carries none.
fn bin_title(e2e: bool, doc: Option<&mae_sync::kb::KbNodeDoc>, listed: Option<&String>) -> String {
    match (e2e, doc) {
        (true, _) => String::new(),
        (false, Some(d)) => d.title(),
        (false, None) => listed.cloned().unwrap_or_default(),
    }
}

/// The link count a hub delete of `node` counted, if this write is that delete.
fn removal_links(by: &Writer<'_>, node: &str) -> Option<u64> {
    match by.manifest_op {
        Some(op) if op.title.is_none() && op.node_id == node => by.removal_links,
        // an unsigned hub delete (the switch is off) has no manifest op
        None => by.removal_links,
        Some(_) => None,
    }
}

/// A purge record's hash of a node's stored `state` (ADR-125 D5): of its
/// canonical `maenode/v1` encoding when it reads as `node_id` on a plaintext
/// KB, the encoding a revision's `source_sha256` uses; else of the stored
/// state itself, and the record says so.
fn content_hash(state: &[u8], node_id: &str, e2e: bool) -> (String, HashOf) {
    use sha2::{Digest, Sha256};
    let node = (!e2e)
        .then(|| mae_sync::kb::KbNodeDoc::from_bytes(state).ok())
        .flatten()
        .map(|n| n.materialize())
        .filter(|n| n.id == node_id);
    match node {
        Some(n) => {
            let bytes = mae_sync::kb::history::encode_content(&n);
            (hex::encode(Sha256::digest(bytes)), HashOf::Canonical)
        }
        None => (hex::encode(Sha256::digest(state)), HashOf::Ciphertext),
    }
}

/// Whether daemon writer `w` may write a binned node's document. The
/// operator's and the daemon's own maintenance move or reinstall documents
/// whatever their state; a rollback is written by the daemon but asked for
/// by a member, so it is refused like that member's own edit would be.
/// Exhaustive, so a new writer is decided here rather than exempted by
/// default.
fn maintains_binned_documents(w: crate::doc_editors::InternalWriter) -> bool {
    use crate::doc_editors::InternalWriter::*;
    match w {
        CollectionMigration | DocAddressMigration | CheckpointRestore | ControlSocket
        | Scheduler | Seed | OperatorMembership | OperatorRename => true,
        HistoryRollback => false,
    }
}
