//! Knowledge base state extracted from Editor.
//! All fields were previously `kb_*` / `capture_state` on Editor;
//! now accessed via `editor.kb.*`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use mae_kb::query::KbQueryLayer;

use super::kb_ops::KbWatcherStats;
use super::CaptureState;

/// Default `mae-daemon` control-socket path: `$XDG_RUNTIME_DIR/mae-daemon.sock`
/// (e.g. `/run/user/1000/mae-daemon.sock`), falling back to the temp dir. Must
/// match the daemon's bind path and `mae_mcp::daemon_client::default_daemon_socket`
/// — kept as a tiny std-only twin here because `mae-core` does not depend on
/// `mae-mcp`. Used for the field default + the `daemon_socket` option's "auto" value.
pub(crate) fn default_daemon_socket() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("mae-daemon.sock")
}

/// How the editor relates to a `mae-daemon` (ADR-035 boundary). The configured
/// behavior-set behind the `daemon_mode` option; the canonical source of truth
/// for whether/how the editor attaches to a daemon. The in-process embedded KB
/// is the **floor** (`Off`) — the daemon is an optional optimization, never a
/// hard dependency for single-user KB/AI/IDE features (principle #12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DaemonMode {
    /// Pure in-process embedded CozoDB. No daemon, no IPC, no setup. The floor.
    #[default]
    Off,
    /// `emacsclient -a ''` model: attach to a running daemon if present, else
    /// auto-spawn + supervise a co-located one (the spawn/supervision wiring is a
    /// follow-up; today this attaches when a daemon is present, like `Shared`).
    /// The recommended "persistence/collab without thinking about it" mode.
    OnDemand,
    /// Attach to an existing OS-supervised (systemd/launchd) or remote-mesh
    /// daemon; never auto-spawn or own its lifecycle. The multi-session /
    /// multi-machine + P2P tier (ADR-025/026/027).
    Shared,
}

impl DaemonMode {
    /// Stable wire/config string (matches the option's enum variants + `daemon.mode`).
    pub fn as_str(&self) -> &'static str {
        match self {
            DaemonMode::Off => "off",
            DaemonMode::OnDemand => "on-demand",
            DaemonMode::Shared => "shared",
        }
    }

    /// Parse a configured value. Accepts `on_demand`/`ondemand` as conveniences.
    pub fn parse(s: &str) -> Option<DaemonMode> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "off" => Some(DaemonMode::Off),
            "on-demand" | "ondemand" => Some(DaemonMode::OnDemand),
            "shared" => Some(DaemonMode::Shared),
            _ => None,
        }
    }

    /// Whether this mode connects to a daemon at all (`Off` does not). This is the
    /// configured equivalent of the legacy `daemon_enabled` bool.
    pub fn connects(&self) -> bool {
        !matches!(self, DaemonMode::Off)
    }
}

/// Synchronous daemon control-socket operations the editor needs but cannot
/// perform itself — `mae-core` deliberately does not depend on `mae-mcp` /
/// `DaemonClient`. The binary injects a concrete `DaemonClient`-backed
/// implementation, exactly like [`KbContext::set_daemon_query_layer`].
///
/// This is the **single backend** behind every P2P lifecycle surface (editor
/// command, Scheme primitive, MCP tool) — the contract that lets a human (editor
/// or CLI) and an AI peer drive the mesh identically (ADR-025 §"Driving
/// surfaces"). New P2P actions add one method here + thin shims, never
/// surface-specific logic.
pub trait DaemonControl: Send + Sync {
    /// Establish (or widen) the P2P mesh share for `kb_id` via the daemon's
    /// `p2p/share_kb` control method — exposes the `kbc:{kb_id}` collection on the
    /// mesh so a joining peer can actually pull it. Optional `transport`
    /// (hub|p2p|both) + `policy` (restrictive|invite|permissive). Call this BEFORE
    /// minting: a ticket is only joinable once the KB is shared. Returns the
    /// daemon's confirmation, or a human-readable error.
    fn share_kb_p2p(
        &self,
        kb_id: &str,
        transport: Option<&str>,
        policy: Option<&str>,
    ) -> Result<String, String>;

    /// Mint a shareable P2P join ticket ("magnet link") for `kb_id` via the
    /// daemon's `p2p/mint_ticket` control method. Returns the `mae://join/…`
    /// string, or a human-readable error (daemon down, P2P disabled, …).
    fn mint_p2p_ticket(&self, kb_id: &str) -> Result<String, String>;

    /// Queue a P2P join from a `ticket` ("magnet link") via the daemon's
    /// `p2p/join_ticket` control method. The background dialer then connects +
    /// pulls the KB (after the owner approves). Returns a human-readable
    /// confirmation, or an error (daemon down, P2P disabled, malformed ticket).
    fn join_p2p_ticket(&self, ticket: &str) -> Result<String, String>;
}

/// What the background system-KB provisioning thread sends back: each corpus's
/// catalog name paired with its opened store.
pub type SystemStoreReceiver = std::sync::mpsc::Receiver<Vec<(String, Arc<mae_kb::CozoKbStore>)>>;

/// Knowledge base context: backing store, federation, watchers, and config.
/// Per-replica activity timestamps for a node, used only to rank
/// activity-sorted search and help results.
///
/// @ai-caution: [kb-truth] This is **local, derived state and must never become
/// node content.** It was previously written into the node's `:PROPERTIES:`
/// drawer *and its `.org` file*, and the file was then reimported over the
/// store — so merely READING a node reverted it to disk and could delete
/// store-only siblings outright (#729). It is also the highest-frequency writer
/// in the system (every node read), which on a CRDT-backed node would retire a
/// `Y.Map` entry per read, forever, on the one field class with no compaction
/// story.
///
/// Excluding derived/local attributes from synced content is the mainstream
/// design, not a local workaround: Anytype diverts
/// `LocalAndDerivedRelationKeys` out of its change stream entirely, Evolu uses
/// `_`-prefixed local-only tables, and Automerge/Yjs keep this class in
/// ephemeral messages and Awareness respectively.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NodeActivity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<String>,
    /// Body hash at the last recorded modification, for change detection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

impl NodeActivity {
    /// Overlay these timestamps onto a node's own properties for scoring.
    ///
    /// The node's properties are the FALLBACK, not the loser: a corpus ingested
    /// before this existed carries years of `:last-accessed:` values in its
    /// `.org` files, and those must keep counting. Local values win where both
    /// exist, because only the local ones are still being updated.
    pub fn overlay(&self, props: &HashMap<String, String>) -> HashMap<String, String> {
        let mut merged = props.clone();
        for (key, val) in [
            ("last-accessed", &self.accessed),
            ("last-modified", &self.modified),
            ("last-linked", &self.linked),
        ] {
            if let Some(v) = val {
                merged.insert(key.to_string(), v.clone());
            }
        }
        merged
    }
}

pub struct KbContext {
    /// Last store-read failure seen by a `&self` read path, awaiting surfacing.
    ///
    /// The KB read surface (`kb_all_node_pairs`, `kb_find_candidates`, the
    /// federated search passes) takes `&self`, so it cannot call `set_status` —
    /// which is why six sites rendered a storage error as `Vec::new()` plus a
    /// `tracing::warn!` nobody sees. `watchers.rs`'s link validation already
    /// does this correctly on the write side (*"A storage failure is surfaced to
    /// the user, not silently rendered as 'no broken links'"*); this is the
    /// read-side twin it names.
    ///
    /// Interior mutability follows `RemoteHubQueryLayer::set_outcome`, the same
    /// shape for the same reason. Drained by `on_idle_tick`.
    ///
    /// @ai-caution: [kb-truth] Post-cutover this matters far more than it used
    /// to: a store error used to mean "degraded", because the `.org` files were
    /// still the truth. Once the store IS the truth it means the entire KB reads
    /// as empty — and an empty result is indistinguishable from a KB with
    /// nothing in it.
    pub(crate) read_error: std::sync::Mutex<Option<String>>,
    /// Primary knowledge base instance (manual + user notes + AI-facing kb_* tools).
    pub primary: mae_kb::KnowledgeBase,
    /// Persistent backing store (CozoDB). When present, all KB mutations
    /// are written through to this store. Loaded at startup, persists across sessions.
    pub store: Option<Arc<dyn mae_kb::KbStore>>,
    /// Typed CozoDB store handle (same as `store`, but typed for query layer construction).
    pub primary_cozo: Option<Arc<mae_kb::CozoKbStore>>,
    /// Set when the durable primary store FAILED to open (e.g. a second daemon-less
    /// process hit the sled single-writer lock, or corruption). KB mutations refuse
    /// loudly instead of silently writing to a mirror that will never persist.
    pub store_unavailable: bool,
    /// Phase 1a: background primary-store preload. The loader thread runs the O(n)
    /// `load_all` off the UI thread and sends the node set here; `drain_kb_preload`
    /// consumes it on an idle tick. `Some` while loading (keeps the ~10s load off the
    /// main thread, which otherwise tripped the startup watchdog on large stores).
    pub pending_preload: Option<std::sync::mpsc::Receiver<Result<Vec<mae_kb::Node>, String>>>,
    /// Background provisioning of MAE's own guidance corpora (DevPractices,
    /// MaePractices), drained by `drain_kb_system_stores` on an idle tick.
    ///
    /// These used to be built and opened synchronously during
    /// `init_kb_federation`, justified by a measurement — 0.021s + 0.198s —
    /// taken on one fast Linux developer machine. On a Windows CI runner the
    /// same work is dramatically slower, and since MAE started embedding the
    /// corpora (#706) Windows builds them on *every* first launch, having
    /// previously shipped none. GUI startup went from ~46s to ~92-110s and the
    /// window-appears test began failing intermittently against its 120s bound
    /// (issue #713).
    ///
    /// Nothing at first tick needs them: guidance is read at MCP `initialize`
    /// and at `mae-agent-cli` start, and search reaches them through the query
    /// layer, which is rebuilt when this drains. The **manual** deliberately
    /// stays synchronous — ADR-104 / #707's invariant is that the query layer
    /// carries MAE's documentation from the first tick, and deferring that is
    /// the regression #707 exists to have fixed.
    pub pending_system_stores: Option<SystemStoreReceiver>,
    /// Phase 4: watches the durable primary store for changes by OTHER daemon-less
    /// processes. `Some` only for a locally-owned sqlite primary (the multi-instance
    /// case); `None` for sled or a daemon-hosted primary.
    pub store_watcher: Option<mae_kb::watch::StoreWatcher>,
    /// Phase 4: timestamp of our last local write to the durable store. The store
    /// watcher skips a reload within a short cooldown of this so our OWN writes don't
    /// trigger churn (their file events are drained-and-ignored, not reloaded).
    pub last_local_store_write: Option<std::time::Instant>,
    /// Stores for MAE's own **system KBs** (`mae_kb::system_kb`), keyed by
    /// catalog name — read-only, their content shipped with the binary.
    ///
    /// Deliberately **not** `registry.instances`. A system KB is not the user's
    /// data: its truth ships with MAE, it is rebuilt rather than migrated on
    /// upgrade, it is never CRDT-shared, and losing one is harmless. Modelling
    /// it as a registry row made every operation that iterates the registry
    /// treat a bundled corpus as user data — which is where the `kb_share`,
    /// `kb_reimport` and duplicate-name bugs came from.
    ///
    /// Generalises what `manual_cozo` already was: a single system store held
    /// outside the registry and joined into the query layer as a pseudo-instance.
    /// The manual was the only KB that got that treatment; now all of them do,
    /// and every one is labelled with its own name rather than the manual's
    /// nodes landing indistinguishably in `primary`.
    pub system_stores: std::collections::BTreeMap<String, Arc<mae_kb::CozoKbStore>>,
    /// Standardized KB data directory layout (XDG-compliant).
    pub data_dir: Option<mae_kb::data_dir::KbDataDir>,
    /// KB federation: registry of external KB instances (org-roam dirs etc.).
    pub registry: mae_kb::federation::KbRegistry,
    /// Watches `kb-registry.toml` for changes by OTHER `mae` processes (e.g. a
    /// KB registered from a second concurrently-running editor), so this
    /// process's `self.registry` can pick it up without a local KB operation
    /// having to trigger a reload. Mirrors `store_watcher` above.
    pub registry_watcher: Option<mae_kb::watch::StoreWatcher>,
    /// Timestamp of our last local write to `kb-registry.toml` (via
    /// `KbRegistry::update`). The registry watcher skips a reload within a
    /// short cooldown of this so our OWN writes don't trigger churn.
    pub last_local_registry_write: Option<std::time::Instant>,
    /// KB federation: loaded KB instances keyed by registry UUID.
    pub instances: HashMap<String, mae_kb::KnowledgeBase>,
    /// CozoDB store handles for federated KB instances (retained for runtime queries).
    pub instance_stores: HashMap<String, Arc<mae_kb::CozoKbStore>>,
    /// KB federation: live file watchers for registered org directories.
    pub watchers: HashMap<String, mae_kb::watch::OrgDirWatcher>,
    /// Instance UUIDs whose `OrgDirWatcher::new` failed to attach, with the
    /// error — otherwise `watcher_count: 0` in introspection is ambiguous
    /// between "no instance was ever registered" and "a watcher should exist
    /// but silently didn't." Cleared on a successful (re-)attach.
    pub watcher_attach_errors: HashMap<String, String>,
    /// KB watcher: last drain timestamp per instance UUID (for debounce).
    pub last_drain: HashMap<String, std::time::Instant>,
    /// KB watcher: changes drained from an instance's watcher and not yet
    /// applied, per instance UUID. A tick applies what its budget allows and
    /// leaves the rest here for the next one: an event is never dropped
    /// (research 126, R1b). Coalesced by path on the way in.
    pub watch_backlog: HashMap<String, std::collections::VecDeque<mae_kb::watch::OrgChange>>,
    /// Registered file-backed instances queued at startup to be watched and
    /// caught up (`IngestMode::Sync`: what changed on disk while no editor
    /// watched). Taken by the first KB tick, so `init.scm`'s options apply (R1).
    pub pending_catch_up: std::collections::VecDeque<String>,
    /// Instances whose catch-up import is running off-thread. Their watcher
    /// events wait in `watch_backlog` until it lands, so a change seen during
    /// the import is applied after it, never overwritten by it.
    pub catching_up: HashSet<String>,
    /// Results of the off-thread catch-up, one per instance. Created with
    /// `catch_up_tx` on first use and kept for the editor's life.
    pub catch_up_rx: Option<std::sync::mpsc::Receiver<crate::editor::kb_ops::CatchUpResult>>,
    pub catch_up_tx: Option<std::sync::mpsc::Sender<crate::editor::kb_ops::CatchUpResult>>,
    /// Instances whose watcher lost events while a catch-up was already
    /// running: re-read again once it lands.
    pub rescan_after_catch_up: HashSet<String>,
    /// Run the startup catch-up at all (`kb_startup_catch_up`).
    pub startup_catch_up: bool,
    /// Check the links near every KB write (`kb_check_on_change`, ADR-121
    /// Amendment 4 E3). The agent cannot change it (principle #16).
    pub check_on_change: bool,
    /// The review queue: broken links found near a change, per KB (instance
    /// uuid, `""` = the primary KB). See `kb_ops/review.rs`.
    pub review: std::collections::BTreeMap<String, Vec<mae_kb::check::near::NearFinding>>,
    /// KB watcher: cumulative statistics.
    pub watcher_stats: KbWatcherStats,
    /// Active capture state (org-roam C-c C-c / C-c C-k flow).
    pub capture_state: Option<CaptureState>,
    /// KB node IDs visited via AI tools (kb_get/links_from/links_to) this session.
    pub ai_visited_ids: HashSet<String>,
    /// Per-node last-visit ordinal (monotonic; higher = more recently visited).
    /// Drives `KbSort::Recency`. Ordering-only, so a sequence counter rather
    /// than wall-clock — deterministic and free of `SystemTime` skew.
    pub visit_log: HashMap<String, u64>,
    /// Monotonic counter backing `visit_log`; bumped on every recorded visit.
    pub visit_seq: u64,
    /// Paths currently being written by MAE itself (activity tracking, chain-fill).
    pub write_guard: HashSet<PathBuf>,
    /// CozoDB-first query layer (federated across primary + instances).
    /// Falls back to in-memory KnowledgeBase when no CozoDB store is available.
    query: Option<Arc<dyn KbQueryLayer>>,
    /// LRU-cached query layer backed by daemon RPC.
    /// When set, `effective_query_layer()` returns this instead of the local query layer.
    daemon_query: Option<Arc<dyn KbQueryLayer>>,
    /// `daemon_query` federated with every remote hub, so a daemon-hosted
    /// primary does not hide the hubs from `query_layer()` (ADR-111 P1). `None`
    /// when there is no daemon layer or no hub; see `recompose_daemon_layer`.
    daemon_federated: Option<Arc<dyn KbQueryLayer>>,
    /// One off-thread query layer per enabled `RemoteHub` registry row, by
    /// instance name. Rebuilt by `rebuild_query_layer`.
    remote_hubs: Vec<(String, Arc<dyn KbQueryLayer>)>,
    /// Remote hubs whose answer to the most recent federated search was incomplete
    /// (unreachable, timed out, refused, or truncated at the hub) —
    /// read back by the `kb_search` tool so a partial result never reads as a
    /// complete one.
    last_search_incomplete: std::sync::Mutex<Vec<String>>,
    /// The configured editor↔daemon relationship (ADR-035): the canonical,
    /// `:set-save`-persisted source of truth for *whether/how* the editor attaches
    /// to a daemon. `Off` is the in-process floor. Drives `daemon_enabled` at
    /// config time (set together); the legacy `daemon_enabled` option is a
    /// back-compat alias that maps to/from this.
    pub daemon_mode: DaemonMode,
    /// Runtime connection gate: is daemon connectivity active *right now*? Derived
    /// from `daemon_mode` when the option is set, but the startup probe may force
    /// it true at runtime when a daemon is detected hosting the primary
    /// (config-vs-runtime split — not persisted independently of `daemon_mode`).
    pub daemon_enabled: bool,
    /// Option (`daemon_default`): when a local daemon is connected, host the
    /// primary KB on it (CRDT source of truth) instead of the editor's on-disk
    /// store (Phase D, ADR-029). Opt-in; default off. Persisted via `set-save`.
    pub daemon_default: bool,
    /// Runtime single-source-of-truth (NOT persisted): is the daemon hosting the
    /// primary KB *right now*? Computed only by `Editor::refresh_daemon_host_state`
    /// from `daemon_default` + daemon read-layer presence + collab connectivity.
    /// Distinct from the durable `registry.primary_shared` (peer-share intent), so
    /// hosting never implies peer broadcast and never survives into a daemon-less
    /// launch. Read via [`KbContext::daemon_hosts_primary`].
    daemon_hosts_primary: bool,
    /// Runtime (NOT persisted): was the primary mirror left UN-preloaded at startup
    /// (Phase D3 thin startup)? Set when `load_all` was skipped because the daemon
    /// already hosts the primary. Gates lazy single-node hydration on edit — it must
    /// fire as soon as the daemon READ layer is up (post-probe), NOT wait for the
    /// collab write channel (which `daemon_hosts_primary` requires); otherwise an
    /// edit in the startup→collab-connect window can't resolve an un-loaded node.
    primary_thin: bool,
    /// Daemon control channel for synchronous control-socket ops (P2P ticket
    /// mint/join, …). Injected by the binary; `None` when no daemon is wired.
    daemon_control: Option<Arc<dyn DaemonControl>>,
    /// Daemon Unix socket path.
    pub daemon_socket: std::path::PathBuf,
    /// LRU cache capacity (0 = unbounded).
    pub daemon_cache_size: usize,
    /// Consecutive failed-to-stay-up restarts of an `on-demand` daemon the editor
    /// owns (ADR-035 PR B2 supervision). The binary's health-check watchdog bumps
    /// this each time it finds the daemon down and re-spawns it, and resets it to 0
    /// when a check finds the daemon healthy. A circuit-breaker stops re-spawning
    /// once it crosses the limit, so a daemon that won't stay up can't respawn-loop.
    pub daemon_restart_failures: u32,

    // --- Options ---
    /// KB option (ADR-092 D5): which surface `:kb-edit-source` opens for a node
    /// — `auto` (default, reproduces today's behaviour exactly), `file`, `node`.
    ///
    /// Lives here rather than on `Editor` because it is KB state, and because
    /// `Editor::new`'s initializer is 270 lines against an 80-line ceiling —
    /// every new top-level field pushes it further past a gate whose remedy is
    /// meant to be local.
    pub edit_surface: String,
    /// KB option: enable/disable file watchers.
    pub watcher_enabled: bool,
    /// KB option: debounce interval in ms between watcher drains.
    pub watcher_debounce_ms: u64,
    /// KB option: max events processed per idle tick.
    pub max_drain_events: usize,
    /// KB option: largest body (UTF-8 bytes) an edit may give a node; 0 =
    /// unlimited (`kb_max_node_bytes`, ADR-109 D6).
    pub max_node_bytes: usize,
    /// KB option: max bytes for RAG excerpt truncation.
    pub search_excerpt_length: usize,
    /// KB option: hard cap for kb_search_context results.
    pub search_max_results: usize,
    /// KB option: auto-register org directories in project root.
    pub auto_register: bool,
    /// KB option: default directory for user-created notes (org-roam-directory equivalent).
    pub notes_dir: Option<PathBuf>,
    /// KB option: enable activity tracking (last-accessed/modified/linked timestamps).
    pub activity_tracking: bool,
    /// Per-replica activity timestamps, keyed by node id. Local only — never
    /// written into a node, a `.org` file, or the CRDT. See [`NodeActivity`].
    pub activity: HashMap<String, NodeActivity>,
    /// Whether `activity` has unsaved changes.
    pub activity_dirty: bool,
    /// KB option: decay rate for activity scoring.
    pub activity_decay: f64,
    /// KB option: search result ordering ("relevance", "activity", "alphabetical", "recency").
    pub search_sort: String,
    /// KB option: default search scope ("all", "local", "remote", or instance name).
    pub search_scope: String,
    /// KB option: max federated instances queried per search/agenda/list fan-out
    /// (ADR-062 Phase B).
    pub federated_max_fanout_instances: usize,
    /// KB option: per-request timeout for remote hub queries (ADR-111 P1).
    pub remote_hub_timeout_ms: u64,
    /// KB option `kb_show_property_edges` (ADR-121 D1): which property edges
    /// the graph surfaces read.
    pub property_edges: mae_kb::PropertyEdgeReading,
    /// KB option: dailies directory (explicit setting or derived from notes_dir/daily).
    pub dailies_dir: Option<PathBuf>,
    /// KB option: max days to walk backwards when chain-filling dailies (default 90).
    pub daily_chain_gap_max: usize,
    /// KB option: durable store backend ("sqlite" or "sled") — see `kb_storage_engine`'s
    /// doc comment in `options.rs` for the tradeoffs. Read by bootstrap's sled→sqlite
    /// migration + store-open logic at startup.
    pub storage_engine: String,
}

impl KbContext {
    /// Is the **primary** KB's store the source of truth (KB cutover, Phase 1)?
    ///
    /// The primary's policy lives on the registry itself — `primary_ingest_policy`
    /// — because the machine-global primary has **no `KbInstance` row**, and
    /// `KbRegistry::set_ingest_policy` writes exactly that field when
    /// `:kb-detach primary` runs.
    ///
    /// @ai-caution: [kb-truth] Do NOT reimplement this as
    /// `instances.iter().find(|i| i.primary)`. That flag means "the first row
    /// ever registered on this machine" — an artifact of registration order, as
    /// `KbInstance`'s own doc says — so reading policy off it made
    /// `:kb-detach primary` a no-op for dailies and the edit surface, while
    /// detaching one unrelated user KB flipped both **for the primary**. Two
    /// call sites had drifted this way; there is one answer and this is it.
    /// Record a store-read failure from a `&self` path. First one wins — the
    /// user needs to know reads are failing, not to watch a counter.
    pub(crate) fn note_read_error(&self, what: &str, e: impl std::fmt::Display) {
        tracing::warn!(error = %e, what, "KB store read failed");
        if let Ok(mut slot) = self.read_error.lock() {
            slot.get_or_insert_with(|| format!("KB read failed ({what}): {e}"));
        }
    }

    /// Take the pending read failure, if any.
    pub(crate) fn take_read_error(&self) -> Option<String> {
        self.read_error.lock().ok().and_then(|mut s| s.take())
    }

    pub fn primary_store_is_truth(&self) -> bool {
        !self.registry.primary_ingest_policy.allows_ingest()
    }

    /// Name of the currently active KB instance for collab operations.
    ///
    /// Returns the first registered instance name, or None (caller should
    /// default to "default" which maps to `self.primary`).
    pub fn active_instance_name(&self) -> Option<String> {
        self.registry.instances.first().map(|e| e.name.clone())
    }

    /// Record that node `id` was just visited (by the user via `:help` or the
    /// AI via kb tools). Bumps the monotonic counter so later visits sort ahead
    /// of earlier ones under `KbSort::Recency`.
    pub fn record_visit(&mut self, id: &str) {
        self.visit_seq += 1;
        self.visit_log.insert(id.to_string(), self.visit_seq);
    }

    /// Last-visit ordinal for `id` (0 if never visited this session).
    pub fn visit_rank(&self, id: &str) -> u64 {
        self.visit_log.get(id).copied().unwrap_or(0)
    }

    /// Return the effective query layer: daemon LRU if connected, else local.
    pub fn query_layer(&self) -> Option<&dyn KbQueryLayer> {
        self.daemon_federated
            .as_deref()
            .or(self.daemon_query.as_deref())
            .or(self.query.as_deref())
    }

    /// Whether `id` belongs to the primary KB specifically. Handles the thin-
    /// primary case (Phase D3: in-memory mirror skipped, daemon-hosted) by
    /// falling back to the query layer, but excludes ids also owned by a
    /// federated instance's in-memory mirror so a shared daemon-hosted query
    /// layer's federation-wide reach doesn't get misattributed to "primary".
    fn primary_contains(&self, id: &str) -> bool {
        if self.primary_thin() {
            self.query_layer().is_some_and(|q| q.contains(id))
                && !self.instances.values().any(|kb| kb.contains(id))
        } else {
            self.primary.contains(id)
        }
    }

    /// Whether a node id belongs to the given scope's participating KB(s).
    /// Mirrors `Editor::kb_federated_search_scoped`'s per-scope inclusion
    /// rules (primary participates for All/LocalOnly, a specific instance
    /// for Named, any non-primary federated instance for RemoteOnly, any
    /// matching `Project`-kind instance for Project — ADR-058 Phase C) but
    /// checks a single already-known id rather than performing a fresh
    /// search. Used to post-filter `kb_health`/`kb_agenda`, whose underlying
    /// queries (`agenda_query`, the per-instance health loop) aren't scope-
    /// aware themselves — unlike `kb_search`, which filters during the scan.
    /// See mae#372 (external-agent window-visibility gap found while
    /// preparing the DevPractices KB-health-check demo, which surfaced this
    /// as a real blocker: no way to run kb_health against one federated
    /// instance without scanning every other registered KB too).
    pub fn node_matches_scope(&self, id: &str, scope: &mae_kb::KbScope) -> bool {
        if matches!(scope, mae_kb::KbScope::All) {
            return true;
        }
        (scope.includes_local() && self.primary_contains(id))
            || self
                .registry
                .instances
                .iter()
                .filter(|inst| scope.includes_instance(inst))
                .any(|inst| {
                    self.instances
                        .get(&inst.uuid)
                        .is_some_and(|kb| kb.contains(id))
                })
    }

    /// Return the local-only query layer (bypasses daemon).
    pub fn local_query_layer(&self) -> Option<&dyn KbQueryLayer> {
        self.query.as_deref()
    }

    /// Set the daemon-backed LRU query layer.
    pub fn set_daemon_query_layer(&mut self, layer: Option<Arc<dyn KbQueryLayer>>) {
        self.daemon_query = layer;
        self.recompose_daemon_layer();
    }

    /// Inject the daemon control channel (binary-provided, `DaemonClient`-backed).
    pub fn set_daemon_control(&mut self, control: Option<Arc<dyn DaemonControl>>) {
        self.daemon_control = control;
    }

    /// Whether a daemon control channel is wired (P2P control ops are available).
    pub fn has_daemon_control(&self) -> bool {
        self.daemon_control.is_some()
    }

    /// A clone of the injected daemon control channel, if any. Lets other
    /// subsystems (e.g. the Scheme runtime's `SharedState`) drive the same backend
    /// off the editor thread.
    pub fn daemon_control(&self) -> Option<Arc<dyn DaemonControl>> {
        self.daemon_control.clone()
    }

    /// Mint a P2P join ticket ("magnet link") for `kb_id` over the daemon control
    /// channel. The **single backend** behind the `kb-share-p2p` command, the
    /// `(kb-share-p2p)` Scheme primitive, and the `kb_share_p2p` MCP tool — so
    /// the human and the AI peer drive the identical action (ADR-025 parity).
    pub fn share_p2p(&self, kb_id: &str) -> Result<String, String> {
        let control = self
            .daemon_control
            .as_deref()
            .ok_or_else(|| self.p2p_unavailable_message())?;
        // Establish the mesh share FIRST (default transport=p2p; default join policy =
        // the collection's Invite — joins go pending for owner approval), THEN mint a
        // ticket: a minted ticket is only joinable once the KB is actually shared
        // over the mesh (ADR-025 §"Driving surfaces").
        control.share_kb_p2p(kb_id, None, None)?;
        control.mint_p2p_ticket(kb_id)
    }

    /// Queue a P2P join from a `ticket` over the daemon control channel. The
    /// **single backend** behind the `kb-join-p2p` command, the `(kb-join-ticket)`
    /// Scheme primitive, and the `kb_join_p2p` MCP tool — human + AI peer drive the
    /// identical action (ADR-025 parity). The background dialer does the dial+pull.
    pub fn join_p2p(&self, ticket: &str) -> Result<String, String> {
        let control = self
            .daemon_control
            .as_deref()
            .ok_or_else(|| self.p2p_unavailable_message())?;
        control.join_p2p_ticket(ticket)
    }

    /// The actionable "P2P needs a daemon" message, sourced from the capability
    /// model (ADR-035) so every P2P surface gives identical, mode-aware advice
    /// instead of a bespoke string. `collab_connected` is not tracked on
    /// `KbContext` and is irrelevant to the P2P gate (which keys on the control
    /// channel); the Editor-level snapshot fills it in for sync-related features.
    fn p2p_unavailable_message(&self) -> String {
        let snapshot = crate::editor::DaemonStateSnapshot {
            mode: self.daemon_mode,
            control_wired: self.daemon_control.is_some(),
            read_layer_up: self.daemon_query.is_some(),
            collab_connected: false,
            hosting_primary: self.daemon_hosts_primary,
        };
        match crate::editor::DaemonFeature::P2pKbSharing.availability(&snapshot) {
            crate::editor::FeatureAvailability::Unavailable { reason, fix } => {
                format!("{reason} — {fix}")
            }
            _ => "P2P KB sharing is unavailable".to_string(),
        }
    }

    /// Whether a daemon query layer is active.
    pub fn has_daemon(&self) -> bool {
        self.daemon_query.is_some()
    }

    /// Whether the daemon is hosting the primary KB right now (Phase D). The
    /// runtime gate for routing primary edits to the daemon's CRDT + (later
    /// phases) skipping the local cozo. Written only by
    /// `Editor::refresh_daemon_host_state`.
    pub fn daemon_hosts_primary(&self) -> bool {
        self.daemon_hosts_primary
    }

    /// Set the runtime daemon-hosts-primary flag. Internal to
    /// `Editor::refresh_daemon_host_state` — do not toggle elsewhere.
    pub(crate) fn set_daemon_hosts_primary(&mut self, hosting: bool) {
        self.daemon_hosts_primary = hosting;
    }

    /// Whether the primary mirror was left un-preloaded at startup (Phase D3 thin
    /// startup). Gates lazy single-node hydration on edit.
    pub fn primary_thin(&self) -> bool {
        self.primary_thin
    }

    /// Mark the primary mirror as thin (preload skipped). Set at startup by the
    /// binary when the daemon-host probe succeeds.
    pub fn set_primary_thin(&mut self, thin: bool) {
        self.primary_thin = thin;
    }

    /// Build or rebuild the federated query layer from current stores.
    /// Call after store/instance_store changes (register, unregister, reimport).
    pub fn rebuild_query_layer(&mut self) {
        // Hubs first and unconditionally: they need no local store, so a thin
        // (daemon-hosted) primary must not leave them out.
        self.remote_hubs = self.build_remote_hub_layers();
        // Determine the primary query layer: prefer the user's primary CozoDB
        // store, falling back to the manual system store when there is none.
        let primary_arc = self
            .primary_cozo
            .as_ref()
            .or_else(|| self.system_stores.get(mae_kb::system_kb::MANUAL))
            .cloned();

        if let Some(ref cozo) = primary_arc {
            let primary_layer = Arc::new(mae_kb::CozoQueryLayer::new(cozo.clone()));
            let mut federated = mae_kb::FederatedQuery::new(primary_layer);
            federated.set_max_fanout_instances(self.federated_max_fanout_instances);

            // Every system store participates as a pseudo-instance **under its
            // own catalog name**, at the default (0) priority — none of them has
            // a `KbInstance` registry row to take a priority from.
            //
            // The name is the point, not incidental. Previously only the manual
            // got this treatment, and its nodes were ALSO inserted into
            // `kb.primary` at startup, so a `kb_search` hit from MAE's own
            // documentation came back with `instance: null` — indistinguishable
            // from one of the user's own notes. Labelling each system store lets
            // a caller (and an AI peer) tell "this is MAE's docs" from "this is
            // your note" without guessing from an id prefix.
            for (name, store) in &self.system_stores {
                // Skip the one already serving AS primary (the no-user-store
                // fallback above) — adding it twice would double every hit.
                if primary_arc.as_ref().is_some_and(|p| Arc::ptr_eq(p, store)) {
                    continue;
                }
                let layer = Arc::new(mae_kb::CozoQueryLayer::new(store.clone()));
                federated.add_instance(name.clone(), 0, layer);
            }

            for (name, inst_store) in &self.instance_stores {
                let layer = Arc::new(mae_kb::CozoQueryLayer::new(inst_store.clone()));
                // Priority (ADR-062 Phase B) comes from the registry entry when one
                // exists; an instance store with no matching registry row (shouldn't
                // normally happen, but not fatal) falls back to the default (0).
                let priority = self
                    .registry
                    .find(name)
                    .map(|inst| inst.priority)
                    .unwrap_or(0);
                federated.add_instance(name.clone(), priority, layer);
            }

            // ADR-062 Phase D: `RemoteHub` registry entries have no local store —
            // they are queried live, through `self.remote_hubs`.
            for (name, layer) in &self.remote_hubs {
                federated.add_instance(name.clone(), self.hub_priority(name), layer.clone());
            }

            self.query = Some(Arc::new(federated));
        }
        self.recompose_daemon_layer();
    }

    /// One off-thread layer per enabled `RemoteHub` registry row.
    ///
    /// @ai-caution: [runtime] Never hand the editor a bare `RemoteHubQueryLayer`:
    /// its blocking HTTP client must not be driven from inside the event loop's
    /// `block_on` (reqwest panics on it in debug builds and silently allows the
    /// misuse in release), and this function's result is used and replaced
    /// there on every rebuild. `OffThreadQueryLayer` builds, queries and drops it
    /// on its own thread (see that module's `@ai-caution`).
    #[cfg(feature = "remote-hub")]
    fn build_remote_hub_layers(&self) -> Vec<(String, Arc<dyn KbQueryLayer>)> {
        let timeout = std::time::Duration::from_millis(self.remote_hub_timeout_ms);
        self.registry
            .instances
            .iter()
            .filter(|i| i.enabled && i.kind == mae_kb::federation::KbInstanceKind::RemoteHub)
            .filter_map(|inst| {
                let config = inst.remote_hub.clone()?;
                let layer = mae_kb::OffThreadQueryLayer::spawn(&inst.name, move || {
                    mae_kb::remote_hub::RemoteHubQueryLayer::with_timeout(config, timeout)
                });
                match layer {
                    Ok(l) => Some((inst.name.clone(), Arc::new(l) as Arc<dyn KbQueryLayer>)),
                    Err(e) => {
                        tracing::warn!(hub = %inst.name, error = %e, "could not start the hub query thread");
                        None
                    }
                }
            })
            .collect()
    }

    #[cfg(not(feature = "remote-hub"))]
    fn build_remote_hub_layers(&self) -> Vec<(String, Arc<dyn KbQueryLayer>)> {
        Vec::new()
    }

    fn hub_priority(&self, name: &str) -> u32 {
        self.registry.find(name).map(|i| i.priority).unwrap_or(0)
    }

    /// With a daemon-hosted primary, `query_layer()` answers from the daemon's
    /// LRU layer, which knows nothing about remote hubs. Federate the two so a
    /// registered hub is reachable from every read, not only from search.
    /// Purely additive: with no hub registered nothing changes.
    fn recompose_daemon_layer(&mut self) {
        self.daemon_federated = match &self.daemon_query {
            Some(daemon) if !self.remote_hubs.is_empty() => {
                let mut f = mae_kb::FederatedQuery::new(daemon.clone());
                f.set_max_fanout_instances(self.federated_max_fanout_instances);
                for (name, layer) in &self.remote_hubs {
                    f.add_instance(name.clone(), self.hub_priority(name), layer.clone());
                }
                Some(Arc::new(f))
            }
            _ => None,
        };
    }

    /// The remote hubs' query layers, by instance name.
    pub fn remote_hubs(&self) -> &[(String, Arc<dyn KbQueryLayer>)] {
        &self.remote_hubs
    }

    /// Record which hubs answered the latest federated search incompletely.
    pub fn set_last_search_incomplete(&self, names: Vec<String>) {
        if let Ok(mut g) = self.last_search_incomplete.lock() {
            *g = names;
        }
    }

    /// Hubs whose answer to the latest federated search was incomplete (empty = complete).
    pub fn last_search_incomplete(&self) -> Vec<String> {
        self.last_search_incomplete
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Return all available CozoDB store handles (primary + instances).
    pub fn all_stores(&self) -> Vec<(&str, &dyn mae_kb::KbStore)> {
        let mut stores: Vec<(&str, &dyn mae_kb::KbStore)> = Vec::new();
        if let Some(ref s) = self.store {
            stores.push(("primary", s.as_ref()));
        }
        for (name, store) in &self.instance_stores {
            stores.push((name.as_str(), store.as_ref()));
        }
        stores
    }

    pub fn new(primary: mae_kb::KnowledgeBase) -> Self {
        Self {
            read_error: std::sync::Mutex::new(None),
            primary,
            store: None,
            primary_cozo: None,
            store_unavailable: false,
            pending_preload: None,
            pending_system_stores: None,
            store_watcher: None,
            last_local_store_write: None,
            system_stores: std::collections::BTreeMap::new(),
            data_dir: None,
            registry: mae_kb::federation::KbRegistry::default(),
            registry_watcher: None,
            last_local_registry_write: None,
            instances: HashMap::new(),
            instance_stores: HashMap::new(),
            watchers: HashMap::new(),
            watcher_attach_errors: HashMap::new(),
            last_drain: HashMap::new(),
            watch_backlog: HashMap::new(),
            pending_catch_up: std::collections::VecDeque::new(),
            catching_up: HashSet::new(),
            catch_up_rx: None,
            catch_up_tx: None,
            rescan_after_catch_up: HashSet::new(),
            startup_catch_up: true,
            check_on_change: true,
            review: Default::default(),
            watcher_stats: KbWatcherStats::default(),
            capture_state: None,
            ai_visited_ids: HashSet::new(),
            visit_log: HashMap::new(),
            visit_seq: 0,
            write_guard: HashSet::new(),
            query: None,
            daemon_query: None,
            daemon_federated: None,
            remote_hubs: Vec::new(),
            last_search_incomplete: std::sync::Mutex::new(Vec::new()),
            daemon_mode: DaemonMode::Off,
            daemon_enabled: false,
            daemon_default: false,
            daemon_hosts_primary: false,
            primary_thin: false,
            daemon_control: None,
            daemon_socket: default_daemon_socket(),
            daemon_cache_size: 200,
            daemon_restart_failures: 0,
            edit_surface: "auto".to_string(),
            watcher_enabled: true,
            watcher_debounce_ms: 500,
            max_drain_events: 100,
            max_node_bytes: 1_048_576,
            search_excerpt_length: 500,
            search_max_results: 20,
            auto_register: false,
            notes_dir: None,
            activity_tracking: true,
            activity: HashMap::new(),
            activity_dirty: false,
            activity_decay: 0.01,
            search_sort: "relevance".to_string(),
            search_scope: "all".to_string(),
            federated_max_fanout_instances: 128,
            remote_hub_timeout_ms: 1500,
            property_edges: mae_kb::PropertyEdgeReading::default(),
            dailies_dir: None,
            daily_chain_gap_max: 90,
            storage_engine: "sqlite".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stub control channel returning a fixed result — stands in for the
    /// binary's `DaemonClient`-backed impl so the single-backend dispatch is
    /// testable without a running daemon.
    struct StubControl(Result<String, String>);
    impl DaemonControl for StubControl {
        fn share_kb_p2p(
            &self,
            _kb_id: &str,
            _transport: Option<&str>,
            _policy: Option<&str>,
        ) -> Result<String, String> {
            self.0.clone()
        }
        fn mint_p2p_ticket(&self, _kb_id: &str) -> Result<String, String> {
            self.0.clone()
        }
        fn join_p2p_ticket(&self, _ticket: &str) -> Result<String, String> {
            self.0.clone()
        }
    }

    fn ctx() -> KbContext {
        KbContext::new(mae_kb::KnowledgeBase::new())
    }

    #[test]
    fn share_p2p_without_daemon_control_is_an_actionable_error() {
        let kb = ctx();
        assert!(!kb.has_daemon_control());
        let err = kb.share_p2p("concept:x").unwrap_err();
        assert!(
            err.contains("daemon"),
            "error should point the user at the daemon: {err}"
        );
    }

    #[test]
    fn share_p2p_delegates_to_the_injected_control() {
        let mut kb = ctx();
        kb.set_daemon_control(Some(Arc::new(StubControl(Ok(
            "mae://join/STUB".to_string()
        )))));
        assert!(kb.has_daemon_control());
        assert_eq!(kb.share_p2p("concept:x").unwrap(), "mae://join/STUB");

        // Backend errors propagate verbatim — every surface shows the same message.
        kb.set_daemon_control(Some(Arc::new(StubControl(Err(
            "P2P mesh not enabled".into()
        )))));
        assert_eq!(kb.share_p2p("k").unwrap_err(), "P2P mesh not enabled");
    }

    #[test]
    fn join_p2p_without_daemon_control_is_an_actionable_error() {
        let kb = ctx();
        let err = kb.join_p2p("mae://join/x").unwrap_err();
        assert!(
            err.contains("daemon"),
            "error should point the user at the daemon: {err}"
        );
    }

    #[test]
    fn join_p2p_delegates_to_the_injected_control() {
        let mut kb = ctx();
        kb.set_daemon_control(Some(Arc::new(StubControl(Ok("Join recorded".into())))));
        assert_eq!(kb.join_p2p("mae://join/x").unwrap(), "Join recorded");

        kb.set_daemon_control(Some(Arc::new(StubControl(Err(
            "malformed join ticket".into()
        )))));
        assert_eq!(kb.join_p2p("garbage").unwrap_err(), "malformed join ticket");
    }
}
