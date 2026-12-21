//! DaemonScheduler — tokio interval tasks for background KB maintenance.

use crate::config::DaemonConfig;
use crate::handler::{resolve_kb_store, DaemonState};
use mae_kb::CozoKbStore;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::time::{interval, Duration};

/// Background task scheduler for daemon maintenance operations.
pub struct DaemonScheduler {
    config: DaemonConfig,
    /// Shared daemon state for scheduler tasks to operate on.
    state: Arc<Mutex<SchedulerState>>,
    /// Shared daemon state (stores, query layer).
    daemon_state: Arc<Mutex<DaemonState>>,
    /// Live per-instance org-directory watchers (ADR-065 item 2), keyed by
    /// instance UUID. Lazily created as org-directory-backed instances are
    /// registered and torn down when they're unregistered — `run()` only
    /// borrows `&self`, hence the `Mutex` for interior mutability.
    watchers: Arc<Mutex<HashMap<String, mae_kb::watch::OrgDirWatcher>>>,
    /// Instances this process has fully reimported once. Their later changes
    /// are reimported with `IngestMode::Sync` (only changed files parsed,
    /// vanished files' nodes removed) instead of `Full` (every file re-derived
    /// and rewritten). The first stays `Full` so a daemon running newer ingest
    /// logic re-derives what older logic stored (#323).
    fully_ingested: Arc<Mutex<std::collections::HashSet<String>>>,
    /// When each instance was last reimported because its watcher lost events
    /// ([`mae_kb::watch::RESCAN_MIN_INTERVAL`]).
    rescanned: Arc<Mutex<HashMap<String, std::time::Instant>>>,
    /// Last-seen mtime of `kb-registry.toml`, so the reload is one `stat` in
    /// the common case rather than a TOML parse every tick.
    registry_mtime: Arc<Mutex<Option<std::time::SystemTime>>>,
    /// ADR-123 D11: the periodic checks, when any is configured.
    verify: Option<crate::verify_tick::VerifyRunner>,
}

/// Mutable state accessed by scheduler tasks.
#[derive(Default)]
pub struct SchedulerState {
    /// Number of watcher drain cycles completed.
    pub drain_cycles: u64,
    /// Number of maintenance cycles completed.
    pub maintenance_cycles: u64,
    /// Number of health checks completed.
    pub health_cycles: u64,
    /// Whether the scheduler is running.
    pub running: bool,
}

impl DaemonScheduler {
    /// Reload `kb-registry.toml` into `DaemonState` when its mtime has moved.
    ///
    /// The editor and the daemon are separate processes sharing one registry
    /// file; the editor is the only writer for ingest policy. Without this the
    /// daemon's view is frozen at startup — see the `@ai-caution` at the call
    /// site.
    async fn reload_registry_if_changed(&self) {
        let data_dir = self.config.effective_data_dir();
        let path = data_dir.join("kb-registry.toml");
        let Ok(mtime) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
            return;
        };
        {
            let last = self.registry_mtime.lock().await;
            if *last == Some(mtime) {
                return;
            }
        }
        let registry = mae_kb::federation::KbRegistry::load(&data_dir);
        {
            let mut ds = self.daemon_state.lock().await;
            ds.registry = registry;
        }
        *self.registry_mtime.lock().await = Some(mtime);
        tracing::info!("kb-registry.toml changed on disk — daemon view reloaded");
    }

    pub fn new(config: DaemonConfig, daemon_state: Arc<Mutex<DaemonState>>) -> Self {
        let verify = (!config.verify.check.is_empty()).then(|| {
            crate::verify_tick::VerifyRunner::new(config.verify.clone(), Arc::clone(&daemon_state))
        });
        Self {
            verify,
            config,
            state: Arc::new(Mutex::new(SchedulerState::default())),
            daemon_state,
            watchers: Arc::new(Mutex::new(HashMap::new())),
            fully_ingested: Arc::new(Mutex::new(std::collections::HashSet::new())),
            rescanned: Arc::new(Mutex::new(HashMap::new())),
            registry_mtime: Arc::new(Mutex::new(None)),
        }
    }

    /// Run all scheduled tasks. Cancels on shutdown signal.
    pub async fn run(&self, mut shutdown: tokio::sync::broadcast::Receiver<()>) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().await;
            s.running = true;
        }

        // 0 watches nothing, but the tick also re-reads the registry, which a
        // detach must still reach: it keeps the default pace for that.
        let watcher_interval = Duration::from_millis(match self.config.watcher_interval_ms {
            0 => DaemonConfig::default().watcher_interval_ms,
            ms => ms,
        });
        let maintenance_interval = Duration::from_secs(self.config.maintenance_interval_secs);
        let health_interval = Duration::from_secs(self.config.health_interval_secs);

        let mut watcher_tick = interval(watcher_interval);
        let mut maintenance_tick = interval(maintenance_interval);
        let mut health_tick = interval(health_interval);
        let mut verify_tick = interval(crate::verify_tick::POLL);

        loop {
            tokio::select! {
                _ = shutdown.recv() => {
                    tracing::info!("Scheduler shutting down");
                    break;
                }
                _ = watcher_tick.tick() => {
                    self.run_watcher_tick(&state).await;
                }
                _ = verify_tick.tick(), if self.verify.is_some() => {
                    if let Some(v) = &self.verify {
                        // Each run proceeds on its own task (ADR-123 D11).
                        let _started = v.tick().await;
                    }
                }
                _ = maintenance_tick.tick() => {
                    // Deterministic half only (ADR-065 item 2) — integrity check +
                    // stats. AI-driven enrichment is a separate, larger capability
                    // (ADR-061 Phase C) that claims the *other* half of this same
                    // tick; the two are coordinated by scope, not by a shared
                    // function, so neither implementation collides with the other.
                    self.run_maintenance_tick(&state).await;
                }
                _ = health_tick.tick() => {
                    let mut s = state.lock().await;
                    s.health_cycles += 1;
                    tracing::debug!(cycle = s.health_cycles, "Health check tick");
                    drop(s);

                    // Run hygiene scan if a store is available
                    let ds = self.daemon_state.lock().await;
                    if let Some(ref store) = ds.store {
                        let store = std::sync::Arc::clone(store);
                        drop(ds); // Release lock before blocking scan
                        // Off the async executor (ADR-054) — a synchronous CozoDB
                        // scan left inline here would starve every connection's
                        // I/O sharing this worker thread for the scan's duration.
                        let result = match tokio::task::spawn_blocking(move || {
                            crate::hygiene::run_hygiene_scan(&store)
                        })
                        .await
                        {
                            Ok(result) => result,
                            Err(e) => {
                                tracing::warn!(error = %e, "hygiene scan task panicked");
                                continue;
                            }
                        };
                        if result.suggestions_created > 0 {
                            tracing::info!(
                                created = result.suggestions_created,
                                scanned = result.nodes_scanned,
                                "Hygiene scan complete"
                            );
                        }
                        for err in &result.errors {
                            tracing::warn!(error = %err, "Hygiene scan error");
                        }
                    }
                }
            }
        }

        let mut s = state.lock().await;
        s.running = false;
    }

    /// Whether `uuid`'s watcher lost events and the directory is to be read
    /// again now. Not more than once per `RESCAN_MIN_INTERVAL`: until then
    /// the watcher keeps its mark. `reimporting`: a reimport runs this tick
    /// anyway and reads the whole directory, so it answers the mark at once.
    async fn rescan_due(
        &self,
        uuid: &str,
        watcher: &mae_kb::watch::OrgDirWatcher,
        reimporting: bool,
    ) -> bool {
        let mut rescanned = self.rescanned.lock().await;
        let waited = rescanned
            .get(uuid)
            .is_none_or(|at| at.elapsed() >= mae_kb::watch::RESCAN_MIN_INTERVAL);
        if !(waited || reimporting) || !watcher.take_rescan_needed() {
            return false;
        }
        rescanned.insert(uuid.to_string(), std::time::Instant::now());
        tracing::warn!(
            uuid,
            "watcher_tick: more file events than are kept; reading the whole directory"
        );
        true
    }

    /// ADR-065 item 2: drain pending org-file-watcher events for every
    /// registered, org-directory-backed KB instance and trigger a reimport
    /// for any that changed. A no-op today for the daemon's own primary
    /// `daemon-kb.cozo` store — it is populated via collaborative RPC writes
    /// (`kb/create`, `kb/update`), not an org directory, and carries no
    /// `org_dir` — and for `registry.instances` until something registers
    /// one with a real `org_dir` (federated-instance registration is not yet
    /// wired into daemon startup; tracked separately under ADR-060). This
    /// activates automatically the moment either happens, with no further
    /// changes needed here.
    async fn run_watcher_tick(&self, state: &Arc<Mutex<SchedulerState>>) {
        {
            let mut s = state.lock().await;
            s.drain_cycles += 1;
        }

        // Re-read `kb-registry.toml` when it has changed on disk.
        //
        // @ai-caution: [kb-truth] The daemon used to load the registry exactly
        // once, at startup. An editor-side `:kb-detach` writes the FILE, so a
        // running daemon never saw it and kept reimporting with the pre-detach
        // policy — `IngestMode::Full`, which deletes nodes whose source file is
        // gone. The detach was cosmetic for the life of the daemon process.
        // mtime-guarded so the common case is one `stat`, not a TOML parse.
        self.reload_registry_if_changed().await;

        // Off: no watcher is created, rather than one nothing would drain.
        if self.config.watcher_interval_ms == 0 {
            return;
        }

        // Snapshot (uuid, org_dir, store) triples without holding the
        // daemon_state lock across the blocking reimport below.
        let targets: Vec<(String, PathBuf, Arc<CozoKbStore>)> = {
            let ds = self.daemon_state.lock().await;
            ds.registry
                .instances
                .iter()
                .filter(|inst| is_watcher_ingest_target(inst))
                .filter_map(|inst| {
                    let store = resolve_kb_store(&ds, &inst.uuid)?;
                    Some((inst.uuid.clone(), inst.org_dir.clone(), store))
                })
                .collect()
        };

        let mut watchers = self.watchers.lock().await;
        // Drop watchers for instances unregistered since the last tick — the
        // registry can change live (kb_register/kb_unregister RPCs).
        let live_uuids: std::collections::HashSet<&str> =
            targets.iter().map(|(u, _, _)| u.as_str()).collect();
        watchers.retain(|uuid, _| live_uuids.contains(uuid.as_str()));
        let mut fully_ingested = self.fully_ingested.lock().await;
        fully_ingested.retain(|uuid| live_uuids.contains(uuid.as_str()));
        self.rescanned
            .lock()
            .await
            .retain(|uuid, _| live_uuids.contains(uuid.as_str()));

        for (uuid, org_dir, store) in &targets {
            if !watchers.contains_key(uuid) {
                match mae_kb::watch::OrgDirWatcher::new(org_dir) {
                    Ok(w) => {
                        watchers.insert(uuid.clone(), w);
                    }
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            uuid,
                            org_dir = %org_dir.display(),
                            "watcher_tick: failed to start watcher for instance"
                        );
                        continue;
                    }
                }
            }
            let Some(watcher) = watchers.get(uuid) else {
                continue;
            };
            let changes = watcher.drain();
            let rescan = self.rescan_due(uuid, watcher, !changes.is_empty()).await;
            if changes.is_empty() && !rescan {
                continue;
            }
            tracing::debug!(
                uuid,
                changed = changes.len(),
                "watcher_tick: reimporting instance after detected change"
            );
            let org_dir = org_dir.clone();
            let store = Arc::clone(store);
            let mode = reimport_mode(&fully_ingested, uuid);
            let was_full = matches!(mode, mae_kb::federation::IngestMode::Full);
            // Off the async executor (ADR-054) — a synchronous whole-directory
            // reimport left inline here would starve every connection's I/O
            // sharing this worker thread for the reimport's duration.
            //
            // Idempotent by construction: both modes re-derive nodes from
            // current file content and upsert by id (deleted files' nodes are
            // removed too), so a kill mid-reimport followed by a restart-and-retry
            // converges to the same end state — a restart begins with `Full`.
            let result = tokio::task::spawn_blocking(move || {
                mae_kb::federation::import_org_dir_to_store(&org_dir, &store, &mode)
            })
            .await;
            // Only a pass that did not happen. One that skipped an unreadable
            // file is done: a file caught mid-write makes its own event when
            // the write ends, and a file that stays broken would otherwise
            // have the whole directory read again every minute.
            if rescan && !matches!(result, Ok(Ok(_))) {
                watcher.mark_rescan_needed();
            }
            match result {
                Ok(Ok((_kb, report))) => {
                    if was_full {
                        fully_ingested.insert(uuid.clone());
                    }
                    // The watcher reports a deleted file by the ids it held, and
                    // knows them only from here: unseeded, a deletion arrived as
                    // no change at all and its nodes stayed until some unrelated
                    // edit triggered a reimport.
                    watcher.seed(report.path_to_ids.iter().cloned());
                    tracing::info!(
                        uuid,
                        full = was_full,
                        imported = report.nodes_imported,
                        updated = report.nodes_updated,
                        removed = report.nodes_removed,
                        errors = report.errors.len(),
                        "watcher_tick: reimport complete"
                    );
                }
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, uuid, "watcher_tick: reimport failed");
                }
                Err(e) => {
                    tracing::warn!(error = %e, uuid, "watcher_tick: reimport task panicked");
                }
            }
        }
    }

    /// ADR-065 item 2: deterministic maintenance pass (stats + integrity
    /// check — see `crate::maintenance::run_maintenance_scan`) against the
    /// primary store and every registered instance store. Read-only; safe to
    /// interrupt and re-run at any point (no partial-write state).
    /// ADR-116 D4: sign each KB's history head with the daemon's key, where
    /// it changed since the last one. A failure is logged and retried on the
    /// next tick; it never blocks the rest of maintenance.
    async fn sign_history_heads(&self) {
        let doc_store = { self.daemon_state.lock().await.doc_store.clone() };
        let Some(doc_store) = doc_store else {
            return;
        };
        match doc_store.history_sign_heads().await {
            Ok(0) => {}
            Ok(n) => tracing::info!(heads = n, "maintenance_tick: signed history heads"),
            Err(e) => tracing::warn!(error = %e, "maintenance_tick: history heads not signed"),
        }
    }

    async fn run_maintenance_tick(&self, state: &Arc<Mutex<SchedulerState>>) {
        {
            let mut s = state.lock().await;
            s.maintenance_cycles += 1;
            tracing::debug!(cycle = s.maintenance_cycles, "DB maintenance tick");
        }

        // ADR-060 Phase C: idle-tenant quota/connection-state sweep. Cheap
        // (a `dashmap::retain` scan, no store I/O), so it runs inline here
        // rather than off the async executor like the store scans below.
        {
            let tenants = { self.daemon_state.lock().await.tenants.clone() };
            let evicted = tenants.evict_idle();
            if !evicted.is_empty() {
                tracing::info!(tenants = ?evicted, "maintenance_tick: idle-evicted tenant quota state");
            }
        }

        self.sign_history_heads().await;

        let stores: Vec<(String, Arc<CozoKbStore>)> = {
            let ds = self.daemon_state.lock().await;
            let mut stores = Vec::new();
            if let Some(ref store) = ds.store {
                stores.push(("primary".to_string(), Arc::clone(store)));
            }
            for (name, store) in &ds.instance_stores {
                stores.push((name.clone(), Arc::clone(store)));
            }
            stores
        };

        for (name, store) in &stores {
            let name = name.clone();
            let store = Arc::clone(store);
            // Off the async executor (ADR-054) — same rationale as the
            // hygiene/watcher ticks above.
            let result = tokio::task::spawn_blocking(move || scan_and_checkpoint(&store)).await;
            match result {
                Ok(result) => {
                    if !result.integrity_failures.is_empty() {
                        tracing::warn!(
                            instance = %name,
                            failures = ?result.integrity_failures,
                            "maintenance_tick: integrity check found tampered/corrupted version(s)"
                        );
                    }
                    for err in &result.errors {
                        tracing::warn!(instance = %name, error = %err, "maintenance_tick: scan error");
                    }
                    if let Some(stats) = result.stats {
                        tracing::debug!(
                            instance = %name,
                            total_nodes = stats.total_nodes,
                            total_links = stats.total_links,
                            orphans = stats.orphan_ids.len(),
                            broken_links = stats.broken_links.len(),
                            "maintenance_tick: stats"
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, instance = %name, "maintenance_tick: scan task panicked");
                }
            }
        }

        // ADR-061 Phase C: the AI-driven enrichment half of this tick — a
        // separate pass, not folded into the loop above, so a disabled
        // (default) enrichment config costs nothing beyond this one flag
        // check and never touches the maintenance scan's own control flow.
        if self.config.enrichment.enabled {
            let backend = crate::enrichment::OllamaEmbedBackend::new(
                self.config.enrichment.base_url.clone(),
                self.config.enrichment.api_key.clone(),
            );
            // ADR-061 Phase D2: read the collab handles once per tick (not
            // per store) — `None` when collab is disabled or not yet up
            // (`main.rs` starts the scheduler before conditionally
            // constructing the collab `doc_store`), in which case every
            // store below falls back to `NoFence` (nothing to coordinate).
            let (doc_store, broadcaster, owner_fp) = {
                let ds = self.daemon_state.lock().await;
                (
                    ds.doc_store.clone(),
                    ds.broadcaster.clone(),
                    ds.owner.as_ref().map(|o| o.fingerprint()),
                )
            };
            for (name, store) in &stores {
                let (residency, collab_id) = {
                    let ds = self.daemon_state.lock().await;
                    if name == "primary" {
                        let collab_id = ds
                            .registry
                            .primary_shared
                            .then(|| ds.registry.primary_collab_id.clone())
                            .flatten();
                        (ds.registry.primary_ai_residency, collab_id)
                    } else {
                        let inst = ds.registry.instances.iter().find(|i| &i.uuid == name);
                        let residency = inst.map(|i| i.ai_residency).unwrap_or_default();
                        let collab_id = inst.filter(|i| i.shared).and_then(|i| i.collab_id.clone());
                        (residency, collab_id)
                    }
                };

                // ADR-061 Phase D2 / ADR-033: claim the enrichment lease before
                // sweeping a KB that IS collab-shared. An unshared KB (the
                // common case) has no coordination to do at all -- NoFence.
                let fence: Box<dyn mae_daemon::lease_fence::LeaseFence> = match (
                    &collab_id,
                    &doc_store,
                    &broadcaster,
                    &owner_fp,
                ) {
                    (Some(kb_id), Some(ds_arc), Some(bc), Some(holder_fp)) => {
                        match mae_daemon::collab_handler::kb_lease::claim_lease_for_scheduler(
                            ds_arc,
                            bc,
                            kb_id,
                            "enrichment",
                            holder_fp,
                            self.config.enrichment.lease_ttl_secs,
                        )
                        .await
                        {
                            Ok(lease) if lease.holder_fp == *holder_fp => {
                                Box::new(mae_daemon::collab_handler::kb_lease::DaemonLeaseFence {
                                    doc_store: Arc::clone(ds_arc),
                                    kb_id: kb_id.clone(),
                                    op_kind: "enrichment".to_string(),
                                    holder_fp: holder_fp.clone(),
                                    generation: lease.generation,
                                })
                            }
                            Ok(lease) => {
                                tracing::debug!(
                                    instance = %name,
                                    kb_id = %kb_id,
                                    holder = %lease.holder_fp,
                                    "maintenance_tick: enrichment lease held by a peer, skipping this tick"
                                );
                                continue;
                            }
                            Err(e) => {
                                tracing::warn!(
                                    instance = %name,
                                    kb_id = %kb_id,
                                    error = %e,
                                    "maintenance_tick: lease claim failed, skipping enrichment this tick"
                                );
                                continue;
                            }
                        }
                    }
                    _ => Box::new(mae_daemon::lease_fence::NoFence),
                };

                let result = crate::enrichment::run_enrichment_sweep(
                    Arc::clone(store),
                    residency,
                    &backend,
                    &self.config.enrichment,
                    fence.as_ref(),
                )
                .await;
                if result.residency_blocked {
                    tracing::debug!(
                        instance = %name,
                        provider = %self.config.enrichment.provider,
                        "maintenance_tick: enrichment skipped -- residency policy forbids this provider"
                    );
                } else if result.newly_embedded > 0 || !result.errors.is_empty() {
                    tracing::info!(
                        instance = %name,
                        scanned = result.nodes_scanned,
                        cache_hits = result.cache_hits,
                        newly_embedded = result.newly_embedded,
                        errors = result.errors.len(),
                        "maintenance_tick: enrichment sweep complete"
                    );
                }
                for err in &result.errors {
                    tracing::warn!(instance = %name, error = %err, "maintenance_tick: enrichment error");
                }
            }
        }
    }
}

/// Whether the 500 ms watcher tick may re-ingest this instance's org directory.
///
/// @ai-caution: [kb-truth] Named and extracted so it can be TESTED. This tick
/// runs every 500 ms with `IngestMode::Full` — the most destructive ingest mode,
/// which also deletes nodes whose source file is gone — and no editor option ever
/// reached it: `kb_watcher_enabled` gates the *editor's* watcher and has never
/// had a consumer in this file. So before the `allows_ingest` check, the daemon
/// could re-ingest text over a store the user had explicitly made authoritative,
/// on a timer, with nothing available to turn it off.
///
/// A dir-less instance (every joined collab KB) has no org directory to watch,
/// and a disabled one is not loaded at all.
/// One store's maintenance pass, then a WAL checkpoint. Stores checkpoint
/// themselves as they write; this folds in whatever a quiet store was left
/// holding (see `CozoKbStore::checkpoint`).
fn scan_and_checkpoint(store: &Arc<CozoKbStore>) -> crate::maintenance::MaintenanceResult {
    let scan = crate::maintenance::run_maintenance_scan(store);
    let _ = store.checkpoint();
    scan
}

/// The ingest mode for an instance's next watcher reimport.
///
/// @ai-caution: [storage] `Full` on every change rewrote every node of the KB
/// (unchanged ones too) for each edit in its directory: a 7,500-node KB wrote
/// ~105 MB per commit. The first reimport per instance in this process is
/// `Full` (#323: re-derive what older ingest logic stored); after that, `Sync`
/// parses only what changed and still removes vanished files' nodes.
fn reimport_mode(
    fully_ingested: &std::collections::HashSet<String>,
    uuid: &str,
) -> mae_kb::federation::IngestMode {
    mae_kb::federation::pass_mode(!fully_ingested.contains(uuid))
}

pub(crate) fn is_watcher_ingest_target(inst: &mae_kb::federation::KbInstance) -> bool {
    inst.enabled && !inst.org_dir.as_os_str().is_empty() && inst.allows_ingest()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config whose data dir is a fresh temp dir. The watcher tick reloads
    /// `kb-registry.toml` from the data dir, and the default resolves to the
    /// real XDG one: a test using it read the machine's actual KB registry,
    /// one step from reimporting a real KB.
    fn isolated_config() -> (DaemonConfig, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let config = DaemonConfig {
            data_dir: Some(dir.path().to_path_buf()),
            ..DaemonConfig::default()
        };
        (config, dir)
    }

    #[tokio::test]
    async fn scheduler_starts_and_stops() {
        let (config, _data) = isolated_config();
        let daemon_state = Arc::new(Mutex::new(DaemonState::new()));
        let scheduler = DaemonScheduler::new(config, daemon_state);
        let state = Arc::clone(&scheduler.state);

        let (shutdown_tx, shutdown_rx) = tokio::sync::broadcast::channel(1);

        let handle = tokio::spawn(async move {
            scheduler.run(shutdown_rx).await;
        });

        // Wait for it to tick at least once.
        assert!(
            mae_mcp::ready::wait_until(|| {
                let st = Arc::clone(&state);
                async move { st.lock().await.drain_cycles > 0 }
            })
            .await,
            "{}",
            mae_mcp::ready::timeout_message("the scheduler's first drain cycle")
        );
        assert!(state.lock().await.running);

        // Shutdown
        shutdown_tx.send(()).unwrap();
        handle.await.unwrap();

        let s = state.lock().await;
        assert!(!s.running);
    }

    /// #461: `main()` used to call `DaemonScheduler::new(DaemonConfig::load(),
    /// ...)` -- the hardcoded-default-path config -- instead of the already
    /// CLI-resolved `--config <path>` local, so a scheduler-relevant setting
    /// (like `watcher_interval_ms`, consumed directly by `run()` above) was
    /// silently ignored regardless of what the caller passed in. This proves
    /// the actual property that fix depends on: the scheduler ticks at the
    /// cadence of the `DaemonConfig` it's CONSTRUCTED with, not some other
    /// (e.g. default) config -- a fast custom interval must produce
    /// meaningfully more drain cycles, within a bounded window, than the
    /// stock 500ms default could ever produce.
    #[tokio::test]
    async fn scheduler_honors_the_config_it_is_constructed_with_not_a_default() {
        let (mut config, _data) = isolated_config();
        assert_ne!(config.watcher_interval_ms, 20, "test needs a real override");
        config.watcher_interval_ms = 20;
        let daemon_state = Arc::new(Mutex::new(DaemonState::new()));
        let scheduler = DaemonScheduler::new(config, daemon_state);
        let state = Arc::clone(&scheduler.state);

        let (shutdown_tx, shutdown_rx) = tokio::sync::broadcast::channel(1);
        let started = std::time::Instant::now();
        let handle = tokio::spawn(async move {
            scheduler.run(shutdown_rx).await;
        });

        // Wait for four drain cycles, then check how long they took. The
        // default interval ticks at 0, 500, 1000 and 1500 ms (`interval`'s
        // first tick is immediate), so it cannot reach four before 1500 ms;
        // the configured 20 ms one reaches them in about 60 ms. Waiting for
        // the count rather than sleeping a fixed 150 ms window keeps the
        // positive half from failing on a loaded machine, and the bound
        // keeps the negative half: four cycles that took 1500 ms or more
        // could have come from the default interval.
        const DEFAULT_FOURTH_TICK: Duration = Duration::from_millis(1500);
        assert_eq!(DaemonConfig::default().watcher_interval_ms, 500);
        assert!(
            mae_mcp::ready::wait_until(|| {
                let st = Arc::clone(&state);
                async move { st.lock().await.drain_cycles >= 4 }
            })
            .await,
            "{}",
            mae_mcp::ready::timeout_message("four drain cycles")
        );
        let took = started.elapsed();
        assert!(
            took < DEFAULT_FOURTH_TICK,
            "four drain cycles took {took:?}: no faster than the 500ms DEFAULT \
             interval could manage, so the scheduler may be running with a \
             DIFFERENT config than the one it was constructed with"
        );

        shutdown_tx.send(()).unwrap();
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn watcher_tick_reimport_converges_after_a_partial_then_full_pass() {
        // Adversarial per CLAUDE.md principle #14 + ADR-065 item 2's DoD ("kill
        // mid-tick, resume must not double-apply completed work and must not
        // silently drop pending work"). A `spawn_blocking` task can't be
        // faithfully interrupted mid-flight in a deterministic unit test (Tokio
        // runs it to completion on its OS thread regardless of `abort()`), so
        // this test instead proves the actual property that makes an
        // interruption safe: `import_org_dir_to_store(..., IngestMode::Full)`
        // re-derives every node from current directory content and upserts by
        // id rather than replaying an incremental diff. Simulate "the daemon
        // was killed after file A was imported but before file B" by reimporting
        // a directory containing only A first, then reimporting again once B has
        // been added — the second (full) pass must converge to both nodes
        // present, correct, and not duplicated.
        let tmp = tempfile::tempdir().unwrap();
        let org_dir = tmp.path().join("notes");
        std::fs::create_dir_all(&org_dir).unwrap();
        std::fs::write(
            org_dir.join("a.org"),
            ":PROPERTIES:\n:ID: test:a\n:END:\n#+title: Note A\n\nBody A.\n",
        )
        .unwrap();

        let store = CozoKbStore::open_mem().unwrap();

        // "Killed after A" — only a.org exists yet.
        let (_kb, report1) = mae_kb::federation::import_org_dir_to_store(
            &org_dir,
            &store,
            &mae_kb::federation::IngestMode::Full,
        )
        .unwrap();
        assert_eq!(report1.nodes_imported, 1);
        assert!(report1.errors.is_empty());

        // "Restart, next tick" — b.org has since appeared.
        std::fs::write(
            org_dir.join("b.org"),
            ":PROPERTIES:\n:ID: test:b\n:END:\n#+title: Note B\n\nBody B.\n",
        )
        .unwrap();
        let (_kb, report2) = mae_kb::federation::import_org_dir_to_store(
            &org_dir,
            &store,
            &mae_kb::federation::IngestMode::Full,
        )
        .unwrap();
        assert!(report2.errors.is_empty());

        // Converged correctly: both nodes present, A not duplicated (still
        // exactly one node under id "test:a", correct final content) despite
        // having been imported by two separate passes.
        use mae_kb::KbStore;
        let node_a = store.get_node("test:a").unwrap().unwrap();
        assert_eq!(node_a.title, "Note A");
        let node_b = store.get_node("test:b").unwrap().unwrap();
        assert_eq!(node_b.title, "Note B");
        let report = store.health_report().unwrap();
        assert_eq!(
            report.total_nodes, 2,
            "the partial-then-full reimport sequence must converge to exactly \
             2 nodes, not 1 (dropped) or 3+ (duplicated): {report:?}"
        );
    }

    #[tokio::test]
    async fn watcher_tick_is_a_correct_no_op_when_nothing_is_registered() {
        // The daemon's default, real-world deployment shape today: no
        // org-directory-backed instance registered at all (the primary
        // `daemon-kb.cozo` store is populated via collaborative RPC writes,
        // not org files). `run_watcher_tick` must handle this cleanly — no
        // panic, no spurious reimport attempt — not merely "eventually work
        // once instances exist".
        let (config, _data) = isolated_config();
        let daemon_state = Arc::new(Mutex::new(DaemonState::new()));
        let scheduler = DaemonScheduler::new(config, daemon_state);
        let state = Arc::clone(&scheduler.state);

        scheduler.run_watcher_tick(&state).await;

        let s = state.lock().await;
        assert_eq!(s.drain_cycles, 1);
    }

    // ADR-061 Phase C: enrichment is dispatched from `run_maintenance_tick`
    // ONLY when explicitly enabled (default: disabled), and consults the
    // per-instance residency policy from the SAME registry the query-time
    // `kb_access`/`check_kb_residency` gates already read — exercised here at
    // the tick level (not just `run_enrichment_sweep` in isolation), so a
    // wiring regression between the two is caught, not just a logic
    // regression in the sweep itself.

    #[tokio::test]
    async fn maintenance_tick_does_not_touch_the_cache_when_enrichment_is_disabled() {
        let mut config = DaemonConfig::default();
        assert!(
            !config.enrichment.enabled,
            "enrichment must default to disabled"
        );
        config.maintenance_interval_secs = 3600; // irrelevant here -- calling the tick directly

        let store = Arc::new(CozoKbStore::open_mem().unwrap());
        {
            use mae_kb::store::KbStore;
            use mae_kb::{Node, NodeKind};
            store
                .insert_node(&Node::new("n:1", "One", NodeKind::Note, "some body"))
                .unwrap();
        }
        let mut daemon_state = DaemonState::new();
        daemon_state.store = Some(Arc::clone(&store));
        let daemon_state = Arc::new(Mutex::new(daemon_state));

        let scheduler = DaemonScheduler::new(config, daemon_state);
        let state = Arc::clone(&scheduler.state);
        scheduler.run_maintenance_tick(&state).await;

        let content_hash = mae_kb::activity::body_hash("some body");
        assert_eq!(
            store
                .get_cached_embedding(&content_hash, "nomic-embed-text", 1)
                .unwrap(),
            None,
            "disabled enrichment must never populate the cache, even though a \
             maintenance tick ran"
        );
    }

    #[tokio::test]
    async fn maintenance_tick_skips_enrichment_for_a_local_models_only_primary_kb_against_a_hosted_provider(
    ) {
        let mut config = DaemonConfig::default();
        config.enrichment.enabled = true;
        config.enrichment.provider = "claude".to_string(); // a hosted, non-local provider
        config.enrichment.base_url = "http://unused.invalid".to_string();

        let store = Arc::new(CozoKbStore::open_mem().unwrap());
        {
            use mae_kb::store::KbStore;
            use mae_kb::{Node, NodeKind};
            store
                .insert_node(&Node::new(
                    "n:1",
                    "Sensitive",
                    NodeKind::Note,
                    "must never leave this machine",
                ))
                .unwrap();
        }
        let mut daemon_state = DaemonState::new();
        daemon_state.store = Some(Arc::clone(&store));
        daemon_state.registry.primary_ai_residency =
            mae_kb::federation::AiResidency::LocalModelsOnly;
        let daemon_state = Arc::new(Mutex::new(daemon_state));

        let scheduler = DaemonScheduler::new(config, daemon_state);
        let state = Arc::clone(&scheduler.state);
        // Must complete without ever attempting a real HTTP call to the
        // invalid base_url -- if the residency gate were bypassed, this tick
        // would hang/error trying to actually reach `unused.invalid`.
        scheduler.run_maintenance_tick(&state).await;

        let content_hash = mae_kb::activity::body_hash("must never leave this machine");
        assert_eq!(
            store
                .get_cached_embedding(&content_hash, "nomic-embed-text", 1)
                .unwrap(),
            None,
            "a LocalModelsOnly KB must never have its content embedded via a hosted provider"
        );
    }
}

#[cfg(test)]
mod ingest_policy_tests {
    use super::is_watcher_ingest_target;
    use mae_kb::federation::{AiResidency, IngestPolicy, KbInstance, KbInstanceKind};

    pub(super) fn instance(policy: IngestPolicy, org_dir: &str, enabled: bool) -> KbInstance {
        KbInstance {
            uuid: "u".into(),
            name: "kb".into(),
            org_dir: org_dir.into(),
            db_path: "/tmp/kb.db".into(),
            primary: false,
            enabled,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::default(),
            ingest_policy: policy,
            import_record: None,
            priority: 0,
            remote_hub: None,
        }
    }

    /// The gap this closes: the tick fires every 500 ms with `IngestMode::Full`
    /// — which also DELETES nodes whose source file is gone — and no editor
    /// option ever reached it. `kb_watcher_enabled` gates the editor's watcher
    /// and has no consumer in this file, so a user who detached a KB in the
    /// editor still had the daemon re-ingesting text over it on a timer, with
    /// nothing available to stop it.
    #[test]
    fn a_detached_instance_is_never_a_watcher_target() {
        assert!(
            !is_watcher_ingest_target(&instance(IngestPolicy::StoreIsTruth, "/tmp/org", true)),
            "the 500 ms tick must not re-ingest a detached instance"
        );
    }

    /// The complement, so the filter cannot be "return false" and still pass.
    #[test]
    fn an_attached_instance_with_an_org_dir_is_a_watcher_target() {
        assert!(is_watcher_ingest_target(&instance(
            IngestPolicy::FromOrgDir,
            "/tmp/org",
            true
        )));
    }

    /// The pre-existing exclusions must survive the new one — a dir-less
    /// instance (every joined collab KB) has nothing to watch, and a disabled
    /// instance is not loaded at all.
    #[test]
    fn dir_less_and_disabled_instances_remain_excluded() {
        assert!(
            !is_watcher_ingest_target(&instance(IngestPolicy::FromOrgDir, "", true)),
            "a dir-less instance has no org directory to watch"
        );
        assert!(
            !is_watcher_ingest_target(&instance(IngestPolicy::FromOrgDir, "/tmp/org", false)),
            "a disabled instance is not loaded"
        );
    }
}

/// The watcher tick against a real registered instance and real file events:
/// the first reimport is `Full`, later ones `Sync`, and a deleted file takes
/// its nodes with it (which needs the watcher seeded from the import).
#[cfg(test)]
mod watcher_reimport_tests {
    use super::*;
    use mae_kb::federation::{AiResidency, IngestPolicy, KbInstance, KbInstanceKind, KbRegistry};
    use mae_kb::KbStore as _;

    fn note(id: &str, body: &str) -> String {
        format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
    }

    /// Tick until `done` holds, or fail after a generous deadline: file events
    /// arrive asynchronously, so the property is "eventually", checked often.
    async fn tick_until(
        s: &DaemonScheduler,
        state: &Arc<Mutex<SchedulerState>>,
        what: &str,
        done: impl Fn() -> bool,
    ) {
        for _ in 0..200 {
            s.run_watcher_tick(state).await;
            if done() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("timed out waiting for: {what}");
    }

    #[tokio::test]
    async fn the_watcher_reimports_full_once_then_sync_and_a_deleted_file_takes_its_node() {
        let data = tempfile::tempdir().unwrap();
        let org = tempfile::tempdir().unwrap();
        std::fs::write(org.path().join("a.org"), note("n:a", "v1")).unwrap();
        std::fs::write(org.path().join("b.org"), note("n:b", "x")).unwrap();
        let registry = KbRegistry {
            instances: vec![KbInstance {
                uuid: "u".into(),
                name: "kb".into(),
                org_dir: org.path().to_path_buf(),
                db_path: data.path().join("kb.sqlite"),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: KbInstanceKind::default(),
                ingest_policy: IngestPolicy::FromOrgDir,
                import_record: None,
                priority: 0,
                remote_hub: None,
            }],
            ..Default::default()
        };
        registry.save(data.path()).unwrap();
        let store = Arc::new(CozoKbStore::open_mem().unwrap());
        let mut ds = DaemonState::new();
        ds.instance_stores.insert("u".into(), Arc::clone(&store));
        let config = DaemonConfig {
            data_dir: Some(data.path().to_path_buf()),
            ..DaemonConfig::default()
        };
        let s = DaemonScheduler::new(config, Arc::new(Mutex::new(ds)));
        let state = Arc::clone(&s.state);
        s.run_watcher_tick(&state).await; // loads the registry, starts the watcher

        std::fs::write(org.path().join("a.org"), note("n:a", "v2")).unwrap();
        let body = |id: &str| store.get_node(id).unwrap().map(|n| n.body);
        tick_until(&s, &state, "the edit to reach the store", || {
            body("n:a").is_some_and(|b| b.contains("v2"))
        })
        .await;
        assert!(
            body("n:b").is_some(),
            "the first (Full) pass ingests every file"
        );
        assert!(
            s.fully_ingested.lock().await.contains("u"),
            "later passes are Sync"
        );

        // A Sync pass leaves an unchanged file's node untouched; a Full one
        // rewrites it (its stored `created_at` is re-stamped, whole seconds).
        let stamp = |id: &str| {
            store
                .raw_query(&format!("?[c] := *nodes{{id: '{id}', created_at: c}}"))
                .unwrap()
                .1
        };
        let b_before = stamp("n:b");
        // Kept: `created_at` has whole-second granularity, so only a pass
        // that runs in a later second can show a rewrite; crossing that
        // boundary is what the test needs, and nothing else signals it.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        std::fs::write(org.path().join("a.org"), note("n:a", "v3")).unwrap();
        tick_until(&s, &state, "the second edit to reach the store", || {
            body("n:a").is_some_and(|b| b.contains("v3"))
        })
        .await;
        assert_eq!(
            stamp("n:b"),
            b_before,
            "the second pass rewrote an unchanged file"
        );

        std::fs::remove_file(org.path().join("b.org")).unwrap();
        tick_until(&s, &state, "the deleted file's node to go", || {
            body("n:b").is_none()
        })
        .await;
        assert!(body("n:a").is_some_and(|b| b.contains("v3")));
    }

    /// A scheduler over one attached KB at `org`, its registry saved under
    /// `data`, with `interval_ms` as the watcher interval.
    fn watching(
        data: &std::path::Path,
        org: &std::path::Path,
        interval_ms: u64,
    ) -> (DaemonScheduler, Arc<CozoKbStore>) {
        let inst = super::ingest_policy_tests::instance(
            IngestPolicy::FromOrgDir,
            org.to_str().unwrap(),
            true,
        );
        let store = Arc::new(CozoKbStore::open_mem().unwrap());
        let mut ds = DaemonState::new();
        ds.instance_stores
            .insert(inst.uuid.clone(), Arc::clone(&store));
        let registry = KbRegistry {
            instances: vec![inst],
            ..Default::default()
        };
        registry.save(data).unwrap();
        let config = DaemonConfig {
            data_dir: Some(data.to_path_buf()),
            watcher_interval_ms: interval_ms,
            ..DaemonConfig::default()
        };
        let s = DaemonScheduler::new(config, Arc::new(Mutex::new(ds)));
        (s, store)
    }

    /// Lost events are made up for by reading the directory again, with no
    /// file event to trigger it, and at most once per interval: a build in
    /// the directory must not keep the daemon reimporting. A mark that has to
    /// wait is kept, not dropped.
    #[tokio::test]
    async fn lost_events_reimport_the_directory_but_not_on_every_tick() {
        let data = tempfile::tempdir().unwrap();
        let org = tempfile::tempdir().unwrap();
        std::fs::write(org.path().join("a.org"), note("n:a", "v1")).unwrap();
        let (s, store) = watching(data.path(), org.path(), 500);
        let state = Arc::clone(&s.state);
        s.run_watcher_tick(&state).await;
        assert!(
            store.get_node("n:a").unwrap().is_none(),
            "a file from before the watcher makes no event"
        );

        let mark = || async {
            let w = s.watchers.lock().await;
            w.values().for_each(|w| w.mark_rescan_needed());
        };
        mark().await;
        s.run_watcher_tick(&state).await;
        assert!(store.get_node("n:a").unwrap().is_some());

        // Within the interval: no second reimport, which would take the mark.
        mark().await;
        s.run_watcher_tick(&state).await;
        let w = s.watchers.lock().await;
        assert!(w.values().all(|w| w.take_rescan_needed()), "mark kept");
    }

    /// `watcher_interval_ms = 0` is off: no watcher is created, since nothing
    /// would drain it, and the scheduler still runs (a zero interval used to
    /// panic it) and still sees the registry change.
    #[tokio::test]
    async fn a_zero_watcher_interval_watches_nothing_and_still_reads_the_registry() {
        let data = tempfile::tempdir().unwrap();
        let org = tempfile::tempdir().unwrap();
        let (s, _store) = watching(data.path(), org.path(), 0);
        let (watchers, ds) = (Arc::clone(&s.watchers), Arc::clone(&s.daemon_state));
        let state = Arc::clone(&s.state);
        let (tx, rx) = tokio::sync::broadcast::channel(1);
        let run = tokio::spawn(async move { s.run(rx).await });
        assert!(
            mae_mcp::ready::wait_until(|| {
                let st = Arc::clone(&state);
                async move { st.lock().await.drain_cycles >= 2 }
            })
            .await,
            "the scheduler is not ticking"
        );
        assert!(watchers.lock().await.is_empty());
        assert_eq!(ds.lock().await.registry.instances.len(), 1);
        tx.send(()).unwrap();
        run.await.unwrap();

        // The control: the same setup with an interval does watch.
        let (s, _store) = watching(data.path(), org.path(), 500);
        s.run_watcher_tick(&Arc::clone(&s.state)).await;
        assert_eq!(s.watchers.lock().await.len(), 1);
    }
}
