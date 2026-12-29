//! Document store — per-document locking with WAL-first persistence.
//!
//! `DocStore` manages in-memory CRDT documents backed by a storage backend.
//! The outer `RwLock` protects the map (read to find, write to create/evict).
//! Each document has its own `Mutex` for concurrent access to different docs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use mae_sync::encoding::validate_update;
use mae_sync::kb::KbCollectionDoc;
use mae_sync::membership::{
    derive_governance, derive_valid_members_governed, Governance, MembershipView, ValidMember,
};
use mae_sync::text::TextSync;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::doc_editors::{
    Authors, EditClock, EditStamp, EditorKind, EditorsSince, PendingChange, Writer,
};
use crate::storage::{
    AnchorSource, Checkpoint, SeedNodeRow, SeedRecord, SeedUpdate, SeedUpdateNode, StorageBackend,
    StorageError,
};

/// Built-in default for the per-update size gate (bytes), used when the operator
/// has not set `[collab.sync] max_update_size_bytes` in `daemon.toml`. A fixed
/// DoS/allocation safety bound (a hostile or buggy peer cannot force an unbounded
/// per-message allocation) with headroom for a large node's full-state push.
/// Kept in sync with `SyncConfig::default().max_update_size_bytes`. Operators can
/// raise it via config (see [`DocStore::with_max_update_size`]).
pub const DEFAULT_MAX_UPDATE_SIZE: usize = 4_194_304; // 4 MiB

/// Per-document state.
struct DocEntry {
    sync: TextSync,
    /// Last WAL sequence ID applied.
    wal_seq: u64,
    /// Updates since last compaction.
    update_count: u64,
    /// Timestamp of last activity (update/read).
    last_activity: std::time::Instant,
    /// Number of clients currently connected to this document.
    connected_clients: u32,
    /// Monotonically increasing save epoch. Incremented on each save_intent.
    save_epoch: u64,
    /// User who last saved this document.
    last_saved_by: Option<String>,
    /// Session ID of the client that shared this document (None if loaded from WAL).
    sharer_session_id: Option<u64>,
}

/// Statistics for a single document.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DocStats {
    pub wal_seq: u64,
    pub update_count: u64,
    pub content_length: usize,
    pub idle_secs: u64,
    pub connected_clients: u32,
    pub save_epoch: u64,
    pub last_saved_by: Option<String>,
}

/// Result of a save intent check.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "status")]
pub enum SaveIntentResult {
    #[serde(rename = "ok")]
    Ok {
        server_hash: String,
        save_epoch: u64,
    },
    #[serde(rename = "conflict")]
    Conflict { server_hash: String },
}

/// Thread-safe document store with per-document locking.
/// The blobs a KB's published revisions reference, and the review event
/// they were computed at (ADR-113 Amendment 5).
pub(crate) type PublishedBlobs = (u64, Arc<BTreeSet<String>>);

pub struct DocStore {
    docs: RwLock<HashMap<String, Arc<Mutex<DocEntry>>>>,
    storage: Arc<dyn StorageBackend>,
    compact_threshold: u64,
    /// Maximum number of documents allowed in memory (0 = unlimited).
    max_documents: usize,
    /// Maximum WAL entries before forced compaction (0 = no forced compaction).
    max_wal_entries: u64,
    /// Largest payload (a KB node's body, or a text document's content) an
    /// update may grow a document to, in UTF-8 bytes (0 = unlimited). ADR-109 D6.
    max_document_size_bytes: usize,
    /// `[collab.sync] max_message_bytes`; see [`DocStore::message_bound`].
    max_message_bytes: Option<usize>,
    /// Maximum single sync-update payload size in bytes (0 = use the built-in
    /// default). Operator-tunable via `daemon.toml` `[collab.sync]
    /// max_update_size_bytes`; enforced by the collab handler's per-update gate.
    max_update_size_bytes: usize,
    /// KB metadata registry (kb_id → metadata JSON).
    kb_metas: RwLock<HashMap<String, serde_json::Value>>,
    /// The daemon's signing identity (ADR-026), set in key-auth mode. Present ⇒ the
    /// daemon signs membership ops for KBs it owns (`signer.fingerprint() == owner`)
    /// into the op-log; absent (psk/none) ⇒ legacy unsigned membership only.
    signer: std::sync::OnceLock<Arc<mae_mcp::identity::Identity>>,
    /// The identity bindings (ADR-098 Amendment 1), when the OAuth listener
    /// binds IdP subjects: publication review asks it whether a named
    /// performer is a person (ADR-113 E11, `performer_not_person`).
    bindings: std::sync::OnceLock<Arc<crate::identity_binding::BindingStore>>,
    /// The KB attachment store (ADR-115), when `oauth.attachments_enabled`
    /// opened one. Set once at startup, beside the signer, so every reader
    /// that is handed this store (the live site, `kb/node.attach`) can ask
    /// whether a KB holds a blob without a second handle being threaded
    /// through the listener. Absent: no attachment resolves.
    blob_store: std::sync::OnceLock<Arc<crate::blob_store::BlobStore>>,
    /// G5.7: the directory reader grants, set once at startup when
    /// `[directory]` is configured. Absent: no directory principal reads
    /// anything.
    directory_grants: std::sync::OnceLock<Arc<crate::directory::GrantStore>>,
    /// ADR-117 Amendment 2: `[directory.kbs]`, set once at startup when
    /// `[directory] source = "claims"`. A reader's groups then come from its
    /// own token (`directory::claims`), and no grant store is attached.
    directory_claims: std::sync::OnceLock<Arc<std::collections::BTreeMap<String, Vec<String>>>>,
    /// ADR-113 E8: the operator's second-factor values and window for
    /// controlled acts, set once at startup. Unset: no accepted value, so an
    /// act that needs one is refused (fail closed).
    step_up: std::sync::OnceLock<crate::sign_in::StepUpRule>,
    /// ADR-117 D9: `[audit] groups`, set once at startup from the daemon's
    /// local configuration. Unset or empty: nobody is an auditor.
    audit_groups: std::sync::OnceLock<Vec<String>>,
    /// Per-KB content trust anchor (ADR-026): the owner pubkey a peer verifies the
    /// op-log genesis against. Registered for a KB JOINED from a relay we don't
    /// trust (the join-ticket node-id, by the dialer), and — ADR-036 Amendment 1
    /// F1 — for a KB an editor shares here (the sharing session's key, at first
    /// share, or at its owner's next share or write for a KB shared before).
    /// When present and the KB's op-log is rooted at a genesis this key signed,
    /// `kb_access` and content-op verification derive membership from that log
    /// (`signed_membership_anchor`); otherwise from the member list.
    /// An in-memory cache written through to the durable `kb_anchors` table and
    /// hydrated at startup ([`DocStore::load_local_state`]).
    kb_anchors: RwLock<HashMap<String, ([u8; 32], AnchorSource)>>,
    /// The read-only KBs (G1.2), from the durable `kb_read_only` table.
    /// `None` until first read: loaded on demand, in the daemon and in every
    /// offline command alike, so no process writes a KB without having read
    /// whether it may. A failed load stays `None` and refuses the write.
    read_only_kbs: RwLock<Option<std::collections::HashSet<String>>>,
    /// The withdrawn KBs (G3.3), from the durable `kb_withdrawn` table, loaded
    /// on first read like `read_only_kbs`. A failed load stays `None`, and
    /// the access check refuses on it.
    withdrawn_kbs: RwLock<Option<std::collections::HashSet<String>>>,
    /// Each KB's incarnation, from the durable `kb_incarnation` table (a KB
    /// not listed is at 0), loaded on first read like `withdrawn_kbs`. A
    /// failed load stays `None`, and the write fence refuses on it.
    kb_incarnations: RwLock<Option<HashMap<String, u64>>>,
    /// G1.1a: KBs a live seed update holds read-only (how many hold each),
    /// changed only under `read_only_kbs`'s write lock.
    read_only_pins: std::sync::Mutex<HashMap<String, usize>>,
    /// ADR-036 Amendment 1 F6: whether unsigned content ops are refused, and how
    /// many were accepted while they were not.
    content_ops: crate::content_op_policy::ContentOpPolicy,
    /// Change-feed sender (ADR-029 B2): every mutation to a durable KB doc (`kbc:`/`kb:`)
    /// emits its doc name here, so the projector re-derives the cozo projection. One
    /// seam for hub (`collab_handler`) and p2p (`dialer`) — both land at `apply_update`.
    /// Absent ⇒ no projector wired (e.g. a pure relay); emits are dropped.
    change_tx: std::sync::OnceLock<tokio::sync::mpsc::UnboundedSender<String>>,
    /// Per KB: the content generation (`kb_generation`) its anchor claims
    /// were last fully refreshed at, so a lookup in an unchanged KB reads no
    /// document (`node_anchors`).
    anchors_clean: std::sync::Mutex<HashMap<String, u64>>,
    /// Per-KB content generation: moves after every committed write to a KB's
    /// collection or node documents (and a deletion of one), so a reader that
    /// took it BEFORE reading content can tell whether what it read is still
    /// current. The live site's derivation cache keys on it (`site_cache`).
    kb_generations: std::sync::Mutex<HashMap<String, u64>>,
    /// Per KB, moved by every change to what decides who may read it: its
    /// collection document, its anchor, its blocklist
    /// ([`Self::kb_access_generation`]).
    kb_access_generations: std::sync::Mutex<HashMap<String, u64>>,
    /// KB → the blobs its published revisions reference (ADR-113 Amendment
    /// 5), under the review event it was computed at: what a reader may
    /// download. Only a review event changes which revisions are published.
    pub(crate) published_blobs: std::sync::Mutex<HashMap<String, PublishedBlobs>>,
    /// KB → its published view's anchor claims (#1148), under the review
    /// event they were derived at (`review::published_anchors`).
    pub(crate) published_anchors:
        std::sync::Mutex<HashMap<String, crate::review::published_anchors::Cached>>,
    /// Held while a KB's published anchor claims are rebuilt, so a burst of
    /// lookups after a review event builds once.
    pub(crate) published_anchor_builds: Mutex<()>,
    /// The live site's derived KBs (ADR-119 D6, first step).
    site_cache: crate::site_cache::SiteCache,
    /// Per-KB LOCAL self-protection blocklist (ADR-039 A2, #162): principals this
    /// daemon refuses to trust, enforced at EVERY membership-derivation site via
    /// [`DocStore::membership_view_for`]. Purely local — NEVER propagated to peers and
    /// NEVER stored in the synced `kbc:` collection (that would be a signed op-log
    /// Remove, a different thing). An in-memory read cache write-through-backed by the
    /// durable `kb_blocklist` table; hydrated at startup by [`DocStore::load_blocklists`].
    kb_blocklists: RwLock<HashMap<String, BTreeSet<String>>>,
    /// ADR-042 (#247): memoized membership derivation. The full op-log decode +
    /// `derive_governance` + `derive_valid_members_governed` runs on EVERY anchored/E2E access;
    /// this caches the result per KB. INVALIDATION triggers: an op-log advance changes the
    /// collection state-vector (SV mismatch ⇒ recompute); a local block/unblock removes the
    /// entry explicitly (the blocklist is per-peer, not in the SV); a member timebox
    /// (`expires_at`) is bounded by `valid_until`. The cache must NEVER serve a stale set that
    /// admits a removed member or misses a rotation.
    derive_cache: RwLock<HashMap<String, CachedDerive>>,
    /// The daemon's `authorized_keys` path (ADR-018, #73), set in key-auth mode. Present ⇒
    /// `load_collection` resolves legacy v1 (label-based) collections to fingerprint-anchored
    /// v2 automatically on load via `migrate_if_legacy`, instead of only on owner re-share.
    /// Re-read fresh from disk on every use (I-10: authorize/revoke take effect live).
    authorized_keys_path: std::sync::OnceLock<std::path::PathBuf>,
    /// The clock the per-document editor record (ADR-113 D3) is stamped with.
    /// Wall clock in production; injectable so tests order edits without sleeping.
    clock: EditClock,
    /// The operator's `[bin]` settings (ADR-125 D7).
    bin_policy: crate::node_bin::BinPolicy,
    /// Striped per-document gates ordering every write against a
    /// whole-document replace (`share_doc`/`restore_doc`), which takes its
    /// stripe EXCLUSIVELY. A replace deletes storage, swaps the in-memory entry
    /// and appends its WAL row outside any entry lock, so the entry lock alone
    /// cannot order it against anyone holding the OLD entry: an edit that
    /// grabbed the old entry could apply to it in memory while its WAL row
    /// landed on the new document (memory and disk then disagree), or be
    /// deleted with the old document after it was acknowledged. `apply_update`,
    /// `compact_doc` and `state_with_high_water` take the stripe SHARED, so
    /// they run alongside each other (the entry lock orders them) but never
    /// across a replace: each is wholly before it or wholly after it.
    ///
    /// @ai-caution: [sync] Always taken BEFORE `docs` or an entry lock, never
    /// while holding one, and never twice in one task (a queued replace would
    /// deadlock a nested shared acquisition) — `apply_update` releases it
    /// before compacting. Striped (not per name) so it stays bounded; two
    /// documents sharing a stripe only wait on each other's replaces.
    replace_gates: Box<[RwLock<()>]>,
    /// Striped per-KB gates for a switch to E2E (see `doc_store_e2e_switch`):
    /// every write to a `kbc:` document holds its KB's stripe, and so does a
    /// review request from its E2E re-check to its commit.
    e2e_switch_gates: Box<[Mutex<()>]>,
    /// Striped per-KB gates for a first share (see [`Self::first_share_gate`]).
    first_share_gates: Box<[Mutex<()>]>,
    /// Writes and anchors refused for switching a KB to E2E over plaintext.
    e2e_switches_refused: std::sync::atomic::AtomicU64,
    /// The per-KB rate limit on those refusals' warnings.
    e2e_refusal_log: e2e_switch::RefusalLog,
    /// Writes refused for setting the E2E flag the signed op-log does not
    /// hold (#1111), and the per-KB rate limit on their warnings.
    unsigned_e2e_switches_refused: std::sync::atomic::AtomicU64,
    unsigned_e2e_refusal_log: e2e_switch::RefusalLog,
    /// KB → whether it reads as E2E, and what that was decided on.
    e2e_known: e2e_switch::KnownE2e,
    /// Test seams: one-shot pauses at the points where the races between a
    /// replace and the others can happen, so each interleaving is driven
    /// deterministically.
    #[cfg(test)]
    pauses: Pauses,
}

/// The test seams (see `DocStore::pauses`).
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Pauses {
    /// `state_with_high_water`, between its state and high-water reads.
    pub high_water: std::sync::Mutex<Option<Pause>>,
    /// A replace, between its size probe and its storage swap.
    pub replace: std::sync::Mutex<Option<Pause>>,
    /// `apply_update`, after it has the entry and before it locks it.
    pub apply: std::sync::Mutex<Option<Pause>>,
    /// `compact_doc`, between reading the state and writing the snapshot.
    pub compact: std::sync::Mutex<Option<Pause>>,
    /// `review_freeze` (ADR-113 A2), between reading the content and reading
    /// the high-water mark.
    pub freeze: std::sync::Mutex<Option<Pause>>,
    /// `derived_membership`, between reading its inputs and caching the
    /// result.
    pub derive: std::sync::Mutex<Option<Pause>>,
    /// `purge_binned` (ADR-125 D5), between dropping the document from memory
    /// and the purge's transaction.
    pub purge: std::sync::Mutex<Option<Pause>>,
    /// The review chain's export, inside its read transaction, between
    /// reading the events and reading the last one. A closure, not a
    /// [`Pause`]: a transaction cannot await.
    pub between_export_reads: std::sync::Mutex<Option<ReadHook>>,
    /// A draft reader's working copy (ADR-113 Amendment 9), between the reads
    /// of it and the second decision on its node (`review::served`).
    pub after_working_read: std::sync::Mutex<Option<Pause>>,
    /// A draft reader's list or search, after the read of the published view
    /// and before the reads of the unserved nodes.
    pub after_published_read: std::sync::Mutex<Option<Pause>>,
}

#[cfg(test)]
pub(crate) type ReadHook = Box<dyn FnOnce() + Send>;

/// Number of [`DocStore::replace_gates`] stripes.
const REPLACE_GATE_STRIPES: usize = 64;

/// Number of [`DocStore::first_share_gates`] stripes.
const FIRST_SHARE_GATE_STRIPES: usize = 64;

/// The stripe of `key` among `stripes` (FNV-1a), for the striped gates.
fn stripe_of(key: &str, stripes: usize) -> usize {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    hash as usize % stripes
}

/// A one-shot pause (see `DocStore::pauses`): the paused task signals
/// `reached` and waits for `proceed`.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Pause {
    pub reached: Arc<tokio::sync::Notify>,
    pub proceed: Arc<tokio::sync::Notify>,
}

/// A derived membership snapshot (ADR-042): the governance + valid-member set for a KB at a
/// point in its op-log. Shared behind an `Arc` so a cache hit never clones the member map.
pub struct DerivedMembership {
    pub governance: Governance,
    pub members: BTreeMap<String, ValidMember>,
    /// Whether the log is rooted at a genesis the anchor signed
    /// (`membership::has_anchored_genesis`). Without one, `members` is empty
    /// by construction and the KB's membership is read from its member list
    /// instead (ADR-036 Amendment 1 F2, `signed_membership_anchor`).
    pub genesis_verified: bool,
}

/// Why [`DocStore::set_kb_anchor`] refused a join's anchor: a KB's anchor is
/// stored once (ADR-036 Amendment 1 F1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorRefused {
    /// This hub records the KB's anchor itself: it hosts the KB, so no join
    /// ticket may anchor it, with any key.
    HubRecorded,
    /// The KB is already joined under another owner key.
    OtherKey,
    /// The anchor would make the KB read as E2E while this daemon holds
    /// plaintext the switch would leave readable (`doc_store_e2e_switch`).
    E2eSwitch(crate::storage::PlaintextHeld),
}

impl std::fmt::Display for AnchorRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::HubRecorded => {
                "this daemon hosts the KB and recorded its anchor itself; a join ticket cannot \
                 anchor it"
            }
            Self::OtherKey => "the KB is already anchored to another owner key",
            Self::E2eSwitch(_) => {
                "the anchor would switch the KB to E2E while this daemon holds its plaintext"
            }
        })
    }
}

/// One [`DocStore::derive_cache`] entry. A hit requires the collection SV **and** anchor to still
/// match AND `now < valid_until` (the earliest future member timebox that would flip the set).
struct CachedDerive {
    sv: Vec<u8>,
    anchor: [u8; 32],
    valid_until: u64,
    result: Arc<DerivedMembership>,
}

/// What [`DocStore::apply_patch`] applies.
pub(crate) enum Patch<'a> {
    /// An update the caller already has.
    Bytes(&'a [u8]),
    /// A restore (ADR-116 Amendment 2): a character diff to `target` from the
    /// document as it stands, computed under its lock, with the rollback
    /// version cut after it in the same transaction.
    Restore {
        target: &'a mae_sync::kb::MaterializedNode,
        after: Box<crate::storage::AfterCut>,
    },
}

impl Patch<'_> {
    /// The update to apply to `sync`, and the version to cut after it.
    /// Refused, with nothing applied, when the target's attachments cannot be
    /// restored onto the node (as the seed refuses).
    fn resolve(
        self,
        doc_name: &str,
        sync: &TextSync,
    ) -> Result<(Vec<u8>, Option<crate::storage::AfterCut>), StorageError> {
        let (target, after) = match self {
            Patch::Bytes(update) => return Ok((update.to_vec(), None)),
            Patch::Restore { target, after } => (target, after),
        };
        let mut node = mae_sync::kb::KbNodeDoc::from_bytes(&sync.encode_state())
            .map_err(|e| StorageError::Sqlite(format!("{doc_name}: {e}")))?;
        let update = node.assign(target);
        if node.attachments() != target.attachments {
            return Err(StorageError::Sqlite(format!(
                "{doc_name}: the version's attachments cannot be restored onto the node; nothing was written"
            )));
        }
        validate_update(&update)
            .map_err(|e| StorageError::Sqlite(format!("invalid update: {e}")))?;
        Ok((update, Some(*after)))
    }
}

/// Apply `update` to `doc` in memory. For a collection: whether it changed
/// what "is E2E" is read from, the only kind of write that can switch the KB
/// (`doc_store_e2e_switch`); `false` for any other document.
fn apply_in_memory(
    doc: &mut DocEntry,
    update: &[u8],
    collection: bool,
) -> Result<bool, StorageError> {
    let watch = collection.then(|| KbCollectionDoc::watch_encryption_inputs(doc.sync.doc()));
    doc.sync
        .apply_update(update)
        .map_err(|e| StorageError::Sqlite(format!("apply failed: {e}")))?;
    Ok(watch.is_some_and(|w| w.touched()))
}

/// Result of applying an update.
#[derive(Debug)]
pub struct ApplyResult {
    /// The update bytes to broadcast to other clients.
    pub update: Vec<u8>,
    /// The WAL sequence ID assigned to this update.
    pub wal_seq: u64,
    /// A restore's rollback version, read back under the document's lock
    /// (every cut of the node takes it, so it is the node's latest then).
    /// `None` for any other write, or if it could not be read back.
    pub cut: Option<crate::storage::Listed>,
}

/// May this access bring a DURABLE document into existence? (ADR-105.)
///
/// Ephemeral docs (buffers) are created on demand by design — `sync/share` and
/// `sync/full_state` on a fresh name are supposed to mint one. Durable docs (KB
/// nodes and collections) are not: they exist because someone shared or synced
/// them, and any other path that creates one is manufacturing state out of a
/// question. Keyed on the doc ADDRESS via `is_durable_doc`, the same
/// `DocAddress` machinery ADR-105 Stage 1 introduced for exactly this reason —
/// so the rule is enforced by the type of the thing, not by each caller
/// remembering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DurableCreation {
    /// This access is a genuine creation path (`share_doc`, or a peer update
    /// legitimately delivering content before its manifest entry).
    Allowed,
    /// Anything else. A missing durable doc is an error, never a fresh empty one.
    Refused,
}

/// Whether a document holds **durable KB content** — a KB collection (`kbc:{kb_id}`)
/// or a KB node (`kb:{node_id}`) — versus ephemeral collab-session state.
///
/// Durability follows the KB-content naming contract (ADR-029/032): KB docs are the
/// source of truth and must survive idle eviction. They may be dropped from memory
/// (and lazy-reloaded on next access), but are **never deleted from storage** — so a
/// hosted KB with no connected client is not destroyed. Everything else (e.g. a
/// transient buffer-collab session) keeps the evict-and-delete behavior. A future
/// refinement could make this an explicit per-doc flag (e.g. to distinguish a hosted
/// KB from a transiently-previewed one); the prefix rule matches today's flows.
///
/// @ai-caution: [kb-scoping] (ADR-105 D1) Matches the ADDRESS TYPE, not a string
/// prefix. This predicate decides whether a document is **deleted from storage** on
/// idle eviction, so a KB doc that stops being recognized here is not a subtle
/// degradation — it is silent data loss. Keying on `starts_with("kb:")` meant any
/// change to node addressing would have done exactly that.
pub(crate) fn is_durable_doc(name: &str) -> bool {
    match mae_sync::DocAddress::parse(name) {
        Some(mae_sync::DocAddress::KbNode { .. })
        | Some(mae_sync::DocAddress::KbCollection { .. }) => true,
        // Transient buffer collab, and anything unrecognized: evict-and-delete, as before.
        Some(mae_sync::DocAddress::File { .. })
        | Some(mae_sync::DocAddress::Shared { .. })
        | None => false,
    }
}

impl DocStore {
    /// How the backing store's WAL stands (`daemon/status`): its size, and any
    /// ADR-037 scrub still owed. `None` for a backend with no WAL.
    pub fn storage_health(&self) -> Option<crate::storage::StorageHealth> {
        self.storage.storage_health()
    }

    pub fn new(storage: Arc<dyn StorageBackend>, compact_threshold: u64) -> Self {
        DocStore {
            docs: RwLock::new(HashMap::new()),
            storage,
            compact_threshold,
            max_documents: 0,
            max_wal_entries: 0,
            max_document_size_bytes: 0,
            max_message_bytes: None,
            max_update_size_bytes: 0,
            kb_metas: RwLock::new(HashMap::new()),
            signer: std::sync::OnceLock::new(),
            bindings: std::sync::OnceLock::new(),
            blob_store: std::sync::OnceLock::new(),
            directory_grants: std::sync::OnceLock::new(),
            directory_claims: std::sync::OnceLock::new(),
            step_up: std::sync::OnceLock::new(),
            audit_groups: std::sync::OnceLock::new(),
            kb_anchors: RwLock::new(HashMap::new()),
            read_only_kbs: RwLock::new(None),
            withdrawn_kbs: RwLock::new(None),
            kb_incarnations: RwLock::new(None),
            read_only_pins: std::sync::Mutex::new(HashMap::new()),
            content_ops: crate::content_op_policy::ContentOpPolicy::default(),
            change_tx: std::sync::OnceLock::new(),
            anchors_clean: std::sync::Mutex::new(HashMap::new()),
            kb_generations: std::sync::Mutex::new(HashMap::new()),
            kb_access_generations: std::sync::Mutex::new(HashMap::new()),
            published_blobs: std::sync::Mutex::new(HashMap::new()),
            published_anchors: std::sync::Mutex::new(HashMap::new()),
            published_anchor_builds: Mutex::new(()),
            site_cache: crate::site_cache::SiteCache::default(),
            kb_blocklists: RwLock::new(HashMap::new()),
            derive_cache: RwLock::new(HashMap::new()),
            authorized_keys_path: std::sync::OnceLock::new(),
            clock: crate::doc_editors::system_clock(),
            bin_policy: crate::node_bin::BinPolicy::default(),
            replace_gates: (0..REPLACE_GATE_STRIPES).map(|_| RwLock::new(())).collect(),
            e2e_switch_gates: (0..e2e_switch::SWITCH_GATE_STRIPES)
                .map(|_| Mutex::new(()))
                .collect(),
            first_share_gates: (0..FIRST_SHARE_GATE_STRIPES)
                .map(|_| Mutex::new(()))
                .collect(),
            e2e_switches_refused: std::sync::atomic::AtomicU64::new(0),
            e2e_refusal_log: e2e_switch::RefusalLog::default(),
            unsigned_e2e_switches_refused: std::sync::atomic::AtomicU64::new(0),
            unsigned_e2e_refusal_log: e2e_switch::RefusalLog::default(),
            e2e_known: e2e_switch::KnownE2e::default(),
            #[cfg(test)]
            pauses: Pauses::default(),
        }
    }

    /// Memory-evict the least-recently-used **idle** (no connected client)
    /// document to make room (ADR-032 A2) — the doc stays on disk and
    /// lazy-reloads. Never an in-use entry: a candidate whose entry is locked,
    /// or whose replace gate is held (an edit holding the entry before locking
    /// it, a replace, a compaction), is skipped. Both checks use `try_*`: the
    /// caller holds `docs` (and possibly a stripe shared), so waiting here could
    /// deadlock. Returns the evicted name, `None` when nothing is evictable.
    fn evict_lru(&self, docs: &mut HashMap<String, Arc<Mutex<DocEntry>>>) -> Option<String> {
        let mut idle: Vec<(std::time::Instant, String)> = docs
            .iter()
            .filter_map(|(name, entry)| {
                let doc = entry.try_lock().ok()?;
                (doc.connected_clients == 0).then(|| (doc.last_activity, name.clone()))
            })
            .collect();
        idle.sort();
        for (_, name) in idle {
            if let Ok(_gate) = self.replace_gate(&name).try_write() {
                docs.remove(&name);
                return Some(name);
            }
        }
        None
    }

    /// The gate for `doc_name` (see `replace_gates`).
    fn replace_gate(&self, doc_name: &str) -> &RwLock<()> {
        &self.replace_gates[stripe_of(doc_name, self.replace_gates.len())]
    }

    /// The first-share gate of `kb_id`. A share holds it from its check of
    /// whether the KB exists to the write that creates the KB, so a second
    /// share of the same KB sees it as existing and is checked as a re-share.
    /// The hub's `kb/share` and the control socket's mesh share both take it.
    ///
    /// @ai-caution: [sync] Taken before any other lock of this store, only by
    /// those two share paths, never twice in one task and never across
    /// network I/O. Striped, so it stays bounded; two KBs on one stripe only
    /// wait on each other's first share.
    pub async fn first_share_gate(&self, kb_id: &str) -> tokio::sync::MutexGuard<'_, ()> {
        let stripe = stripe_of(kb_id, self.first_share_gates.len());
        self.first_share_gates[stripe].lock().await
    }

    /// Arm a one-shot pause at the seam `which` picks out of [`Pauses`].
    #[cfg(test)]
    pub(crate) fn pause_next(
        &self,
        which: fn(&Pauses) -> &std::sync::Mutex<Option<Pause>>,
    ) -> Pause {
        let pause = Pause {
            reached: Arc::new(tokio::sync::Notify::new()),
            proceed: Arc::new(tokio::sync::Notify::new()),
        };
        *which(&self.pauses).lock().unwrap() = Some(pause.clone());
        pause
    }

    #[cfg(test)]
    async fn pause_at(slot: &std::sync::Mutex<Option<Pause>>) {
        let pause = slot.lock().unwrap().take();
        if let Some(p) = pause {
            p.reached.notify_one();
            p.proceed.notified().await;
        }
    }

    /// Replace the editor-record clock (Unix ms). For tests.
    /// The operator's `[bin]` settings (ADR-125 D7).
    pub fn with_bin_policy(mut self, policy: crate::node_bin::BinPolicy) -> Self {
        self.bin_policy = policy;
        self
    }

    /// The bin settings in force.
    pub fn bin_policy(&self) -> crate::node_bin::BinPolicy {
        self.bin_policy
    }

    /// The daemon clock, Unix seconds (the bin's, ADR-125).
    pub fn now_secs(&self) -> u64 {
        (self.clock)() / 1000
    }

    pub fn with_clock(mut self, clock: EditClock) -> Self {
        self.clock = clock;
        self
    }

    /// **The read API for ADR-113's author rule.** Who edited `doc_name` after
    /// WAL id `after_wal_id`: every editor whose latest update (or whose held-back
    /// content's integration) is after it — or [`EditorsSince::Incomplete`] when
    /// the cutoff precedes the document's record origin, which is never the same
    /// answer as "nobody".
    ///
    /// The cutoff is a WAL id, not a time: take it with the content it describes
    /// from [`Self::state_with_high_water`] when a revision is frozen. WAL ids
    /// order every write regardless of the wall clock.
    ///
    /// Rows include non-principal kinds. A consumer applying the author rule
    /// should call [`Self::authors_since_wal`], which refuses to name the
    /// authors when any change since the cutoff has none.
    pub async fn editors_since_wal(
        &self,
        doc_name: &str,
        after_wal_id: u64,
    ) -> Result<EditorsSince, StorageError> {
        self.storage.editors_since_wal(doc_name, after_wal_id).await
    }

    /// Each node of `kb_id` whose anchors were derived: `(node, wal, rule)`
    /// (see `node_anchors`).
    pub async fn node_anchors_derived(
        &self,
        kb_id: &str,
    ) -> Result<Vec<(String, u64, i64)>, StorageError> {
        self.storage.node_anchors_derived(kb_id).await
    }

    /// The claims on `anchor_id` (`None`: all) in `kb_id`: `(anchor, node, sha)`.
    pub async fn node_anchor_claims(
        &self,
        kb_id: &str,
        anchor_id: Option<&str>,
    ) -> Result<Vec<(String, String, String)>, StorageError> {
        self.storage.node_anchor_claims(kb_id, anchor_id).await
    }

    /// Replace one node's claims and derivation mark.
    pub async fn node_anchors_replace(
        &self,
        kb_id: &str,
        node_id: &str,
        anchors: &[String],
        body_sha: &str,
        wal: u64,
        rule: i64,
    ) -> Result<(), StorageError> {
        self.storage
            .node_anchors_replace(kb_id, node_id, anchors, body_sha, wal, rule)
            .await
    }

    /// The WAL high-water of every document named `prefix…`.
    pub async fn wal_high_waters(&self, prefix: &str) -> Result<Vec<(String, u64)>, StorageError> {
        self.storage.wal_high_waters(prefix).await
    }

    /// Whether `kb_id`'s anchor claims were fully refreshed at the current
    /// write generation, i.e. nothing has been written since.
    pub fn anchors_current(&self, kb_id: &str) -> bool {
        let clean = self.anchors_clean.lock().unwrap_or_else(|p| p.into_inner());
        clean.get(kb_id) == Some(&self.kb_generation(kb_id))
    }

    /// Record that `kb_id`'s claims were fully refreshed from what was
    /// written up to generation `gen` (read before the refresh began).
    pub fn set_anchors_current(&self, kb_id: &str, gen: u64) {
        let mut clean = self.anchors_clean.lock().unwrap_or_else(|p| p.into_inner());
        clean.insert(kb_id.to_string(), gen);
    }

    /// Drop the claims and marks of nodes `kb_id` no longer holds.
    pub async fn node_anchors_forget(
        &self,
        kb_id: &str,
        nodes: &[String],
    ) -> Result<(), StorageError> {
        self.storage.node_anchors_forget(kb_id, nodes).await
    }

    /// A seeded KB's provenance record and node rows (see `seed::apply`).
    pub async fn seed_record(
        &self,
        kb_id: &str,
    ) -> Result<Option<(SeedRecord, Vec<SeedNodeRow>)>, StorageError> {
        self.storage.seed_record(kb_id).await
    }

    /// A seeded KB's provenance record, without its node rows.
    pub async fn seed_head(&self, kb_id: &str) -> Result<Option<SeedRecord>, StorageError> {
        self.storage.seed_head(kb_id).await
    }

    /// One seeded node's row: its source path and git times.
    pub async fn seed_node(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Option<SeedNodeRow>, StorageError> {
        self.storage.seed_node(kb_id, node_id).await
    }

    /// Insert a seed record and its node rows atomically (see `StorageBackend`).
    pub async fn seed_insert(
        &self,
        record: &SeedRecord,
        nodes: &[SeedNodeRow],
    ) -> Result<(), StorageError> {
        self.storage.seed_insert(record, nodes).await
    }

    /// Record the WAL id of the write that installed a seeded node, and the
    /// node's version as it left it.
    pub async fn seed_set_node_wal(
        &self,
        kb_id: &str,
        node_id: &str,
        wal: u64,
        version: &str,
    ) -> Result<(), StorageError> {
        self.storage
            .seed_set_node_wal(kb_id, node_id, wal, version)
            .await
    }

    /// The seed update in progress for `kb_id`, if any (`seed::update`).
    pub async fn seed_update(
        &self,
        kb_id: &str,
    ) -> Result<Option<(SeedUpdate, Vec<SeedUpdateNode>)>, StorageError> {
        self.storage.seed_update(kb_id).await
    }

    /// Record a seed update's intent, not yet applied, atomically.
    pub async fn seed_update_begin(
        &self,
        update: &SeedUpdate,
        nodes: &[SeedUpdateNode],
    ) -> Result<(), StorageError> {
        self.storage.seed_update_begin(update, nodes).await
    }

    /// Mark one node of a seed update done.
    pub async fn seed_update_node_done(
        &self,
        kb_id: &str,
        node_id: &str,
        wal: Option<u64>,
        version: Option<&str>,
    ) -> Result<(), StorageError> {
        self.storage
            .seed_update_node_done(kb_id, node_id, wal, version)
            .await
    }

    /// Apply a finished seed update to the seed record, atomically.
    pub async fn seed_update_finish(
        &self,
        kb_id: &str,
        applied_at: i64,
    ) -> Result<(), StorageError> {
        self.storage.seed_update_finish(kb_id, applied_at).await
    }

    /// The nodes applied seed updates removed from `kb_id` and none returned.
    pub async fn seed_removed(
        &self,
        kb_id: &str,
    ) -> Result<Vec<crate::storage::SeedRemoved>, StorageError> {
        self.storage.seed_removed(kb_id).await
    }

    /// Mark a seed complete.
    pub async fn seed_complete(&self, kb_id: &str, applied_at: i64) -> Result<(), StorageError> {
        self.storage.seed_complete(kb_id, applied_at).await
    }

    /// The largest WAL id `doc_name` has been written at; 0 if never.
    /// ADR-116 D2: cut a version of KB node `node_id` now: a named version,
    /// or the state before a destructive act. Read and cut under the
    /// document's lock, the one an update's WAL append holds, so the content
    /// and the WAL range the version records agree. `None` when it would
    /// repeat the previous version (never for a named one).
    ///
    /// Refused for a node storage has never seen (`DurableDocMissing`), and
    /// for a document that does not read as its node (E2E ciphertext): a
    /// version must hold the node's readable content.
    pub async fn history_checkpoint(
        &self,
        kb_id: &str,
        node_id: &str,
        kind: mae_sync::kb::history::VersionKind,
        name: Option<String>,
        summary: Option<String>,
    ) -> Result<Option<mae_sync::kb::history::HistoryEntry>, StorageError> {
        self.history_cut_with(kb_id, node_id, kind, name, summary, false)
            .await
    }

    /// A named version (`kb/history.checkpoint`), skipped when the node's
    /// content equals its latest version's when `if_changed` is set.
    pub async fn history_name(
        &self,
        kb_id: &str,
        node_id: &str,
        name: String,
        summary: Option<String>,
        if_changed: bool,
    ) -> Result<Option<mae_sync::kb::history::HistoryEntry>, StorageError> {
        use mae_sync::kb::history::VersionKind;
        let kind = VersionKind::Named;
        self.history_cut_with(kb_id, node_id, kind, Some(name), summary, if_changed)
            .await
    }

    /// [`Self::history_checkpoint`] with a checkpoint's `if_changed`.
    async fn history_cut_with(
        &self,
        kb_id: &str,
        node_id: &str,
        kind: mae_sync::kb::history::VersionKind,
        name: Option<String>,
        summary: Option<String>,
        if_changed: bool,
    ) -> Result<Option<mae_sync::kb::history::HistoryEntry>, StorageError> {
        let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
        if !self.has_durable_doc(&doc_name).await {
            return Err(StorageError::DurableDocMissing(doc_name));
        }
        let entry = self.get_or_create_allowing_durable(&doc_name).await?;
        let doc = entry.lock().await;
        let content = mae_sync::kb::KbNodeDoc::from_bytes(&doc.sync.encode_state())
            .map(|n| n.materialize())
            .ok()
            .filter(|c| c.id == node_id)
            .ok_or_else(|| {
                StorageError::Sqlite(format!("{doc_name} does not read as node {node_id}"))
            })?;
        let cp = Checkpoint {
            kb_id: kb_id.to_string(),
            node_id: node_id.to_string(),
            kind,
            content,
            name,
            summary,
            restored_from: None,
            request: None,
            if_changed,
        };
        let now = ((self.clock)() / 1000) as i64;
        self.storage.history_cut(cp, now).await
    }

    /// ADR-116 D6 + Amendment 2: restore node `node_id` to `target` (a
    /// verified version's content) at the member-signed `request`, as ONE
    /// write under the document's lock and in one transaction:
    /// 1. the request's `base_seq` must still be the latest version, else
    ///    [`StorageError::HistoryMoved`] (two restores from one base cannot
    ///    both land);
    /// 2. the current state is kept as an edit version first, by the
    ///    handoff any write by a new editor cuts, if it is not covered;
    /// 3. the target is written as the daemon's OWN write, a character diff
    ///    of every field (`KbNodeDoc::assign`, ADR-092) from the state as it
    ///    stands, so the epoch fence, the WAL and every peer see it like any
    ///    edit;
    /// 4. a `rollback` version of the node the write leaves, carrying the
    ///    request, is cut after it.
    ///
    /// All of it commits or none does. Refused, with nothing written, if the
    /// target's attachments cannot be restored. Returns that version (`None`
    /// only if it could not be read back: the restore stands), the update and
    /// its WAL id, for the caller to broadcast whatever the version read says.
    pub async fn history_rollback(
        &self,
        kb_id: &str,
        node_id: &str,
        target: &mae_sync::kb::MaterializedNode,
        request: mae_sync::kb::history::RestoreRequest,
    ) -> Result<(Option<crate::storage::Listed>, Vec<u8>, u64), StorageError> {
        use mae_sync::kb::history::VersionKind;
        let doc_name = mae_sync::kb_node_doc_name(kb_id, node_id);
        if !self.has_durable_doc(&doc_name).await {
            return Err(StorageError::DurableDocMissing(doc_name));
        }
        let (seq, base_seq) = (request.op.seq, request.op.base_seq);
        let summary = format!("restored v{seq} at the request of {}", request.op.author);
        let after = crate::storage::AfterCut {
            checkpoint: Checkpoint {
                kb_id: kb_id.to_string(),
                node_id: node_id.to_string(),
                kind: VersionKind::Rollback,
                content: target.clone(),
                name: None,
                summary: Some(summary),
                restored_from: Some(seq),
                request: Some(request),
                if_changed: false,
            },
            base_seq,
        };
        let by = crate::doc_editors::Attribution::Internal(
            crate::doc_editors::InternalWriter::HistoryRollback,
        );
        let patch = Patch::Restore {
            target,
            after: Box::new(after),
        };
        let applied = self.apply_patch(&doc_name, patch, None, by.into()).await?;
        Ok((applied.cut, applied.update, applied.wal_seq))
    }

    /// Whether any version in `kb_id`'s history still holds content (ADR-116).
    pub async fn history_holds_content(&self, kb_id: &str) -> Result<bool, StorageError> {
        self.storage.history_holds_content(kb_id).await
    }

    /// The nodes of `kb_id` that have history, sorted (ADR-116).
    pub async fn history_nodes(&self, kb_id: &str) -> Result<Vec<String>, StorageError> {
        self.storage.history_nodes(kb_id).await
    }

    /// ADR-116 D4: sign `kb_id`'s history head with this daemon's key and
    /// append it to the head log, unless it names the same tips as the latest
    /// head. `None` when nothing was signed: no signer (not in key-auth mode),
    /// no history, or no change. The tips are one snapshot, and versions cut
    /// after it simply follow the head (a head is a prefix commitment), so a
    /// head signed while edits land is never wrong, only already behind.
    pub async fn history_sign_head(
        &self,
        kb_id: &str,
    ) -> Result<Option<mae_sync::kb::history::SignedHead>, StorageError> {
        let Some(signer) = self.signer() else {
            return Ok(None);
        };
        let tips = self.storage.history_tips(kb_id).await?;
        if tips.is_empty() {
            return Ok(None);
        }
        let now = ((self.clock)() / 1000) as i64;
        let head =
            mae_sync::kb::history::SignedHead::sign(kb_id, now, tips, &signer.secret_bytes())
                .map_err(|e| StorageError::Sqlite(format!("history head: {e}")))?;
        let latest = self.storage.history_latest_head(kb_id).await?;
        if latest.is_some_and(|l| l.digest == head.digest && l.signer == head.signer) {
            return Ok(None);
        }
        self.storage.history_append_head(&head).await?;
        Ok(Some(head))
    }

    /// Sign the head of every KB that has history (the maintenance tick, and
    /// before a backup). Returns how many heads were appended.
    pub async fn history_sign_heads(&self) -> Result<usize, StorageError> {
        let mut signed = 0;
        for kb_id in self.storage.history_kbs().await? {
            if self.history_sign_head(&kb_id).await?.is_some() {
                signed += 1;
            }
        }
        Ok(signed)
    }

    /// `kb_id`'s latest signed head, if any (ADR-116 D4).
    pub async fn history_latest_head(
        &self,
        kb_id: &str,
    ) -> Result<Option<mae_sync::kb::history::SignedHead>, StorageError> {
        self.storage.history_latest_head(kb_id).await
    }

    /// `kb_id`'s history key, if it has one that is not released (ADR-116).
    pub async fn history_key(
        &self,
        kb_id: &str,
    ) -> Result<Option<mae_sync::kb::history::HistoryKey>, StorageError> {
        self.storage.history_key(kb_id).await
    }

    /// Every version of a KB node, in `seq` order (ADR-116).
    pub async fn history_list(
        &self,
        kb_id: &str,
        node_id: &str,
    ) -> Result<Vec<mae_sync::kb::history::HistoryEntry>, StorageError> {
        self.storage.history_list(kb_id, node_id).await
    }

    /// A page of a KB node's versions, newest first (ADR-116 D7): see
    /// [`crate::storage::StorageBackend::history_page`].
    pub async fn history_page(
        &self,
        kb_id: &str,
        node_id: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<crate::storage::Listed>, StorageError> {
        self.storage
            .history_page(kb_id, node_id, before, limit)
            .await
    }

    pub async fn wal_high_water(&self, doc_name: &str) -> Result<u64, StorageError> {
        self.storage.wal_high_water(doc_name).await
    }

    /// The ADR-113 author verdict for `doc_name` since `after_wal_id` — see
    /// [`Authors`] for the rule. `Unknown` means approval must be refused.
    pub async fn authors_since_wal(
        &self,
        doc_name: &str,
        after_wal_id: u64,
    ) -> Result<Authors, StorageError> {
        Ok(self
            .editors_since_wal(doc_name, after_wal_id)
            .await?
            .authors())
    }

    /// A document's full state together with the WAL high-water mark it
    /// reflects — the cutoff to freeze for [`Self::editors_since_wal`]. Nothing
    /// can land between the two reads: the replace gate excludes a share or
    /// restore, and the entry lock (held across BOTH reads) excludes
    /// `apply_update`, which appends to the WAL under that lock.
    pub async fn state_with_high_water(
        &self,
        doc_name: &str,
    ) -> Result<(Vec<u8>, u64), StorageError> {
        let _gate = self.replace_gate(doc_name).read().await;
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        let state = doc.sync.encode_state();
        #[cfg(test)]
        Self::pause_at(&self.pauses.high_water).await;
        let high_water = self.storage.wal_high_water(doc_name).await?;
        drop(doc);
        Ok((state, high_water))
    }

    /// Delete an evicted or deleted document's editor record — but only an
    /// EPHEMERAL one. A durable KB doc's editors are the input to ADR-113's author
    /// rule and are kept, as its content is (`is_durable_doc`). Best-effort: a
    /// leftover row costs a little space and never under-reports an author.
    async fn forget_ephemeral_editors(&self, doc_name: &str) {
        if is_durable_doc(doc_name) {
            return;
        }
        if let Err(e) = self.storage.forget_editors(doc_name).await {
            warn!(doc = doc_name, error = %e, "could not drop the editor record");
        }
    }

    /// The stamp for an update applied now by `by`.
    fn stamp(&self, by: Writer<'_>) -> EditStamp {
        EditStamp::new(by, (self.clock)())
    }

    /// ADR-116 D2: the version a write by `editors` cuts before it lands (the
    /// node as the session before it left it) when one of them is not in the
    /// node's current session: a handoff. `None` for anything else, and for a
    /// document that does not read as its own node: E2E ciphertext, whose
    /// content the daemon cannot read (ADR-116 refuses history for it), or a
    /// node with no content yet. Materializes only on a handoff.
    async fn handoff(
        &self,
        doc_name: &str,
        sync: &TextSync,
        editors: &[(EditorKind, String)],
    ) -> Result<Option<Checkpoint>, StorageError> {
        let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
            mae_sync::DocAddress::parse(doc_name)
        else {
            return Ok(None);
        };
        let session = self.storage.history_session(&kb_id, &node_id).await?;
        if editors.iter().all(|e| session.contains(e)) {
            return Ok(None);
        }
        let Ok(node) = mae_sync::kb::KbNodeDoc::from_bytes(&sync.encode_state()) else {
            return Ok(None);
        };
        let content = node.materialize();
        if content.id != node_id {
            return Ok(None);
        }
        Ok(Some(Checkpoint {
            kb_id,
            node_id,
            kind: mae_sync::kb::history::VersionKind::Edit,
            content,
            name: None,
            summary: None,
            restored_from: None,
            request: None,
            if_changed: false,
        }))
    }

    /// ADR-042 (#247): derive `kb_id`'s `(governance, valid_members)` with memoization. The
    /// caller supplies the already-loaded collection + trust anchor; a cache hit (unchanged
    /// op-log SV + anchor, and `now` still before the next timebox horizon) returns the shared
    /// `Arc` without re-decoding the op-log or re-deriving. Correctness invariant: the cache is
    /// keyed on every input to the derive — the op-log (via SV), the anchor, the local blocklist
    /// (invalidated on block/unblock), and time (via `valid_until`) — so it can never serve a
    /// membership that a fresh derive would not (no stale admit of a removed member / missed
    /// rotation / expired timebox).
    ///
    // KLUDGE(#247, Checkpoint-1): the `MembershipView` this derive consumes currently depends ONLY
    // on the local blocklist (invalidated explicitly on block/unblock) — `cascade` is hardcoded to
    // the `PendingOnly` default. If `membership_view_for` ever gains another MUTABLE per-KB input
    // (e.g. a configurable inviter-removal cascade), that input MUST be added to the cache key OR
    // trigger `invalidate_derive_cache`, or the cache will silently serve stale membership. This
    // guard exists because the review found it: not a bug today, a trap for a future change.
    pub async fn derived_membership(
        &self,
        kb_id: &str,
        coll: &KbCollectionDoc,
        anchor: &[u8; 32],
        now: u64,
    ) -> Arc<DerivedMembership> {
        let sv = coll.state_vector();
        {
            let cache = self.derive_cache.read().await;
            if let Some(e) = cache.get(kb_id) {
                if e.sv == sv && &e.anchor == anchor && now < e.valid_until {
                    return Arc::clone(&e.result);
                }
            }
        }
        // Miss — recompute. Every derive input is captured in the cache key below,
        // except the blocklist, whose changes move the access generation: read
        // it BEFORE the inputs, so a block landing while this derives is seen at
        // the insert below.
        let generation = self.kb_access_generation(kb_id);
        let ops = coll.oplog_ops(kb_id);
        let governance = derive_governance(&ops, anchor);
        let view = self.membership_view_for(kb_id).await;
        let members = derive_valid_members_governed(&ops, anchor, now, governance, &view);
        // The result holds until the earliest FUTURE member timebox flips a member out. No such
        // timebox ⇒ valid until the op-log (SV) or blocklist changes.
        let valid_until = ops
            .iter()
            .filter_map(|o| o.op.expires_at)
            .filter(|e| *e > now)
            .min()
            .unwrap_or(u64::MAX);
        let result = Arc::new(DerivedMembership {
            governance,
            members,
            genesis_verified: mae_sync::membership::has_anchored_genesis(&ops, anchor),
        });
        #[cfg(test)]
        Self::pause_at(&self.pauses.derive).await;
        let mut cache = self.derive_cache.write().await;
        // A blocklist change since the inputs were read: this result may hold
        // the old blocklist, and its key cannot tell (#1052). Answer it to this
        // caller, a decision made before the change, but never cache it.
        if self.kb_access_generation(kb_id) == generation {
            cache.insert(
                kb_id.to_string(),
                CachedDerive {
                    sv,
                    anchor: *anchor,
                    valid_until,
                    result: Arc::clone(&result),
                },
            );
        }
        result
    }

    /// Drop `kb_id`'s memoized membership (ADR-042). Called when a per-peer input that is NOT in
    /// the collection SV changes — i.e. the local blocklist (block/unblock).
    ///
    /// The generation moves while the cache is still locked: moved after the
    /// unlock, a derive that read the old blocklist could insert in between
    /// and see an unmoved generation (#1052).
    async fn invalidate_derive_cache(&self, kb_id: &str) {
        let mut cache = self.derive_cache.write().await;
        cache.remove(kb_id);
        self.note_access_change(kb_id);
        drop(cache);
    }

    /// Install the daemon's signing identity (ADR-026). Called once at startup in
    /// key-auth mode; idempotent (a second call is ignored).
    pub fn set_signer(&self, identity: Arc<mae_mcp::identity::Identity>) {
        let _ = self.signer.set(identity);
    }

    /// Install the attachment store (ADR-115). Called once at startup;
    /// idempotent (a second call is ignored).
    pub fn set_blob_store(&self, blobs: Arc<crate::blob_store::BlobStore>) {
        let _ = self.blob_store.set(blobs);
    }

    /// The attachment store, if this daemon serves attachments.
    pub fn blob_store(&self) -> Option<&Arc<crate::blob_store::BlobStore>> {
        self.blob_store.get()
    }

    /// Wire the directory reader grants (G5.7). Called once at startup.
    pub fn set_directory_grants(&self, grants: Arc<crate::directory::GrantStore>) {
        let _ = self.directory_grants.set(grants);
    }

    /// The directory reader grants, if `[directory]` is configured.
    pub fn directory_grants(&self) -> Option<&Arc<crate::directory::GrantStore>> {
        self.directory_grants.get()
    }

    /// Wire readers from the sign-in's group claim (ADR-117 Amendment 2):
    /// `[directory.kbs]`. Called once at startup.
    pub fn set_directory_claims(&self, kbs: std::collections::BTreeMap<String, Vec<String>>) {
        let _ = self.directory_claims.set(Arc::new(kbs));
    }

    /// `[directory.kbs]`, when readers come from the sign-in's group claim.
    pub fn directory_claims(&self) -> Option<&std::collections::BTreeMap<String, Vec<String>>> {
        self.directory_claims.get().map(|k| k.as_ref())
    }

    /// Whether any directory source can admit a reader.
    pub fn directory_active(&self) -> bool {
        self.directory_grants.get().is_some() || self.directory_claims.get().is_some()
    }

    /// Wire the projector change feed (ADR-029 B2). Called once at startup; idempotent.
    /// After this, every durable-KB-doc mutation emits its doc name to `tx`.
    pub fn set_change_feed(&self, tx: tokio::sync::mpsc::UnboundedSender<String>) {
        let _ = self.change_tx.set(tx);
    }

    /// Emit a durable KB doc's name to the projector change feed (no-op if no projector
    /// is wired, or for ephemeral docs). Non-blocking unbounded send.
    fn emit_change(&self, doc_name: &str) {
        if is_durable_doc(doc_name) {
            if let Some(tx) = self.change_tx.get() {
                let _ = tx.send(doc_name.to_string());
            }
        }
    }

    /// After a committed write to `doc_name`: if it is one of a KB's documents,
    /// move that KB's generation. Called after the write is visible, so a
    /// generation read before a read of content never names newer content
    /// than it read (a race costs a needless re-read, never a stale one), and
    /// before any later step that can fail (a compaction), so a failure there
    /// never leaves changed content under an unmoved generation.
    fn note_kb_write(&self, doc_name: &str) {
        let kb = match mae_sync::DocAddress::parse(doc_name) {
            Some(mae_sync::DocAddress::KbCollection { kb_id }) => {
                self.note_access_change(&kb_id);
                kb_id
            }
            Some(mae_sync::DocAddress::KbNode { kb_id, .. }) => kb_id,
            _ => return,
        };
        let mut g = self
            .kb_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *g.entry(kb).or_insert(0) += 1;
    }

    /// After a change to an input of `kb_access` for KB `kb_id` is visible:
    /// move its access generation. Never before the change is visible, or a
    /// reader could pair the new generation with the old state and keep a
    /// stale decision.
    fn note_access_change(&self, kb_id: &str) {
        let mut g = self
            .kb_access_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *g.entry(kb_id.to_string()).or_insert(0) += 1;
    }

    /// After KB `kb_id`'s publication-review policy changed: who is a reader
    /// of it (ADR-113 Amendment 5) is an input of every access decision that
    /// serves content, so its access generation moves.
    pub fn note_review_policy_change(&self, kb_id: &str) {
        self.note_access_change(kb_id);
    }

    /// KB `kb_id`'s access generation: it moves whenever anything that
    /// decides who may read the KB changes (the collection document, the
    /// anchor, the blocklist). Take it BEFORE the access decision it vouches
    /// for. Time is the one input it does not cover: see
    /// [`Self::membership_valid_until`].
    pub fn kb_access_generation(&self, kb_id: &str) -> u64 {
        let g = self
            .kb_access_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        g.get(kb_id).copied().unwrap_or(0)
    }

    /// Until when (unix seconds) KB `kb_id`'s last derived membership holds
    /// without a change: the earliest future timebox in its op-log. With no
    /// derivation cached (a KB governed by its member list, which carries no
    /// timeboxes), nothing expires: `u64::MAX`.
    pub async fn membership_valid_until(&self, kb_id: &str) -> u64 {
        self.derive_cache
            .read()
            .await
            .get(kb_id)
            .map_or(u64::MAX, |e| e.valid_until)
    }

    /// KB `kb_id`'s content generation ([`Self::note_kb_write`]). Take it
    /// BEFORE reading the content it vouches for.
    pub fn kb_generation(&self, kb_id: &str) -> u64 {
        let g = self
            .kb_generations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        g.get(kb_id).copied().unwrap_or(0)
    }

    /// Install the operator's second-factor rule (ADR-113 E8). Called once at
    /// startup; idempotent.
    pub fn set_step_up_rule(&self, rule: crate::sign_in::StepUpRule) {
        let _ = self.step_up.set(rule);
    }

    /// The operator's second-factor rule; the fail-closed default when unset.
    pub fn step_up_rule(&self) -> crate::sign_in::StepUpRule {
        self.step_up.get().cloned().unwrap_or_default()
    }

    /// Install `[audit] groups` (ADR-117 D9). Called once at startup.
    ///
    /// @ai-caution: [security] Only the daemon's local configuration reaches
    /// this: no RPC, MCP tool or Scheme primitive may (principle #16).
    pub fn set_audit_groups(&self, groups: Vec<String>) {
        let _ = self.audit_groups.set(groups);
    }

    /// The groups that make a person's sign-in an auditor; none when unset.
    pub fn audit_groups(&self) -> &[String] {
        self.audit_groups.get().map_or(&[], Vec::as_slice)
    }

    /// The live site's derivation cache.
    pub fn site_cache(&self) -> &crate::site_cache::SiteCache {
        &self.site_cache
    }

    /// The daemon's signing identity, if running in key-auth mode.
    pub fn signer(&self) -> Option<&Arc<mae_mcp::identity::Identity>> {
        self.signer.get()
    }

    /// Install the identity bindings. Called once at startup; idempotent.
    pub fn set_bindings(&self, bindings: Arc<crate::identity_binding::BindingStore>) {
        let _ = self.bindings.set(bindings);
    }

    /// The identity bindings, when the listener binds IdP subjects.
    pub fn bindings(&self) -> Option<&Arc<crate::identity_binding::BindingStore>> {
        self.bindings.get()
    }

    /// ADR-098 Amendment 5: the refusal for a session whose key `fp` is
    /// revoked, or whose key cannot be checked (fail closed); `None` to go on,
    /// and always `None` when no binding table is open (nothing can be
    /// revoked then).
    pub async fn key_refusal(&self, fp: &str) -> Option<mae_mcp::protocol::McpError> {
        use mae_mcp::protocol::McpError;
        let store = Arc::clone(self.bindings.get()?);
        let fp = fp.to_string();
        match tokio::task::spawn_blocking(move || store.is_revoked(&fp)).await {
            Ok(Ok(false)) => None,
            Ok(Ok(true)) => Some(McpError::key_revoked(
                "this key was revoked when its binding was removed; the daemon's operator \
                 unrevokes it"
                    .into(),
            )),
            _ => Some(McpError::internal_fault(
                "the revoked keys could not be read".into(),
            )),
        }
    }

    /// Install the daemon's `authorized_keys` path (ADR-018, #73). Called once at
    /// startup in key-auth mode; idempotent (a second call is ignored).
    pub fn set_authorized_keys_path(&self, path: std::path::PathBuf) {
        let _ = self.authorized_keys_path.set(path);
    }

    /// The daemon's `authorized_keys` path, if running in key-auth mode.
    pub fn authorized_keys_path(&self) -> Option<&std::path::PathBuf> {
        self.authorized_keys_path.get()
    }

    /// Register the trust anchor (owner pubkey) for a KB joined from a relay
    /// (ADR-026) — the join-ticket node-id — as [`AnchorSource::Joined`]:
    /// `kb_access` then derives that KB's membership from the signed op-log
    /// and never from the relay's member list, even when the log has no
    /// genesis (fail closed).
    ///
    /// Always installed in memory (a joined KB without its anchor would fall back
    /// to the relay-supplied roster); persisted best-effort, since the dialer
    /// registers it again on every dial.
    ///
    /// @ai-caution: [security] Never replaces an anchor (ADR-036 Amendment 1
    /// F1: a KB's anchor is stored once). A join ticket is not the owner: one
    /// whose `kb_id` names a KB this hub hosts, or names a joined KB with a
    /// different key, would otherwise swap the key its membership is verified
    /// against, and flip a hosted KB to fail-closed `Joined`. The same key from
    /// the same source is a no-op; anything else is refused and the dial ends.
    ///
    /// @ai-caution: [security] An anchor can switch a KB to E2E (the signed
    /// op-log reads as E2E only under one), so a new one meets the E2E-switch
    /// guard under the KB's switch gate (`doc_store_e2e_switch`).
    pub async fn set_kb_anchor(
        &self,
        kb_id: &str,
        owner_pubkey: [u8; 32],
    ) -> Result<(), AnchorRefused> {
        let source = AnchorSource::Joined;
        let _switch = self.e2e_switch_gate(kb_id).await;
        let refused = |existing: Option<&([u8; 32], AnchorSource)>| match existing {
            Some(&(key, AnchorSource::Joined)) if key == owner_pubkey => Some(Ok(())),
            Some(&(_, AnchorSource::HubRecorded)) => Some(Err(AnchorRefused::HubRecorded)),
            Some(_) => Some(Err(AnchorRefused::OtherKey)),
            None => None,
        };
        if let Some(r) = refused(self.kb_anchors.read().await.get(kb_id)) {
            return r;
        }
        if let Some(held) = self.anchor_switch_refusal(kb_id, owner_pubkey).await {
            return Err(AnchorRefused::E2eSwitch(held));
        }
        // Re-checked under the write lock (a startup load is not gated).
        let mut anchors = self.kb_anchors.write().await;
        if let Some(r) = refused(anchors.get(kb_id)) {
            return r;
        }
        if let Err(e) = self
            .storage
            .put_kb_anchor(kb_id, &owner_pubkey, source)
            .await
        {
            warn!(kb_id, error = %e, "KB content anchor not persisted");
        }
        anchors.insert(kb_id.to_string(), (owner_pubkey, source));
        drop(anchors);
        self.note_access_change(kb_id);
        Ok(())
    }

    /// Every KB with a content anchor, sorted (`mae-daemon doctor`).
    pub async fn anchored_kb_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.kb_anchors.read().await.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Record `owner_pubkey` as `kb_id`'s anchor, [`AnchorSource::HubRecorded`],
    /// unless it already has one (ADR-036 Amendment 1 F1: a KB's anchor is
    /// stored once, and a joined KB's never becomes hub-recorded). Durable first: a
    /// failed write records nothing, so memory never claims an anchor the next
    /// start would not have — the owner's next share or write retries it.
    /// Returns whether this call recorded it. An anchor that would switch the
    /// KB to E2E over plaintext is refused, `E2eSwitchRefused`, as
    /// [`set_kb_anchor`](Self::set_kb_anchor) refuses it.
    pub async fn record_kb_anchor_if_absent(
        &self,
        kb_id: &str,
        owner_pubkey: [u8; 32],
    ) -> Result<bool, StorageError> {
        let _switch = self.e2e_switch_gate(kb_id).await;
        if self.kb_anchors.read().await.contains_key(kb_id) {
            return Ok(false);
        }
        if let Some(held) = self.anchor_switch_refusal(kb_id, owner_pubkey).await {
            return Err(StorageError::E2eSwitchRefused {
                kb_id: kb_id.to_string(),
                held,
            });
        }
        let mut anchors = self.kb_anchors.write().await;
        if anchors.contains_key(kb_id) {
            return Ok(false);
        }
        let source = AnchorSource::HubRecorded;
        self.storage
            .put_kb_anchor(kb_id, &owner_pubkey, source)
            .await?;
        anchors.insert(kb_id.to_string(), (owner_pubkey, source));
        drop(anchors);
        self.note_access_change(kb_id);
        Ok(true)
    }

    /// The trust anchor for `kb_id`, if one is registered.
    pub async fn kb_anchor(&self, kb_id: &str) -> Option<[u8; 32]> {
        self.kb_anchor_record(kb_id).await.map(|(key, _)| key)
    }

    /// Whether the operator made `kb_id` read-only (G1.2). An error when the
    /// setting cannot be read: a caller deciding a write refuses on it.
    pub async fn kb_read_only(&self, kb_id: &str) -> Result<bool, StorageError> {
        if let Some(set) = self.read_only_kbs.read().await.as_ref() {
            return Ok(set.contains(kb_id));
        }
        let mut cache = self.read_only_kbs.write().await;
        if cache.is_none() {
            let ids = self.storage.load_read_only_kbs().await?;
            *cache = Some(ids.into_iter().collect());
        }
        Ok(cache.as_ref().is_some_and(|set| set.contains(kb_id)))
    }

    /// Whether the operator withdrew `kb_id` from this daemon (G3.3). An error
    /// when the setting cannot be read: the access check refuses on it.
    pub async fn kb_withdrawn(&self, kb_id: &str) -> Result<bool, StorageError> {
        if let Some(set) = self.withdrawn_kbs.read().await.as_ref() {
            return Ok(set.contains(kb_id));
        }
        let mut cache = self.withdrawn_kbs.write().await;
        if cache.is_none() {
            let ids = self.storage.load_withdrawn_kbs().await?;
            *cache = Some(ids.into_iter().collect());
        }
        Ok(cache.as_ref().is_some_and(|set| set.contains(kb_id)))
    }

    /// Withdraw `kb_id` (`true`) or restore it, durably and logged with
    /// `set_by` and `reason`; whether anything changed. Takes effect for the
    /// next access check, on every transport, when this returns: the cache
    /// is changed under the lock the check reads it through, and only after
    /// the store committed.
    pub async fn set_kb_withdrawn(
        &self,
        kb_id: &str,
        withdrawn: bool,
        set_by: &str,
        reason: &str,
    ) -> Result<bool, StorageError> {
        self.kb_withdrawn(kb_id).await?;
        // Held across the storage write: two changes made at once end with
        // the store and the cache agreeing on whichever wrote last.
        let mut cache = self.withdrawn_kbs.write().await;
        let changed = self
            .storage
            .set_kb_withdrawn(kb_id, withdrawn, set_by, reason)
            .await?;
        let set = cache.get_or_insert_with(Default::default);
        match withdrawn {
            true => set.insert(kb_id.to_string()),
            false => set.remove(kb_id),
        };
        drop(cache);
        // Visible now: a live session's cached admission is decided again on
        // its next event, so a withdrawn KB stops reaching an open socket and
        // a restored one reaches it again.
        self.note_access_change(kb_id);
        Ok(changed)
    }

    /// Hold `kb_id` writable for a write that lands outside its documents (an
    /// attachment upload's commit): `None` if it is read-only. Making it
    /// read-only waits for every hold to end, so nothing held commits after
    /// the setting changes; hold it only for the commit's bounded work. While
    /// a change waits, other reads of the setting wait too (the lock is
    /// fair), daemon-wide, for at most that long.
    pub async fn hold_writable(
        &self,
        kb_id: &str,
    ) -> Result<Option<WritableHold<'_>>, StorageError> {
        self.kb_read_only(kb_id).await?;
        let guard = self.read_only_kbs.read().await;
        if guard.as_ref().is_some_and(|set| set.contains(kb_id)) {
            return Ok(None);
        }
        Ok(Some(WritableHold { _guard: guard }))
    }

    /// Make `kb_id` read-only (`true`) or writable, durably and logged with
    /// `set_by`. Making it read-only returns only once every write that read
    /// the old setting has finished: each write checks it under its
    /// document's replace gate, and this takes every gate in turn after the
    /// change. So from the return on, no write by anyone but the KB's seed
    /// and the operator's membership and rename commands lands in it.
    pub async fn set_kb_read_only(
        &self,
        kb_id: &str,
        read_only: bool,
        set_by: &str,
    ) -> Result<(), StorageError> {
        self.kb_read_only(kb_id).await?;
        {
            // Held across the storage write: two settings made at once end
            // with the store and the cache agreeing on whichever wrote last.
            let mut cache = self.read_only_kbs.write().await;
            if !read_only && self.pins().get(kb_id).is_some_and(|n| *n > 0) {
                return Err(StorageError::ReadOnlyPinned {
                    kb_id: kb_id.to_string(),
                });
            }
            self.storage
                .set_kb_read_only(kb_id, read_only, set_by)
                .await?;
            let set = cache.get_or_insert_with(Default::default);
            match read_only {
                true => set.insert(kb_id.to_string()),
                false => set.remove(kb_id),
            };
        }
        if read_only {
            for gate in self.replace_gates.iter() {
                drop(gate.write().await);
            }
        }
        Ok(())
    }

    fn pins(&self) -> std::sync::MutexGuard<'_, HashMap<String, usize>> {
        self.read_only_pins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Hold `kb_id` read-only until the pin is dropped: `set_kb_read_only`
    /// refuses to make it writable meanwhile (G1.1a, a live seed update,
    /// whose check for edits and its writes are separate reads). `Ok(None)`:
    /// the KB is not read-only, so there is nothing to hold. Decided under
    /// the lock the setting is changed under, so no change slips between the
    /// check and the pin.
    pub async fn pin_read_only(
        self: &Arc<Self>,
        kb_id: &str,
    ) -> Result<Option<ReadOnlyPin>, StorageError> {
        self.kb_read_only(kb_id).await?;
        let cache = self.read_only_kbs.write().await;
        if !cache.as_ref().is_some_and(|s| s.contains(kb_id)) {
            return Ok(None);
        }
        *self.pins().entry(kb_id.to_string()).or_insert(0) += 1;
        Ok(Some(ReadOnlyPin {
            store: Arc::clone(self),
            kb_id: kb_id.to_string(),
        }))
    }

    /// Refuse a write to a document of a read-only KB, unless `by` is one of
    /// the operator's own writers that keep working on one.
    async fn refuse_read_only(&self, doc_name: &str, by: &Writer<'_>) -> Result<(), StorageError> {
        if crate::doc_editors::writes_read_only_kbs(&by.by) {
            return Ok(());
        }
        self.refuse_if_read_only(doc_name).await
    }

    /// Refuse any change to a document of a read-only KB: for the acts no
    /// writer is allowed on one (a purge, a delete).
    pub(crate) async fn refuse_if_read_only(&self, doc_name: &str) -> Result<(), StorageError> {
        let kb_id = match mae_sync::DocAddress::parse(doc_name) {
            Some(mae_sync::DocAddress::KbNode { kb_id, .. })
            | Some(mae_sync::DocAddress::KbCollection { kb_id }) => kb_id,
            _ => return Ok(()),
        };
        match self.kb_read_only(&kb_id).await? {
            true => Err(StorageError::KbReadOnly { kb_id }),
            false => Ok(()),
        }
    }

    /// The trust anchor for `kb_id` and where it came from (ADR-036 Amendment 1
    /// F2: only a hub-recorded anchor falls back to the member list).
    pub async fn kb_anchor_record(&self, kb_id: &str) -> Option<([u8; 32], AnchorSource)> {
        self.kb_anchors.read().await.get(kb_id).copied()
    }

    /// Hydrate the durable per-KB local state — the blocklist and the content
    /// anchors — before anything serves. Called once at startup.
    pub async fn load_local_state(&self) {
        self.load_blocklists().await;
        self.load_kb_anchors().await;
    }

    /// Hydrate the anchor cache from durable storage (ADR-036 Amendment 1 F1).
    pub async fn load_kb_anchors(&self) {
        match self.storage.load_kb_anchors().await {
            Ok(rows) => {
                let n = rows.len();
                let rows = rows.into_iter().map(|(kb, key, src)| (kb, (key, src)));
                self.kb_anchors.write().await.extend(rows);
                info!(anchors = n, "loaded KB content anchors");
            }
            Err(e) => warn!(error = %e, "failed to load KB content anchors; starting empty"),
        }
    }

    /// Hydrate the in-memory blocklist cache from durable storage (ADR-039 A2, #162).
    /// Called once at startup — a self-protection block set in a prior session must be
    /// in force from the first op this session derives membership for.
    pub async fn load_blocklists(&self) {
        match self.storage.load_blocklist().await {
            Ok(pairs) => {
                let mut cache = self.kb_blocklists.write().await;
                for (kb_id, principal) in pairs {
                    cache.entry(kb_id).or_default().insert(principal);
                }
                let kbs = cache.len();
                let total: usize = cache.values().map(|s| s.len()).sum();
                if total > 0 {
                    info!(
                        kbs,
                        blocked = total,
                        "loaded local KB blocklist (ADR-039 A2)"
                    );
                }
            }
            Err(e) => warn!(error = %e, "failed to load local KB blocklist; starting empty"),
        }
    }

    /// The set of principals locally blocked for `kb_id` (ADR-039 A2, #162). Read from
    /// the in-memory cache — cheap enough for the per-op derive hot path.
    pub async fn kb_blocklist(&self, kb_id: &str) -> BTreeSet<String> {
        self.kb_blocklists
            .read()
            .await
            .get(kb_id)
            .cloned()
            .unwrap_or_default()
    }

    /// The full local blocklist as `kb_id → sorted principals` (ADR-039 A2, #162), for
    /// the `kb/blocklist` introspection RPC (the editor's `*KB Sharing*` Blocked view).
    /// Empty sets are omitted. Local-only state — this is the ONLY way a client learns
    /// it, since the blocklist is never in the synced `kbc:` collection.
    pub async fn all_kb_blocklists(&self) -> HashMap<String, Vec<String>> {
        self.kb_blocklists
            .read()
            .await
            .iter()
            .filter(|(_, set)| !set.is_empty())
            .map(|(kb, set)| (kb.clone(), set.iter().cloned().collect()))
            .collect()
    }

    /// The [`MembershipView`] to use when deriving members for `kb_id` — carries this
    /// daemon's local blocklist so a blocked principal is dropped at EVERY derivation
    /// site (complete mediation: the gate, the content paths, and the removal
    /// derivation). The single seam that replaces `MembershipView::default()`.
    pub async fn membership_view_for(&self, kb_id: &str) -> MembershipView {
        MembershipView {
            blocklist: self.kb_blocklist(kb_id).await,
            ..MembershipView::default()
        }
    }

    /// Add `principal` to `kb_id`'s local blocklist: write-through to durable storage
    /// then the cache (ADR-039 A2, #162). Idempotent. Local-only — never broadcast.
    pub async fn add_kb_block(&self, kb_id: &str, principal: &str) -> Result<(), StorageError> {
        self.storage.add_block(kb_id, principal).await?;
        self.kb_blocklists
            .write()
            .await
            .entry(kb_id.to_string())
            .or_default()
            .insert(principal.to_string());
        // ADR-042: the blocklist feeds the derive but is not in the collection SV — invalidate.
        self.invalidate_derive_cache(kb_id).await;
        Ok(())
    }

    /// Remove `principal` from `kb_id`'s local blocklist (write-through). Idempotent.
    pub async fn remove_kb_block(&self, kb_id: &str, principal: &str) -> Result<(), StorageError> {
        self.storage.remove_block(kb_id, principal).await?;
        if let Some(set) = self.kb_blocklists.write().await.get_mut(kb_id) {
            set.remove(principal);
        }
        // ADR-042: blocklist change is not reflected in the collection SV — invalidate.
        self.invalidate_derive_cache(kb_id).await;
        Ok(())
    }

    /// Set maximum documents allowed in memory. 0 = unlimited.
    pub fn with_max_documents(mut self, max: usize) -> Self {
        self.max_documents = max;
        self
    }

    /// Set maximum WAL entries before forced compaction. 0 = disabled.
    pub fn with_max_wal_entries(mut self, max: u64) -> Self {
        self.max_wal_entries = max;
        self
    }

    /// Set the document payload limit (bytes; see the field). 0 = unlimited.
    pub fn with_max_document_size(mut self, max: usize) -> Self {
        self.max_document_size_bytes = max;
        self
    }

    /// The ADR-109 D6 document size limit, bytes; 0 = unlimited.
    pub fn max_document_size(&self) -> usize {
        self.max_document_size_bytes
    }

    /// Override the message bound (`[collab.sync] max_message_bytes`); `None`
    /// keeps it derived from the document size limit.
    pub fn with_max_message_bytes(mut self, max: Option<usize>) -> Self {
        self.max_message_bytes = max;
        self
    }

    /// The largest message on a collab session: the configured override, or
    /// the bound one document at the size limit fits (ADR-022 Amendment 1 E3).
    pub fn message_bound(&self) -> usize {
        self.max_message_bytes
            .unwrap_or_else(|| crate::message_limits::message_bound(self.max_document_size_bytes))
    }

    /// `[collab.auth] require_signed_content_ops` (ADR-036 Amendment 1 F6).
    pub fn with_require_signed_content_ops(mut self, require: bool) -> Self {
        self.content_ops = crate::content_op_policy::ContentOpPolicy::new(require);
        self
    }

    /// The content-op signing policy every write path consults.
    pub fn content_op_policy(&self) -> &crate::content_op_policy::ContentOpPolicy {
        &self.content_ops
    }

    /// Set the maximum single sync-update payload size (bytes). 0 = use the
    /// built-in default ([`DEFAULT_MAX_UPDATE_SIZE`]).
    pub fn with_max_update_size(mut self, max: usize) -> Self {
        self.max_update_size_bytes = max;
        self
    }

    /// The effective per-update size gate: the operator-configured value, or the
    /// built-in default when unset (0). Consulted by the collab handler on every
    /// inbound sync/collection update.
    pub fn max_update_size(&self) -> usize {
        if self.max_update_size_bytes == 0 {
            DEFAULT_MAX_UPDATE_SIZE
        } else {
            self.max_update_size_bytes
        }
    }

    /// Get a document, creating it if absent. Loads from storage if not in memory.
    ///
    /// Refuses to CREATE a durable doc — see [`DurableCreation`]. Use
    /// [`Self::get_or_create_allowing_durable`] on the paths that legitimately
    /// bring a KB doc into existence.
    async fn get_or_create(&self, doc_name: &str) -> Result<Arc<Mutex<DocEntry>>, StorageError> {
        self.get_or_create_with(doc_name, DurableCreation::Refused)
            .await
    }

    /// [`Self::get_or_create`] for the two paths that may create a durable doc.
    async fn get_or_create_allowing_durable(
        &self,
        doc_name: &str,
    ) -> Result<Arc<Mutex<DocEntry>>, StorageError> {
        self.get_or_create_with(doc_name, DurableCreation::Allowed)
            .await
    }

    async fn get_or_create_with(
        &self,
        doc_name: &str,
        creation: DurableCreation,
    ) -> Result<Arc<Mutex<DocEntry>>, StorageError> {
        // Fast path: read lock.
        {
            let docs = self.docs.read().await;
            if let Some(entry) = docs.get(doc_name) {
                return Ok(Arc::clone(entry));
            }
        }

        // Slow path: write lock + load from storage.
        let mut docs = self.docs.write().await;
        // Double-check after acquiring write lock.
        if let Some(entry) = docs.get(doc_name) {
            return Ok(Arc::clone(entry));
        }

        // ADR-032 (Phase A2): max_documents bounds the IN-MEMORY working set, not the
        // durable set. When full, memory-evict the least-recently-used idle doc (kept on
        // disk, lazy-reloaded later) to make room — so a large KB loads via LRU instead of
        // erroring. If every doc is actively connected, exceed the soft cap rather than
        // fail a load.
        if self.max_documents > 0 && docs.len() >= self.max_documents {
            match self.evict_lru(&mut docs) {
                Some(victim) => {
                    debug!(doc = %victim, "lru-evicted idle doc from memory to make room (retained on disk)");
                }
                None => {
                    warn!(
                        in_memory = docs.len(),
                        max = self.max_documents,
                        "doc working set over capacity but all docs active — growing past the soft cap"
                    );
                }
            }
        }

        let (sync, wal_seq) = match self.load_from_storage(doc_name).await? {
            Some(loaded) => loaded,
            None => {
                // ADR-105: the chokepoint. A durable doc that does not exist is not
                // created by whoever asked about it — that is how `kb/join` on an
                // unknown id used to materialize a collection with no owner, letting
                // a stranger pre-squat an id the real owner would later be given a
                // stripped copy of.
                if creation == DurableCreation::Refused && is_durable_doc(doc_name) {
                    return Err(StorageError::DurableDocMissing(doc_name.to_string()));
                }
                debug!(doc = doc_name, "new document created");
                (TextSync::empty_relay(), 0)
            }
        };

        let entry = Arc::new(Mutex::new(DocEntry {
            sync,
            wal_seq,
            update_count: 0,
            last_activity: std::time::Instant::now(),
            connected_clients: 0,
            save_epoch: 0,
            last_saved_by: None,
            sharer_session_id: None,
        }));
        docs.insert(doc_name.to_string(), Arc::clone(&entry));
        Ok(entry)
    }

    /// A document as storage holds it: its snapshot with the WAL tail replayed,
    /// and the last WAL id. `None` if storage has never seen it.
    async fn load_from_storage(
        &self,
        doc_name: &str,
    ) -> Result<Option<(TextSync, u64)>, StorageError> {
        let Some(state) = self.storage.load_document(doc_name).await? else {
            return Ok(None);
        };
        let mut sync = if let Some(snapshot) = state.snapshot {
            TextSync::from_state(&snapshot)
                .map_err(|e| StorageError::Sqlite(format!("bad snapshot: {e}")))?
        } else {
            TextSync::empty_relay()
        };
        let mut last_id = 0u64;
        for entry in &state.wal_tail {
            sync.apply_update(&entry.update)
                .map_err(|e| StorageError::Sqlite(format!("WAL replay: {e}")))?;
            last_id = entry.id;
        }
        info!(
            doc = doc_name,
            wal_entries = state.wal_tail.len(),
            "recovered document from storage"
        );
        Ok(Some((sync, last_id)))
    }

    /// Put `doc` back to what storage holds, after an update was applied in
    /// memory but not logged (refused, or the WAL append failed). Every update
    /// that IS logged is logged under the same lock that applied it, so storage
    /// is exactly the in-memory state minus that one update.
    async fn restore_from_storage(
        &self,
        doc_name: &str,
        doc: &mut DocEntry,
    ) -> Result<(), StorageError> {
        let (sync, wal_seq) = self
            .load_from_storage(doc_name)
            .await?
            .unwrap_or_else(|| (TextSync::empty_relay(), 0));
        doc.sync = sync;
        doc.wal_seq = wal_seq;
        Ok(())
    }

    /// ADR-109 D6: whether a document that held `before` payload bytes may
    /// now hold `after`. A document may not GROW past the limit; one already
    /// past it (stored before the limit existed) may still shrink or stay, so
    /// its owner can bring it back under.
    fn size_refusal(&self, doc_name: &str, before: usize, after: usize) -> Option<StorageError> {
        let limit = self.max_document_size_bytes;
        (limit > 0 && after > limit && after > before).then(|| StorageError::TooLarge {
            doc: doc_name.to_string(),
            size: after,
            limit,
        })
    }

    /// Refuse the update just applied to `doc` in memory, putting `doc` back
    /// to what storage holds: one that grows it past the size limit (ADR-109
    /// D6), or, for a collection whose encryption inputs it changed
    /// (`coll_touched`: its KB), one that switches the KB to E2E over
    /// plaintext (`doc_store_e2e_switch`), or one that removes a node holding
    /// a revision (`removal`: the node list before, `doc_store_delete_guard`).
    async fn refuse_applied(
        &self,
        doc_name: &str,
        doc: &mut DocEntry,
        (size_before, coll_touched, removal): (
            usize,
            Option<&str>,
            Option<delete_guard::RemovalBaseline>,
        ),
        list: Option<node_list_guard::ListBaseline>,
    ) -> Result<(), StorageError> {
        let after = doc.sync.payload_bytes();
        let mut refused = self.size_refusal(doc_name, size_before, after);
        if refused.is_some() {
            warn!(
                doc = doc_name,
                size = after,
                "refused an update over the document size limit"
            );
        } else if let Some(kb) = coll_touched {
            refused = self.applied_switch_refusal(kb, doc_name, &doc.sync).await;
        }
        if refused.is_none() {
            refused = self.applied_list_refusal(list, &doc.sync).await;
        }
        match refused {
            Some(refused) => {
                self.restore_from_storage(doc_name, doc).await?;
                Err(refused)
            }
            None => self.refuse_applied_removal(doc_name, doc, removal).await,
        }
    }

    /// Apply an update to a document: validate -> apply in memory -> size check
    /// (ADR-109 D6) -> WAL append + editor record, under the document's lock; a
    /// refused or unlogged update is taken back by reloading from storage.
    /// Returns the update bytes for broadcasting.
    ///
    /// `by` is who is applying it (ADR-113 D3). It is recorded only when the
    /// update is persisted — in the WAL append's own transaction — so a refused
    /// or failed update records nobody, and a persisted one is never unattributed.
    pub async fn apply_update(
        &self,
        doc_name: &str,
        update: &[u8],
        client_id: Option<u64>,
        by: impl Into<Writer<'_>>,
    ) -> Result<ApplyResult, StorageError> {
        self.apply_patch(doc_name, Patch::Bytes(update), client_id, by.into())
            .await
    }

    /// [`Self::apply_update`] for a [`Patch`]: an update the caller has, or
    /// one computed under the document's lock (a restore).
    pub(crate) async fn apply_patch(
        &self,
        doc_name: &str,
        patch: Patch<'_>,
        client_id: Option<u64>,
        by: Writer<'_>,
    ) -> Result<ApplyResult, StorageError> {
        // Validate before touching storage (a restore's update is computed,
        // and validated, under the lock).
        if let Patch::Bytes(update) = &patch {
            validate_update(update)
                .map_err(|e| StorageError::Sqlite(format!("invalid update: {e}")))?;
        }
        // A collection write holds its KB's switch gate first (lock order:
        // `doc_store_e2e_switch`), so a review request and a switch serialize.
        let switch = self.collection_switch_gate(doc_name).await;
        // Shared: wholly before or wholly after any replace (see `replace_gates`).
        let gate = self.replace_gate(doc_name).read().await;
        // Under the gate, so making a KB read-only can wait out every write
        // that read the setting before it changed (`set_kb_read_only`).
        self.refuse_read_only(doc_name, &by).await?;
        // ADR-105: a peer's update may legitimately be the first thing that brings a
        // KB doc into existence here — join and mesh relay both deliver content before
        // the manifest entry that lists it (the reason D6 was withdrawn in Stage 2).
        let entry = self.get_or_create_allowing_durable(doc_name).await?;
        #[cfg(test)]
        Self::pause_at(&self.pauses.apply).await;
        let kb = switch.as_ref().map(|(k, _)| k.as_str());
        let (should_compact, wal_id, update, cut) = {
            let mut doc = entry.lock().await;
            self.apply_locked(doc_name, &mut doc, kb, patch, client_id, by)
                .await?
        };
        // Committed: before anything below can fail, and before the switch gate
        // goes. @ai-caution: [security] A replace holding that gate next trusts
        // a remembered "not E2E" for as long as the KB's access generation
        // stands (`kb_reads_as_e2e`): moved later, it would keep a readable
        // version on a KB that has just switched.
        self.note_kb_write(doc_name);
        drop((gate, switch)); // before compacting, which takes the gate again

        if should_compact {
            // Logged, never an error: the write has committed, and its WAL
            // rows stay the record until a later compaction.
            match self.compact(doc_name).await {
                Ok(()) => debug!(doc = doc_name, "apply_update: compacted"),
                Err(e) => warn!(doc = doc_name, error = %e, "apply_update: compaction skipped"),
            }
        }

        // Notify the projector (ADR-029 B2) — covers hub + p2p (both land here).
        self.emit_change(doc_name);

        Ok(ApplyResult {
            update,
            wal_seq: wal_id,
            cut,
        })
    }

    /// Apply, measure, log — all under the document's lock (held by the
    /// caller), so no other update interleaves and no reader sees a state that
    /// is then taken back. Returns whether to compact, the WAL id, the
    /// update applied, and a restore's rollback version read back.
    ///
    /// @ai-caution: [sync] The size check measures the document AFTER applying,
    /// never "size before + update length": yrs holds an update whose
    /// dependencies are missing as pending, and a later small update integrates
    /// it, so an update's length does not bound how much the document grows.
    async fn apply_locked(
        &self,
        doc_name: &str,
        doc: &mut DocEntry,
        kb: Option<&str>,
        patch: Patch<'_>,
        client_id: Option<u64>,
        by: Writer<'_>,
    ) -> Result<(bool, u64, Vec<u8>, Option<crate::storage::Listed>), StorageError> {
        // ADR-116 D2: decided before the update lands, since the version a
        // handoff cuts is the node as the previous session left it.
        // ADR-125 D3: a node in the bin is not edited, on any path.
        self.refuse_binned_edit(doc_name, &by).await?;
        let mut stamp = self.stamp(by);
        stamp.checkpoint = self.handoff(doc_name, &doc.sync, &stamp.editors).await?;
        let (update, after) = patch.resolve(doc_name, &doc.sync)?;
        let (before, pending_before) = (doc.sync.payload_bytes(), doc.sync.pending_digest());
        let removal = self.removal_baseline(kb, &doc.sync).await;
        let list = self.list_baseline(kb, &by, &doc.sync);
        let binned = self.bin_baseline(kb, &doc.sync);
        let touched = apply_in_memory(doc, &update, kb.is_some())?;
        let coll_touched = kb.filter(|_| touched);
        self.refuse_applied(doc_name, doc, (before, coll_touched, removal), list)
            .await?;
        // ADR-125 D1, D4: the rows this write makes, or the refusal of a
        // re-listing it may not make (put back like any refused write).
        let at = stamp.at_ms / 1000;
        stamp.bin = match self.bin_change(binned, &doc.sync, &by, at).await {
            Ok(change) => change,
            Err(e) => {
                self.restore_from_storage(doc_name, doc).await?;
                return Err(e);
            }
        };
        stamp.after = match after {
            Some(a) => Some(self.restored_as_asked(doc_name, doc, a).await?),
            None => None,
        };

        // WAL append (durability) before the update is acknowledged or relayed.
        // The editor record commits with it, or neither does — including any
        // held-back content this update integrated (`PendingChange`).
        stamp.pending = PendingChange::between(&pending_before, &doc.sync.pending_digest());
        let wal_id = match self
            .storage
            .wal_append(doc_name, &update, client_id, &stamp)
            .await
        {
            Ok(id) => id,
            Err(e) => {
                self.restore_from_storage(doc_name, doc).await?;
                return Err(e);
            }
        };
        debug!(
            doc = doc_name,
            update_len = update.len(),
            wal_id,
            "apply_update: WAL appended"
        );
        doc.wal_seq = wal_id;
        doc.update_count += 1;
        doc.last_activity = std::time::Instant::now();

        // Force compaction at WAL entry hard limit.
        let forced = self.max_wal_entries > 0 && doc.update_count >= self.max_wal_entries;
        let compact = forced || doc.update_count >= self.compact_threshold;
        let cut = match &stamp.after {
            Some(a) => self.cut_read_back(&a.checkpoint).await,
            None => None,
        };
        Ok((compact, wal_id, update, cut))
    }

    /// The node's latest version, which under the document's lock is the one
    /// this write just cut. A read that fails is logged: the write stands.
    async fn cut_read_back(&self, cp: &Checkpoint) -> Option<crate::storage::Listed> {
        match self
            .storage
            .history_page(&cp.kb_id, &cp.node_id, None, 1)
            .await
        {
            Ok(page) => page.into_iter().next(),
            Err(e) => {
                warn!(kb_id = %cp.kb_id, node_id = %cp.node_id, error = %e,
                    "rollback: committed, but its version could not be read back");
                None
            }
        }
    }

    /// A restore's version, of the node as the restore leaves it, which must
    /// be the version asked for: else the write is taken back (a restore is
    /// computed under the same lock, so this holds unless `assign` cannot
    /// reproduce the target).
    async fn restored_as_asked(
        &self,
        doc_name: &str,
        doc: &mut DocEntry,
        mut after: crate::storage::AfterCut,
    ) -> Result<crate::storage::AfterCut, StorageError> {
        let left = mae_sync::kb::KbNodeDoc::from_bytes(&doc.sync.encode_state())
            .map(|n| n.materialize())
            .ok();
        if left.as_ref() != Some(&after.checkpoint.content) {
            self.restore_from_storage(doc_name, doc).await?;
            return Err(StorageError::Sqlite(format!(
                "{doc_name}: the restore did not reproduce the version; nothing was written"
            )));
        }
        after.checkpoint.content = left.expect("checked");
        Ok(after)
    }

    /// Get the state vector for a document (for sync protocol).
    pub async fn state_vector(&self, doc_name: &str) -> Result<Vec<u8>, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        Ok(doc.sync.state_vector())
    }

    /// Encode the full state for a document (for new client sync).
    pub async fn encode_state(&self, doc_name: &str) -> Result<Vec<u8>, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        Ok(doc.sync.encode_state())
    }

    /// Get text content of a document.
    pub async fn content(&self, doc_name: &str) -> Result<String, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        Ok(doc.sync.content())
    }

    /// Compact a document: snapshot + WAL trim.
    async fn compact(&self, doc_name: &str) -> Result<(), StorageError> {
        self.compact_doc(doc_name).await
    }

    /// Compact all documents (e.g. on shutdown).
    pub async fn compact_all(&self) -> Result<(), StorageError> {
        let names: Vec<String> = {
            let docs = self.docs.read().await;
            docs.keys().cloned().collect()
        };
        for name in names {
            if let Err(e) = self.compact(&name).await {
                warn!(doc = %name, error = %e, "compaction failed on shutdown");
            }
        }
        Ok(())
    }

    /// Delete a document from memory and storage.
    pub async fn delete_doc(&self, doc_name: &str) -> Result<(), StorageError> {
        self.refuse_if_read_only(doc_name).await?;
        // Remove from in-memory map.
        {
            let mut docs = self.docs.write().await;
            docs.remove(doc_name);
        }
        // Remove from persistent storage.
        self.storage.delete_document(doc_name).await?;
        self.note_kb_write(doc_name);
        self.forget_ephemeral_editors(doc_name).await;
        info!(doc = doc_name, "document deleted");
        Ok(())
    }

    /// List all in-memory documents.
    pub async fn document_names(&self) -> Vec<String> {
        let docs = self.docs.read().await;
        docs.keys().cloned().collect()
    }

    /// Number of documents currently in memory.
    pub async fn document_count(&self) -> usize {
        let docs = self.docs.read().await;
        docs.len()
    }

    /// Check if a document exists in memory.
    pub async fn has_doc(&self, name: &str) -> bool {
        let docs = self.docs.read().await;
        docs.contains_key(name)
    }

    /// List all KB collection ids hosted here (`kbc:{id}` → `id`), unioning the
    /// in-memory set with the persisted set (a durable collection may be idle-
    /// evicted from memory but still on disk). Deduped + sorted. Phase D
    /// introspection: lets a connecting editor ask "does the daemon host my
    /// primary KB?" before warming its own store.
    pub async fn list_collection_ids(&self) -> Vec<String> {
        let mut ids = std::collections::HashSet::new();
        {
            let docs = self.docs.read().await;
            for name in docs.keys() {
                // @ai-caution: [kb-scoping] (ADR-105 D1) Address type, not string prefix.
                if let Some(mae_sync::DocAddress::KbCollection { kb_id }) =
                    mae_sync::DocAddress::parse(name)
                {
                    ids.insert(kb_id);
                }
            }
        }
        if let Ok(names) = self.storage.list_documents().await {
            for name in names {
                if let Some(mae_sync::DocAddress::KbCollection { kb_id }) =
                    mae_sync::DocAddress::parse(&name)
                {
                    ids.insert(kb_id);
                }
            }
        }
        let mut out: Vec<String> = ids.into_iter().collect();
        out.sort();
        out
    }

    /// Whether `name` exists durably — in memory OR persisted (a durable KB doc may
    /// be idle-evicted from memory but still on disk). Unlike `has_doc` (memory
    /// only), this avoids a false negative; used to guard a read so we don't
    /// `get_or_create` (and thus materialize) an empty doc for a non-existent node.
    /// A storage error reads as "absent": a check that must fail closed reads
    /// [`Self::try_has_durable_doc`] instead.
    pub async fn has_durable_doc(&self, name: &str) -> bool {
        self.try_has_durable_doc(name).await.unwrap_or(false)
    }

    /// [`Self::has_durable_doc`], with a storage error returned rather than
    /// read as "absent".
    pub async fn try_has_durable_doc(&self, name: &str) -> Result<bool, StorageError> {
        if self.has_doc(name).await {
            return Ok(true);
        }
        self.storage.doc_exists(name).await
    }

    /// Whether storage holds `name` (a snapshot or WAL rows). A document in
    /// memory that was never written, such as the empty one a member's fetch
    /// of a listed node brings into memory, is not stored. A failed lookup is
    /// an error, not an absent document.
    pub async fn try_is_stored(&self, name: &str) -> Result<bool, StorageError> {
        self.storage.doc_exists(name).await
    }

    /// Find a document by suffix matching. Returns the full doc name if exactly
    /// one document ends with `/<suffix>` or `:<suffix>`. Returns None if zero
    /// or multiple matches (ambiguous).
    pub async fn find_doc_by_suffix(&self, suffix: &str) -> Option<String> {
        let docs = self.docs.read().await;
        // Exact match takes priority.
        if docs.contains_key(suffix) {
            return Some(suffix.to_string());
        }
        let mut matches: Vec<&String> = docs
            .keys()
            .filter(|k| {
                k.ends_with(&format!("/{}", suffix)) || k.ends_with(&format!(":{}", suffix))
            })
            .collect();
        if matches.len() == 1 {
            Some(matches.remove(0).clone())
        } else {
            None // ambiguous or no match
        }
    }

    /// Compute a diff from a given state vector (for reconnect protocol).
    pub async fn encode_diff(
        &self,
        doc_name: &str,
        remote_sv: &[u8],
    ) -> Result<Vec<u8>, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        mae_sync::encoding::encode_diff(doc.sync.doc(), remote_sv)
            .map_err(|e| StorageError::Sqlite(format!("diff encoding: {e}")))
    }

    /// Compute SHA-256 content hash for a document.
    pub async fn content_hash(&self, doc_name: &str) -> Result<String, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        let content = doc.sync.content();
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        Ok(hex::encode(hasher.finalize()))
    }

    /// Check if a client's expected hash matches the server's current content hash.
    /// Used before a save-to-disk operation to prevent overwriting concurrent edits.
    /// On success, increments save_epoch and returns it.
    pub async fn check_save_intent(
        &self,
        doc_name: &str,
        expected_hash: &str,
    ) -> Result<SaveIntentResult, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let mut doc = entry.lock().await;
        let content = doc.sync.content();
        let mut hasher = Sha256::new();
        hasher.update(content.as_bytes());
        let server_hash = hex::encode(hasher.finalize());
        if server_hash == expected_hash {
            doc.save_epoch += 1;
            Ok(SaveIntentResult::Ok {
                server_hash,
                save_epoch: doc.save_epoch,
            })
        } else {
            Ok(SaveIntentResult::Conflict { server_hash })
        }
    }

    /// Record a completed save. Updates metadata for tracking.
    pub async fn record_save(&self, doc_name: &str, saved_by: &str) -> Result<(), StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let mut doc = entry.lock().await;
        doc.last_saved_by = Some(saved_by.to_string());
        doc.last_activity = std::time::Instant::now();
        Ok(())
    }

    /// Get statistics for a document.
    pub async fn doc_stats(&self, doc_name: &str) -> Result<DocStats, StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        Ok(DocStats {
            wal_seq: doc.wal_seq,
            update_count: doc.update_count,
            content_length: doc.sync.content().len(),
            idle_secs: doc.last_activity.elapsed().as_secs(),
            connected_clients: doc.connected_clients,
            save_epoch: doc.save_epoch,
            last_saved_by: doc.last_saved_by.clone(),
        })
    }

    /// Track a client connecting to a document.
    pub async fn track_client_connect(&self, doc_name: &str) -> Result<(), StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let mut doc = entry.lock().await;
        doc.connected_clients += 1;
        doc.last_activity = std::time::Instant::now();
        debug!(
            doc = doc_name,
            connected_clients = doc.connected_clients,
            "track_client_connect"
        );
        Ok(())
    }

    /// Track a client disconnecting from a document.
    pub async fn track_client_disconnect(&self, doc_name: &str) -> Result<(), StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let mut doc = entry.lock().await;
        doc.connected_clients = doc.connected_clients.saturating_sub(1);
        debug!(
            doc = doc_name,
            connected_clients = doc.connected_clients,
            "track_client_disconnect"
        );
        Ok(())
    }

    /// Evict idle documents with no connected clients.
    /// Returns the names of evicted documents.
    /// Evict `name` if it is still idle: drop its in-memory entry and — for an
    /// EPHEMERAL doc (BUG B fix) — delete it from storage so recovery doesn't
    /// reload it. ADR-032: durable KB content (kbc:/kb:) is memory-evicted ONLY,
    /// never deleted, so a hosted KB with no connected client survives on disk
    /// and lazy-reloads (it was compacted just before, so the snapshot is fresh).
    ///
    /// Under the doc's replace gate, EXCLUSIVELY: an edit that already holds the
    /// entry but has not locked it yet looks idle, and evicting it would let a
    /// later edit load a fresh entry while the first one applied to the dropped
    /// one — memory and disk would then disagree. The caller must not hold the
    /// gate (it is taken here, after `compact_doc` released its shared hold).
    async fn evict_if_idle(&self, name: &str, max_idle_secs: u64) -> bool {
        let _gate = self.replace_gate(name).write().await;
        {
            let mut docs = self.docs.write().await;
            let Some(entry) = docs.get(name) else {
                return false;
            };
            let doc = entry.lock().await;
            let idle_secs = doc.last_activity.elapsed().as_secs();
            if doc.connected_clients != 0 || idle_secs < max_idle_secs {
                return false;
            }
            info!(doc = %name, idle_secs, "evict_idle: evicting document");
            drop(doc);
            docs.remove(name);
        }
        if is_durable_doc(name) {
            debug!(doc = %name, "evict_idle: durable KB doc memory-evicted, retained on disk");
        } else {
            match self.storage.delete_document(name).await {
                Ok(()) => self.forget_ephemeral_editors(name).await,
                Err(e) => warn!(doc = %name, error = %e, "storage delete after eviction failed"),
            }
        }
        true
    }

    pub async fn evict_idle(&self, max_idle_secs: u64) -> Vec<String> {
        let mut to_evict = Vec::new();

        // First pass: identify candidates (read lock).
        {
            let docs = self.docs.read().await;
            for (name, entry) in docs.iter() {
                let doc = entry.lock().await;
                if doc.connected_clients == 0
                    && doc.last_activity.elapsed().as_secs() >= max_idle_secs
                {
                    to_evict.push(name.clone());
                }
            }
        }

        if to_evict.is_empty() {
            return Vec::new();
        }

        // Compact before eviction, then remove. `compact_doc` takes the gate
        // shared and releases it before `evict_if_idle` takes it exclusively.
        for name in &to_evict {
            if let Err(e) = self.compact_doc(name).await {
                warn!(doc = %name, error = %e, "compaction before eviction failed");
            }
        }

        let mut evicted = Vec::new();
        for name in &to_evict {
            if self.evict_if_idle(name, max_idle_secs).await {
                evicted.push(name.clone());
            }
        }
        if !evicted.is_empty() {
            info!(count = evicted.len(), "evicted idle documents");
        }
        evicted
    }

    /// Encode full state and state vector atomically (single lock acquisition).
    /// Used by `sync/resync` to satisfy INV-2 (state vector consistency).
    /// [`Self::encode_state_and_sv`] for a read that has ALREADY authorized the
    /// document and may legitimately bring it into existence (ADR-105).
    ///
    /// The one such read is `kb/node_fetch` after `require_node_in_kb`: the node is
    /// in this KB's manifest, so materializing its document is not a squat — it is
    /// a member fetching a node whose content has not arrived yet, which is a real
    /// intermediate state under D7's manifest-first ordering. The authorization is
    /// what makes it safe, and it is why that check is ordered above this call.
    pub async fn encode_state_and_sv_authorized(
        &self,
        doc_name: &str,
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        let entry = self.get_or_create_allowing_durable(doc_name).await?;
        let doc = entry.lock().await;
        Ok((doc.sync.encode_state(), doc.sync.state_vector()))
    }

    pub async fn encode_state_and_sv(
        &self,
        doc_name: &str,
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        let state = doc.sync.encode_state();
        let sv = doc.sync.state_vector();
        Ok((state, sv))
    }

    /// Encode diff and state vector atomically (single lock acquisition).
    /// Used by `sync/diff` to satisfy INV-2 (state vector consistency).
    pub async fn encode_diff_and_sv(
        &self,
        doc_name: &str,
        remote_sv: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        let entry = self.get_or_create(doc_name).await?;
        let doc = entry.lock().await;
        let diff = mae_sync::encoding::encode_diff(doc.sync.doc(), remote_sv)
            .map_err(|e| StorageError::Sqlite(format!("diff encoding: {e}")))?;
        let sv = doc.sync.state_vector();
        Ok((diff, sv))
    }

    /// Atomically share a document: delete old, create new, apply update, set connected_clients=1.
    /// Used by `sync/share` to satisfy INV-5 (connected_clients accuracy).
    ///
    /// A share REPLACES the content, so it is an edit like any other for ADR-113
    /// D3 and records `by` with its WAL entry. The delete below does not touch the
    /// editor record: a reseal or rebirth must not wipe the node's earlier authors.
    pub async fn share_doc(
        &self,
        doc_name: &str,
        update: &[u8],
        by: impl Into<Writer<'_>>,
    ) -> Result<ApplyResult, StorageError> {
        self.replace_doc(doc_name, update, by.into(), false, ReplaceKind::Ingest)
            .await
    }

    /// [`Self::share_doc`] for content whose authorship was never recorded — a
    /// checkpoint restore, a migration copy. It also RESETS the document's
    /// record origin to this write (ADR-113 D3), so any cutoff before it reads
    /// as `EditorsSince::Incomplete` instead of crediting `by` with content it
    /// only carried. Earlier editor rows are kept (over-inclusion is safe).
    pub async fn restore_doc(
        &self,
        doc_name: &str,
        update: &[u8],
        by: impl Into<Writer<'_>>,
    ) -> Result<ApplyResult, StorageError> {
        self.replace_doc(doc_name, update, by.into(), true, ReplaceKind::Ingest)
            .await
    }

    /// [`Self::share_doc`] for a reseal (#171): the node's own content comes
    /// back sealed, and its readable document is purged. No version of it is
    /// kept (ADR-116 A5): that would leave readable what the reseal purges.
    ///
    /// @ai-caution: [security] The update decides, not the caller's word: one
    /// that holds no sealed op is a replace like any other and keeps a version.
    /// On the flag alone, a client could drop a node's content with no trace.
    pub async fn reseal_doc(
        &self,
        doc_name: &str,
        update: &[u8],
        by: impl Into<Writer<'_>>,
    ) -> Result<ApplyResult, StorageError> {
        let kind = if mae_sync::op_set::op_ids(update).is_empty() {
            ReplaceKind::Ingest
        } else {
            ReplaceKind::Reseal
        };
        self.replace_doc(doc_name, update, by.into(), false, kind)
            .await
    }

    /// [`Self::share_doc`] for a rebirth (ADR-107): the version kept of the
    /// node it replaces is a `rebirth` one.
    pub async fn rebirth_doc(
        &self,
        doc_name: &str,
        update: &[u8],
        by: impl Into<Writer<'_>>,
    ) -> Result<ApplyResult, StorageError> {
        self.replace_doc(doc_name, update, by.into(), false, ReplaceKind::Rebirth)
            .await
    }

    /// ADR-116 D2.2: before a KB node is replaced wholesale, its current
    /// content is kept as a version, so what was written since the last
    /// version survives the replace (which deletes the document and its WAL
    /// rows). Nothing is kept for a document that does not exist yet, or does
    /// not read as its node. An error refuses the replace, before anything has
    /// been deleted.
    ///
    /// Plaintext KBs only (ADR-116 A5): a reseal is never versioned, and
    /// nothing is on a KB that reads as E2E. A node's document stays readable
    /// between the KB's switch and the node's reseal, so "does not read as its
    /// node" does not cover it: a version cut there would keep for good the
    /// plaintext the reseal purges (#171).
    ///
    /// @ai-caution: [security] Called with the KB's switch gate held, so a
    /// switch to E2E cannot land between the E2E check and the cut: it waits,
    /// then sees the version and is refused (`e2e_switch_refusal`).
    ///
    /// @ai-caution: [kb-history] Called with the replace gate held and after
    /// every refusal: an edit landing between this cut and the delete would
    /// be lost again, and a refused replace must keep no version.
    async fn keep_before_replace(
        &self,
        doc_name: &str,
        kind: ReplaceKind,
    ) -> Result<(), StorageError> {
        let Some(version_kind) = kind.version_kind() else {
            return Ok(());
        };
        let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
            mae_sync::DocAddress::parse(doc_name)
        else {
            return Ok(());
        };
        // Not `has_durable_doc`: it reads a failed lookup as "no document", and
        // the replace would then keep nothing.
        if !self.has_doc(doc_name).await && !self.storage.doc_exists(doc_name).await? {
            return Ok(());
        }
        let entry = self.get_or_create_allowing_durable(doc_name).await?;
        let content = {
            let doc = entry.lock().await;
            mae_sync::kb::KbNodeDoc::from_bytes(&doc.sync.encode_state())
                .map(|n| n.materialize())
                .ok()
                .filter(|c| c.id == node_id)
        };
        let Some(content) = content else {
            return Ok(());
        };
        if self.kb_reads_as_e2e(&kb_id).await? {
            return Ok(());
        }
        let cp = Checkpoint {
            kb_id,
            node_id,
            kind: version_kind,
            content,
            name: None,
            summary: None,
            restored_from: None,
            request: None,
            if_changed: false,
        };
        let now = ((self.clock)() / 1000) as i64;
        self.storage.history_cut(cp, now).await.map(drop)
    }

    /// The first destructive step of a replace: the old document leaves
    /// storage and memory. From here it has changed whatever fails after, so
    /// its KB's generation moves now (and again once the new one is in place).
    async fn remove_for_replace(&self, doc_name: &str) {
        // Delete old doc from storage. Log errors — silent swallow could
        // lead to corrupted recovery if WAL append succeeds but old data remains.
        if let Err(e) = self.storage.delete_document(doc_name).await {
            warn!(doc = doc_name, error = %e, "share_doc: failed to delete old document from storage");
        }
        self.docs.write().await.remove(doc_name);
        self.note_kb_write(doc_name);
    }

    async fn replace_doc(
        &self,
        doc_name: &str,
        update: &[u8],
        by: Writer<'_>,
        resets_origin: bool,
        kind: ReplaceKind,
    ) -> Result<ApplyResult, StorageError> {
        // Validate before touching anything.
        validate_update(update)
            .map_err(|e| StorageError::Sqlite(format!("invalid update: {e}")))?;
        let switch = self.collection_switch_gate(doc_name).await;
        let kb = switch.as_ref().map(|(k, _)| k.as_str());
        // A node's replace takes its KB's switch gate too, in the same place
        // in the lock order: see `keep_before_replace`.
        let _node_switch = self.node_switch_gate(doc_name).await;
        let _gate = self.replace_gate(doc_name).write().await;
        self.refuse_read_only(doc_name, &by).await?;

        // ADR-109 D6: a share is the document's whole state, so measure it on its
        // own before the old document is deleted — a refused share changes nothing.
        // Against the document it replaces: a reseal or rebirth (E2E key rotation)
        // of a node already past the limit re-shares it at the same size, and
        // must not be refused for it.
        let (before, state_before) = match self.get_or_create(doc_name).await {
            Ok(entry) => {
                let doc = entry.lock().await;
                let state = kb.map(|_| doc.sync.encode_state());
                (doc.sync.payload_bytes(), state)
            }
            Err(StorageError::DurableDocMissing(_)) => (0, None),
            Err(e) => return Err(e),
        };
        let mut probe = TextSync::empty_relay();
        probe
            .apply_update(update)
            .map_err(|e| StorageError::Sqlite(format!("apply failed: {e}")))?;
        if let Some(refused) = self.size_refusal(doc_name, before, probe.payload_bytes()) {
            return Err(refused);
        }
        // On the whole state it would leave: no switch to E2E over plaintext
        // (ADR-116 Amendment 1, O17), no node with a revision dropped (E7).
        self.refuse_replacing(kb, state_before.as_deref(), &probe)
            .await?;
        self.refuse_replacing_list(kb, &by, state_before.as_deref(), &probe)?;
        // ADR-125: a share replaces a binned node no more than an edit does,
        // and a replaced collection bins and restores as an update would.
        self.refuse_binned_edit(doc_name, &by).await?;
        let mut stamp = self.stamp(by);
        let at = stamp.at_ms / 1000;
        let bin = self
            .replacing_bin_change(kb, state_before.as_deref(), &probe, &by, at)
            .await?;
        #[cfg(test)]
        Self::pause_at(&self.pauses.replace).await;

        self.keep_before_replace(doc_name, kind).await?;
        self.remove_for_replace(doc_name).await;

        // WAL append first (durability), with the editor record (ADR-113 D3).
        stamp.resets_origin = resets_origin;
        stamp.bin = bin;
        stamp.pending = PendingChange::replacing(probe.pending_digest().is_some());
        let wal_id = self
            .storage
            .wal_append(doc_name, update, None, &stamp)
            .await?;

        // Create new doc, apply update, set connected_clients=1.
        // ADR-105: share IS the creation path for a KB collection/node.
        let entry = self.get_or_create_allowing_durable(doc_name).await?;
        {
            let mut doc = entry.lock().await;
            doc.sync
                .apply_update(update)
                .map_err(|e| StorageError::Sqlite(format!("apply failed: {e}")))?;
            doc.wal_seq = wal_id;
            doc.update_count = 1;
            doc.last_activity = std::time::Instant::now();
            doc.connected_clients = 1; // BUG D fix: sharer is connected
        }
        info!(
            doc = doc_name,
            wal_seq = wal_id,
            update_len = update.len(),
            "share_doc: document shared"
        );

        // Notify the projector (ADR-029 B2).
        self.note_kb_write(doc_name);
        self.emit_change(doc_name);

        Ok(ApplyResult {
            update: update.to_vec(),
            wal_seq: wal_id,
            cut: None,
        })
    }

    /// Set the sharer session ID for a document.
    pub async fn set_sharer_session(&self, doc_name: &str, session_id: u64) {
        let docs = self.docs.read().await;
        if let Some(entry) = docs.get(doc_name) {
            let mut doc = entry.lock().await;
            doc.sharer_session_id = Some(session_id);
        }
    }

    /// Check if a session is the sharer for a document.
    pub async fn is_sharer(&self, doc_name: &str, session_id: u64) -> bool {
        let docs = self.docs.read().await;
        if let Some(entry) = docs.get(doc_name) {
            let doc = entry.lock().await;
            doc.sharer_session_id == Some(session_id)
        } else {
            false
        }
    }

    /// Clear the sharer for a document (called on sharer disconnect).
    pub async fn clear_sharer(&self, doc_name: &str) {
        let docs = self.docs.read().await;
        if let Some(entry) = docs.get(doc_name) {
            let mut doc = entry.lock().await;
            doc.sharer_session_id = None;
        }
    }

    /// Compact a single document (public interface for background tasks).
    pub async fn compact_doc(&self, doc_name: &str) -> Result<(), StorageError> {
        // Shared (see `replace_gates`): a snapshot of the OLD document written
        // after a replace would overwrite the new one's storage.
        let _gate = self.replace_gate(doc_name).read().await;
        let entry = self.get_or_create(doc_name).await?;
        let (state, wal_seq) = {
            let mut doc = entry.lock().await;
            let state = doc.sync.encode_state();
            let seq = doc.wal_seq;
            doc.update_count = 0;
            (state, seq)
        };
        // Writes are WAL-first, so a KB document storage does not hold (no
        // snapshot, no WAL) was never written, or was deleted after this entry
        // was loaded: a refused first write's empty entry, or a reader's copy
        // of a node purged meanwhile. Storing it would create the document out
        // of a refusal (ADR-105's chokepoint), or bring a purged node back
        // (ADR-125 Amendment 2).
        if is_durable_doc(doc_name) && !self.storage.doc_exists(doc_name).await? {
            debug!(
                doc = doc_name,
                "compact_doc: never written, nothing to store"
            );
            return Ok(());
        }
        #[cfg(test)]
        Self::pause_at(&self.pauses.compact).await;
        self.storage.compact(doc_name, &state, wal_seq).await?;
        info!(
            doc = doc_name,
            wal_seq,
            state_len = state.len(),
            "compact_doc: snapshot written"
        );
        Ok(())
    }

    // --- KB metadata registry ---

    /// Store metadata for a shared KB (lightweight, non-CRDT).
    pub async fn set_kb_meta(&self, kb_id: &str, meta: serde_json::Value) {
        self.kb_metas.write().await.insert(kb_id.to_string(), meta);
    }

    /// List all registered KB metadata entries.
    pub async fn list_kb_metas(&self) -> Vec<serde_json::Value> {
        self.kb_metas.read().await.values().cloned().collect()
    }

    /// Remove KB metadata by ID.
    pub async fn remove_kb_meta(&self, kb_id: &str) {
        self.kb_metas.write().await.remove(kb_id);
    }
}

// ADR-115 D5: the blobs a KB references, for the sweep.
#[path = "attachment_refs.rs"]
mod attachment_refs;
pub use attachment_refs::ReferencedBlobs;

// ADR-116 Amendment 1, ADR-113 O17: the one guard on a switch to E2E.
#[path = "doc_store_e2e_switch.rs"]
mod e2e_switch;

// ADR-113 E7: a node holding a revision is never removed from its KB.
#[path = "doc_store_delete_guard.rs"]
mod delete_guard;

// ADR-036 Amendment 2 G3: a session changes a node list only by a signed op.
#[path = "doc_store_node_list_guard.rs"]
mod node_list_guard;

// ADR-125: the node bin's rows and restore rule, on every collection write.
#[path = "doc_store_bin.rs"]
mod bin;

// A KB's incarnation: replaced by every restore, folded into client ids.
#[path = "doc_store_incarnation.rs"]
mod incarnation;

// ADR-113 D1/D2: the review tables, and the freeze of a node for a request.
#[path = "doc_store_review.rs"]
mod review_freeze;
pub use review_freeze::{FreezeError, Frozen};

/// What a wholesale replace of a KB node is, for the version kept of the
/// node it replaces (ADR-116 D2.2). Each caller of `replace_doc` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplaceKind {
    /// A share, a checkpoint import or a migration copy: an ingest.
    Ingest,
    /// A reseal (#171): the node's own content, sealed.
    Reseal,
    /// A rebirth (ADR-107).
    Rebirth,
}

impl ReplaceKind {
    /// `None`: never versioned (ADR-116 A5).
    fn version_kind(self) -> Option<mae_sync::kb::history::VersionKind> {
        use mae_sync::kb::history::VersionKind;
        match self {
            Self::Ingest => Some(VersionKind::Import),
            Self::Reseal => None,
            Self::Rebirth => Some(VersionKind::Rebirth),
        }
    }
}

#[cfg(test)]
#[path = "doc_replace_race_tests.rs"]
mod replace_race_tests;

#[cfg(test)]
#[path = "doc_store_d2_writers_tests.rs"]
mod d2_writers_tests;

#[cfg(test)]
#[path = "doc_store_d2_cut_tests.rs"]
mod d2_cut_tests;

#[cfg(test)]
#[path = "doc_store_rollback_tests.rs"]
mod rollback_tests;

/// A KB held writable (`DocStore::hold_writable`) until this is dropped.
pub struct WritableHold<'a> {
    _guard: tokio::sync::RwLockReadGuard<'a, Option<std::collections::HashSet<String>>>,
}

/// A KB held read-only (`DocStore::pin_read_only`) until this is dropped.
pub struct ReadOnlyPin {
    store: Arc<DocStore>,
    kb_id: String,
}

impl ReadOnlyPin {
    /// The store the KB is pinned in: a live update writes through its pin,
    /// so the pin cannot end before the update does.
    pub fn store(&self) -> &DocStore {
        &self.store
    }
}

impl Drop for ReadOnlyPin {
    fn drop(&mut self) {
        let mut pins = self.store.pins();
        if let Some(n) = pins.get_mut(&self.kb_id) {
            *n -= 1;
            if *n == 0 {
                pins.remove(&self.kb_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every test write is attributed; the editor-record tests use their own.
    const TEST_BY: crate::doc_editors::Attribution<'static> =
        crate::doc_editors::Attribution::Principal("test-editor");
    use crate::storage::SqliteBackend;
    use mae_sync::text::TextSync;

    fn test_store() -> DocStore {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        DocStore::new(backend, 500)
    }

    #[test]
    fn max_update_size_honors_config_and_falls_back_to_default() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        // Unset (0) → the built-in default, not zero-length.
        let store = DocStore::new(backend.clone(), 500);
        assert_eq!(store.max_update_size(), DEFAULT_MAX_UPDATE_SIZE);

        // A configured value is actually consulted (the bug this guards: the
        // daemon.toml `max_update_size_bytes` field used to be dead — the gate
        // ignored it and always used the hardcoded const).
        let tuned = DocStore::new(backend, 500).with_max_update_size(4096);
        assert_eq!(tuned.max_update_size(), 4096);
    }

    #[tokio::test]
    async fn list_collection_ids_returns_hosted_kbc_ids() {
        let store = test_store();
        // Two collections + a node doc (which must NOT be counted as a collection).
        let c1 = mae_sync::kb::KbCollectionDoc::new("default", "owner");
        store
            .share_doc("kbc:default", &c1.encode_state(), TEST_BY)
            .await
            .unwrap();
        let c2 = mae_sync::kb::KbCollectionDoc::new("notes", "owner");
        store
            .share_doc("kbc:notes", &c2.encode_state(), TEST_BY)
            .await
            .unwrap();
        let node = mae_sync::kb::KbNodeDoc::new("concept:x", "X", "body", &[]);
        store
            .share_doc("kbn:testkb:concept:x", &node.encode(), TEST_BY)
            .await
            .unwrap();

        let ids = store.list_collection_ids().await;
        assert!(ids.contains(&"default".to_string()), "ids: {ids:?}");
        assert!(ids.contains(&"notes".to_string()), "ids: {ids:?}");
        assert!(
            !ids.iter().any(|i| i.contains("concept:x")),
            "node docs must not be listed as collections: {ids:?}"
        );
    }

    #[tokio::test]
    async fn apply_and_read() {
        let store = test_store();

        // Generate a valid yrs update.
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello world");

        let result = store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        assert!(result.wal_seq > 0);

        let content = store.content("doc1").await.unwrap();
        assert_eq!(content, "hello world");
    }

    #[tokio::test]
    async fn state_vector_and_diff() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        let sv = store.state_vector("doc1").await.unwrap();
        assert!(!sv.is_empty());

        // A new client with empty state vector gets the full diff.
        let empty_sv = TextSync::new("").state_vector();
        let diff = store.encode_diff("doc1", &empty_sv).await.unwrap();
        assert!(!diff.is_empty());
    }

    #[tokio::test]
    async fn invalid_update_rejected() {
        let store = test_store();
        let result = store.apply_update("doc1", b"garbage", None, TEST_BY).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn concurrent_docs() {
        let store = test_store();

        let mut ts1 = TextSync::with_client_id("", 1);
        let mut ts2 = TextSync::with_client_id("", 2);
        let u1 = ts1.insert(0, "doc1");
        let u2 = ts2.insert(0, "doc2");

        store
            .apply_update("a", &u1, Some(1), TEST_BY)
            .await
            .unwrap();
        store
            .apply_update("b", &u2, Some(2), TEST_BY)
            .await
            .unwrap();

        assert_eq!(store.content("a").await.unwrap(), "doc1");
        assert_eq!(store.content("b").await.unwrap(), "doc2");
        assert_eq!(store.document_count().await, 2);
    }

    #[tokio::test]
    async fn compaction_on_threshold() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend.clone(), 3); // compact every 3

        let mut ts = TextSync::with_client_id("", 1);
        for i in 0..5 {
            let update = ts.insert(i, "x");
            store
                .apply_update("doc1", &update, Some(1), TEST_BY)
                .await
                .unwrap();
        }

        // After 5 updates with threshold 3, compaction should have run.
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        // Snapshot should exist after compaction.
        assert!(state.snapshot.is_some());
    }

    #[tokio::test]
    async fn compact_all_on_shutdown() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "persist me");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        store.compact_all().await.unwrap();
        // No error — success.
    }

    #[tokio::test]
    async fn apply_update_persists_to_wal() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend.clone(), 500);

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // WAL should have an entry.
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(!state.wal_tail.is_empty(), "WAL should have entries");
    }

    #[tokio::test]
    async fn get_or_create_loads_from_storage() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());

        // Phase 1: create doc, persist, then evict from memory.
        {
            let store = DocStore::new(backend.clone(), 500);
            let mut ts = TextSync::with_client_id("", 1);
            let update = ts.insert(0, "persisted content");
            store
                .apply_update("doc1", &update, Some(1), TEST_BY)
                .await
                .unwrap();
            store.compact_doc("doc1").await.unwrap();
        }

        // Phase 2: new store instance loads from storage.
        {
            let store = DocStore::new(backend.clone(), 500);
            let content = store.content("doc1").await.unwrap();
            assert_eq!(content, "persisted content");
        }
    }

    #[tokio::test]
    async fn evict_idle_deletes_from_storage() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend.clone(), 500);

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "evict me");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Evict with 0 idle threshold (immediate).
        let evicted = store.evict_idle(0).await;
        assert_eq!(evicted, vec!["doc1"]);

        // BUG B regression: storage should also be cleared.
        let docs = backend.list_documents().await.unwrap();
        assert!(
            docs.is_empty(),
            "storage should be empty after eviction, got: {:?}",
            docs
        );
    }

    #[tokio::test]
    async fn durable_kb_doc_survives_idle_eviction() {
        // ADR-032 (Phase A1): a hosted KB with no connected client must NOT be
        // destroyed by idle eviction — durable KB docs (kbc:/kb:) are memory-evicted
        // only, never deleted from disk; ephemeral docs keep the evict-and-delete path.
        let store = test_store();

        // A durable KB node doc with content; the sharer then disconnects.
        let mut ts = TextSync::with_client_id("", 1);
        let kb_update = ts.insert(0, "ZEPHYRINE");
        store
            .share_doc("kbn:testkb:concept:x", &kb_update, TEST_BY)
            .await
            .unwrap();
        store
            .track_client_disconnect("kbn:testkb:concept:x")
            .await
            .unwrap();

        // An ephemeral (non-KB) doc.
        let mut ts2 = TextSync::with_client_id("", 2);
        let eph_update = ts2.insert(0, "scratch");
        store
            .share_doc("scratch:buf", &eph_update, TEST_BY)
            .await
            .unwrap();
        store.track_client_disconnect("scratch:buf").await.unwrap();

        // Idle-evict everything (threshold 0).
        let evicted = store.evict_idle(0).await;
        assert!(evicted.contains(&"kbn:testkb:concept:x".to_string()));
        assert!(evicted.contains(&"scratch:buf".to_string()));

        // Both are dropped from memory.
        assert!(!store.has_doc("kbn:testkb:concept:x").await);
        assert!(!store.has_doc("scratch:buf").await);

        // The durable KB doc survives on disk and lazy-reloads with its content intact.
        assert_eq!(
            store.content("kbn:testkb:concept:x").await.unwrap(),
            "ZEPHYRINE",
            "durable KB doc must survive idle eviction on disk"
        );
        // The ephemeral doc was deleted from storage → reloads empty.
        assert_eq!(
            store.content("scratch:buf").await.unwrap(),
            "",
            "ephemeral doc should be deleted from storage on eviction"
        );
    }

    #[tokio::test]
    async fn evict_skips_active_docs() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "active doc");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Mark as having a connected client.
        store.track_client_connect("doc1").await.unwrap();

        let evicted = store.evict_idle(0).await;
        assert!(evicted.is_empty(), "active docs should not be evicted");
    }

    #[tokio::test]
    async fn compact_creates_snapshot_trims_wal() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend.clone(), 500);

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "compact me");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        store.compact_doc("doc1").await.unwrap();

        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(
            state.snapshot.is_some(),
            "snapshot should exist after compaction"
        );
        assert!(
            state.wal_tail.is_empty(),
            "WAL should be trimmed after compaction"
        );
    }

    #[tokio::test]
    async fn recovery_loads_all_docs() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());

        // Create 3 docs, compact them (so they have snapshots).
        {
            let store = DocStore::new(backend.clone(), 500);
            let mut ts = TextSync::with_client_id("", 1);
            for name in &["alpha", "beta", "gamma"] {
                let update = ts.insert(0, name);
                store
                    .apply_update(name, &update, Some(1), TEST_BY)
                    .await
                    .unwrap();
                store.compact_doc(name).await.unwrap();
            }
        }

        // New store should find all docs in storage.
        let docs = backend.list_documents().await.unwrap();
        assert_eq!(docs.len(), 3, "all 3 docs should be in storage");
    }

    #[tokio::test]
    async fn encode_state_and_sv_consistent() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "consistent");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Atomic: both from same lock.
        let (state, sv) = store.encode_state_and_sv("doc1").await.unwrap();
        assert!(!state.is_empty());
        assert!(!sv.is_empty());

        // Verify they describe the same doc state: applying state to empty doc
        // should produce a doc whose sv matches.
        let ts2 = TextSync::from_state(&state).unwrap();
        assert_eq!(ts2.content(), "consistent");
    }

    #[tokio::test]
    async fn share_doc_atomic() {
        let store = test_store();

        // Create an initial doc.
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "old content");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Share replaces with new content.
        let ts2 = TextSync::new("new content");
        let new_state = ts2.encode_state();
        let result = store.share_doc("doc1", &new_state, TEST_BY).await.unwrap();
        assert!(result.wal_seq > 0);

        // Content should be new, not concatenated.
        let content = store.content("doc1").await.unwrap();
        assert_eq!(content, "new content");

        // connected_clients should be 1 (BUG D regression).
        let stats = store.doc_stats("doc1").await.unwrap();
        assert_eq!(stats.connected_clients, 1);
    }

    #[tokio::test]
    async fn client_disconnect_decrements_count() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "test");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        store.track_client_connect("doc1").await.unwrap();
        let stats = store.doc_stats("doc1").await.unwrap();
        assert_eq!(stats.connected_clients, 1);

        store.track_client_disconnect("doc1").await.unwrap();
        let stats = store.doc_stats("doc1").await.unwrap();
        assert_eq!(stats.connected_clients, 0);
    }

    #[tokio::test]
    async fn document_names() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let u1 = ts.insert(0, "a");
        store
            .apply_update("alpha", &u1, None, TEST_BY)
            .await
            .unwrap();
        store
            .apply_update("beta", &u1, None, TEST_BY)
            .await
            .unwrap();

        let mut names = store.document_names().await;
        names.sort();
        assert_eq!(names, vec!["alpha", "beta"]);
    }

    #[tokio::test]
    async fn max_documents_lru_evicts_to_make_room() {
        // ADR-032 (Phase A2): max_documents bounds the in-memory working set; a load
        // past the cap memory-evicts the LRU idle doc (kept on disk) instead of erroring.
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend, 500).with_max_documents(2);

        let mut ts1 = TextSync::with_client_id("", 1);
        let u1 = ts1.insert(0, "one");
        store
            .apply_update("doc1", &u1, Some(1), TEST_BY)
            .await
            .unwrap();
        let mut ts2 = TextSync::with_client_id("", 2);
        let u2 = ts2.insert(0, "two");
        store
            .apply_update("doc2", &u2, Some(2), TEST_BY)
            .await
            .unwrap();

        // The third load does NOT error — it LRU-evicts an idle doc from memory.
        let mut ts3 = TextSync::with_client_id("", 3);
        let u3 = ts3.insert(0, "three");
        store
            .apply_update("doc3", &u3, Some(3), TEST_BY)
            .await
            .unwrap();
        assert!(
            store.document_count().await <= 2,
            "in-memory working set must respect the cap"
        );

        // All three are retrievable — the LRU-evicted one reloads from disk.
        assert_eq!(store.content("doc1").await.unwrap(), "one");
        assert_eq!(store.content("doc2").await.unwrap(), "two");
        assert_eq!(store.content("doc3").await.unwrap(), "three");
    }

    #[tokio::test]
    async fn large_kb_loads_past_the_memory_cap() {
        // A KB with more node docs than the in-memory cap must fully load (every node
        // retrievable), bounded by LRU memory eviction — the RoamNotes-scale case.
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend, 500).with_max_documents(4);

        for i in 0..20u32 {
            let mut ts = TextSync::with_client_id("", i as u64 + 1);
            let u = ts.insert(0, &format!("node {i}"));
            store
                .apply_update(
                    &format!("kbn:testkb:node:{i}"),
                    &u,
                    Some(i as u64 + 1),
                    TEST_BY,
                )
                .await
                .unwrap();
        }
        assert!(
            store.document_count().await <= 4,
            "memory bounded by the cap, got {}",
            store.document_count().await
        );
        // Every node is still retrievable (reloads from disk on access).
        for i in 0..20u32 {
            assert_eq!(
                store
                    .content(&format!("kbn:testkb:node:{i}"))
                    .await
                    .unwrap(),
                format!("node {i}")
            );
        }
    }

    #[tokio::test]
    async fn max_documents_allows_existing() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend, 500).with_max_documents(2);

        let mut ts = TextSync::with_client_id("", 1);
        let u1 = ts.insert(0, "hello");
        let u2 = ts.insert(5, " world");

        // Create both documents.
        store
            .apply_update("doc1", &u1, Some(1), TEST_BY)
            .await
            .unwrap();
        store
            .apply_update("doc2", &u1, Some(2), TEST_BY)
            .await
            .unwrap();

        // Applying a second update to an existing document must succeed even
        // though the map is at capacity — get_or_create takes the fast path.
        store
            .apply_update("doc1", &u2, Some(1), TEST_BY)
            .await
            .expect("second update to existing doc must succeed at capacity");

        let content = store.content("doc1").await.unwrap();
        assert_eq!(content, "hello world");
    }

    #[tokio::test]
    async fn max_wal_entries_forces_compaction() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        // compact_threshold is high (500), but max_wal_entries is low (3).
        let store = DocStore::new(backend.clone(), 500).with_max_wal_entries(3);

        let mut ts = TextSync::with_client_id("", 1);
        for i in 0..5 {
            let update = ts.insert(i, "x");
            store
                .apply_update("doc1", &update, Some(1), TEST_BY)
                .await
                .unwrap();
        }

        // After 5 updates with max_wal_entries=3, forced compaction should have run.
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(
            state.snapshot.is_some(),
            "snapshot should exist after forced WAL compaction"
        );
    }

    #[tokio::test]
    async fn has_doc_returns_true_for_existing() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        assert!(store.has_doc("doc1").await);
        assert!(!store.has_doc("nonexistent").await);
    }

    #[tokio::test]
    async fn find_doc_by_suffix_exact_match() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("test.txt", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        assert_eq!(
            store.find_doc_by_suffix("test.txt").await,
            Some("test.txt".to_string())
        );
    }

    #[tokio::test]
    async fn find_doc_by_suffix_file_address() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("file:no-project/test.txt", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        assert_eq!(
            store.find_doc_by_suffix("test.txt").await,
            Some("file:no-project/test.txt".to_string())
        );
    }

    #[tokio::test]
    async fn find_doc_by_suffix_no_match() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        assert_eq!(store.find_doc_by_suffix("nonexistent").await, None);
    }

    #[tokio::test]
    async fn find_doc_by_suffix_ambiguous() {
        let store = test_store();
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "hello");
        // Two docs that both end with /test.txt
        store
            .apply_update("file:proj-a/test.txt", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        store
            .apply_update("file:proj-b/test.txt", &update, Some(1), TEST_BY)
            .await
            .unwrap();
        // Ambiguous — should return None
        assert_eq!(store.find_doc_by_suffix("test.txt").await, None);
    }

    // ---- ADR-109 D6: the document size limit ----

    fn sized_store(backend: &Arc<SqliteBackend>, limit: usize) -> DocStore {
        DocStore::new(Arc::clone(backend) as Arc<dyn StorageBackend>, 500)
            .with_max_document_size(limit)
    }

    fn assert_too_large(r: Result<ApplyResult, StorageError>, what: &str) {
        match r {
            Err(StorageError::TooLarge { size, limit, .. }) => assert!(size > limit, "{what}"),
            Err(e) => panic!("{what}: wrong error {e}"),
            Ok(_) => panic!("{what}: accepted"),
        }
    }

    /// An edit that would grow a document past the limit is refused, and
    /// neither memory nor storage keeps any of it: a fresh store over the same
    /// database sees the document as it was.
    #[tokio::test]
    async fn an_update_past_the_limit_is_refused_and_leaves_nothing() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = sized_store(&backend, 16);
        let mut ts = TextSync::with_client_id("", 1);
        store
            .apply_update("doc1", &ts.insert(0, "hello"), Some(1), TEST_BY)
            .await
            .unwrap();

        let grow = ts.insert(5, " world, past sixteen bytes");
        assert_too_large(
            store.apply_update("doc1", &grow, Some(1), TEST_BY).await,
            "growth past 16 bytes",
        );
        assert_eq!(
            store.content("doc1").await.unwrap(),
            "hello",
            "memory kept the refused edit"
        );
        let reopened = sized_store(&backend, 16);
        assert_eq!(
            reopened.content("doc1").await.unwrap(),
            "hello",
            "storage logged the refused edit"
        );

        // The document still takes an edit that fits.
        let mut ok = TextSync::from_state(&store.encode_state("doc1").await.unwrap()).unwrap();
        store
            .apply_update("doc1", &ok.insert(5, "!"), Some(2), TEST_BY)
            .await
            .unwrap();
        assert_eq!(store.content("doc1").await.unwrap(), "hello!");
    }

    /// A KB node is measured by its body. The check this replaced read only a
    /// text document's `content` root, so a node of any size passed it.
    #[tokio::test]
    async fn a_kb_node_body_past_the_limit_is_refused() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = sized_store(&backend, 64);
        let name = mae_sync::kb_node_doc_name("kb1", "n1");
        let small = mae_sync::kb::KbNodeDoc::new("n1", "Title", &"x".repeat(60), &[]);
        store
            .apply_update(&name, &small.encode(), None, TEST_BY)
            .await
            .unwrap();

        let big = mae_sync::kb::KbNodeDoc::new("n2", "Title", &"y".repeat(65), &[]);
        let other = mae_sync::kb_node_doc_name("kb1", "n2");
        assert_too_large(
            store
                .apply_update(&other, &big.encode(), None, TEST_BY)
                .await,
            "65-byte body",
        );
        // Bytes, not characters: 20 four-byte characters are 80 bytes.
        let wide = mae_sync::kb::KbNodeDoc::new("n3", "T", &"\u{1F600}".repeat(20), &[]);
        let third = mae_sync::kb_node_doc_name("kb1", "n3");
        assert_too_large(
            store
                .apply_update(&third, &wide.encode(), None, TEST_BY)
                .await,
            "80 UTF-8 bytes",
        );
    }

    /// A document stored before the limit existed (or under a larger one) may
    /// shrink or stay, so its owner can bring it back under; it may not grow.
    #[tokio::test]
    async fn a_document_already_past_the_limit_may_shrink_but_not_grow() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let mut ts = TextSync::with_client_id("", 1);
        let unlimited = sized_store(&backend, 0);
        unlimited
            .apply_update("doc1", &ts.insert(0, &"a".repeat(50)), Some(1), TEST_BY)
            .await
            .unwrap();

        let store = sized_store(&backend, 10);
        store
            .apply_update("doc1", &ts.delete(0, 5), Some(1), TEST_BY)
            .await
            .unwrap();
        assert_eq!(
            store.content("doc1").await.unwrap().len(),
            45,
            "a shrink is accepted"
        );
        assert_too_large(
            store
                .apply_update("doc1", &ts.insert(0, "b"), Some(1), TEST_BY)
                .await,
            "growth of a doc already past the limit",
        );
        assert_eq!(store.content("doc1").await.unwrap().len(), 45);
    }

    /// The attack a "size before + update length" shortcut would let through:
    /// an update whose dependency is missing is held pending (the document
    /// does not change, so it is accepted), and a one-byte update that supplies
    /// the dependency then integrates it. Measured after applying, the second
    /// update is what crosses the limit, so it is refused.
    #[tokio::test]
    async fn a_pending_update_cannot_smuggle_growth_past_the_limit() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = sized_store(&backend, 32);
        let mut ts = TextSync::with_client_id("", 1);
        let first = ts.insert(0, "a");
        let bulk = ts.insert(1, &"b".repeat(100));

        store
            .apply_update("doc1", &bulk, Some(1), TEST_BY)
            .await
            .unwrap();
        assert_eq!(
            store.content("doc1").await.unwrap(),
            "",
            "premise: the bulk is pending"
        );
        assert_too_large(
            store.apply_update("doc1", &first, Some(1), TEST_BY).await,
            "the update that integrates the bulk",
        );
        assert_eq!(store.content("doc1").await.unwrap(), "");
        let reopened = sized_store(&backend, 32);
        assert_eq!(reopened.content("doc1").await.unwrap(), "");
    }

    /// Two edits that each fit but together do not: the check and the log
    /// happen under the document's lock, so exactly one of them lands.
    #[tokio::test]
    async fn two_concurrent_updates_cannot_together_pass_the_limit() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = Arc::new(sized_store(&backend, 30));
        let a = TextSync::with_client_id("", 1).insert(0, &"a".repeat(20));
        let b = TextSync::with_client_id("", 2).insert(0, &"b".repeat(20));
        let (s1, s2) = (Arc::clone(&store), Arc::clone(&store));
        let (r1, r2) = tokio::join!(
            tokio::spawn(
                async move { s1.apply_update("doc1", &a, Some(1), TEST_BY).await.is_ok() }
            ),
            tokio::spawn(
                async move { s2.apply_update("doc1", &b, Some(2), TEST_BY).await.is_ok() }
            ),
        );
        assert_eq!(
            [r1.unwrap(), r2.unwrap()].iter().filter(|ok| **ok).count(),
            1
        );
        assert_eq!(store.content("doc1").await.unwrap().len(), 20);
    }

    /// A share over the limit is refused before the document it would replace
    /// is deleted; a re-share at a size the document already had (a reseal or
    /// rebirth, E2E key rotation) is accepted even past the limit.
    #[tokio::test]
    async fn a_share_is_measured_against_the_document_it_replaces() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = sized_store(&backend, 16);
        store
            .share_doc(
                "doc1",
                &TextSync::with_client_id("", 1).insert(0, "kept"),
                TEST_BY,
            )
            .await
            .unwrap();
        let over = TextSync::with_client_id("", 2).insert(0, &"z".repeat(17));
        match store.share_doc("doc1", &over, TEST_BY).await {
            Err(StorageError::TooLarge { .. }) => {}
            other => panic!(
                "an oversized share was not refused: {:?}",
                other.map(|r| r.wal_seq)
            ),
        }
        assert_eq!(store.content("doc1").await.unwrap(), "kept");

        let big = TextSync::with_client_id("", 3).insert(0, &"q".repeat(40));
        sized_store(&backend, 0)
            .share_doc("doc2", &big, TEST_BY)
            .await
            .unwrap();
        let reseal = TextSync::with_client_id("", 4).insert(0, &"r".repeat(40));
        let fresh = sized_store(&backend, 16);
        fresh.share_doc("doc2", &reseal, TEST_BY).await.unwrap();
        assert_eq!(fresh.content("doc2").await.unwrap(), "r".repeat(40));
    }

    #[tokio::test]
    async fn share_doc_error_logged_not_swallowed() {
        let store = test_store();

        // Create an initial document.
        let mut ts = TextSync::with_client_id("", 1);
        let initial = ts.insert(0, "old content");
        store
            .apply_update("doc1", &initial, Some(1), TEST_BY)
            .await
            .unwrap();

        // share_doc replaces the document with brand-new content.
        // The happy path must still produce the correct content even after the
        // internal delete (which logs errors instead of swallowing them via `let _ =`).
        let ts2 = TextSync::new("replaced content");
        let new_state = ts2.encode_state();
        let result = store.share_doc("doc1", &new_state, TEST_BY).await;
        assert!(
            result.is_ok(),
            "share_doc must succeed on the happy path: {:?}",
            result.err()
        );

        let content = store.content("doc1").await.unwrap();
        assert_eq!(
            content, "replaced content",
            "share_doc must replace document content, not append"
        );

        // connected_clients is set to 1 by share_doc (BUG D invariant).
        let stats = store.doc_stats("doc1").await.unwrap();
        assert_eq!(stats.connected_clients, 1);
    }

    #[tokio::test]
    async fn sharer_session_tracking() {
        let store = test_store();
        let ts = TextSync::new("content");
        let state = ts.encode_state();
        store.share_doc("doc1", &state, TEST_BY).await.unwrap();

        // Initially no sharer.
        assert!(!store.is_sharer("doc1", 42).await);

        // Set sharer.
        store.set_sharer_session("doc1", 42).await;
        assert!(store.is_sharer("doc1", 42).await);
        assert!(!store.is_sharer("doc1", 99).await);

        // Clear sharer.
        store.clear_sharer("doc1").await;
        assert!(!store.is_sharer("doc1", 42).await);
    }

    // --- WU-D: branch-level coverage tests ---

    #[tokio::test]
    async fn concurrent_tokio_spawn_access_same_doc() {
        let store = Arc::new(test_store());

        // Create initial doc.
        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "base");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Spawn 10 concurrent tasks that all write to the same doc.
        let mut handles = Vec::new();
        for i in 0u64..10 {
            let store = Arc::clone(&store);
            handles.push(tokio::spawn(async move {
                let mut ts = TextSync::with_client_id("", 100 + i);
                // Read state first to get correct base.
                let sv = store.state_vector("doc1").await.unwrap();
                let _ = sv; // just ensure no deadlock
                let update = ts.insert(0, &format!("{i}"));
                store
                    .apply_update("doc1", &update, Some(100 + i), TEST_BY)
                    .await
                    .unwrap();
            }));
        }

        // 5 second timeout — if this deadlocks, the test fails.
        let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            for h in handles {
                h.await.unwrap();
            }
        })
        .await;
        assert!(result.is_ok(), "concurrent access must not deadlock");

        // All 10 spawned tasks + initial should have contributed.
        let content = store.content("doc1").await.unwrap();
        assert!(
            content.len() >= 14,
            "content should contain all contributions, got: {content}"
        );
    }

    #[tokio::test]
    async fn compaction_during_active_edits() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = Arc::new(DocStore::new(backend.clone(), 3)); // compact every 3

        // Make 10 edits in a tight loop — compaction will trigger at 3, 6, 9.
        let mut ts = TextSync::with_client_id("", 1);
        for i in 0u32..10 {
            let update = ts.insert(i, "x");
            store
                .apply_update("doc1", &update, Some(1), TEST_BY)
                .await
                .unwrap();
        }

        // Content must be intact despite multiple compactions.
        let content = store.content("doc1").await.unwrap();
        assert_eq!(content.len(), 10, "all 10 chars must survive compaction");

        // Snapshot must exist.
        let state = backend.load_document("doc1").await.unwrap().unwrap();
        assert!(state.snapshot.is_some());

        // Now reload from storage in a fresh store and verify.
        let store2 = DocStore::new(backend.clone(), 500);
        let content2 = store2.content("doc1").await.unwrap();
        assert_eq!(content, content2, "reloaded content must match");
    }

    #[tokio::test]
    async fn idle_eviction_with_short_timeout() {
        let backend = Arc::new(SqliteBackend::open_memory().unwrap());
        let store = DocStore::new(backend.clone(), 500);

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "evict after timeout");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // With idle threshold 0, eviction is immediate.
        let evicted = store.evict_idle(0).await;
        assert_eq!(evicted, vec!["doc1"]);
        assert_eq!(store.document_count().await, 0);

        // Reload from storage (doc should be gone since eviction deletes).
        let docs = backend.list_documents().await.unwrap();
        assert!(docs.is_empty(), "eviction should remove from storage too");
    }

    #[tokio::test]
    async fn save_intent_and_committed() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "saveme");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        // Save intent with correct hash.
        let content = store.content("doc1").await.unwrap();
        let hash = {
            let mut h = Sha256::new();
            h.update(content.as_bytes());
            hex::encode(h.finalize())
        };

        let result = store.check_save_intent("doc1", &hash).await.unwrap();
        match result {
            SaveIntentResult::Ok { save_epoch, .. } => {
                assert!(save_epoch > 0);
            }
            SaveIntentResult::Conflict { .. } => {
                panic!("expected Ok, got Conflict");
            }
        }
    }

    #[tokio::test]
    async fn save_intent_conflict_on_wrong_hash() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let update = ts.insert(0, "content");
        store
            .apply_update("doc1", &update, Some(1), TEST_BY)
            .await
            .unwrap();

        let result = store.check_save_intent("doc1", "wrong-hash").await.unwrap();
        match result {
            SaveIntentResult::Conflict { server_hash } => {
                assert!(!server_hash.is_empty());
            }
            SaveIntentResult::Ok { .. } => {
                panic!("expected Conflict, got Ok");
            }
        }
    }

    #[tokio::test]
    async fn content_of_nonexistent_doc() {
        let store = test_store();
        let content = store.content("nonexistent").await.unwrap();
        assert_eq!(content, "", "nonexistent doc should return empty string");
    }

    #[tokio::test]
    async fn multiple_share_doc_replaces() {
        let store = test_store();

        for i in 0..5 {
            let ts = TextSync::new(&format!("version {i}"));
            let state = ts.encode_state();
            store.share_doc("doc1", &state, TEST_BY).await.unwrap();
        }

        let content = store.content("doc1").await.unwrap();
        assert_eq!(content, "version 4", "last share_doc wins");
    }

    #[tokio::test]
    async fn wal_seq_monotonic_across_updates() {
        let store = test_store();

        let mut ts = TextSync::with_client_id("", 1);
        let mut last_seq = 0u64;
        for i in 0u32..10 {
            let update = ts.insert(i, "x");
            let result = store
                .apply_update("doc1", &update, Some(1), TEST_BY)
                .await
                .unwrap();
            assert!(
                result.wal_seq > last_seq,
                "wal_seq must increase monotonically"
            );
            last_seq = result.wal_seq;
        }
    }
}
