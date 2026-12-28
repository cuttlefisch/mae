//! Storage backend trait + SQLite implementation.
//!
//! WAL-first persistence: every sync update is appended to the WAL before
//! being applied in memory. Periodic compaction writes a full snapshot and
//! trims the WAL.
//!
//! Uses the `sqlite` crate (same native library as CozoDB) to avoid
//! `links = "sqlite3"` conflicts with rusqlite.

use std::path::Path;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tracing::{debug, info, warn};

use crate::doc_editors::{EditStamp, EditorKind, EditorsSince};
use mae_sync::kb::history::{HistoryEntry, HistoryKey, SignedHead, Tip};

#[path = "storage_bin.rs"]
mod bin;
#[path = "storage_bin_purge.rs"]
mod bin_purge;
#[path = "storage_editor_record.rs"]
mod editor_record;
#[path = "storage_history.rs"]
mod history;
#[path = "storage_kb_anchor.rs"]
mod kb_anchor;
pub use kb_anchor::AnchorSource;
#[path = "storage_kb_incarnation.rs"]
mod kb_incarnation;
pub use kb_incarnation::IncarnationChange;
/// A fresh non-zero incarnation other than `current`.
pub fn fresh_incarnation_unlike(current: u64) -> u64 {
    kb_incarnation::fresh_unlike(current)
}
#[path = "storage_kb_withdrawn.rs"]
mod kb_withdrawn;
#[path = "storage_kb_writers.rs"]
mod kb_writers;
#[path = "storage_node_anchor.rs"]
mod node_anchor;
#[path = "storage_seed_record.rs"]
mod seed_record;
#[path = "storage_seed_update.rs"]
mod seed_update;
#[path = "storage_writer.rs"]
mod writer;

pub use history::{AfterCut, Checkpoint, Listed};
pub use seed_record::{SeedNodeRow, SeedRecord};
pub use seed_update::{SeedRemoved, SeedUpdate, SeedUpdateNode};
pub use writer::{inspect_store, CheckpointPolicy, StorageHealth, StoreInspection};
use writer::{Checkpointer, WriteConn, WriterLock};

/// Errors from storage operations.
#[derive(Debug)]
#[allow(dead_code)] // Io variant reserved for future backends
pub enum StorageError {
    Sqlite(String),
    Io(String),
    /// A durable document (a KB node or collection — see `is_durable_doc`) does
    /// not exist, and the access that asked for it is not one that may create
    /// one (ADR-105).
    ///
    /// A distinct variant rather than a stringly-typed `Sqlite`, because callers
    /// branch on it: "this KB is not here" is an ordinary answer for a read and a
    /// hard error for a write, and neither is a storage fault.
    DurableDocMissing(String),
    /// An update would take a document's payload (a KB node's body, or a text
    /// document's content) over `[collab.sync] max_document_size_bytes`
    /// (ADR-109 D6). Refused before it is logged or applied, so nothing changes.
    TooLarge {
        doc: String,
        size: usize,
        limit: usize,
    },
    /// A write to `kbc:{kb_id}` would switch the KB to end-to-end encryption
    /// while this daemon holds plaintext the switch would leave readable
    /// (ADR-116 Amendment 1, ADR-113 O17). Refused whole, before it is logged,
    /// so the collection is left as it was. See `doc_store_e2e_switch`.
    E2eSwitchRefused {
        kb_id: String,
        held: PlaintextHeld,
    },
    /// A write to `kbc:{kb_id}` would set the collection's E2E display flag
    /// while the KB's signed op-log, read under its content anchor, does not
    /// hold the owner's `SetEncryption("e2e")` (ADR-039 D2, #1111): a switch
    /// to E2E is the owner's signed op, never the unsigned flag. Refused whole,
    /// before it is logged. See `doc_store_e2e_switch`.
    UnsignedE2eSwitch {
        kb_id: String,
    },
    /// A write to `kbc:{kb_id}` would remove `nodes` from the KB, and each
    /// holds a publication-review revision: a controlled document is never
    /// deleted, only derogated (ADR-113 E7). Refused whole, before it is
    /// logged. `nodes` empty: whether they hold one could not be read.
    NodeHasRevisions {
        kb_id: String,
        nodes: Vec<String>,
    },
    /// A write to a document of KB `kb_id`, which the operator made read-only
    /// (G1.2), by a writer other than its seed or the operator's own
    /// membership and rename commands. Refused whole, before it is logged.
    KbReadOnly {
        kb_id: String,
    },
    /// KB `kb_id` cannot be made writable now: a seed update is running on
    /// it and relies on nothing else writing it until it finishes (G1.1a).
    ReadOnlyPinned {
        kb_id: String,
    },
    /// A session's write to `kbc:{kb_id}` would change the KB's node list while
    /// the hub requires signed ops: the node list changes only through a signed
    /// manifest op (ADR-036 Amendment 2, G3). Refused whole, before it is
    /// logged. See `doc_store_node_list_guard`.
    UnsignedNodeListChange {
        kb_id: String,
    },
    /// A write that restores a version names `base_seq` as the node's latest
    /// version, and the latest is now `latest` (ADR-116 Amendment 2). Checked
    /// in the write's own transaction, so two restores from the same base
    /// cannot both land. Refused whole, before it is logged.
    HistoryMoved {
        base_seq: u64,
        latest: u64,
    },
    /// ADR-125: `node_id` of KB `kb_id` is in the bin. A write re-listing it
    /// by a writer that may not restore it (D4: not the owner, nor its
    /// deleter inside `undo_until`), or editing it (D3, `undo_until` `None`).
    /// Refused whole, before it is logged.
    InBin {
        kb_id: String,
        node_id: String,
        deleted_at: u64,
        undo_until: Option<u64>,
    },
    /// ADR-125 Amendment 2: `node_id` of KB `kb_id` was purged at
    /// `purged_at`. A member's write editing it or re-listing it is refused
    /// whole, before it is logged, on every path: otherwise a client holding
    /// the old document would quietly undo the purge.
    Purged {
        kb_id: String,
        node_id: String,
        purged_at: u64,
    },
}

/// What a refused switch to E2E would have left readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaintextHeld {
    /// Publication-review revisions, whose frozen sources are plaintext and
    /// are never deleted (ADR-113 D1, E7).
    Revisions,
    /// Version history that still holds content (ADR-116).
    History,
    /// Bin rows holding a title (ADR-125 Amendment 3). Restoring those
    /// nodes clears them: the switch then encrypts their documents.
    Bin,
    /// Purge records holding a title, which are never deleted (ADR-125
    /// Amendment 3), as revisions are not.
    Purges,
    /// Neither could be read. Refused rather than allowed: a switch the
    /// daemon cannot check is not one it may let through. The cause is logged
    /// server-side, never returned to the client.
    Unreadable,
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(msg) => write!(f, "sqlite: {msg}"),
            Self::Io(msg) => write!(f, "io: {msg}"),
            Self::DurableDocMissing(doc) => write!(f, "no such document: {doc}"),
            Self::TooLarge { doc, size, limit } => write!(
                f,
                "{doc} would hold {size} bytes, over the {limit}-byte limit \
                 ([collab.sync] max_document_size_bytes)"
            ),
            Self::NodeHasRevisions { kb_id, nodes } if nodes.is_empty() => write!(
                f,
                "KB '{kb_id}': a node could not be removed: whether it holds a \
                 publication-review revision could not be checked"
            ),
            Self::InBin {
                node_id,
                undo_until: Some(_),
                ..
            } => write!(f, "node {node_id} is in the bin; the owner restores it"),
            Self::InBin { node_id, .. } => write!(
                f,
                "node {node_id} is in the bin; restore it before editing it"
            ),
            Self::Purged { node_id, .. } => write!(
                f,
                "node {node_id} was purged; it cannot be edited or listed again"
            ),
            Self::HistoryMoved { base_seq, latest } => write!(
                f,
                "the restore was asked from version {base_seq}, but the latest version is {latest}"
            ),
            Self::KbReadOnly { kb_id } => write!(
                f,
                "KB '{kb_id}' is read-only: its content changes only through its seed \
                 (mae-daemon kb set-writers)"
            ),
            Self::ReadOnlyPinned { kb_id } => write!(
                f,
                "KB '{kb_id}' stays read-only while a seed update runs on it: try again \
                 when it finishes"
            ),
            Self::UnsignedNodeListChange { kb_id } => write!(
                f,
                "a raw write to KB '{kb_id}''s collection may not change its node list: add or \
                 remove a node with kb/collection_node_add or kb/collection_node_remove and a \
                 signed manifest op (ADR-036 Amendment 2)"
            ),
            Self::UnsignedE2eSwitch { kb_id } => write!(
                f,
                "KB '{kb_id}' switches to end-to-end encryption only by its owner's signed \
                 SetEncryption op; the unsigned encryption flag alone is refused (ADR-039 D2)"
            ),
            Self::NodeHasRevisions { kb_id, nodes } => write!(
                f,
                "a node with a revision is never deleted; derogate it (KB '{kb_id}': {})",
                nodes.join(", ")
            ),
            Self::E2eSwitchRefused { kb_id, held } => match held {
                PlaintextHeld::Revisions => write!(
                    f,
                    "KB '{kb_id}' cannot switch to end-to-end encryption: it holds \
                     publication-review revisions, whose frozen sources are plaintext and are \
                     kept for good"
                ),
                PlaintextHeld::History => write!(
                    f,
                    "KB '{kb_id}' cannot switch to end-to-end encryption while its version \
                     history holds plaintext content"
                ),
                PlaintextHeld::Bin => write!(
                    f,
                    "KB '{kb_id}' cannot switch to end-to-end encryption while its bin holds \
                     plaintext titles; restore those nodes first (purging them would keep \
                     their titles in the purge record for good)"
                ),
                PlaintextHeld::Purges => write!(
                    f,
                    "KB '{kb_id}' cannot switch to end-to-end encryption: its purge record \
                     holds plaintext titles, and is kept for good"
                ),
                PlaintextHeld::Unreadable => write!(
                    f,
                    "KB '{kb_id}' cannot switch to end-to-end encryption: what it holds could \
                     not be checked"
                ),
            },
        }
    }
}

impl std::error::Error for StorageError {}

/// Commit `done`'s transaction, or roll it back. A COMMIT that fails is rolled
/// back too: SQLite can keep the transaction open after a failed COMMIT (on
/// SQLITE_BUSY and on a deferred constraint), and a pooled connection left so
/// would carry its writes into whichever transaction next uses it.
fn finish_txn<T>(
    conn: &sqlite::Connection,
    done: Result<T, StorageError>,
) -> Result<T, StorageError> {
    match done.and_then(|v| conn.execute("COMMIT").map(|()| v).map_err(Into::into)) {
        Ok(v) => Ok(v),
        Err(e) => {
            let _ = conn.execute("ROLLBACK");
            Err(e)
        }
    }
}

impl From<sqlite::Error> for StorageError {
    fn from(e: sqlite::Error) -> Self {
        StorageError::Sqlite(e.to_string())
    }
}

/// State loaded for a single document.
pub struct DocumentState {
    /// Full state from last compaction snapshot (if any).
    pub snapshot: Option<Vec<u8>>,
    /// WAL entries since the snapshot.
    pub wal_tail: Vec<WalEntry>,
}

/// A single WAL entry.
#[allow(dead_code)] // client_id used for audit logging in future
pub struct WalEntry {
    pub id: u64,
    pub update: Vec<u8>,
    pub client_id: Option<u64>,
}

/// Trait for pluggable persistence backends.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Append an update to the WAL and record who applied it (ADR-113 D3), as one
    /// atomic write: either both persist or neither does. Returns the assigned
    /// sequence ID.
    ///
    /// There is no unattributed variant. An update that persists without its
    /// editor would drop out of ADR-113's author set, letting that author approve
    /// their own revision — so attribution is part of durability, not a log line.
    async fn wal_append(
        &self,
        doc_name: &str,
        update: &[u8],
        client_id: Option<u64>,
        by: &EditStamp,
    ) -> Result<u64, StorageError>;

    /// ADR-125: the bin rows of `kb_id` among `node_ids`. A backend that never
    /// writes bin rows (its `wal_append` ignores `EditStamp::bin`) has none to
    /// read, which is what the default answers.
    async fn bin_rows(
        &self,
        _kb_id: &str,
        _node_ids: &[String],
    ) -> Result<Vec<crate::node_bin::BinRow>, StorageError> {
        Ok(Vec::new())
    }

    /// What plaintext titles KB `kb_id`'s bin holds (ADR-125 Amendment 3):
    /// `Purges` when its purge record holds one (checked first: it is kept
    /// for good), else `Bin` when a bin row does, else `None`. No default:
    /// a backend that did not answer would let the E2E switch through.
    async fn bin_plaintext(&self, kb_id: &str) -> Result<Option<PlaintextHeld>, StorageError>;

    /// ADR-125 D6: a page of `kb_id`'s bin in node-id order (see `bin_rows`
    /// for the default).
    async fn bin_page(
        &self,
        _kb_id: &str,
        _after: Option<&crate::node_bin::BinCursor>,
        _limit: u32,
        _deleted_by: Option<&str>,
    ) -> Result<Vec<crate::node_bin::BinRow>, StorageError> {
        Ok(Vec::new())
    }

    /// ADR-125 D5: purge `expect`'s node (its document `doc_name`) and append
    /// `record`, in one transaction, if `expect` is still its bin row. A
    /// backend that keeps no bin has nothing to purge.
    async fn bin_purge(
        &self,
        _expect: &crate::node_bin::BinRow,
        _doc_name: &str,
        _record: &crate::node_bin::PurgeRecord,
    ) -> Result<crate::node_bin::PurgeOutcome, StorageError> {
        Ok(crate::node_bin::PurgeOutcome::NotInBin)
    }

    /// ADR-125 Amendment 2: the ids among `node_ids` of KB `kb_id` that were
    /// purged, each with when. A backend that keeps no bin purged none.
    async fn purged_nodes(
        &self,
        _kb_id: &str,
        _node_ids: &[String],
    ) -> Result<Vec<(String, u64)>, StorageError> {
        Ok(Vec::new())
    }

    /// ADR-125 D6: a page of `kb_id`'s purge records, newest first.
    async fn bin_purges_page(
        &self,
        _kb_id: &str,
        _after: Option<crate::node_bin::PurgeCursor>,
        _limit: u32,
    ) -> Result<Vec<(crate::node_bin::PurgeCursor, crate::node_bin::PurgeRecord)>, StorageError>
    {
        Ok(Vec::new())
    }

    /// Who edited `doc_name` after WAL id `after_wal_id` (ADR-113 D3): every
    /// editor whose latest update is after it, or `Incomplete` when the cutoff
    /// precedes the document's record origin. No default: a backend that cannot
    /// answer must not answer "nobody".
    async fn editors_since_wal(
        &self,
        doc_name: &str,
        after_wal_id: u64,
    ) -> Result<EditorsSince, StorageError>;

    /// The largest WAL id `doc_name` has been written at (in the WAL or folded
    /// into its snapshot); 0 if storage has never seen it.
    async fn wal_high_water(&self, doc_name: &str) -> Result<u64, StorageError>;

    /// The editors since a KB node's last version (ADR-116 D2): the session a
    /// handoff is measured against.
    async fn history_session(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Vec<(EditorKind, String)>, StorageError>;

    /// Cut a version of a KB node in its own transaction (a named version, or
    /// the state before a destructive act). `None` when it would repeat the
    /// previous version's content.
    async fn history_cut(
        &self,
        cp: Checkpoint,
        now: i64,
    ) -> Result<Option<HistoryEntry>, StorageError>;

    /// Whether any version in `kb_id`'s history still holds content.
    async fn history_holds_content(&self, kb_id: &str) -> Result<bool, StorageError>;

    /// The nodes of `kb_id` that have history, sorted.
    async fn history_nodes(&self, kb_id: &str) -> Result<Vec<String>, StorageError>;

    /// The KBs that have history, sorted.
    async fn history_kbs(&self) -> Result<Vec<String>, StorageError>;

    /// Every node's latest version in `kb_id`, read as one snapshot.
    async fn history_tips(&self, kb_id: &str) -> Result<Vec<Tip>, StorageError>;

    /// Append a signed head to `head.kb_id`'s head log (ADR-116 D4).
    async fn history_append_head(&self, head: &SignedHead) -> Result<(), StorageError>;

    /// `kb_id`'s latest signed head, if any.
    async fn history_latest_head(&self, kb_id: &str) -> Result<Option<SignedHead>, StorageError>;
    /// `kb_id`'s history key, if it has one that is not released.
    async fn history_key(&self, kb_id: &str) -> Result<Option<HistoryKey>, StorageError>;

    /// Every entry of a KB node's history, in `seq` order.
    async fn history_list(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Vec<HistoryEntry>, StorageError>;

    /// Up to `limit` versions of a KB node with `seq < before` (every version,
    /// without `before`), newest first, without their content.
    async fn history_page(
        &self,
        kb_id: &str,
        node_id: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<Listed>, StorageError>;

    /// Drop `doc_name`'s editor record and origin. For a document whose content
    /// is gone for good (an evicted ephemeral buffer), so the table stays bounded.
    async fn forget_editors(&self, doc_name: &str) -> Result<(), StorageError>;

    /// Load snapshot + WAL tail for a document.
    async fn load_document(&self, doc_name: &str) -> Result<Option<DocumentState>, StorageError>;

    /// Write a compaction snapshot and trim WAL.
    async fn compact(
        &self,
        doc_name: &str,
        state: &[u8],
        up_to_wal_id: u64,
    ) -> Result<(), StorageError>;

    /// List all known documents.
    async fn list_documents(&self) -> Result<Vec<String>, StorageError>;

    /// Fast existence check for a single document. The default scans
    /// `list_documents`; `SqliteBackend` overrides it with an indexed point
    /// lookup so per-read existence guards don't materialize every doc name.
    async fn doc_exists(&self, doc_name: &str) -> Result<bool, StorageError> {
        Ok(self.list_documents().await?.iter().any(|n| n == doc_name))
    }

    /// Delete all data for a document (snapshot + WAL entries).
    async fn delete_document(&self, doc_name: &str) -> Result<(), StorageError>;

    /// How the store's WAL stands (its size, and any ADR-037 scrub still
    /// owed), for `daemon/status`. `None` for a backend with no WAL.
    fn storage_health(&self) -> Option<StorageHealth> {
        None
    }

    /// Load the entire LOCAL per-KB blocklist as `(kb_id, principal)` pairs
    /// (ADR-039 A2, #162). Local self-protection only — never synced to peers.
    /// Default: no durable blocklist (an in-memory-only backend has nothing to load).
    async fn load_blocklist(&self) -> Result<Vec<(String, String)>, StorageError> {
        Ok(Vec::new())
    }

    /// Add `principal` to `kb_id`'s local blocklist (idempotent). Default no-op.
    async fn add_block(&self, _kb_id: &str, _principal: &str) -> Result<(), StorageError> {
        Ok(())
    }

    /// Remove `principal` from `kb_id`'s local blocklist (idempotent). Default no-op.
    async fn remove_block(&self, _kb_id: &str, _principal: &str) -> Result<(), StorageError> {
        Ok(())
    }

    /// Every read-only KB (G1.2). Default: none, for a backend without the
    /// table (test doubles); every real store has it.
    async fn load_read_only_kbs(&self) -> Result<Vec<String>, StorageError> {
        Ok(Vec::new())
    }

    /// Make `kb_id` read-only or writable, logged with `set_by`. A backend
    /// without the table says so rather than pretending it did.
    async fn set_kb_read_only(
        &self,
        _kb_id: &str,
        _read_only: bool,
        _set_by: &str,
    ) -> Result<(), StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not persist read-only KBs".into(),
        ))
    }

    /// Every withdrawn KB (G3.3). Default: none, for a backend without the
    /// table (test doubles); every real store has it.
    async fn load_withdrawn_kbs(&self) -> Result<Vec<String>, StorageError> {
        Ok(Vec::new())
    }

    /// Withdraw `kb_id` or restore it, logged with `set_by` and `reason`;
    /// whether anything changed. A backend without the table says so rather
    /// than pretending it did.
    async fn set_kb_withdrawn(
        &self,
        _kb_id: &str,
        _withdrawn: bool,
        _set_by: &str,
        _reason: &str,
    ) -> Result<bool, StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not persist withdrawn KBs".into(),
        ))
    }

    /// Every KB whose incarnation was ever set, with its value; a KB not
    /// listed is at 0, "never restored". Default: none, for a backend without
    /// the table (test doubles); every real store has it.
    async fn load_kb_incarnations(&self) -> Result<Vec<(String, u64)>, StorageError> {
        Ok(Vec::new())
    }

    /// Set `kb_id`'s incarnation to `value` (never 0), logged with `set_by`
    /// and `reason`. A backend without the table says so rather than
    /// pretending it did.
    async fn set_kb_incarnation(
        &self,
        _kb_id: &str,
        _value: u64,
        _set_by: &str,
        _reason: &str,
    ) -> Result<(), StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not persist KB incarnations".into(),
        ))
    }

    /// Every change of `kb_id`'s incarnation, oldest first. Default: none.
    async fn kb_incarnation_log(
        &self,
        _kb_id: &str,
    ) -> Result<Vec<IncarnationChange>, StorageError> {
        Ok(Vec::new())
    }

    /// Every KB content anchor as `(kb_id, owner pubkey, source)` (ADR-036
    /// Amendment 1 F1/F2). Default: none (an in-memory-only backend has nothing).
    async fn load_kb_anchors(&self) -> Result<Vec<(String, [u8; 32], AnchorSource)>, StorageError> {
        Ok(Vec::new())
    }

    /// Record `kb_id`'s content anchor and its source, replacing any previous
    /// one. A backend without the table says so rather than pretending it did.
    async fn put_kb_anchor(
        &self,
        _kb_id: &str,
        _pubkey: &[u8; 32],
        _source: AnchorSource,
    ) -> Result<(), StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not persist KB content anchors".into(),
        ))
    }

    /// Each node of `kb_id` whose anchors were derived, with the WAL
    /// high-water and rule version they were derived at (`node_anchors`).
    ///
    /// The node-anchor methods have no silent default: a backend without the
    /// tables answers an error, never "no anchors", which would read every
    /// anchor as absent.
    async fn node_anchors_derived(
        &self,
        _kb_id: &str,
    ) -> Result<Vec<(String, u64, i64)>, StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not keep node anchors".into(),
        ))
    }

    /// The claims on `anchor_id` in `kb_id` (`None`: every claim), as
    /// `(anchor_id, node_id, body_sha)`.
    async fn node_anchor_claims(
        &self,
        _kb_id: &str,
        _anchor_id: Option<&str>,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not keep node anchors".into(),
        ))
    }

    /// Replace one node's claims and its derivation mark, atomically.
    async fn node_anchors_replace(
        &self,
        _kb_id: &str,
        _node_id: &str,
        _anchors: &[String],
        _body_sha: &str,
        _wal: u64,
        _rule: i64,
    ) -> Result<(), StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not keep node anchors".into(),
        ))
    }

    /// The WAL high-water of every document whose name starts with `prefix`.
    async fn wal_high_waters(&self, _prefix: &str) -> Result<Vec<(String, u64)>, StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not keep node anchors".into(),
        ))
    }

    /// Drop the claims and marks of nodes `kb_id` no longer holds.
    async fn node_anchors_forget(
        &self,
        _kb_id: &str,
        _nodes: &[String],
    ) -> Result<(), StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend does not keep node anchors".into(),
        ))
    }

    /// A seeded KB's provenance and node rows (`seed::apply`), if it has any.
    ///
    /// The seed methods have no silent default: a backend without the tables
    /// answers an error, never "not seeded", which would let an apply treat an
    /// existing seed as absent.
    async fn seed_record(
        &self,
        _kb_id: &str,
    ) -> Result<Option<(SeedRecord, Vec<SeedNodeRow>)>, StorageError> {
        Err(no_seed_tables())
    }

    /// A seeded KB's provenance record alone, without its node rows. A
    /// backend without the seed tables answers "not seeded": this is read to
    /// report, never to decide whether to apply.
    async fn seed_head(&self, _kb_id: &str) -> Result<Option<SeedRecord>, StorageError> {
        Ok(None)
    }

    /// One seeded node's row.
    async fn seed_node(
        &self,
        _kb_id: &str,
        _node_id: &str,
    ) -> Result<Option<SeedNodeRow>, StorageError> {
        Err(no_seed_tables())
    }

    /// Insert a seed record (not yet applied) and its node rows atomically;
    /// an error, writing nothing, if the KB already has one.
    async fn seed_insert(
        &self,
        _record: &SeedRecord,
        _nodes: &[SeedNodeRow],
    ) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// Record the WAL id of the write that installed a seeded node, and its
    /// version as that write left it.
    async fn seed_set_node_wal(
        &self,
        _kb_id: &str,
        _node_id: &str,
        _wal: u64,
        _version: &str,
    ) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// Mark a seed complete.
    async fn seed_complete(&self, _kb_id: &str, _applied_at: i64) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// The seed update in progress for a KB, if any (`seed::update`).
    async fn seed_update(
        &self,
        _kb_id: &str,
    ) -> Result<Option<(SeedUpdate, Vec<SeedUpdateNode>)>, StorageError> {
        Err(no_seed_tables())
    }

    /// Record a seed update's intent and its nodes atomically; an error,
    /// writing nothing, if the KB has no seed record or an update already.
    async fn seed_update_begin(
        &self,
        _update: &SeedUpdate,
        _nodes: &[SeedUpdateNode],
    ) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// Mark one node of a seed update done.
    async fn seed_update_node_done(
        &self,
        _kb_id: &str,
        _node_id: &str,
        _wal: Option<u64>,
        _version: Option<&str>,
    ) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// Apply a finished seed update to the seed record, atomically.
    async fn seed_update_finish(&self, _kb_id: &str, _applied_at: i64) -> Result<(), StorageError> {
        Err(no_seed_tables())
    }

    /// The nodes applied seed updates removed from a KB and none returned.
    async fn seed_removed(&self, _kb_id: &str) -> Result<Vec<SeedRemoved>, StorageError> {
        Err(no_seed_tables())
    }

    /// Run `op` against the publication-review tables (ADR-113 D1) in one
    /// transaction: a write transaction as the store's one writer when
    /// `write`, else a read snapshot. `op`'s error rolls everything back.
    /// No silent default: a backend without the tables answers an error,
    /// never "no revisions", which would let a guard treat a KB as having none.
    async fn review_txn(&self, _write: bool, _op: ReviewOp) -> Result<ReviewOut, StorageError> {
        Err(StorageError::Sqlite(
            "this storage backend has no publication-review tables".into(),
        ))
    }
}

/// What [`StorageBackend::review_txn`] returns: the op's own value, boxed.
pub type ReviewOut = Box<dyn std::any::Any + Send>;
/// An operation over the review tables (see [`StorageBackend::review_txn`]).
pub type ReviewOp = Box<dyn FnOnce(&sqlite::Connection) -> Result<ReviewOut, StorageError> + Send>;

/// The tables each module keeps beside the documents, created if absent: one
/// list, for the file store and the in-memory one alike.
fn ensure_side_tables(conn: &sqlite::Connection) -> Result<(), StorageError> {
    editor_record::ensure_schema(conn)?;
    bin::ensure_schema(conn)?;
    bin_purge::ensure_schema(conn)?;
    seed_record::ensure_schema(conn)?;
    seed_update::ensure_schema(conn)?;
    history::ensure_schema(conn)?;
    kb_anchor::ensure_schema(conn)?;
    kb_writers::ensure_schema(conn)?;
    kb_withdrawn::ensure_schema(conn)?;
    kb_incarnation::ensure_schema(conn)?;
    node_anchor::ensure_schema(conn)?;
    crate::review::store::ensure_schema(conn)?;
    Ok(())
}

fn no_seed_tables() -> StorageError {
    StorageError::Sqlite("this storage backend has no seed record".into())
}

/// Sharded SQLite connection pool.
///
/// Multiple connections in WAL mode to the same file allow concurrent reads
/// across different documents. Documents are assigned to shards via FNV-1a hash.
/// Writes are serialised in-process by one [`WriterLock`] and checkpointed by a
/// background [`Checkpointer`] (see `storage_writer.rs` for both, and for the
/// lock order).
pub struct SqlitePool {
    shards: Vec<std::sync::Mutex<sqlite::Connection>>,
    writer: WriterLock,
    policy: CheckpointPolicy,
    /// The WAL file; `None` for an in-memory pool, which has none.
    wal: Option<std::path::PathBuf>,
    /// `None` for an in-memory pool, which has no WAL.
    _checkpointer: Option<Checkpointer>,
}

impl SqlitePool {
    /// Open `shard_count` connections in WAL mode to the same file.
    pub fn open(path: &Path, shard_count: usize) -> Result<Self, StorageError> {
        Self::open_with_policy(path, shard_count, CheckpointPolicy::PRODUCTION)
    }

    /// [`Self::open`] with a checkpoint policy other than production's.
    pub fn open_with_policy(
        path: &Path,
        shard_count: usize,
        policy: CheckpointPolicy,
    ) -> Result<Self, StorageError> {
        let count = shard_count.max(1);
        let mut shards = Vec::with_capacity(count);
        for i in 0..count {
            let conn = sqlite::Connection::open(path)?;
            conn.execute(
                "PRAGMA journal_mode=WAL;
                 PRAGMA synchronous=NORMAL;
                 PRAGMA busy_timeout=5000;
                 PRAGMA secure_delete=ON;",
            )?;
            // Checkpoints are the background checkpointer's; a commit runs one
            // only past the backstop (`storage_writer.rs`).
            conn.execute(format!(
                "PRAGMA wal_autocheckpoint={};",
                policy.backstop_pages
            ))?;
            // ADR-037 (#171): a key-blind daemon must not retain RECOVERABLE plaintext
            // at rest. `secure_delete=ON` zeroes freed pages on DELETE, so when E2E is
            // enabled on a previously-plaintext KB and the node docs are reseal-replaced
            // (delete + recreate as ciphertext, see `delete_document` + `share_doc`), the
            // pre-enable plaintext bytes are overwritten in the main DB file rather than
            // lingering in free pages. The delete marks a WAL scrub pending, and the
            // checkpointer TRUNCATEs the WAL so a pre-image can't linger there either
            // (`storage_writer.rs`).
            // Only the first connection creates tables (idempotent via IF NOT EXISTS).
            if i == 0 {
                conn.execute(
                    "CREATE TABLE IF NOT EXISTS wal (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         doc_name TEXT NOT NULL,
                         update_bytes BLOB NOT NULL,
                         client_id INTEGER,
                         created_at TEXT NOT NULL DEFAULT (datetime('now'))
                     );
                     CREATE INDEX IF NOT EXISTS idx_wal_doc ON wal(doc_name, id);

                     CREATE TABLE IF NOT EXISTS snapshots (
                         doc_name TEXT PRIMARY KEY,
                         state BLOB NOT NULL,
                         wal_id INTEGER NOT NULL,
                         hash TEXT NOT NULL DEFAULT '',
                         updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                     );

                     -- ADR-039 A2 (#162): the per-KB LOCAL self-protection blocklist.
                     -- A purely local deny-list of principals this daemon refuses to
                     -- trust — NEVER propagated to peers (distinct from a signed op-log
                     -- Remove/Revoke), so it lives in local storage and NOT in the synced
                     -- `kbc:` collection doc. Durable so a self-protection block survives
                     -- restart (an evaporating deny-list is a weak defense).
                     CREATE TABLE IF NOT EXISTS kb_blocklist (
                         kb_id TEXT NOT NULL,
                         principal TEXT NOT NULL,
                         created_at TEXT NOT NULL DEFAULT (datetime('now')),
                         PRIMARY KEY (kb_id, principal)
                     );",
                )?;
                ensure_side_tables(&conn)?;
                // ADR-032 A5: migrate snapshot tables created before the integrity
                // hash column. Errors (duplicate column on a fresh table) are ignored.
                let _ =
                    conn.execute("ALTER TABLE snapshots ADD COLUMN hash TEXT NOT NULL DEFAULT ''");
            }
            shards.push(std::sync::Mutex::new(conn));
        }
        let writer = WriterLock::default();
        let checkpointer = Checkpointer::spawn(path, policy, writer.clone())?;
        Ok(SqlitePool {
            shards,
            writer,
            policy,
            wal: Some(writer::wal_path(path)),
            _checkpointer: Some(checkpointer),
        })
    }

    /// Open an in-memory pool (for tests). shard_count is forced to 1
    /// because in-memory databases cannot share state across connections.
    pub fn open_memory(_shard_count: usize) -> Result<Self, StorageError> {
        let conn = sqlite::Connection::open(":memory:")?;
        conn.execute(
            "CREATE TABLE wal (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 doc_name TEXT NOT NULL,
                 update_bytes BLOB NOT NULL,
                 client_id INTEGER,
                 created_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE INDEX idx_wal_doc ON wal(doc_name, id);

             CREATE TABLE snapshots (
                 doc_name TEXT PRIMARY KEY,
                 state BLOB NOT NULL,
                 wal_id INTEGER NOT NULL,
                 hash TEXT NOT NULL DEFAULT '',
                 updated_at TEXT NOT NULL DEFAULT (datetime('now'))
             );

             CREATE TABLE kb_blocklist (
                 kb_id TEXT NOT NULL,
                 principal TEXT NOT NULL,
                 created_at TEXT NOT NULL DEFAULT (datetime('now')),
                 PRIMARY KEY (kb_id, principal)
             );",
        )?;
        ensure_side_tables(&conn)?;
        Ok(SqlitePool {
            shards: vec![std::sync::Mutex::new(conn)],
            writer: WriterLock::default(),
            policy: CheckpointPolicy::PRODUCTION,
            wal: None,
            _checkpointer: None,
        })
    }

    /// Select the shard for a given document name (FNV-1a hash).
    fn shard_for(&self, doc_name: &str) -> &std::sync::Mutex<sqlite::Connection> {
        let mut hash: u64 = 0xcbf29ce484222325;
        for byte in doc_name.as_bytes() {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        &self.shards[hash as usize % self.shards.len()]
    }

    /// Primary shard (index 0) — used for schema operations and cross-doc queries.
    pub fn primary(&self) -> &std::sync::Mutex<sqlite::Connection> {
        &self.shards[0]
    }

    /// Lock a document's shard, recovering from a poisoned mutex instead of
    /// propagating the panic. Without this, a single panic while a connection
    /// guard was held would poison the shard and turn every subsequent op on
    /// it into a panic — a daemon-wide crash amplifier on the persistence hot
    /// path. The `sqlite::Connection` stays usable after an unwind.
    fn lock_shard(&self, doc_name: &str) -> std::sync::MutexGuard<'_, sqlite::Connection> {
        self.shard_for(doc_name)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Lock the primary shard with the same poison-recovery guarantee as
    /// [`Self::lock_shard`].
    fn lock_primary(&self) -> std::sync::MutexGuard<'_, sqlite::Connection> {
        self.primary()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A document's shard, held as the store's one writer: queue for the
    /// writer slot, then lock the shard. Every write goes through this or
    /// [`Self::write_primary`]; reads use [`Self::lock_shard`].
    async fn write_shard(&self, doc_name: &str) -> WriteConn<'_> {
        self.writer.write(|| self.lock_shard(doc_name)).await
    }

    /// The primary shard, held as the store's one writer.
    async fn write_primary(&self) -> WriteConn<'_> {
        self.writer.write(|| self.lock_primary()).await
    }
}

/// A connection held either as the store's one writer or for reading.
enum Either<'a> {
    Write(WriteConn<'a>),
    Read(std::sync::MutexGuard<'a, sqlite::Connection>),
}

impl std::ops::Deref for Either<'_> {
    type Target = sqlite::Connection;
    fn deref(&self) -> &sqlite::Connection {
        match self {
            Either::Write(w) => w,
            Either::Read(r) => r,
        }
    }
}

/// SQLite-backed storage using WAL journal mode with connection pooling.
pub struct SqliteBackend {
    pool: SqlitePool,
}

impl SqliteBackend {
    /// Run raw SQL against the database, for tests that play someone with
    /// write access to `state.db` (ADR-116 P3: tampering must be detected).
    #[cfg(test)]
    pub(crate) fn execute_for_test(&self, sql: &str) {
        self.pool.lock_primary().execute(sql).expect("test SQL");
    }

    /// [`Self::execute_for_test`] for a statement the test expects to fail:
    /// the error's text, or `Ok` if it ran.
    #[cfg(test)]
    pub(crate) fn try_execute_for_test(&self, sql: &str) -> Result<(), String> {
        self.pool
            .lock_primary()
            .execute(sql)
            .map_err(|e| e.to_string())
    }

    /// The single integer `sql` selects (a count).
    #[cfg(test)]
    pub(crate) fn count_for_test(&self, sql: &str) -> i64 {
        let conn = self.pool.lock_primary();
        let mut stmt = conn.prepare(sql).expect("test SQL");
        assert_eq!(stmt.next().expect("test SQL"), sqlite::State::Row);
        stmt.read::<i64, _>(0).expect("an integer")
    }

    /// Wait until no ADR-037 scrub is owed: what a test that reads the files at
    /// rest after a delete or compaction must do first.
    #[cfg(test)]
    pub(crate) async fn wait_for_scrub(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while self.pool.writer.scrub_pending() {
            assert!(
                std::time::Instant::now() < deadline,
                "the WAL scrub never completed"
            );
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    }

    /// Open or create the SQLite database at the given path (default 4 shards).
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        Self::open_with_pool_size(path, 4)
    }

    /// Open with a specific pool size.
    pub fn open_with_pool_size(path: &Path, pool_size: usize) -> Result<Self, StorageError> {
        Self::open_with_policy(path, pool_size, CheckpointPolicy::PRODUCTION)
    }

    /// Open with a specific pool size and checkpoint policy.
    pub fn open_with_policy(
        path: &Path,
        pool_size: usize,
        policy: CheckpointPolicy,
    ) -> Result<Self, StorageError> {
        let pool = SqlitePool::open_with_policy(path, pool_size, policy)?;
        info!(path = %path.display(), shards = pool.shards.len(), "SQLite storage opened");
        Ok(SqliteBackend { pool })
    }

    /// Open an in-memory database (for testing).
    pub fn open_memory() -> Result<Self, StorageError> {
        let pool = SqlitePool::open_memory(1)?;
        Ok(SqliteBackend { pool })
    }

    /// Give every KB this store holds a fresh incarnation, logged with
    /// `set_by` and `reason`, all in one transaction; the KBs and their new
    /// values. For an operator command that put the whole store back to an
    /// earlier state (`backup install`), run on the store it installed with
    /// no daemon serving it. A daemon reads the values when it starts.
    pub fn rotate_every_kb_incarnation(
        &self,
        set_by: &str,
        reason: &str,
    ) -> Result<Vec<(String, u64)>, StorageError> {
        kb_incarnation::rotate_all(&self.pool.lock_primary(), set_by, reason)
    }

    /// Query WAL entries with sequence ID > `since_seq` for a document.
    pub fn wal_entries_since(
        &self,
        doc_name: &str,
        since_seq: u64,
    ) -> Result<Vec<(u64, Vec<u8>)>, StorageError> {
        let conn = self.pool.lock_shard(doc_name);
        let mut stmt = conn.prepare(
            "SELECT id, update_bytes FROM wal WHERE doc_name = ?1 AND id > ?2 ORDER BY id",
        )?;
        stmt.bind((1, doc_name))?;
        stmt.bind((2, since_seq as i64))?;

        let mut entries = Vec::new();
        while let Ok(sqlite::State::Row) = stmt.next() {
            let id = stmt.read::<i64, _>("id")? as u64;
            let update = stmt.read::<Vec<u8>, _>("update_bytes")?;
            entries.push((id, update));
        }
        Ok(entries)
    }
}

#[async_trait]
impl StorageBackend for SqliteBackend {
    async fn wal_append(
        &self,
        doc_name: &str,
        update: &[u8],
        client_id: Option<u64>,
        by: &EditStamp,
    ) -> Result<u64, StorageError> {
        let conn = self.pool.write_shard(doc_name).await;
        // One transaction: the WAL row and the editor record commit together or
        // not at all (see the trait doc for why a lost attribution is a failure).
        conn.execute("BEGIN IMMEDIATE")?;
        // ADR-116 D2: a version the update cuts (a handoff) commits with it, or
        // neither does.
        let written = history::cut_for(&conn, doc_name, by).and_then(|()| {
            let id = editor_record::write_attributed(&conn, doc_name, update, client_id, by)?;
            history::cut_after(&conn, doc_name, by)?;
            // ADR-125 D1: the bin rows the write's node-list change makes.
            bin::write(&conn, &by.bin)?;
            Ok(id)
        });
        let id = match written {
            Ok(id) => editor_record::commit_or_rollback(&conn, Ok(id))
                .map_err(|e| StorageError::Sqlite(format!("wal append: {e}")))?,
            Err(e) => {
                let _ = conn.execute("ROLLBACK");
                return Err(e);
            }
        };
        debug!(doc = doc_name, wal_id = id, "WAL append");
        Ok(id)
    }

    async fn bin_plaintext(&self, kb_id: &str) -> Result<Option<PlaintextHeld>, StorageError> {
        // the collection's shard, where both tables are written
        let conn = self.pool.lock_shard(&format!("kbc:{kb_id}"));
        bin::plaintext(&conn, kb_id)
    }

    async fn bin_rows(
        &self,
        kb_id: &str,
        node_ids: &[String],
    ) -> Result<Vec<crate::node_bin::BinRow>, StorageError> {
        // the collection's shard: where its WAL, and so its bin, is written
        let conn = self.pool.lock_shard(&format!("kbc:{kb_id}"));
        bin::rows_for(&conn, kb_id, node_ids).map_err(|e| StorageError::Sqlite(format!("bin: {e}")))
    }

    async fn bin_page(
        &self,
        kb_id: &str,
        after: Option<&crate::node_bin::BinCursor>,
        limit: u32,
        deleted_by: Option<&str>,
    ) -> Result<Vec<crate::node_bin::BinRow>, StorageError> {
        let conn = self.pool.lock_shard(&format!("kbc:{kb_id}"));
        bin::page(&conn, kb_id, after, limit, deleted_by)
            .map_err(|e| StorageError::Sqlite(format!("bin: {e}")))
    }

    async fn bin_purge(
        &self,
        expect: &crate::node_bin::BinRow,
        doc_name: &str,
        record: &crate::node_bin::PurgeRecord,
    ) -> Result<crate::node_bin::PurgeOutcome, StorageError> {
        use crate::node_bin::PurgeOutcome;
        // The bin row's shard; every shard is a connection to the one file, so
        // the node's document, its history and the record are in reach.
        let conn = self
            .pool
            .write_shard(&format!("kbc:{}", expect.kb_id))
            .await;
        conn.execute("BEGIN IMMEDIATE")?;
        let outcome = match bin_purge::purge(&conn, expect, doc_name, record) {
            Ok(PurgeOutcome::Purged) => conn.execute("COMMIT").map(|()| PurgeOutcome::Purged),
            Ok(other) => conn.execute("ROLLBACK").map(|()| other),
            Err(e) => Err(e),
        };
        let outcome = match outcome {
            Ok(o) => o,
            Err(e) => {
                let _ = conn.execute("ROLLBACK");
                return Err(StorageError::Sqlite(format!("bin purge: {e}")));
            }
        };
        if outcome == PurgeOutcome::Purged {
            // ADR-037: `secure_delete` zeroed the pages in the main file; the
            // WAL still holds their pre-images until it is truncated.
            conn.mark_scrub();
            info!(doc = doc_name, "purged from the bin");
        }
        Ok(outcome)
    }

    async fn purged_nodes(
        &self,
        kb_id: &str,
        node_ids: &[String],
    ) -> Result<Vec<(String, u64)>, StorageError> {
        let conn = self.pool.lock_shard(&format!("kbc:{kb_id}"));
        bin_purge::purged(&conn, kb_id, node_ids)
            .map_err(|e| StorageError::Sqlite(format!("bin purged: {e}")))
    }

    async fn bin_purges_page(
        &self,
        kb_id: &str,
        after: Option<crate::node_bin::PurgeCursor>,
        limit: u32,
    ) -> Result<Vec<(crate::node_bin::PurgeCursor, crate::node_bin::PurgeRecord)>, StorageError>
    {
        let conn = self.pool.lock_shard(&format!("kbc:{kb_id}"));
        bin_purge::page(&conn, kb_id, after, limit)
            .map_err(|e| StorageError::Sqlite(format!("bin purges: {e}")))
    }

    async fn editors_since_wal(
        &self,
        doc_name: &str,
        after_wal_id: u64,
    ) -> Result<EditorsSince, StorageError> {
        let conn = self.pool.lock_shard(doc_name);
        editor_record::editors_since_wal(&conn, doc_name, after_wal_id)
    }

    async fn history_session(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Vec<(EditorKind, String)>, StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
        let conn = self.pool.lock_shard(&doc_name);
        history::session(&conn, &doc_name, kb_id, node_id)
    }

    async fn history_cut(
        &self,
        cp: Checkpoint,
        now: i64,
    ) -> Result<Option<HistoryEntry>, StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(&cp.kb_id, &cp.node_id);
        let conn = self.pool.write_shard(&doc_name).await;
        conn.execute("BEGIN IMMEDIATE")?;
        finish_txn(&conn, history::cut_in_txn(&conn, &doc_name, cp, now))
    }

    async fn history_holds_content(&self, kb_id: &str) -> Result<bool, StorageError> {
        history::holds_content(&self.pool.lock_primary(), kb_id)
    }

    async fn review_txn(&self, write: bool, op: ReviewOp) -> Result<ReviewOut, StorageError> {
        // A read takes a snapshot too, so a method's several reads agree.
        let (conn, begin) = if write {
            (
                Either::Write(self.pool.write_primary().await),
                "BEGIN IMMEDIATE",
            )
        } else {
            (Either::Read(self.pool.lock_primary()), "BEGIN")
        };
        conn.execute(begin)?;
        finish_txn(&conn, op(&conn))
    }

    async fn history_nodes(&self, kb_id: &str) -> Result<Vec<String>, StorageError> {
        history::nodes(&self.pool.lock_primary(), kb_id)
    }

    async fn history_kbs(&self) -> Result<Vec<String>, StorageError> {
        history::kbs(&self.pool.lock_primary())
    }

    async fn history_tips(&self, kb_id: &str) -> Result<Vec<Tip>, StorageError> {
        history::tips(&self.pool.lock_primary(), kb_id)
    }

    async fn history_append_head(&self, head: &SignedHead) -> Result<(), StorageError> {
        history::append_head(&*self.pool.write_primary().await, head)
    }

    async fn history_latest_head(&self, kb_id: &str) -> Result<Option<SignedHead>, StorageError> {
        history::latest_head(&self.pool.lock_primary(), kb_id)
    }

    async fn history_key(&self, kb_id: &str) -> Result<Option<HistoryKey>, StorageError> {
        history::key(&self.pool.lock_primary(), kb_id)
    }

    async fn history_list(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Vec<HistoryEntry>, StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
        let conn = self.pool.lock_shard(&doc_name);
        history::list(&conn, kb_id, node_id)
    }

    async fn history_page(
        &self,
        kb_id: &str,
        node_id: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<Listed>, StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
        let conn = self.pool.lock_shard(&doc_name);
        history::page(&conn, kb_id, node_id, before, limit)
    }

    async fn wal_high_water(&self, doc_name: &str) -> Result<u64, StorageError> {
        let conn = self.pool.lock_shard(doc_name);
        Ok(editor_record::high_water(&conn, doc_name)?)
    }

    async fn forget_editors(&self, doc_name: &str) -> Result<(), StorageError> {
        let conn = self.pool.write_shard(doc_name).await;
        Ok(editor_record::forget(&conn, doc_name)?)
    }

    async fn node_anchors_derived(
        &self,
        kb_id: &str,
    ) -> Result<Vec<(String, u64, i64)>, StorageError> {
        node_anchor::derived(&self.pool.lock_primary(), kb_id)
    }

    async fn node_anchor_claims(
        &self,
        kb_id: &str,
        anchor_id: Option<&str>,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        node_anchor::claims(&self.pool.lock_primary(), kb_id, anchor_id)
    }

    async fn node_anchors_replace(
        &self,
        kb_id: &str,
        node_id: &str,
        anchors: &[String],
        body_sha: &str,
        wal: u64,
        rule: i64,
    ) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        node_anchor::replace(&conn, kb_id, node_id, anchors, body_sha, wal, rule)
    }

    async fn wal_high_waters(&self, prefix: &str) -> Result<Vec<(String, u64)>, StorageError> {
        node_anchor::high_waters(&self.pool.lock_primary(), prefix)
    }

    async fn node_anchors_forget(&self, kb_id: &str, nodes: &[String]) -> Result<(), StorageError> {
        node_anchor::forget(&*self.pool.write_primary().await, kb_id, nodes)
    }

    async fn seed_record(
        &self,
        kb_id: &str,
    ) -> Result<Option<(SeedRecord, Vec<SeedNodeRow>)>, StorageError> {
        seed_record::load(&self.pool.lock_primary(), kb_id)
    }

    async fn seed_head(&self, kb_id: &str) -> Result<Option<SeedRecord>, StorageError> {
        seed_record::load_head(&self.pool.lock_primary(), kb_id)
    }

    async fn seed_node(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Option<SeedNodeRow>, StorageError> {
        let rows = seed_record::load_nodes(&self.pool.lock_primary(), kb_id, Some(node_id))?;
        Ok(rows.into_iter().next())
    }

    async fn seed_insert(
        &self,
        record: &SeedRecord,
        nodes: &[SeedNodeRow],
    ) -> Result<(), StorageError> {
        seed_record::insert(&*self.pool.write_primary().await, record, nodes)
    }

    async fn seed_set_node_wal(
        &self,
        kb_id: &str,
        node_id: &str,
        wal: u64,
        version: &str,
    ) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        seed_record::set_node_wal(&conn, kb_id, node_id, wal, version)
    }

    async fn seed_complete(&self, kb_id: &str, applied_at: i64) -> Result<(), StorageError> {
        seed_record::complete(&*self.pool.write_primary().await, kb_id, applied_at)
    }

    async fn seed_update(
        &self,
        kb_id: &str,
    ) -> Result<Option<(SeedUpdate, Vec<SeedUpdateNode>)>, StorageError> {
        seed_update::load(&self.pool.lock_primary(), kb_id)
    }

    async fn seed_update_begin(
        &self,
        update: &SeedUpdate,
        nodes: &[SeedUpdateNode],
    ) -> Result<(), StorageError> {
        seed_update::begin(&*self.pool.write_primary().await, update, nodes)
    }

    async fn seed_update_node_done(
        &self,
        kb_id: &str,
        node_id: &str,
        wal: Option<u64>,
        version: Option<&str>,
    ) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        seed_update::node_done(&conn, kb_id, node_id, wal, version)
    }

    async fn seed_update_finish(&self, kb_id: &str, applied_at: i64) -> Result<(), StorageError> {
        seed_update::finish(&*self.pool.write_primary().await, kb_id, applied_at)
    }

    async fn seed_removed(&self, kb_id: &str) -> Result<Vec<SeedRemoved>, StorageError> {
        seed_update::removed(&self.pool.lock_primary(), kb_id)
    }

    async fn load_document(&self, doc_name: &str) -> Result<Option<DocumentState>, StorageError> {
        let conn = self.pool.lock_shard(doc_name);

        // Load snapshot if exists.
        let mut snap_stmt =
            conn.prepare("SELECT state, wal_id, hash FROM snapshots WHERE doc_name = ?1")?;
        snap_stmt.bind((1, doc_name))?;

        let (snapshot_bytes, wal_id_cutoff) = if let Ok(sqlite::State::Row) = snap_stmt.next() {
            let state = snap_stmt.read::<Vec<u8>, _>("state")?;
            let wal_id = snap_stmt.read::<i64, _>("wal_id")?;
            let stored_hash = snap_stmt.read::<String, _>("hash")?;
            // ADR-032 A5: verify snapshot integrity. An empty hash is a legacy snapshot
            // (pre-A5), left unverified for back-compat. A non-empty hash that does not
            // match the stored bytes means corruption — DISCARD the snapshot and degrade
            // to a WAL-only load (cutoff 0) so the doc stays loadable and can self-heal
            // via mesh re-sync / projection rebuild / backup restore, rather than
            // silently serving corrupt state.
            if !stored_hash.is_empty() && hex::encode(Sha256::digest(&state)) != stored_hash {
                warn!(
                    doc = doc_name,
                    "snapshot integrity check FAILED — discarding corrupt snapshot; doc reloads \
                     from WAL and heals via re-sync/rebuild (ADR-032 A5)"
                );
                (None, 0)
            } else {
                (Some(state), wal_id)
            }
        } else {
            (None, 0)
        };

        // Load WAL entries after the snapshot.
        let mut wal_stmt = conn.prepare(
            "SELECT id, update_bytes, client_id FROM wal WHERE doc_name = ?1 AND id > ?2 ORDER BY id",
        )?;
        wal_stmt.bind((1, doc_name))?;
        wal_stmt.bind((2, wal_id_cutoff))?;

        let mut entries = Vec::new();
        while let Ok(sqlite::State::Row) = wal_stmt.next() {
            let id = wal_stmt.read::<i64, _>("id")? as u64;
            let update = wal_stmt.read::<Vec<u8>, _>("update_bytes")?;
            let client_id = match wal_stmt.read::<sqlite::Value, _>("client_id")? {
                sqlite::Value::Integer(v) => Some(v as u64),
                _ => None,
            };
            entries.push(WalEntry {
                id,
                update,
                client_id,
            });
        }

        if snapshot_bytes.is_none() && entries.is_empty() {
            return Ok(None);
        }

        Ok(Some(DocumentState {
            snapshot: snapshot_bytes,
            wal_tail: entries,
        }))
    }

    async fn compact(
        &self,
        doc_name: &str,
        state: &[u8],
        up_to_wal_id: u64,
    ) -> Result<(), StorageError> {
        // ADR-032 A5: a content hash committed with the snapshot, verified on load.
        let hash = hex::encode(Sha256::digest(state));
        let conn = self.pool.write_shard(doc_name).await;
        // Atomic: snapshot write + WAL trim in a single transaction.
        conn.execute("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<(), sqlite::Error> {
            // A STALE compaction changes nothing. A snapshot already covering a
            // later WAL id means another compaction read a newer state and has
            // trimmed the WAL up to it; replacing that snapshot with this older
            // state would lose every update in between, on disk. It also keeps a
            // snapshot's `wal_id` from moving backwards (a doc reloaded with no
            // WAL tail compacts with `up_to_wal_id` 0), which would lower the
            // document's WAL high-water mark that ADR-113 cutoffs compare to.
            let mut newer =
                conn.prepare("SELECT 1 FROM snapshots WHERE doc_name = ?1 AND wal_id > ?2")?;
            newer.bind((1, doc_name))?;
            newer.bind((2, up_to_wal_id as i64))?;
            if let sqlite::State::Row = newer.next()? {
                return Ok(());
            }
            let mut snap_stmt = conn.prepare(
                "INSERT OR REPLACE INTO snapshots (doc_name, state, wal_id, hash, updated_at)
                 VALUES (?1, ?2, ?3, ?4, datetime('now'))",
            )?;
            snap_stmt.bind((1, doc_name))?;
            snap_stmt.bind((2, state))?;
            snap_stmt.bind((3, up_to_wal_id as i64))?;
            snap_stmt.bind((4, hash.as_str()))?;
            snap_stmt.next()?;

            let mut del_stmt = conn.prepare("DELETE FROM wal WHERE doc_name = ?1 AND id <= ?2")?;
            del_stmt.bind((1, doc_name))?;
            del_stmt.bind((2, up_to_wal_id as i64))?;
            del_stmt.next()?;
            Ok(())
        })();
        // A failed COMMIT leaves the transaction open, wedging this shard (every
        // later BEGIN fails): `commit_or_rollback` rolls that back too.
        editor_record::commit_or_rollback(&conn, result)
            .map_err(|e| StorageError::Sqlite(format!("compact transaction: {e}")))?;
        // ADR-037 (#156 F5): the WAL trim above frees the superseded update rows,
        // and `secure_delete=ON` zeroes those pages in the main DB — but the
        // pre-images stay in the WAL file until it is truncated. Owe a scrub: the
        // checkpointer TRUNCATEs on its next ticks until no reader blocks it, so a
        // freed update's plaintext (e.g. a pre-E2e-enable manifest title superseded
        // by the F5 blank) cannot linger at rest. Not run here: a TRUNCATE holds the
        // writer slot through its fsyncs, and up to `busy_timeout` behind a reader,
        // stalling every writer queued behind this compaction.
        conn.mark_scrub();
        drop(conn);
        info!(doc = doc_name, up_to = up_to_wal_id, "compacted");
        Ok(())
    }

    async fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        let conn = self.pool.lock_primary();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT doc_name FROM (
                 SELECT doc_name FROM wal
                 UNION
                 SELECT doc_name FROM snapshots
             )",
        )?;
        let mut names = Vec::new();
        while let Ok(sqlite::State::Row) = stmt.next() {
            names.push(stmt.read::<String, _>("doc_name")?);
        }
        Ok(names)
    }

    async fn doc_exists(&self, doc_name: &str) -> Result<bool, StorageError> {
        let conn = self.pool.lock_shard(doc_name);
        // Indexed point lookup (idx_wal_doc + snapshots PK) instead of a full
        // DISTINCT scan of every doc just to test one name.
        let mut stmt = conn.prepare(
            "SELECT 1 FROM snapshots WHERE doc_name = ?1
             UNION ALL
             SELECT 1 FROM wal WHERE doc_name = ?1
             LIMIT 1",
        )?;
        stmt.bind((1, doc_name))?;
        // A step error is an error, never "absent".
        Ok(matches!(stmt.next()?, sqlite::State::Row))
    }

    async fn delete_document(&self, doc_name: &str) -> Result<(), StorageError> {
        let conn = self.pool.write_shard(doc_name).await;

        // ADR-037 (#171): with `secure_delete=ON` the rows below are zeroed in the
        // main DB, but the WAL file keeps their pre-images until it is truncated.
        // Owe a scrub, which the checkpointer retries until it succeeds (see
        // `compact`). Marked BEFORE the deletes: they are two autocommit
        // statements, so if the second fails the first has already put deleted
        // content in the WAL. A mark with nothing to scrub costs one TRUNCATE.
        conn.mark_scrub();

        let mut stmt1 = conn.prepare("DELETE FROM snapshots WHERE doc_name = ?1")?;
        stmt1.bind((1, doc_name))?;
        stmt1.next()?;

        let mut stmt2 = conn.prepare("DELETE FROM wal WHERE doc_name = ?1")?;
        stmt2.bind((1, doc_name))?;
        stmt2.next()?;

        info!(doc = doc_name, "deleted document from storage");
        Ok(())
    }

    fn storage_health(&self) -> Option<StorageHealth> {
        let wal = self.pool.wal.as_ref()?;
        Some(self.pool.writer.health(&self.pool.policy, wal))
    }

    async fn load_blocklist(&self) -> Result<Vec<(String, String)>, StorageError> {
        let conn = self.pool.lock_primary();
        let mut stmt = conn.prepare("SELECT kb_id, principal FROM kb_blocklist")?;
        let mut pairs = Vec::new();
        while let Ok(sqlite::State::Row) = stmt.next() {
            let kb_id = stmt.read::<String, _>("kb_id")?;
            let principal = stmt.read::<String, _>("principal")?;
            pairs.push((kb_id, principal));
        }
        Ok(pairs)
    }

    async fn add_block(&self, kb_id: &str, principal: &str) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        // Idempotent: re-blocking an already-blocked principal is a no-op.
        let mut stmt =
            conn.prepare("INSERT OR IGNORE INTO kb_blocklist (kb_id, principal) VALUES (?1, ?2)")?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, principal))?;
        stmt.next()?;
        Ok(())
    }

    async fn remove_block(&self, kb_id: &str, principal: &str) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        let mut stmt =
            conn.prepare("DELETE FROM kb_blocklist WHERE kb_id = ?1 AND principal = ?2")?;
        stmt.bind((1, kb_id))?;
        stmt.bind((2, principal))?;
        stmt.next()?;
        Ok(())
    }

    async fn load_kb_anchors(&self) -> Result<Vec<(String, [u8; 32], AnchorSource)>, StorageError> {
        kb_anchor::load(&self.pool.lock_primary())
    }

    async fn load_read_only_kbs(&self) -> Result<Vec<String>, StorageError> {
        kb_writers::load(&self.pool.lock_primary())
    }

    async fn set_kb_read_only(
        &self,
        kb_id: &str,
        read_only: bool,
        set_by: &str,
    ) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        kb_writers::set(&conn, kb_id, read_only, set_by)
    }

    async fn load_withdrawn_kbs(&self) -> Result<Vec<String>, StorageError> {
        kb_withdrawn::load(&self.pool.lock_primary())
    }

    async fn set_kb_withdrawn(
        &self,
        kb_id: &str,
        withdrawn: bool,
        set_by: &str,
        reason: &str,
    ) -> Result<bool, StorageError> {
        let conn = self.pool.write_primary().await;
        kb_withdrawn::set(&conn, kb_id, withdrawn, set_by, reason)
    }

    async fn load_kb_incarnations(&self) -> Result<Vec<(String, u64)>, StorageError> {
        kb_incarnation::load(&self.pool.lock_primary())
    }

    async fn set_kb_incarnation(
        &self,
        kb_id: &str,
        value: u64,
        set_by: &str,
        reason: &str,
    ) -> Result<(), StorageError> {
        let conn = self.pool.write_primary().await;
        kb_incarnation::set(&conn, kb_id, value, set_by, reason)
    }

    async fn kb_incarnation_log(
        &self,
        kb_id: &str,
    ) -> Result<Vec<IncarnationChange>, StorageError> {
        kb_incarnation::log(&self.pool.lock_primary(), kb_id)
    }

    async fn put_kb_anchor(
        &self,
        kb_id: &str,
        pubkey: &[u8; 32],
        source: AnchorSource,
    ) -> Result<(), StorageError> {
        kb_anchor::put(&self.pool.lock_primary(), kb_id, pubkey, source)
    }
}

#[cfg(test)]
#[path = "storage_change_index_bench_tests.rs"]
mod change_index_bench;

#[cfg(test)]
#[path = "storage_writer_tests.rs"]
mod writer_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc_editors::{Attribution, InternalWriter};
    use std::sync::Arc;

    /// A checkpointer that ticks every 5 ms, for a test that waits on a scrub.
    const FAST_SCRUB: CheckpointPolicy = CheckpointPolicy {
        interval: std::time::Duration::from_millis(5),
        ..CheckpointPolicy::PRODUCTION
    };

    /// An attribution for tests that exercise the WAL, not the editor record.
    fn stamp() -> EditStamp {
        EditStamp::new(Attribution::Internal(InternalWriter::Scheduler).into(), 0)
    }

    /// ADR-113 D3: the WAL row and the editor row are one write. If recording
    /// the editor fails, the WAL append must fail too and leave NO row behind —
    /// an update that persisted unattributed would drop its author from the
    /// author set. Made to fail for real by removing the table under it.
    #[tokio::test]
    async fn a_failed_editor_write_rolls_back_the_wal_append() {
        let backend = SqliteBackend::open_memory().unwrap();
        backend
            .wal_append("doc1", b"kept", None, &stamp())
            .await
            .unwrap();
        backend
            .pool
            .lock_primary()
            .execute("DROP TABLE doc_editors")
            .unwrap();

        let r = backend.wal_append("doc1", b"lost", None, &stamp()).await;
        assert!(r.is_err(), "an unrecordable edit was accepted: {r:?}");
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        let tail: Vec<&[u8]> = state.wal_tail.iter().map(|e| e.update.as_slice()).collect();
        assert_eq!(
            tail,
            vec![b"kept".as_slice()],
            "the failed append left a WAL row"
        );

        // And the connection is not left inside an open transaction.
        backend
            .pool
            .lock_primary()
            .execute(editor_record::DOC_EDITORS_SCHEMA)
            .unwrap();
        backend
            .wal_append("doc1", b"after", None, &stamp())
            .await
            .unwrap();
    }

    /// Make every COMMIT on this (single-connection, in-memory) database fail
    /// after an insert into `table`: a deferred foreign key the insert violates
    /// is only checked at COMMIT, and SQLite then leaves the transaction OPEN.
    fn fail_commits_after_insert_into(backend: &SqliteBackend, table: &str) {
        backend
            .pool
            .lock_primary()
            .execute(format!(
                "PRAGMA foreign_keys = ON;
                 CREATE TABLE guard_parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE guard (p INTEGER REFERENCES guard_parent(id)
                     DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER guard_{table} AFTER INSERT ON {table}
                     BEGIN INSERT INTO guard VALUES (42); END;"
            ))
            .unwrap();
    }

    fn stop_failing_commits(backend: &SqliteBackend, table: &str) {
        backend
            .pool
            .lock_primary()
            .execute(format!("DROP TRIGGER guard_{table}"))
            .unwrap();
    }

    /// A compaction whose COMMIT fails must roll back, not leave the
    /// transaction open: an open transaction wedges the shard, so every later
    /// write (`BEGIN IMMEDIATE`) fails.
    #[tokio::test]
    async fn a_failed_compaction_commit_does_not_wedge_the_shard() {
        let backend = SqliteBackend::open_memory().unwrap();
        let id = backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        fail_commits_after_insert_into(&backend, "snapshots");
        assert!(backend.compact("doc1", b"state", id).await.is_err());
        stop_failing_commits(&backend, "snapshots");

        backend
            .wal_append("doc1", b"u2", None, &stamp())
            .await
            .unwrap();
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(
            state.snapshot.is_none(),
            "the failed compaction left a snapshot"
        );
        assert_eq!(
            state.wal_tail.len(),
            2,
            "the failed compaction trimmed the WAL"
        );
    }

    /// The same for the attributed WAL append: a failed COMMIT persists neither
    /// the update nor its editor, and leaves the shard usable.
    #[tokio::test]
    async fn a_failed_wal_append_commit_does_not_wedge_the_shard() {
        let backend = SqliteBackend::open_memory().unwrap();
        fail_commits_after_insert_into(&backend, "wal");
        assert!(backend
            .wal_append("doc1", b"lost", None, &stamp())
            .await
            .is_err());
        stop_failing_commits(&backend, "wal");

        backend
            .wal_append("doc1", b"kept", None, &stamp())
            .await
            .unwrap();
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        let tail: Vec<&[u8]> = state.wal_tail.iter().map(|e| e.update.as_slice()).collect();
        assert_eq!(tail, vec![b"kept".as_slice()]);
        match backend.editors_since_wal("doc1", 0).await.unwrap() {
            EditorsSince::Known(rows) => assert_eq!(rows[0].updates, 1, "the lost append counted"),
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn wal_append_and_load() {
        let backend = SqliteBackend::open_memory().unwrap();
        let id1 = backend
            .wal_append("doc1", b"update1", Some(1), &stamp())
            .await
            .unwrap();
        let id2 = backend
            .wal_append("doc1", b"update2", None, &stamp())
            .await
            .unwrap();
        assert!(id2 > id1);

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(state.snapshot.is_none());
        assert_eq!(state.wal_tail.len(), 2);
        assert_eq!(state.wal_tail[0].update, b"update1");
        assert_eq!(state.wal_tail[1].update, b"update2");
    }

    /// A lookup that fails while reading a row is an error, not "absent".
    #[tokio::test]
    async fn doc_exists_reports_a_failed_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.db");
        let backend = SqliteBackend::open(&path).unwrap();
        sqlite::open(&path)
            .unwrap()
            .execute(
                "ALTER TABLE snapshots RENAME TO snapshots_real;
                 CREATE VIEW snapshots AS SELECT abs(-9223372036854775808) AS doc_name;",
            )
            .unwrap();
        assert!(backend.doc_exists("d").await.is_err());
    }

    #[tokio::test]
    async fn load_nonexistent_returns_none() {
        let backend = SqliteBackend::open_memory().unwrap();
        assert!(backend.load_document("nope").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn doc_exists_point_lookup_agrees_with_list() {
        let backend = SqliteBackend::open_memory().unwrap();
        assert!(!backend.doc_exists("missing").await.unwrap());

        backend
            .wal_append("d-wal", b"u", None, &stamp())
            .await
            .unwrap();
        backend.compact("d-snap", b"snap", 0).await.unwrap();

        // Present via WAL and via snapshot; absent otherwise.
        assert!(backend.doc_exists("d-wal").await.unwrap());
        assert!(backend.doc_exists("d-snap").await.unwrap());
        assert!(!backend.doc_exists("d-nope").await.unwrap());

        // The fast path must agree with the list-based fallback.
        let listed = backend.list_documents().await.unwrap();
        assert!(listed.contains(&"d-wal".to_string()));
        assert!(listed.contains(&"d-snap".to_string()));
        assert!(!listed.contains(&"d-nope".to_string()));
    }

    #[tokio::test]
    async fn poisoned_shard_lock_recovers_instead_of_cascading() {
        // #14: a panic while a connection guard is held must NOT turn every
        // subsequent op on that shard into a panic — that would be a
        // daemon-wide crash amplifier on the persistence hot path.
        let backend = SqliteBackend::open_memory().unwrap();
        let pool = &backend.pool;

        // Poison the shard by unwinding while holding its guard.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = pool.shard_for("doc-poison").lock().unwrap();
            panic!("boom while holding the connection guard");
        }));
        assert!(caught.is_err());
        assert!(
            pool.shard_for("doc-poison").lock().is_err(),
            "shard should now be poisoned"
        );

        // The poison-recovering helper still yields a usable connection...
        {
            let conn = pool.lock_shard("doc-poison");
            conn.execute("SELECT 1").unwrap();
        }
        // ...and the normal async persistence API keeps working afterward.
        backend
            .wal_append("doc-poison", b"after-poison", None, &stamp())
            .await
            .unwrap();
        let state = backend.load_document("doc-poison").await.unwrap().unwrap();
        assert_eq!(state.wal_tail.len(), 1);
        assert_eq!(state.wal_tail[0].update, b"after-poison");
    }

    #[tokio::test]
    async fn compact_creates_snapshot_and_trims_wal() {
        let backend = SqliteBackend::open_memory().unwrap();
        let _id1 = backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        let id2 = backend
            .wal_append("doc1", b"u2", None, &stamp())
            .await
            .unwrap();
        let _id3 = backend
            .wal_append("doc1", b"u3", None, &stamp())
            .await
            .unwrap();

        backend.compact("doc1", b"full-state", id2).await.unwrap();

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert_eq!(state.snapshot.as_deref(), Some(b"full-state".as_slice()));
        assert_eq!(state.wal_tail.len(), 1);
        assert_eq!(state.wal_tail[0].update, b"u3");
    }

    #[tokio::test]
    async fn corrupt_snapshot_is_detected_and_discarded() {
        // ADR-032 A5: a snapshot carries a content hash; on load, a mismatch (disk
        // corruption / tampering) is detected and the corrupt snapshot is NOT served.
        let backend = SqliteBackend::open_memory().unwrap();
        backend.compact("d", b"valid-state", 0).await.unwrap();

        // A valid (hash-matching) snapshot loads normally.
        let ok = backend.load_document("d").await.unwrap().unwrap();
        assert_eq!(ok.snapshot.as_deref(), Some(b"valid-state".as_slice()));

        // Corrupt the snapshot bytes WITHOUT updating its hash.
        {
            let conn = backend.pool.shard_for("d").lock().unwrap();
            let mut s = conn
                .prepare("UPDATE snapshots SET state = ?1 WHERE doc_name = 'd'")
                .unwrap();
            s.bind((1, &b"tampered"[..])).unwrap();
            s.next().unwrap();
        }

        // The corrupt snapshot is discarded (degraded to WAL-only, here empty).
        let loaded = backend.load_document("d").await.unwrap();
        assert!(
            loaded.as_ref().is_none_or(|ds| ds.snapshot.is_none()),
            "a corrupt snapshot must be discarded, not served"
        );
    }

    #[tokio::test]
    async fn list_documents_from_wal_and_snapshots() {
        let backend = SqliteBackend::open_memory().unwrap();
        backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        backend
            .wal_append("doc2", b"u2", None, &stamp())
            .await
            .unwrap();
        backend.compact("doc3", b"state", 0).await.unwrap();

        let mut docs = backend.list_documents().await.unwrap();
        docs.sort();
        assert_eq!(docs, vec!["doc1", "doc2", "doc3"]);
    }

    #[tokio::test]
    async fn compact_idempotent() {
        let backend = SqliteBackend::open_memory().unwrap();
        let id = backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        backend.compact("doc1", b"state1", id).await.unwrap();
        backend.compact("doc1", b"state2", id).await.unwrap();

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert_eq!(state.snapshot.as_deref(), Some(b"state2".as_slice()));
        assert!(state.wal_tail.is_empty());
    }

    #[tokio::test]
    async fn delete_document_removes_wal_and_snapshot() {
        let backend = SqliteBackend::open_memory().unwrap();
        let id = backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        backend.compact("doc1", b"snapshot", id).await.unwrap();
        backend
            .wal_append("doc1", b"u2", None, &stamp())
            .await
            .unwrap();

        backend.delete_document("doc1").await.unwrap();

        assert!(backend.load_document("doc1").await.unwrap().is_none());
        assert!(backend.list_documents().await.unwrap().is_empty());
    }

    /// ADR-037 (#171) — the AT-REST confidentiality oracle (the attacker's test). A
    /// key-blind daemon must not retain RECOVERABLE plaintext after a doc is purged. With
    /// `secure_delete=ON` + a TRUNCATE checkpoint, `delete_document` must scrub the bytes
    /// from the DB FILE itself — not merely unlink the rows (SQLite leaves deleted content
    /// legible in free pages / the WAL sidecar otherwise). This is what makes reseal-as-
    /// replace (delete plaintext lineage → recreate as ciphertext) an actual purge.
    #[tokio::test]
    async fn delete_document_scrubs_plaintext_from_the_db_file_at_rest() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collab.sqlite");
        // A unique, recognizable plaintext "canary" — what a pre-enable plaintext share
        // would have written to the daemon before E2E was turned on.
        let canary = b"PLAINTEXT-CANARY-7f3a9e21-must-not-survive-purge";

        let raw_contains_canary = |p: &std::path::Path| -> bool {
            // Scan the DB file AND any -wal/-shm sidecars in the dir (an attacker reads
            // the whole on-disk footprint, not just the main file).
            let mut hit = false;
            for entry in std::fs::read_dir(p.parent().unwrap()).unwrap() {
                let path = entry.unwrap().path();
                let mut buf = Vec::new();
                if std::fs::File::open(&path)
                    .and_then(|mut f| f.read_to_end(&mut buf))
                    .is_ok()
                    && buf.windows(canary.len()).any(|w| w == canary.as_slice())
                {
                    hit = true;
                }
            }
            hit
        };

        {
            // A 5 ms tick: the scrub awaited below need not wait a production second.
            let backend = SqliteBackend::open_with_policy(&db_path, 4, FAST_SCRUB).unwrap();
            // Write the plaintext canary as a node's content, then compact it into the
            // snapshot (mirrors a plaintext share that has been checkpointed to disk).
            let id = backend
                .wal_append("kbn:testkb:n1", canary, None, &stamp())
                .await
                .unwrap();
            backend.compact("kbn:testkb:n1", canary, id).await.unwrap();
            // Also leave a fresh WAL-tail copy (mirrors a not-yet-compacted plaintext edit).
            backend
                .wal_append("kbn:testkb:n1", canary, None, &stamp())
                .await
                .unwrap();
            assert!(
                raw_contains_canary(&db_path),
                "precondition: the plaintext canary is on disk before purge (else the test is vacuous)"
            );

            // The purge (what reseal-as-replace's share_doc triggers), then the scrub
            // it owes, which the background checkpointer runs.
            backend.delete_document("kbn:testkb:n1").await.unwrap();
            backend.wait_for_scrub().await;

            assert!(
                !raw_contains_canary(&db_path),
                "the plaintext canary MUST be scrubbed from the DB file at rest after delete_document (secure_delete + checkpoint)"
            );
        }
    }

    /// ADR-039 A2 (#162): the local blocklist round-trips through storage and — the
    /// security-relevant property — SURVIVES a reopen (a self-protection deny-list that
    /// evaporates on restart is a weak defense). Uses a file-backed DB so the second
    /// `open` is a genuine restart, not a shared in-memory handle.
    #[tokio::test]
    async fn blocklist_round_trips_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collab.sqlite");
        {
            let backend = SqliteBackend::open(&db_path).unwrap();
            backend.add_block("kbA", "SHA256:evil").await.unwrap();
            backend.add_block("kbA", "SHA256:alsobad").await.unwrap();
            backend.add_block("kbB", "SHA256:evil").await.unwrap();
            // Idempotent re-block is a no-op (PRIMARY KEY + INSERT OR IGNORE).
            backend.add_block("kbA", "SHA256:evil").await.unwrap();
            // Unblock drops exactly one (kb_id, principal) pair.
            backend.remove_block("kbA", "SHA256:alsobad").await.unwrap();
        }
        // Reopen — a fresh process would see the durable table.
        let backend = SqliteBackend::open(&db_path).unwrap();
        let mut pairs = backend.load_blocklist().await.unwrap();
        pairs.sort();
        assert_eq!(
            pairs,
            vec![
                ("kbA".to_string(), "SHA256:evil".to_string()),
                ("kbB".to_string(), "SHA256:evil".to_string()),
            ],
            "blocks persist across restart; the unblocked pair is gone; the block is per-KB"
        );
    }

    /// #156 F5 — the compaction AT-REST oracle (the attacker's test). When a superseded
    /// update is trimmed by `compact` (e.g. the pre-E2e-enable manifest title, superseded
    /// by the F5 blank), its plaintext must be scrubbed from the DB FILE — not just
    /// unlinked from the live snapshot. `secure_delete=ON` zeroes the freed pages and the
    /// TRUNCATE checkpoint clears the WAL sidecar, so a grep of the on-disk footprint
    /// finds nothing. This is what makes the F5 `scrub` (compact-after-blank) a real purge.
    #[tokio::test]
    async fn compact_scrubs_superseded_wal_content_from_the_db_file_at_rest() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collab.sqlite");
        let canary = b"TITLE-CANARY-preenable-must-not-survive-compact";

        let raw_contains_canary = |p: &std::path::Path| -> bool {
            let mut hit = false;
            for entry in std::fs::read_dir(p.parent().unwrap()).unwrap() {
                let path = entry.unwrap().path();
                let mut buf = Vec::new();
                if std::fs::File::open(&path)
                    .and_then(|mut f| f.read_to_end(&mut buf))
                    .is_ok()
                    && buf.windows(canary.len()).any(|w| w == canary.as_slice())
                {
                    hit = true;
                }
            }
            hit
        };

        {
            // A 5 ms tick: the scrub awaited below need not wait a production second.
            let backend = SqliteBackend::open_with_policy(&db_path, 4, FAST_SCRUB).unwrap();
            // The original update carrying the cleartext manifest title (the `add_node`).
            let id = backend
                .wal_append("kbc:x", canary, None, &stamp())
                .await
                .unwrap();
            assert!(
                raw_contains_canary(&db_path),
                "precondition: the title is on disk before compaction (else the test is vacuous)"
            );
            // F5 blank → compact: re-snapshot a CLEAN (title-blanked) state + trim the WAL.
            backend
                .compact("kbc:x", b"BLANKED-STATE-no-title", id)
                .await
                .unwrap();
            backend.wait_for_scrub().await;
            assert!(
                !raw_contains_canary(&db_path),
                "the superseded cleartext title MUST be scrubbed from the DB file after compaction \
                 (secure_delete + TRUNCATE checkpoint)"
            );
        }
    }

    #[tokio::test]
    async fn wal_entries_since_filters_correctly() {
        let backend = SqliteBackend::open_memory().unwrap();
        let id1 = backend
            .wal_append("doc1", b"u1", None, &stamp())
            .await
            .unwrap();
        let id2 = backend
            .wal_append("doc1", b"u2", None, &stamp())
            .await
            .unwrap();
        let _id3 = backend
            .wal_append("doc1", b"u3", None, &stamp())
            .await
            .unwrap();

        let entries = backend.wal_entries_since("doc1", id1).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, id2);
        assert_eq!(entries[0].1, b"u2");
    }

    #[tokio::test]
    async fn wal_append_with_and_without_client_id() {
        let backend = SqliteBackend::open_memory().unwrap();
        backend
            .wal_append("doc1", b"with-client", Some(42), &stamp())
            .await
            .unwrap();
        backend
            .wal_append("doc1", b"no-client", None, &stamp())
            .await
            .unwrap();

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert_eq!(state.wal_tail[0].client_id, Some(42));
        assert_eq!(state.wal_tail[1].client_id, None);
    }

    #[tokio::test]
    async fn compact_with_zero_wal_id() {
        let backend = SqliteBackend::open_memory().unwrap();
        backend
            .compact("doc1", b"initial-snapshot", 0)
            .await
            .unwrap();

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert_eq!(
            state.snapshot.as_deref(),
            Some(b"initial-snapshot".as_slice())
        );
        assert!(state.wal_tail.is_empty());
    }

    #[tokio::test]
    async fn delete_nonexistent_document_is_noop() {
        let backend = SqliteBackend::open_memory().unwrap();
        backend.delete_document("does-not-exist").await.unwrap();
    }

    #[tokio::test]
    async fn concurrent_wal_writes_different_docs() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());

        let mut handles = Vec::new();
        for i in 0u64..10 {
            let backend = Arc::clone(&backend);
            let doc_name = format!("doc{i}");
            handles.push(tokio::spawn(async move {
                for j in 0u8..5 {
                    backend
                        .wal_append(&doc_name, &[j], Some(i), &stamp())
                        .await
                        .unwrap();
                }
            }));
        }

        let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            for h in handles {
                h.await.unwrap();
            }
        })
        .await;
        assert!(result.is_ok(), "concurrent writes must not deadlock");

        let docs = backend.list_documents().await.unwrap();
        assert_eq!(docs.len(), 10);
        for i in 0..10 {
            let state = backend
                .load_document(&format!("doc{i}"))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(state.wal_tail.len(), 5, "doc{i} should have 5 WAL entries");
        }
    }

    /// The SQLite every daemon build links must retry a busy lock in
    /// milliseconds. Without `HAVE_USLEEP`, SQLite's busy handler sleeps in
    /// whole seconds, so a write that meets another writer's lock waits at
    /// least a second (measured: hosted write rates fell from 162/s to about
    /// 20/s, and an 8-writer burst returned "database is locked"). A lock
    /// held for 50 ms must therefore cost a waiter well under a second.
    #[test]
    fn a_busy_lock_is_retried_in_milliseconds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("busy.db");
        let holder = sqlite::open(&path).unwrap();
        holder
            .execute("PRAGMA journal_mode=WAL; CREATE TABLE t (x)")
            .unwrap();
        holder.execute("BEGIN IMMEDIATE").unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            holder.execute("COMMIT").unwrap();
        });
        let waiter = sqlite::open(&path).unwrap();
        waiter.execute("PRAGMA busy_timeout=5000").unwrap();
        let started = std::time::Instant::now();
        waiter.execute("BEGIN IMMEDIATE").unwrap();
        let waited = started.elapsed();
        waiter.execute("COMMIT").unwrap();
        release.join().unwrap();
        assert!(
            waited < std::time::Duration::from_millis(800),
            "a 50 ms lock cost {waited:?}: SQLite is sleeping in whole seconds (built without HAVE_USLEEP)"
        );
    }

    /// ADR-116 D2: a version an update carries (a handoff) as `who`, at time
    /// 5 s, recording node `n` titled `title`.
    fn handoff_stamp(who: &str, title: Option<&str>) -> EditStamp {
        use mae_sync::kb::history::VersionKind;
        let mut s = EditStamp::new(Attribution::Principal(who).into(), 5_000);
        s.checkpoint = title.map(|t| Checkpoint {
            kb_id: "kb".into(),
            node_id: "n".into(),
            kind: VersionKind::Edit,
            content: mae_sync::kb::KbNodeDoc::new_created_at("n", t, "", &[], 1).materialize(),
            name: None,
            summary: None,
            restored_from: None,
            request: None,
            if_changed: false,
        });
        s
    }

    /// A version cut by an update commits with it or not at all: when the
    /// update's COMMIT fails, the version is gone too, and the shard is usable.
    /// Kills a cut made in its own transaction, which would record a handoff
    /// to an update that never landed.
    #[tokio::test]
    async fn a_version_cut_by_an_update_rolls_back_with_it() {
        let backend = SqliteBackend::open_memory().unwrap();
        let doc = mae_sync::kb_node_doc_name("kb", "n");
        backend
            .wal_append(&doc, b"u1", None, &handoff_stamp("alice", None))
            .await
            .unwrap();
        fail_commits_after_insert_into(&backend, "wal");
        let lost = backend
            .wal_append(&doc, b"u2", None, &handoff_stamp("bob", Some("A")))
            .await;
        assert!(lost.is_err());
        stop_failing_commits(&backend, "wal");
        assert!(backend.history_list("kb", "n").await.unwrap().is_empty());
        backend
            .wal_append(&doc, b"u2", None, &handoff_stamp("bob", Some("A")))
            .await
            .unwrap();
        let h = backend.history_list("kb", "n").await.unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!((h[0].wal_from, h[0].wal_to, h[0].created_at), (0, 1, 5));
        assert_eq!(h[0].editors.len(), 1, "{:?}", h[0].editors);
        assert_eq!(h[0].editors[0].principal, "alice");
    }

    /// A checkpoint for another document than the one written is refused, and
    /// the write with it: a version can only ever describe its own node.
    #[tokio::test]
    async fn a_checkpoint_for_another_document_is_refused() {
        let backend = SqliteBackend::open_memory().unwrap();
        let other = mae_sync::kb_node_doc_name("kb", "m");
        assert!(backend
            .wal_append(&other, b"u", None, &handoff_stamp("bob", Some("A")))
            .await
            .is_err());
        assert!(backend.load_document(&other).await.unwrap().is_none());
        assert!(backend.history_list("kb", "n").await.unwrap().is_empty());
    }

    /// A cut that finds the content unchanged writes no version but still
    /// starts a new session: the handoff after it is seen. Kills a session
    /// measured from the last WRITTEN version, under which this back-and-forth
    /// loses a version.
    #[tokio::test]
    async fn an_unchanged_cut_still_starts_a_new_session() {
        let backend = SqliteBackend::open_memory().unwrap();
        let doc = mae_sync::kb_node_doc_name("kb", "n");
        backend
            .wal_append(&doc, b"a", None, &handoff_stamp("alice", None))
            .await
            .unwrap();
        backend
            .wal_append(&doc, b"b", None, &handoff_stamp("bob", Some("A")))
            .await
            .unwrap();
        backend
            .wal_append(&doc, b"c", None, &handoff_stamp("carol", Some("A")))
            .await
            .unwrap();
        assert_eq!(
            backend.history_list("kb", "n").await.unwrap().len(),
            1,
            "unchanged: no version"
        );
        let s = backend.history_session("kb", "n").await.unwrap();
        assert_eq!(s, vec![(EditorKind::Principal, "carol".to_string())]);
    }

    fn checkpoint_for(node: &str, title: &str) -> Checkpoint {
        Checkpoint {
            kb_id: "kb".into(),
            node_id: node.into(),
            kind: mae_sync::kb::history::VersionKind::Edit,
            content: mae_sync::kb::KbNodeDoc::new_created_at(node, title, "", &[], 1).materialize(),
            name: None,
            summary: None,
            restored_from: None,
            request: None,
            if_changed: false,
        }
    }

    fn key_rows(backend: &SqliteBackend) -> i64 {
        let conn = backend.pool.lock_primary();
        let mut stmt = conn
            .prepare("SELECT COUNT(*) FROM kb_history_keys")
            .unwrap();
        stmt.next().unwrap();
        stmt.read::<i64, _>(0).unwrap()
    }

    /// A KB's first versions, cut at the same moment on different nodes (so
    /// on different shard connections of one database file), all use one
    /// history key: the first transaction makes it and the rest read it.
    /// Kills a key made outside the cut's transaction, or one that replaces
    /// an existing key, under either of which earlier versions stop verifying.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_first_cuts_share_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(SqliteBackend::open(&dir.path().join("state.db")).unwrap());
        for round in 0..3 {
            let tasks: Vec<_> = (0..16)
                .map(|i| {
                    let b = Arc::clone(&backend);
                    tokio::spawn(async move {
                        let cp = checkpoint_for(&format!("n{i}"), &format!("r{round}"));
                        b.history_cut(cp, 1).await.unwrap()
                    })
                })
                .collect();
            for t in tasks {
                t.await.unwrap();
            }
        }
        assert_eq!(key_rows(&backend), 1);
        let key = backend.history_key("kb").await.unwrap().expect("a key");
        for i in 0..16 {
            let node = format!("n{i}");
            let h = backend.history_list("kb", &node).await.unwrap();
            assert_eq!(h.len(), 3, "{node}");
            let verified = mae_sync::kb::history::verify_chain("kb", &node, &h, None, Some(&key));
            assert!(verified.is_ok(), "{node}: {verified:?}");
        }
    }

    /// Once a KB's history key is released (it switched to E2E), an update
    /// that would cut a version still lands, cuts nothing, and makes no new
    /// key. Kills a cut that fails its update, and one that re-creates a key.
    #[tokio::test]
    async fn a_released_key_skips_the_cut_and_is_not_recreated() {
        let backend = SqliteBackend::open_memory().unwrap();
        let doc = mae_sync::kb_node_doc_name("kb", "n");
        backend
            .history_cut(checkpoint_for("n", "before"), 1)
            .await
            .unwrap();
        backend
            .pool
            .lock_primary()
            .execute("UPDATE kb_history_keys SET key = NULL, released_at = 2 WHERE kb_id = 'kb'")
            .unwrap();
        backend
            .wal_append(&doc, b"u", None, &handoff_stamp("bob", Some("after")))
            .await
            .unwrap();
        let state = backend.load_document(&doc).await.unwrap().unwrap();
        assert_eq!(state.wal_tail.len(), 1, "the update landed");
        assert_eq!(
            backend.history_list("kb", "n").await.unwrap().len(),
            1,
            "no version cut"
        );
        assert!(
            backend.history_key("kb").await.unwrap().is_none(),
            "no new key"
        );
        assert_eq!(key_rows(&backend), 1, "the released marker stays");
    }
}
