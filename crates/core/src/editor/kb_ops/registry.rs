//! KB instance registry: register/unregister/reimport, instance store
//! adoption, and instance-persistence plumbing.
//!
//! @ai-caution: [architecture-debt] Over the source-size ceiling and accepted in
//! `docs/AUDIT_BASELINE.json`. This file is the KB registry's whole lifecycle —
//! register, reimport, detach, store resolution, primary/system handling — and it
//! is a genuine split candidate along those seams, not a data table that is
//! correct to grow. Cross-referenced from ROADMAP.md's "Architecture Debt".
//! Do not add a new lifecycle verb here without splitting first.

use std::collections::HashSet;

use super::*;

/// Open a KB store at `path` honouring `engine`, auto-migrating an existing
/// sled store to sqlite once.
///
/// A free function rather than only an `Editor` method because system-KB
/// provisioning now runs on a background thread, which has no `&Editor` — and
/// the alternative, calling `CozoKbStore::open_with_engine` directly from
/// there, is exactly the mistake this helper exists to prevent: it gets sled
/// unconditionally (its hardcoded default) regardless of `kb_storage_engine`,
/// and then sticks on sled's single-writer exclusive lock. [`Editor::kb_open_instance_store`]
/// delegates here so both paths cannot drift (principle #8).
pub fn open_instance_store_with_engine(
    path: &Path,
    configured_engine: &str,
) -> Result<mae_kb::CozoKbStore, mae_kb::KbStoreError> {
    let mut engine = configured_engine.to_string();

    if engine == "sqlite" {
        if let Err(e) = mae_kb::migrate::migrate_sled_to_sqlite(path) {
            tracing::warn!(
                error = %e,
                path = %path.display(),
                "sled→sqlite migration failed; opening existing store"
            );
            if path.is_dir() {
                engine = "sled".to_string();
            }
        }
    }

    mae_kb::CozoKbStore::open_with_engine(path, &engine)
}

impl Editor {
    /// Above this loaded-node count, kb-find switches from eager all-load +
    /// client-filter to a bounded, query-driven ranked window (lazy at scale).
    /// Sits above the bundled manual (~870) so the default UX is unchanged.
    pub const KB_FIND_LAZY_THRESHOLD: usize = 2000;
    /// Size of the lazy ranked window fetched per query for large KBs.
    pub const KB_FIND_LAZY_LIMIT: usize = 200;

    /// Resolve the MAE data directory (~/.local/share/mae).
    /// Checks `data_dir_override` first (for test isolation).
    ///
    /// @ai-caution: [test-safety] This is the sole resolver for everything
    /// under `~/.local/share/mae` — the KB registry, the project list, collab
    /// collections and content keys. The `$XDG_DATA_HOME`/`$HOME` fallback is
    /// *ambient*, so a test that forgets `data_dir_override` silently reads and
    /// rewrites the contributor's real data: `cargo test -p mae-ai --lib` was
    /// observed overwriting `kb-registry.toml` (their registered KB list),
    /// `projects.toml`, and writing real `transcripts/`, while a full workspace
    /// run also wrote a `collab/content_keys/*.key`.
    ///
    /// The override existed and worked — it was just opt-in, and forgetting it
    /// failed *silently toward the real directory*. Under the effect sandbox
    /// the fallback is refused instead, so forgetting now fails toward `None`,
    /// which every caller already handles (`let Some(dir) = … else { return }`).
    /// See [`crate::effect_sandbox`].
    pub fn mae_data_dir(&self) -> Option<PathBuf> {
        if let Some(ref dir) = self.data_dir_override {
            return Some(dir.clone());
        }
        if crate::external_effects_blocked!() {
            return None;
        }
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            Some(PathBuf::from(xdg).join("mae"))
        } else if let Ok(home) = std::env::var("HOME") {
            Some(PathBuf::from(home).join(".local").join("share").join("mae"))
        } else {
            None
        }
    }

    /// Open a federated KB instance's durable store, honoring the configured
    /// `kb_storage_engine` (default sqlite) and auto-migrating an existing sled
    /// store once — the same multi-process-safe path the primary store takes
    /// (main.rs). Without this, callers using `CozoKbStore::open()` directly
    /// get sled unconditionally (its hardcoded default), permanently stuck on
    /// sled's single-writer exclusive lock regardless of `kb_storage_engine`.
    pub fn kb_open_instance_store(
        &self,
        path: &Path,
    ) -> Result<mae_kb::CozoKbStore, mae_kb::KbStoreError> {
        open_instance_store_with_engine(path, &self.kb.storage_engine)
    }

    /// Adopt a DETACHED instance: load its store, attach no org watcher.
    ///
    /// Returns empty reports — nothing was imported, which is the point. A
    /// detached instance has no org ingest and therefore no import to report on.
    fn kb_adopt_detached_instance(
        &mut self,
        uuid: &str,
        db_path: Option<&Path>,
    ) -> (ImportReport, ImportHealth) {
        let mut kb = mae_kb::KnowledgeBase::new();
        if let Some(db_path) = db_path {
            match self.kb_open_instance_store(db_path) {
                Ok(store) => {
                    match store.load_all() {
                        Ok(nodes) => {
                            for node in nodes {
                                kb.insert(node);
                            }
                        }
                        Err(e) => tracing::warn!(
                            uuid = %uuid, error = %e,
                            "detached instance: could not load its store"
                        ),
                    }
                    self.kb
                        .instance_stores
                        .insert(uuid.to_string(), std::sync::Arc::new(store));
                }
                Err(e) => tracing::warn!(
                    uuid = %uuid, error = %e,
                    "detached instance: could not open its store"
                ),
            }
        }
        let health = mae_kb::ImportHealth::from_kb(&kb);
        self.kb.instances.insert(uuid.to_string(), kb);
        self.kb.rebuild_query_layer();
        (ImportReport::default(), health)
    }

    /// Open the durable store for a registered org-dir KB instance, import
    /// its org files, insert it into `self.kb.instances`, and start a file
    /// watcher for live updates — the common "adopt this instance" tail
    /// shared by `kb_register()` (an instance this process just registered)
    /// and `drain_kb_registry_watch()` (an instance that appeared via
    /// another `mae` process's registration). Returns the import report and
    /// health so callers building a `KbImportResult` don't need to duplicate
    /// the try-CozoDB-then-fall-back-to-in-memory logic.
    pub(super) fn kb_adopt_instance(
        &mut self,
        uuid: &str,
        org_dir: &Path,
        db_path: Option<&Path>,
    ) -> (ImportReport, ImportHealth) {
        // KB cutover, Phase 1: a detached instance's store is the truth. Adopt it
        // by LOADING that store, never by importing its org dir — which
        // `IngestMode::Full` would reset to the stale archive, deleting every
        // store-only node.
        //
        // @ai-caution: [kb-truth] This is the path `:kb-register <name> <dir>` on
        // an already-registered dir takes: `KbRegistry::register` returns the
        // EXISTING uuid, so the policy survives while the content would not. It
        // is also the path `drain_kb_registry_watch` takes when another mae
        // process touches the registry.
        if self
            .kb
            .registry
            .find_by_uuid(uuid)
            .is_some_and(|i| !i.allows_ingest())
        {
            return self.kb_adopt_detached_instance(uuid, db_path);
        }

        let (kb, report, health) = if let Some(db_path) = db_path {
            match self.kb_open_instance_store(db_path) {
                Ok(store) => {
                    match mae_kb::federation::import_org_dir_to_store(
                        org_dir,
                        &store,
                        &mae_kb::federation::pass_mode(true),
                    ) {
                        Ok((kb, report)) => {
                            let health = mae_kb::ImportHealth::from_kb(&kb);
                            // Retain the CozoDB store handle for runtime queries.
                            self.kb
                                .instance_stores
                                .insert(uuid.to_string(), std::sync::Arc::new(store));
                            (kb, report, health)
                        }
                        Err(e) => {
                            // #265: a persistent-store ingestion failure must NOT swap silently
                            // to an unpersisted in-memory KB — the user would lose everything on
                            // restart with no warning. (Per-node parse errors no longer land here;
                            // `import_org_dir_to_store` now tolerates those and reports them in
                            // `report.errors`. Reaching this arm means a catastrophic store
                            // failure.) Surface it prominently, then fall back so the editor is
                            // still usable — but the user KNOWS this KB is in-memory only.
                            tracing::warn!(
                                error = %e,
                                "CozoDB ingestion failed, falling back to in-memory import"
                            );
                            self.message_log.push(
                                crate::messages::MessageLevel::Error,
                                "kb-import",
                                format!(
                                    "KB '{uuid}' could NOT be persisted ({e}) — loaded IN-MEMORY only; \
                                     changes will be LOST on restart. Fix the store and re-import."
                                ),
                            );
                            mae_kb::federation::import_org_dir(org_dir)
                        }
                    }
                }
                Err(_) => mae_kb::federation::import_org_dir(org_dir),
            }
        } else {
            mae_kb::federation::import_org_dir(org_dir)
        };

        // Store the instance
        self.kb.instances.insert(uuid.to_string(), kb);

        // Start file watcher for live updates (if enabled)
        if self.kb.watcher_enabled {
            match mae_kb::watch::OrgDirWatcher::new(org_dir) {
                Ok(watcher) => {
                    watcher.seed(self.kb_watcher_seed(uuid, &report.path_to_ids));
                    self.kb.watchers.insert(uuid.to_string(), watcher);
                    self.kb.watcher_attach_errors.remove(uuid);
                }
                Err(e) => {
                    let msg = e.to_string();
                    // Watcher is optional — registration still succeeds — but every
                    // attach failure is now surfaced, not just the inotify-limit
                    // case: `watcher_count: 0` alone is otherwise ambiguous between
                    // "no instance was ever registered" and "a watcher should exist
                    // but silently didn't attach." Tracked in watcher_attach_errors
                    // for kb_sync_status; also always logged/status'd.
                    tracing::warn!(uuid = %uuid, org_dir = %org_dir.display(), error = %msg, "KB watcher failed to attach");
                    self.kb
                        .watcher_attach_errors
                        .insert(uuid.to_string(), msg.clone());
                    if msg.contains("inotify")
                        || msg.contains("No space left")
                        || msg.contains("Too many open files")
                    {
                        // Deliberately does NOT tell the user to raise
                        // fs.inotify.max_user_instances/max_user_watches: MAE
                        // now spends ONE instance per process no matter how
                        // many KBs are registered (see mae_kb::watch's
                        // @ai-caution), so hitting the cap means something
                        // else on the machine is monopolising it — most often
                        // leftover mae processes from a crashed session.
                        // Raising the cap would hide that, and the cap exists
                        // precisely to stop one application starving the rest.
                        self.set_status(
                            "KB watcher failed: the system inotify limit is exhausted. \
                             Check for stray processes holding watches \
                             (`ls -l /proc/*/fd | grep inotify`), \
                             or set `kb_watcher_enabled=false` to run without live updates.",
                        );
                    } else {
                        self.set_status(format!(
                            "KB watcher failed to attach for this instance: {msg}"
                        ));
                    }
                }
            }
        }

        (report, health)
    }

    /// Register an external org directory as a federated KB instance.
    ///
    /// Recursively imports all `.org` files, computes health metrics,
    /// and reports results via the status bar.
    /// Create a **native** KB — a store with no org directory.
    ///
    /// `kb_register` requires an existing directory to import, and the only
    /// other way to get a KB was to join a peer's. So a new user could not
    /// start from a native KB at all, which is the whole point of the cutover.
    /// Reuses `kb_adopt_detached_instance` (opens the store, no org import)
    /// rather than a second adoption path.
    /// `base`, or the first free `base-N`, such that no registered KB already
    /// maps to the same store directory.
    ///
    /// A KB's store directory derives from its NAME, so two projects sharing a
    /// folder name used to share one SQLite store — hidden because the test
    /// compared only uuids. `register` now refuses a taken store name; a
    /// genuinely different project gets the next free name instead.
    fn kb_free_instance_name(&self, base: &str) -> String {
        let taken = |n: &str| {
            let slug = mae_kb::data_dir::slugify(n);
            self.kb
                .registry
                .instances
                .iter()
                .any(|i| mae_kb::data_dir::slugify(&i.name) == slug)
        };
        std::iter::once(base.to_string())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|n| !taken(n))
            .expect("an unbounded sequence has a free name")
    }

    pub fn kb_new(&mut self, name: &str) -> Result<String, String> {
        let data_dir = self
            .mae_data_dir()
            .ok_or("cannot determine the MAE data directory")?;
        let _ = std::fs::create_dir_all(&data_dir);

        // `KbDataDir` is not `Clone`, so borrow it for the closure instead —
        // `update` runs the closure synchronously, so a borrow is fine.
        let kb_data_dir = self.kb.data_dir.as_ref();
        let (registry, uuid) = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
            reg.register_native(name.to_string(), &data_dir, kb_data_dir)
        })
        .map_err(registry_error)?;
        let uuid = uuid?;
        self.kb_adopt_registry(registry);

        let db_path = self.kb.registry.find(&uuid).map(|i| i.db_path.clone());
        self.kb_adopt_detached_instance(&uuid, db_path.as_deref());
        self.kb.rebuild_query_layer();

        Ok(format!(
            "Created native KB '{name}' — its store is the source of truth and there is no \
             org directory. Add notes with :kb-create."
        ))
    }

    pub fn kb_register(&mut self, name: &str, org_dir: &Path) -> Option<KbImportResult> {
        if !org_dir.exists() {
            self.set_status(format!(
                "KB register error: path does not exist: {}",
                org_dir.display()
            ));
            return None;
        }
        if !org_dir.is_dir() {
            self.set_status(format!(
                "KB register error: not a directory: {}",
                org_dir.display()
            ));
            return None;
        }

        let Some(data_dir) = self.mae_data_dir() else {
            self.set_status("KB register error: cannot determine data directory");
            return None;
        };
        let _ = std::fs::create_dir_all(&data_dir);

        // Refuse a reserved system-KB name BEFORE `update()` so no registry
        // write happens at all — a rejected registration must not leave a
        // rewritten `kb-registry.toml` behind.
        if mae_kb::system_kb::is_reserved_name(name) {
            self.set_status(format!(
                "KB register error: '{name}' is a reserved MAE system KB name — \
                 use a different name"
            ));
            return None;
        }

        let updated = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
            reg.register(
                name.to_string(),
                org_dir.to_path_buf(),
                &data_dir,
                self.kb.data_dir.as_ref(),
            )
        });
        let (registry, uuid) = match updated {
            Ok(done) => done,
            Err(e) => {
                self.set_status(format!("KB register error: {}", registry_error(e)));
                return None;
            }
        };
        // The reserved-name check above already returned, so the only way this
        // errors is a future refusal added to `register` — surface it rather
        // than proceeding with an unusable uuid.
        let uuid = match uuid {
            Ok(uuid) => uuid,
            Err(e) => {
                self.set_status(format!("KB register error: {e}"));
                return None;
            }
        };
        self.kb_adopt_registry(registry);

        // Import org files, open the durable store, start a watcher — shared
        // with `drain_kb_registry_watch` (an instance appearing via another
        // process's registration goes through the exact same adoption path).
        // Ingest from the REGISTERED `org_dir`, which `register` canonicalized —
        // not the caller's spelling. `source_files` keys are the walked paths, so
        // ingesting a symlink/`..`/non-canonical temp spelling recorded keys no
        // later reader walks, and retirement refused every file as never imported.
        let (db_path, org_dir) = match self.kb.registry.find(&uuid) {
            Some(i) => (Some(i.db_path.clone()), i.org_dir.clone()),
            None => (None, org_dir.to_path_buf()),
        };
        let (report, health) = self.kb_adopt_instance(&uuid, &org_dir, db_path.as_deref());

        // Update last_import timestamp and persist. The KB is registered and
        // imported by now; a failed stamp is reported, not fatal.
        self.kb_stamp_last_import(&uuid);

        let watched = self.kb.watchers.contains_key(&uuid);
        let result = KbImportResult {
            name: name.to_string(),
            uuid,
            report,
            health,
            watched,
        };

        // Rebuild the query layer to include the new instance.
        self.kb.rebuild_query_layer();

        self.set_status(result.status_summary());
        Some(result)
    }

    /// Register a `Project`-kind KB instance scoped to `root` (or the current project root
    /// if `root` is `None`) — ADR-058 Phase B, the always-available explicit path
    /// (`:kb-init-project` / `kb_init_project` MCP tool) that `maybe_suggest_project_kb_provisioning`'s
    /// notification action also invokes. A thin wrapper around `kb_register`, reusing its
    /// full registration/import/adoption logic (principle #8) rather than reimplementing it —
    /// the only addition is deriving a deterministic, project-scoped `org_dir`
    /// (`<project_root>/.mae-kb`) and patching the newly-registered instance's `kind`/
    /// `project_root` fields (Phase A), which `kb_register` predates and doesn't set.
    ///
    /// Idempotent: if a `Project`-kind instance already covers `root`, returns it rather than
    /// erroring or creating a duplicate — this, combined with `org_dir` being deterministically
    /// derived from `root` (so two concurrent callers for the same root compute the identical
    /// path) and `kb_register`'s own org_dir-based dedup running inside `KbRegistry::update`'s
    /// file-lock-serialized critical section, is what makes a race between multiple sessions
    /// provisioning the same project converge to exactly one instance rather than duplicates.
    pub fn kb_init_project(&mut self, root: Option<PathBuf>) -> Result<KbImportResult, String> {
        let root = root
            .or_else(|| self.active_project_root().map(|p| p.to_path_buf()))
            .ok_or_else(|| {
                "No project root detected — pass an explicit path or open a file inside a project"
                    .to_string()
            })?;
        let canonical_root = root
            .canonicalize()
            .map_err(|e| format!("cannot resolve project root {}: {e}", root.display()))?;

        // Story B / R11: resolve the project's DURABLE identity, not its path.
        // A rename or a move leaves `project_root` stale; matching on the minted
        // key finds the existing KB anyway and repairs the path, instead of
        // provisioning a second KB for the same project — which is the VS Code
        // `workspaceStorage` failure, and which Microsoft classified as a backlog
        // feature request rather than a bug.
        let identity = mae_kb::project_identity::resolve(&canonical_root).ok();
        let key = identity.as_ref().map(|i| i.key());
        if let Some(existing) = self.kb_adopt_project(&canonical_root, key.as_deref()) {
            return Ok(existing);
        }

        let base_name = canonical_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project");
        let project_name = self.kb_free_instance_name(base_name);
        let org_dir = canonical_root.join(".mae-kb");
        std::fs::create_dir_all(&org_dir)
            .map_err(|e| format!("failed to create {}: {e}", org_dir.display()))?;

        let result = self.kb_register(&project_name, &org_dir).ok_or_else(|| {
            "kb_register failed — see status line for the specific error".to_string()
        })?;

        let Some(data_dir) = self.mae_data_dir() else {
            return Err("cannot determine data directory".to_string());
        };
        let uuid = result.uuid.clone();
        // The KB is already registered; if marking it as THIS project's KB
        // cannot be saved, say so rather than report a project KB that a
        // restart will not find.
        let (registry, _) = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
            if let Some(inst) = reg.instances.iter_mut().find(|i| i.uuid == uuid) {
                inst.kind = mae_kb::federation::KbInstanceKind::Project;
                inst.project_root = Some(canonical_root.clone());
                inst.project_key = key.clone();
            }
        })
        .map_err(|e| {
            format!(
                "registered KB '{}' but could not mark it as this project's KB: {}",
                result.name,
                registry_error(e)
            )
        })?;
        self.kb_adopt_registry(registry);

        Ok(result)
    }

    /// Record a decline of project-KB provisioning for `root` (or the current project root)
    /// — ADR-058 Phase E. Persisted via the same concurrent-safe `KbRegistry::update` every
    /// other registry mutation uses, so it survives a restart and a decline recorded by one
    /// session is visible to another.
    pub fn kb_decline_project_provisioning(&mut self, root: Option<PathBuf>) -> Result<(), String> {
        let root = root
            .or_else(|| self.active_project_root().map(|p| p.to_path_buf()))
            .ok_or_else(|| "No project root detected".to_string())?;
        let canonical_root = root
            .canonicalize()
            .map_err(|e| format!("cannot resolve project root {}: {e}", root.display()))?;
        let Some(data_dir) = self.mae_data_dir() else {
            return Err("cannot determine data directory".to_string());
        };
        let (registry, _) = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
            reg.decline_project(canonical_root.clone());
        })
        .map_err(registry_error)?;
        self.kb_adopt_registry(registry);
        Ok(())
    }

    /// The opt-in-by-default provisioning trigger (ADR-058 Phase B). Call from a KB-touching
    /// entry point (wired into `kb_exec::dispatch`, the AI/MCP tool-dispatch chokepoint) to
    /// check whether the current project should be offered its own KB instance, and raise a
    /// deduped, non-blocking notification if so. Cheap no-op in the common case (no
    /// detectable project root, already provisioned, or already declined) — every check here
    /// is an in-memory comparison against already-loaded state, no filesystem/network I/O
    /// beyond the one `canonicalize()` call.
    ///
    /// Never silently auto-creates by default — the notification's "Register" action still
    /// requires an explicit user/agent act — **unless** `kb_auto_register` is explicitly set
    /// (wiring up that previously-dead option, per CLAUDE.md principle #15: a registered,
    /// gettable/settable option with no consumer is drift, not a feature). Even then, a
    /// failure is logged, not surfaced as a nagging notification on every subsequent call.
    pub fn maybe_suggest_project_kb_provisioning(&mut self) {
        let Some(root) = self.active_project_root().map(|p| p.to_path_buf()) else {
            return;
        };
        let Ok(canonical_root) = root.canonicalize() else {
            return;
        };
        if self
            .kb
            .registry
            .instances
            .iter()
            .any(|i| i.matches_project_root(&canonical_root))
        {
            return;
        }
        if self.kb.registry.has_declined_project(&canonical_root) {
            return;
        }

        if self.kb.auto_register {
            if let Err(e) = self.kb_init_project(Some(canonical_root)) {
                tracing::warn!(error = %e, "kb_auto_register: failed to auto-provision project KB");
            }
            return;
        }

        let key = format!("kb-init-project:{}", canonical_root.display());
        self.notify(
            crate::notifications::Notification::action_required(
                "kb",
                "Register a KB for this project?",
            )
            .key(key)
            .body(format!(
                "No knowledge base is registered for {}. MAE can maintain one automatically, \
                 kept separate from your other KBs.",
                canonical_root.display()
            ))
            .action(
                "Register project KB",
                crate::notifications::NotifCommand::Command("kb-init-project".to_string()),
            )
            .action(
                "Don't ask again",
                crate::notifications::NotifCommand::Command(
                    "kb-decline-project-provisioning".to_string(),
                ),
            ),
        );
    }

    /// Unregister a KB instance by name or UUID.
    /// Whether `name_or_uuid` resolves to one of MAE's own system KBs
    /// (`mae_kb::system_kb`), which the user manages neither the lifecycle nor
    /// the content of.
    ///
    /// Checks the resolved instance's *name* rather than the argument, so
    /// passing a uuid does not walk past the guard.
    ///
    /// Shared by the lifecycle operations rather than repeated at each, so a
    /// fourth one cannot be added without the check — the same reason node
    /// provenance is stamped at one write boundary in `kb_build::insert_nodes`.
    pub(crate) fn kb_is_system(&self, name_or_uuid: &str) -> Option<String> {
        let name = self
            .kb
            .registry
            .find(name_or_uuid)
            .map(|i| i.name.clone())
            .unwrap_or_else(|| name_or_uuid.to_string());
        mae_kb::system_kb::is_reserved_name(&name).then_some(name)
    }

    pub fn kb_unregister(&mut self, name_or_uuid: &str) {
        // Unregistering a system KB is a no-op that looks like an action: the
        // startup engine re-adds it on the next launch (registration is
        // additive and idempotent), so the user gets a success message and an
        // unchanged editor one restart later.
        if let Some(name) = self.kb_is_system(name_or_uuid) {
            self.set_status(format!(
                "'{name}' is a MAE system KB — it cannot be unregistered (it is \
                 re-provisioned at startup)"
            ));
            return;
        }
        let found = self.kb.registry.find(name_or_uuid).map(|i| i.uuid.clone());
        match found {
            Some(uuid) => {
                // Persist first: dropping the instance in memory and then failing
                // to save left a KB gone from this editor but still registered.
                if let Some(data_dir) = self.mae_data_dir() {
                    match mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
                        reg.unregister(name_or_uuid)
                    }) {
                        Ok((registry, ())) => self.kb_adopt_registry(registry),
                        Err(e) => {
                            self.set_status(format!(
                                "KB unregister '{name_or_uuid}' failed: {}",
                                registry_error(e)
                            ));
                            return;
                        }
                    }
                } else {
                    self.kb.registry.unregister(name_or_uuid);
                }
                self.kb.instances.remove(&uuid);
                self.kb.instance_stores.remove(&uuid);
                self.kb.watchers.remove(&uuid);
                // Rebuild query layer without the removed instance.
                self.kb.rebuild_query_layer();
                self.set_status(format!("KB instance '{}' unregistered", name_or_uuid));
            }
            None => {
                self.set_status(format!(
                    "KB unregister: no instance found matching '{}'",
                    name_or_uuid
                ));
            }
        }
    }

    /// Set a KB's AI-residency policy (ADR-048): `"primary"` for the primary/local KB, or
    /// an instance name/UUID. A `LocalModelsOnly` KB may only be read/written by a
    /// locally-classified AI provider (see `ai_event_handler.rs`'s residency gate) — this
    /// is a plain, freely-toggleable local registry field, not the anti-downgrade signed
    /// op-log `kb_set_encryption`/`kb_set_policy` use for *shared*-KB peer trust (that
    /// mechanism doesn't apply here: this is one local user's own KB, not a multi-peer
    /// trust problem).
    pub fn kb_set_ai_residency(
        &mut self,
        name_or_uuid: &str,
        policy: mae_kb::federation::AiResidency,
    ) -> Result<String, String> {
        let is_primary = name_or_uuid.eq_ignore_ascii_case("primary");
        let label = if is_primary {
            "primary".to_string()
        } else {
            name_or_uuid.to_string()
        };
        let changed = if let Some(data_dir) = self.mae_data_dir() {
            let (registry, changed) = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
                reg.set_ai_residency(name_or_uuid, policy)
            })
            .map_err(|e| format!("KB set-ai-residency: {}", registry_error(e)))?;
            self.kb_adopt_registry(registry);
            changed
        } else {
            self.kb.registry.set_ai_residency(name_or_uuid, policy)
        };
        if !changed {
            return Err(format!(
                "KB set-ai-residency: no instance found matching '{}'",
                label
            ));
        }
        let policy_str = match policy {
            mae_kb::federation::AiResidency::Open => "open",
            mae_kb::federation::AiResidency::LocalModelsOnly => "local_models_only",
        };
        Ok(format!("KB '{}' AI residency set to {}", label, policy_str))
    }

    /// Re-import an existing KB instance (refresh after org file edits).
    ///
    /// When `mode` is `None`, defaults to `IngestMode::Full`.
    pub fn kb_reimport(
        &mut self,
        name_or_uuid: &str,
        mode: Option<mae_kb::IngestMode>,
    ) -> Option<KbImportResult> {
        // Reimporting a system KB actively corrupts it. A bundled corpus is
        // registered dir-less (`org_dir` is empty), so the import walks nothing
        // and the empty result is written straight back over the in-memory KB —
        // emptying this session's guidance. The durable store survives only by
        // luck: `kb_build` never calls `record_source_file`, so `IngestMode::Full`'s
        // deletion sweep finds no recorded sources and removes nothing. Had the
        // builder recorded them, a reimport would have deleted every node.
        if let Some(name) = self.kb_is_system(name_or_uuid) {
            self.set_status(format!(
                "'{name}' is a MAE system KB — its content comes from MAE, not from an \
                 org directory, so there is nothing to reimport"
            ));
            return None;
        }
        let inst = self.kb.registry.find(name_or_uuid).cloned();
        match inst {
            Some(instance) => {
                if let Some(refusal) = kb_reimport_refusal(&instance) {
                    self.set_status(refusal);
                    return None;
                }
                // A reimport rewrites the instance's nodes from MAE's ingest.
                if let Err(refusal) =
                    self.kb_refuse_foreign_body_format(&Some(instance.uuid.clone()))
                {
                    self.set_status(refusal);
                    return None;
                }
                let mode = mode.unwrap_or_default();

                if self.kb_refuse_stale_plan(&instance) {
                    return None;
                }

                // Reuse the already-open store handle if this instance's store
                // was opened at startup (or a prior register/reimport) — sled is
                // single-writer with an exclusive dir lock, so opening a second
                // handle to the same store from within this same process fails
                // and silently falls back to a non-persistent in-memory import.
                let existing_store = self.kb.instance_stores.get(&instance.uuid).cloned();
                let (kb, report, health, store_for_layer) = match existing_store.or_else(|| {
                    self.kb_open_instance_store(&instance.db_path)
                        .ok()
                        .map(std::sync::Arc::new)
                }) {
                    Some(store) => {
                        match mae_kb::federation::import_org_dir_to_store(
                            &instance.org_dir,
                            &store,
                            &mode,
                        ) {
                            Ok((kb, report)) => {
                                let health = mae_kb::ImportHealth::from_kb(&kb);
                                (kb, report, health, Some(store))
                            }
                            Err(e) => {
                                tracing::warn!(
                                    error = %e,
                                    "CozoDB ingestion failed, falling back to in-memory import"
                                );
                                let (kb, report, health) =
                                    mae_kb::federation::import_org_dir(&instance.org_dir);
                                (kb, report, health, None)
                            }
                        }
                    }
                    None => {
                        // No CozoDB store for this instance — use in-memory import.
                        let (kb, report, health) =
                            mae_kb::federation::import_org_dir(&instance.org_dir);
                        (kb, report, health, None)
                    }
                };

                self.kb.instances.insert(instance.uuid.clone(), kb);
                if let Some(store) = store_for_layer {
                    self.kb.instance_stores.insert(instance.uuid.clone(), store);
                }

                self.kb_write_loss_report(&instance, &report);

                self.kb_stamp_last_import(&instance.uuid);

                // Rebuild the query layer so kb-find and other query-layer
                // consumers see the reimported nodes immediately (matches
                // kb_register/kb_unregister — previously missing here, so
                // reimports were invisible to kb-find whenever a query layer
                // was active).
                self.kb.rebuild_query_layer();

                let result = KbImportResult {
                    name: instance.name.clone(),
                    uuid: instance.uuid.clone(),
                    report,
                    health,
                    watched: self.kb.watchers.contains_key(&instance.uuid),
                };

                let msg = format!(
                    "Reimported '{}': {}",
                    instance.name,
                    result.status_summary()
                );
                self.set_status(&msg);
                Some(result)
            }
            None => {
                self.set_status(format!(
                    "KB reimport: no instance found matching '{}'",
                    name_or_uuid
                ));
                None
            }
        }
    }

    /// Record that this instance was just imported, and persist the registry.
    ///
    /// Extracted from `kb_reimport` to keep that function off the structural
    /// gate's function-length ceiling — the gate is per-function so the remedy
    /// is local (CLAUDE.md, 2026-08-25 amendment).
    pub(super) fn kb_stamp_last_import(&mut self, uuid: &str) {
        self.kb.missed_changes.remove(uuid);
        let Some(data_dir) = self.mae_data_dir() else {
            return;
        };
        match mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
            if let Some(reg_inst) = reg.instances.iter_mut().find(|i| i.uuid == uuid) {
                reg_inst.last_import = Some(chrono_now());
            }
        }) {
            Ok((registry, ())) => self.kb_adopt_registry(registry),
            // Bookkeeping only: the import itself happened. Logged where the user
            // can see it, and the in-memory registry is left as it was.
            Err(e) => self.message_log.push(
                crate::messages::MessageLevel::Warn,
                "kb-import",
                format!("could not record the import time: {}", registry_error(e)),
            ),
        }
    }

    /// Persist a node to the backing store (if present). Best-effort — logs errors.
    pub(super) fn kb_persist_node(&self, node: &mae_kb::Node) {
        // Phase D3b: when the daemon hosts the primary, the daemon's CRDT is the
        // source of truth — retire the per-edit local write-through. Edits already
        // reach the daemon (pending queue); the local cozo is refreshed in batch via
        // snapshot-back on disconnect/shutdown and remains the daemon-less fallback.
        if self.kb.daemon_hosts_primary() {
            return;
        }
        if let Some(ref store) = self.kb.store {
            if let Err(e) = store.update_node(node) {
                tracing::warn!(node_id = %node.id, error = %e, "KB store write-through failed");
            }
        }
    }

    /// Write freshly-ingested nodes through to the durable primary store.
    ///
    /// `KnowledgeBase::ingest_org_dir` only populates the in-memory mirror. On a
    /// daemon-less primary nothing else flushes that mirror to disk (the shutdown
    /// snapshot is gated on `daemon_hosts_primary`), so without this a
    /// `:kb-ingest <dir>` import silently vanishes on the next launch — `load_all`
    /// reads the durable store, which never saw the nodes. Persist the exact set
    /// the ingest reported (looked up from the mirror, which now holds them).
    ///
    /// No-op when the daemon hosts the primary: there the daemon's CRDT is the
    /// source of truth and the local store is refreshed via snapshot-back instead
    /// (mirrors the `kb_persist_node` write-through guard).
    pub fn kb_persist_ingested(&self, ids: &[String]) -> usize {
        if self.kb.daemon_hosts_primary() {
            return 0;
        }
        let Some(ref store) = self.kb.store else {
            return 0;
        };
        let mut n = 0usize;
        for id in ids {
            if let Some(node) = self.kb.primary.get(id) {
                if store.update_node(node).is_ok() {
                    n += 1;
                }
            }
        }
        n
    }

    /// Write freshly-ingested federated-instance nodes through to their durable
    /// instance store. The counterpart of [`Editor::kb_persist_ingested`] for a
    /// registered instance: `ingest_org_file` (file watcher / reimport) only fills
    /// the in-memory instance mirror, so without this the watcher/reimport edits are
    /// lost on restart — the same class of bug as the `:kb-ingest` durability gap.
    /// Returns the count persisted; counts failures into `watcher_stats`.
    /// What every path-driven ingest (editor save, watcher) must do after
    /// parsing a file: persist its nodes AND record the file as their source, as
    /// a full import does. One call, so a new ingest path cannot do half (#832).
    ///
    /// Returns the ids the file's last record listed that it no longer
    /// declares, for [`Self::kb_retract_unless_declared`]; deletes none.
    pub(super) fn kb_persist_file_ingest(
        &mut self,
        uuid: &str,
        path: &std::path::Path,
        ids: &[String],
    ) -> Vec<String> {
        self.kb_persist_instance_ids(uuid, ids);
        self.kb_record_source_file(uuid, path, ids)
    }

    /// Track `path` as the source of `ids` in `uuid`'s durable store, as a full
    /// import does; returns what the record dropped.
    fn kb_record_source_file(
        &self,
        uuid: &str,
        path: &std::path::Path,
        ids: &[String],
    ) -> Vec<String> {
        let Some(store) = self.kb.instance_stores.get(uuid) else {
            return Vec::new();
        };
        mae_kb::federation::record_ingested_file(store, path, ids).unwrap_or_else(|e| {
            tracing::warn!(path = %path.display(), error = %e, "could not record the source file");
            Vec::new()
        })
    }

    /// Retract `ids`, which a file stopped declaring or which a removed file
    /// declared, from instance `uuid`'s mirror and store, except those a file
    /// under the KB's directory still declares: those files are ingested
    /// again, so the node takes their text. Retracts nothing when a listed
    /// file cannot be read or the KB has no directory.
    ///
    /// @ai-caution: [kb-ingest] The one way the editor deletes a node because
    /// of a file. A watcher event or a save names one file; a copy, a split or
    /// a duplicate elsewhere may declare the same id, and deleting it there
    /// lost nodes whose files were still on disk (#1277).
    pub(super) fn kb_retract_unless_declared(&mut self, uuid: &str, ids: Vec<String>) {
        let candidates: std::collections::HashSet<String> = ids.into_iter().collect();
        if candidates.is_empty() {
            return;
        }
        // Cheap first: an id a record on a file still on disk lists is kept
        // without reading the KB. Keeping is the safe direction: a stale
        // record costs a ghost node until that file's own event or the next
        // pass, never a lost one.
        let (mut kept, mut reingest) = self.kb_kept_by_live_records(uuid, &candidates);
        let rest: std::collections::HashSet<String> =
            candidates.difference(&kept).cloned().collect();
        if !rest.is_empty() {
            // Reads every listed file: only for ids no live record lists.
            let org_dir = self
                .kb
                .registry
                .instances
                .iter()
                .find(|i| i.uuid == uuid)
                .map(|i| i.org_dir.clone())
                .filter(|d| !d.as_os_str().is_empty());
            let Some(declaring) = org_dir
                .as_deref()
                .and_then(|d| mae_kb::federation::still_declared(d, &rest))
            else {
                tracing::warn!(uuid = %uuid, ids = rest.len(),
                    "kept dropped KB ids: the KB's directory is unknown or a file in it could not be read");
                return;
            };
            for (path, found) in declaring {
                kept.extend(found);
                reingest.insert(path);
            }
        }
        for path in reingest {
            let Some(Ok(ids)) = self
                .kb
                .instances
                .get_mut(uuid)
                .map(|kb| kb.try_ingest_org_file(&path))
            else {
                continue;
            };
            // Its own drops are none: it still declares what it declared.
            self.kb_persist_file_ingest(uuid, &path, &ids);
            if let Some(w) = self.kb.watchers.get(uuid) {
                w.record_ids(path, ids);
            }
        }
        let gone: Vec<String> = candidates
            .into_iter()
            .filter(|id| !kept.contains(id))
            .collect();
        if let Some(kb) = self.kb.instances.get_mut(uuid) {
            for id in &gone {
                kb.remove(id);
            }
        }
        if let Some(store) = self.kb.instance_stores.get(uuid) {
            if let Err(e) = store.retract_ids(&gone) {
                tracing::warn!(uuid = %uuid, error = %e, "KB instance store retraction failed");
            }
        }
    }

    /// The `candidates` a record on a file still on disk lists, and for those
    /// whose node's text came from another file, one of those live files to
    /// ingest again so the node takes its text.
    fn kb_kept_by_live_records(
        &self,
        uuid: &str,
        candidates: &std::collections::HashSet<String>,
    ) -> (
        std::collections::HashSet<String>,
        std::collections::BTreeSet<std::path::PathBuf>,
    ) {
        let mut kept = std::collections::HashSet::new();
        let mut reingest = std::collections::BTreeSet::new();
        let Some(recorded) = self
            .kb
            .instance_stores
            .get(uuid)
            .and_then(|s| s.files_recording(candidates).ok())
        else {
            return (kept, reingest);
        };
        for (id, files) in recorded {
            let live: Vec<std::path::PathBuf> = files
                .into_iter()
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_file())
                .collect();
            let Some(first) = live.first() else {
                continue;
            };
            // The node's text must come from a file that declares it now: not
            // a deleted file, nor one that was edited to drop it (an edited
            // file's record is rewritten before its drops are retracted).
            let text_is_live = self
                .kb
                .instances
                .get(uuid)
                .and_then(|kb| kb.get(&id))
                .and_then(|n| n.source_file.as_ref())
                .is_some_and(|p| live.contains(p));
            if !text_is_live {
                reingest.insert(first.clone());
            }
            kept.insert(id);
        }
        (kept, reingest)
    }

    pub(super) fn kb_persist_instance_ids(&mut self, uuid: &str, ids: &[String]) -> usize {
        let Some(store) = self.kb.instance_stores.get(uuid).cloned() else {
            return 0;
        };
        let mut ok = 0usize;
        let mut errs = 0u64;
        if let Some(kb) = self.kb.instances.get(uuid) {
            for id in ids {
                if let Some(node) = kb.get(id) {
                    match store.update_node(node) {
                        Ok(()) => ok += 1,
                        Err(e) => {
                            errs += 1;
                            tracing::warn!(node_id = %id, error = %e, "KB instance store write-through (watcher/reimport) failed");
                        }
                    }
                }
            }
        }
        self.kb.watcher_stats.store_write_errors += errs;
        ok
    }

    /// Phase 0c: guard for KB mutations when the durable primary store failed to
    /// open (e.g. a second daemon-less process hit the sled single-writer lock, or
    /// corruption). Returns an actionable error to surface to the user instead of
    /// silently writing to a mirror that will never persist. No-op when the daemon
    /// hosts the primary (the daemon is the store of record then).
    pub fn kb_write_blocked(&self) -> Result<(), String> {
        if self.kb.store_unavailable && !self.kb.daemon_hosts_primary() {
            return Err("KB store unavailable — the durable store failed to open (another mae instance may hold it, or it is corrupt). Changes cannot be saved; see *Messages*.".into());
        }
        Ok(())
    }

    /// Phase D3b: snapshot the in-memory primary mirror back to the local store so
    /// the daemon-less fallback stays coherent after the per-edit write-through is
    /// retired. Bypasses the retire guard (writes the store directly). Bounded by the
    /// (lazy) mirror size — only nodes touched this session. Called on collab
    /// disconnect + editor shutdown while the daemon hosts the primary.
    ///
    /// @ai-caution: [kb-provenance] Skips MAE's own built-in content. `kb.primary`
    /// carries the entire bundled manual (~1,200 nodes) alongside the user's notes,
    /// and without this filter every shutdown copied all of it into the user's
    /// `primary.cozo` — where MAE's docs do not belong, since they are served from
    /// `system_stores["manual"]` and rebuilt each launch. The `Seed` stamp is the
    /// discriminator (as in `kb_ops::nodes`), trustworthy only because the manual
    /// ingest re-stamps what it overwrites — see `KnowledgeBase::stamp_source_for`.
    /// Rationale and both oracles: `kb_ops::tests::kb_ops_provenance_tests`.
    pub fn kb_snapshot_primary_to_store(&self) {
        let Some(ref store) = self.kb.store else {
            return;
        };
        let mut n = 0usize;
        let mut skipped = 0usize;
        for id in self.kb.primary.list_ids(None) {
            if let Some(node) = self.kb.primary.get(&id) {
                if node.source == Some(mae_kb::NodeSource::Seed) {
                    skipped += 1;
                    continue;
                }
                if store.update_node(node).is_ok() {
                    n += 1;
                }
            }
        }
        if n > 0 || skipped > 0 {
            tracing::debug!(target: "kb_sync", count = n, skipped_builtin = skipped, "D3b: snapshot primary mirror → local store");
        }
    }

    /// Locate the in-memory KB that owns `id`: `None` = primary, `Some(uuid)` =
    /// a federated instance. Used so writes (update/delete) resolve nodes the
    /// same way reads do — i.e. across `primary` ∪ `instances` — instead of
    /// primary-only (I-9).
    /// Is the STORE the source of truth for the instance owning `id`?
    ///
    /// True when that instance is detached (`IngestPolicy::StoreIsTruth`), which
    /// means any `.org` file still on disk for it is a **stale archive** — no
    /// ingest reads it, and nothing keeps it current.
    ///
    /// The distinction is what makes "open the source file" wrong for a detached
    /// KB: the file exists and opens cleanly, so the user edits a document that
    /// looks live and is silently disconnected from their KB.
    ///
    /// `None` owner = the primary; an unregistered id defaults to `false`
    /// (today's behaviour), so this can only ever narrow.
    pub(crate) fn kb_store_is_truth_for(&self, id: &str) -> bool {
        match self.kb_owner_of(id).unwrap_or(None) {
            Some(uuid) => self
                .kb
                .registry
                .find_by_uuid(&uuid)
                .is_some_and(|i| !i.ingest_policy.allows_ingest()),
            // The primary owns it — its policy lives on the registry, not on any
            // row. See `KbContext::primary_store_is_truth`'s `@ai-caution`.
            None => self.kb.primary_store_is_truth(),
        }
    }

    /// If `path` lies inside a DETACHED instance's `.org` directory, the name of
    /// that instance.
    ///
    /// Those files are a stale archive: no ingest reads them, and nothing keeps
    /// them current. Reading one gets content that may be arbitrarily old while
    /// looking authoritative — the failure mode Story C exists to close, because
    /// an agent that reads a stale archive answers confidently and **wrongly**,
    /// with nothing in the response to signal it.
    ///
    /// `None` for every attached KB, so this can only narrow.
    pub fn kb_stale_archive_instance(&self, path: &std::path::Path) -> Option<String> {
        let inst = self
            .kb_dir_owner(path, super::dir_owner::DirOwnership::Source)
            .filter(|i| !i.ingest_policy.allows_ingest())?;

        // @ai-caution: [kb-truth] The directory prefix is NOT sufficient, and
        // assuming it was shipped a real regression. A KB's `org_dir` is
        // frequently a whole PROJECT REPO -- on a real machine `jenkins`'s
        // org_dir is `~/Projects/jenkins`, holding 20 files of which 5 are
        // `.org`. Matching on the prefix alone claimed every `.tf`, `.yml`,
        // `ansible.cfg` and `.gitignore` in those repos as KB source and
        // refused to read them, telling the caller to use `kb_search`.
        //
        // A file is this KB's source only if the KB actually IMPORTED it, and
        // `source_files` records exactly that set. The lookup is keyed on a
        // single path (`get_source_file_hash`), not a table scan, so it is
        // cheap enough for a file-open path.
        //
        // A `.org` file sitting in the directory that was never imported (no
        // `:ID:`, so ingest skipped it before recording) is deliberately NOT
        // claimed: it genuinely is not in the KB, so editing it loses nothing.
        // `:kb-retire-archive`'s gate is what surfaces those.
        let store = self.kb.instance_stores.get(&inst.uuid)?;
        // Keyed on whatever spelling ingest walked, which need not be the one
        // this path arrives in — `source_file_key` matches any (#832).
        matches!(store.source_file_key(path), Ok(Some(_))).then(|| inst.name.clone())
    }

    /// The store a write that NAMES a KB acts on: `local` is the primary store;
    /// any other name must be a registered instance that is loaded. Never a
    /// fallback: an unknown or unloaded name is an error, so a write aimed at one
    /// KB cannot land in another.
    pub(crate) fn kb_resolve_target(&self, name: &str) -> Result<Option<String>, String> {
        if name.eq_ignore_ascii_case("local") {
            return Ok(None);
        }
        let entry = self
            .kb
            .registry
            .find(name)
            .ok_or_else(|| format!("No KB named '{name}'"))?;
        if !self.kb.instances.contains_key(&entry.uuid) {
            return Err(format!("KB '{name}' is registered but not loaded"));
        }
        Ok(Some(entry.uuid.clone()))
    }

    /// The owner a write to the existing node `id` acts on. With `target`, that
    /// KB, which must hold `id`. Without, the owner [`Self::kb_owner_of`] finds,
    /// unless `id` is held by more than one KB: then the write is refused and must
    /// name one (it used to act on whichever instance a hash map yielded first).
    pub(crate) fn kb_write_owner(
        &self,
        id: &str,
        target: Option<&str>,
    ) -> Result<Option<String>, String> {
        if let Some(name) = target {
            let owner = self.kb_resolve_target(name)?;
            let holds = match &owner {
                None => self.kb.primary.get(id).is_some(),
                Some(uuid) => self
                    .kb
                    .instances
                    .get(uuid)
                    .is_some_and(|kb| kb.contains(id)),
            };
            return holds
                .then_some(owner)
                .ok_or_else(|| format!("No KB node '{id}' in KB '{name}'"));
        }
        self.kb_refuse_ambiguous_id(id, "change")?;
        self.kb_owner_of(id)
            .ok_or_else(|| format!("No KB node: {id}"))
    }

    pub(crate) fn kb_owner_of(&self, id: &str) -> Option<Option<String>> {
        // #76: pre-ADR-019 KB joins dumped nodes straight into `primary`;
        // the ADR-019 join path (`kb_register_joined_instance`) now creates
        // a proper federated instance instead, but never migrates those old
        // copies OUT of `primary` — they're permanently stranded there. A
        // node id can therefore legitimately exist in both `primary` (the
        // stale stranded copy) and a `kb.instances` entry (the correct,
        // actively-synced copy) at once. Checking `primary` unconditionally
        // first means the stale copy always wins, permanently shadowing the
        // correct one for every future read/write/CRDT-apply that resolves
        // through this function — a live correctness bug, not just cosmetic
        // leftover data. `NodeSource::Federation` is the marker every
        // federation-derived node carries (stamped by
        // `apply_remote_update`/`adopt_remote_node` regardless of which
        // store they were called against, including the old pre-ADR-019
        // path) — a `primary` node with that marker is exactly the stranded
        // shape, so prefer an `instances` match over it when one exists.
        // This doesn't attempt to migrate/remove the stranded copy (that
        // needs attribution to the node's correct originating instance,
        // real design work tracked separately) — it just stops the stale
        // copy from winning once a correct one exists.
        let primary_hit = self.kb.primary.get(id);
        let primary_is_stranded_federation_node = matches!(
            primary_hit.and_then(|n| n.source),
            Some(mae_kb::NodeSource::Federation)
        );
        if primary_hit.is_some() && !primary_is_stranded_federation_node {
            return Some(None);
        }
        if let Some((uuid, _)) = self.kb.instances.iter().find(|(_, kb)| kb.contains(id)) {
            return Some(Some(uuid.clone()));
        }
        // No instance match — fall back to the (possibly stranded) primary
        // copy if that's all there is, rather than resolving to nothing.
        if primary_hit.is_some() {
            return Some(None);
        }
        None
    }

    /// Same resolution as `kb_owner_of`, but honors `kb.search_scope` when
    /// it names a specific registered instance (set via
    /// `:kb-set-scope` / `(set-option! "kb_search_scope" ...)`):
    /// if that instance ALSO contains `id`, it wins over the default
    /// primary-first order. This is what lets the graph view (or anything
    /// else resolving a generic id like "index") target a specific
    /// registered KB's own root once the user has scoped to it, instead of
    /// `kb_owner_of` always finding primary's node of the same id first.
    ///
    /// Falls through to plain `kb_owner_of` (byte-identical result) when
    /// the scope is a keyword (`"all"`/`"local"`/`"remote"`, including the
    /// default empty/"all") or when the named instance doesn't actually
    /// contain `id` — this is deliberately a narrowing preference, never a
    /// way to make a resolvable id become unresolvable.
    pub(crate) fn kb_owner_of_scoped(&self, id: &str) -> Option<Option<String>> {
        let scope = self.kb.search_scope.trim();
        let is_keyword = matches!(
            scope.to_ascii_lowercase().as_str(),
            "" | "all" | "local" | "local-only" | "remote" | "remote-only"
        );
        if !is_keyword {
            if let Some(entry) = self.kb.registry.find(scope) {
                if let Some(kb) = self.kb.instances.get(&entry.uuid) {
                    if kb.contains(id) {
                        return Some(Some(entry.uuid.clone()));
                    }
                }
            }
        }
        self.kb_owner_of(id)
    }

    /// Look up a KB node by id, checking the query layer first (when
    /// present) and falling through to the in-memory KB
    /// (`kb.primary`/`kb.instances`) when the query layer misses.
    ///
    /// The query layer (when CozoDB-backed) is a deterministic PROJECTION
    /// of the in-memory/CRDT truth (ADR-029), not the truth itself, and
    /// can legitimately lag behind it. A miss there must never
    /// short-circuit to "doesn't exist" when the in-memory KB — always
    /// current — might still have it; `kb_owner_of` already resolves
    /// existence this way (in-memory-first, no query layer involved at
    /// all). This is the single source of truth for "does this KB contain
    /// X, and if so what is it" that every other call site — including
    /// `crates/ai`'s `help_open` tool implementation, a separate crate —
    /// should build on, rather than each reimplementing the same
    /// query-layer-then-in-memory fallback order independently (which is
    /// exactly how this bug reproduced three times: `kb_contains_any`/
    /// `kb_resolve_title` in this same crate, and a third, divergent copy
    /// in `mae-ai`, each had the fallback missing).
    pub fn kb_get_node_anywhere(&self, id: &str) -> Option<mae_kb::Node> {
        self.kb_resolve_anywhere(id).map(|(node, _)| node)
    }

    /// Split a subgraph's boundary links (`SubgraphResult::boundary_links`)
    /// into "same instance (or unresolvable)" vs "genuinely crosses into a
    /// DIFFERENT registered KB instance" — the multi-KB chord view's (#462)
    /// building block for turning a fringe/boundary stub into a real
    /// cross-diagram edge. `owner_instance` is the KB instance the subgraph
    /// was extracted FROM (`None` = primary, `Some(uuid)` = federated —
    /// matches `GraphView.kb_instance`'s convention), so a link whose
    /// target resolves to that SAME instance is correctly kept as a plain
    /// boundary stub (it's just outside the depth/cap cutoff, not a
    /// cross-KB relationship).
    ///
    /// @ai-caution: [correctness] "Not found anywhere" (`kb_owner_of`
    /// returns `None` — a genuinely dead/unresolvable link) and "found, but
    /// in the SAME instance the subgraph was extracted from" (truncated by
    /// `max_depth`/`node_cap`, not actually missing) are deliberately NOT
    /// distinguished by this split — both land in the plain `SubgraphLink`
    /// bucket returned as `.0`. A future feature that needs to tell a dead
    /// link apart from a same-instance link merely hidden by today's BFS
    /// truncation must NOT assume this two-way split is exhaustive; it
    /// isn't — a third bucket would be needed for that.
    pub(crate) fn partition_boundary_links_by_instance(
        &self,
        owner_instance: Option<&str>,
        boundary_links: Vec<mae_kb::SubgraphLink>,
    ) -> (Vec<mae_kb::SubgraphLink>, Vec<mae_kb::CrossInstanceLink>) {
        let mut same_or_dead = Vec::with_capacity(boundary_links.len());
        let mut cross = Vec::new();
        for link in boundary_links {
            let owner = self.kb_owner_of(&link.target);
            let is_cross_instance = matches!(&owner, Some(o) if o.as_deref() != owner_instance);
            if is_cross_instance {
                cross.push(mae_kb::CrossInstanceLink {
                    source: link.source,
                    target: link.target,
                    rel_type: link.rel_type,
                    weight: link.weight,
                    // Safe to unwrap: `is_cross_instance` only matched the
                    // `Some(o)` arm above.
                    target_instance: owner.unwrap(),
                    // The instance this BATCH of boundary links was
                    // extracted from — see Phase A2's doc comment on
                    // `CrossInstanceLink::source_instance` for why this can
                    // no longer be assumed to always be the seed once this
                    // function is called per-diagram.
                    source_instance: owner_instance.map(str::to_string),
                });
            } else {
                same_or_dead.push(link);
            }
        }
        (same_or_dead, cross)
    }

    /// Phase B1 (#462 full-corpus retrieval): every node id in `instance`'s
    /// own KB (`None` = primary, `Some(uuid)` = a federated instance) that
    /// has at least one outgoing link whose target resolves to a
    /// DIFFERENT registered KB instance — i.e. every node that would ever
    /// produce a `CrossInstanceLink` if this instance's boundary links were
    /// classified via `partition_boundary_links_by_instance`. This is the
    /// "bridge" half of `KnowledgeBase::extract_full_corpus`'s `protected`
    /// set: cutting one of these nodes under a full-corpus node cap would
    /// silently sever the only connection between two rendered diagrams,
    /// which is exactly the failure mode `extract_full_corpus`'s exemption
    /// mechanism exists to prevent.
    ///
    /// Deliberately lives here (`mae-core`), not on `KnowledgeBase` itself
    /// (`shared/kb`) — resolving "which instance owns this link's target"
    /// requires `kb_owner_of` and `self.kb.instances`, neither of which
    /// `mae-kb` has access to (it has no notion of a federation registry at
    /// all). `extract_full_corpus` only knows "here is a protected id set,
    /// exempt it from truncation"; this is where that set gets computed.
    ///
    /// Cost: O(nodes-in-instance × avg-out-degree), each outgoing link
    /// resolved via one `kb_owner_of` call (O(#registered instances) each,
    /// not O(#nodes) — bounded, cheap even for a many-thousand-node
    /// instance). Meant to be called ONCE per instance per
    /// `populate_graph_buffer` call, not once per node-cap truncation.
    pub(crate) fn kb_cross_instance_link_sources(&self, instance: Option<&str>) -> HashSet<String> {
        let kb: &mae_kb::KnowledgeBase = match instance {
            None => &self.kb.primary,
            Some(uuid) => match self.kb.instances.get(uuid) {
                Some(kb) => kb,
                None => return HashSet::new(),
            },
        };
        let mut sources = HashSet::new();
        // A property edge into another instance is a bridge too, under
        // `kb_show_property_edges = all` (ADR-121 D1).
        let targets = |node: &mae_kb::Node| -> Vec<String> {
            match self.kb.property_edges {
                mae_kb::PropertyEdgeReading::Declared => {
                    node.links_typed().into_iter().map(|(t, _, _)| t).collect()
                }
                reading => mae_kb::node_edges(node, reading)
                    .into_iter()
                    .map(|l| l.dst)
                    .collect(),
            }
        };
        for (id, node) in kb.iter() {
            for target in targets(node) {
                if let Some(owner) = self.kb_owner_of(&target) {
                    if owner.as_deref() != instance {
                        sources.insert(id.clone());
                        break;
                    }
                }
            }
        }
        sources
    }

    /// Like [`Self::kb_get_node_anywhere`], but also reports WHICH tier the
    /// node resolved through (query layer / in-memory primary / a specific
    /// federated instance by uuid). Callers that need more than just the
    /// node — e.g. its links, fetched from that SAME tier — use this instead
    /// of re-deriving the query-layer-then-in-memory fallback order a third
    /// time (see `kb_get_node_anywhere`'s doc comment for the history: this
    /// exact fallback order had already been reimplemented independently
    /// three times before that consolidation; a fourth divergent copy, in
    /// `mae-ai`'s `node_json`/`execute_kb_links_from`/`execute_kb_links_to`,
    /// surfaced later — see the mae-audit remediation pass that added this).
    pub fn kb_resolve_anywhere(&self, id: &str) -> Option<(mae_kb::Node, KbResolution)> {
        if let Some(q) = self.kb.query_layer() {
            if let Some(n) = q.get(id) {
                return Some((n, KbResolution::Query));
            }
        }
        if let Some(n) = self.kb.primary.get(id) {
            return Some((n.clone(), KbResolution::Primary));
        }
        self.kb.instances.iter().find_map(|(uuid, kb)| {
            kb.get(id)
                .map(|n| (n.clone(), KbResolution::Instance(uuid.clone())))
        })
    }

    /// What an id resolves to through the anchor index when no tier holds it
    /// as a node: the user's stores (the primary, then each registered
    /// instance) resolved by ADR-121 D10's one rule, so one holder resolves and
    /// a conflict is an error naming it. System KBs are not consulted, as
    /// [`Self::kb_resolve_anywhere`] does not consult them.
    ///
    /// Instances are keyed by uuid, not name: an instance may be registered
    /// under the name `local`, which `kb_get_in` reads as the primary.
    pub fn kb_anchor_anywhere(&self, id: &str) -> Result<Option<AnchorHit>, String> {
        use mae_kb::resolve::{Resolution, Resolver, ResolverKb, StoreNodes};
        let primary = self.kb.store.as_deref().map(StoreNodes);
        let mut kbs = Vec::new();
        if let Some(store) = &primary {
            kbs.push(ResolverKb {
                name: "local".into(),
                kb_id: None,
                nodes: store,
            });
        }
        for inst in &self.kb.registry.instances {
            if let Some(store) = self.kb.instance_stores.get(&inst.uuid) {
                kbs.push(ResolverKb {
                    name: inst.uuid.clone(),
                    kb_id: None,
                    nodes: &**store,
                });
            }
        }
        let name = |key: &str| match self.kb.registry.find_by_uuid(key) {
            Some(inst) => inst.name.clone(),
            None => key.to_string(),
        };
        let readable = |_: &str| true;
        // No KB carries a declared identity here, so two cannot clash.
        let r = Resolver::new(kbs, &readable).map_err(|e| e.to_string())?;
        match r.resolve_anywhere(id) {
            Resolution::Resolved {
                kb,
                id: node,
                anchor,
            } => Ok(Some(AnchorHit {
                name: name(&kb),
                kb,
                node,
                anchor,
            })),
            Resolution::Dangling => Ok(None),
            Resolution::AmbiguousAnchor { kb, nodes } => Err(format!(
                "{} (KB '{}')",
                anchor_conflict(id, &nodes),
                name(&kb)
            )),
            Resolution::Ambiguous { kbs } => Err(format!(
                "'{id}' is held in more than one KB ({}): name one with `kb`",
                kbs.iter().map(|k| name(k)).collect::<Vec<_>>().join(", ")
            )),
            Resolution::Unresolvable => Err(format!(
                "'{id}' could not be looked up: a KB is unavailable"
            )),
        }
    }
}

/// Where [`Editor::kb_anchor_anywhere`] found an id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorHit {
    /// The KB, as `kb_get_in` takes it: `local` or an instance's uuid.
    pub kb: String,
    /// The KB's name, for the reader.
    pub name: String,
    /// The node.
    pub node: String,
    /// The id asked for, when it names a place inside the node; `None` when
    /// it is the node's own id (a store held it that no tier had answered).
    pub anchor: Option<String>,
}

impl Editor {
    /// A node and the ids it links to and from, read from ONE named KB: a
    /// system KB (`manual`, the guidance corpora) or a registered instance,
    /// by name or uuid. `Ok(None)` when that KB has no such node; `Err` when
    /// no KB has that name.
    ///
    /// @ai-caution: [security] Guidance links are followed through this, not
    /// `kb_resolve_anywhere`: the latter reads the user's stores first, so a
    /// node created or promoted under a guidance id would stand in for the
    /// shipped practice (principle #16: the agent does not choose its own
    /// standing instructions).
    pub fn kb_get_in(&self, kb: &str, id: &str) -> Result<Option<ScopedNode>, String> {
        if kb.eq_ignore_ascii_case("local") {
            return self.kb_get_local(id);
        }
        // A system KB under its catalog spelling (`ai_guidance_kb` is matched
        // case-blind, so the name an agent was given may differ in case).
        let system = mae_kb::system_kb::find(kb).map(|k| k.name);
        let loaded = system.and_then(|name| self.kb.system_stores.get(name));
        if let (Some(name), None) = (system, loaded) {
            if self.kb.pending_system_stores.is_some() {
                return Err(format!(
                    "System KB '{name}' is still loading; retry shortly"
                ));
            }
        }
        let store = match loaded {
            Some(s) => s.clone(),
            None => {
                let inst = self
                    .kb
                    .registry
                    .find(kb)
                    .ok_or_else(|| format!("No KB named '{kb}'"))?;
                match self.kb.instance_stores.get(&inst.uuid) {
                    Some(s) => s.clone(),
                    None => {
                        let mem = self
                            .kb
                            .instances
                            .get(&inst.uuid)
                            .ok_or_else(|| format!("KB '{kb}' is registered but not loaded"))?;
                        return Ok(mem.get(id).map(|n| ScopedNode {
                            node: n.clone(),
                            links_from: mem.links_from(id),
                            links_to: mem.links_to(id),
                            anchor: None,
                        }));
                    }
                }
            }
        };
        scoped_node_in_store(&*store, id)
    }

    /// [`Editor::kb_get_in`] for the primary (`local`) KB.
    fn kb_get_local(&self, id: &str) -> Result<Option<ScopedNode>, String> {
        match self.kb.store.as_deref() {
            Some(store) => scoped_node_in_store(store, id),
            None => Ok(self.kb.primary.get(id).map(|n| ScopedNode {
                node: n.clone(),
                links_from: self.kb.primary.links_from(id),
                links_to: self.kb.primary.links_to(id),
                anchor: None,
            })),
        }
    }
}

/// `id` and the ids it links to and from, read from one store. An id that is
/// no node there but an anchor one node holds reads as that node, with the
/// anchor kept; an anchor several nodes claim is an error naming them, never
/// a pick (ADR-121 D10).
fn scoped_node_in_store(
    store: &dyn mae_kb::KbStore,
    id: &str,
) -> Result<Option<ScopedNode>, String> {
    let (node, anchor) = match store.get_node(id).map_err(|e| e.to_string())? {
        Some(node) => (node, None),
        None => match store.node_of_anchor(id).map_err(|e| e.to_string())? {
            mae_kb::AnchorLookup::Node(holder) => {
                match store.get_node(&holder).map_err(|e| e.to_string())? {
                    Some(node) => (node, Some(id.to_string())),
                    None => return Ok(None),
                }
            }
            mae_kb::AnchorLookup::Ambiguous(nodes) => {
                return Err(anchor_conflict(id, &nodes));
            }
            mae_kb::AnchorLookup::NotAnchor | mae_kb::AnchorLookup::None => return Ok(None),
        },
    };
    let id = node.id.clone();
    let id = id.as_str();
    let ids = |links: Vec<mae_kb::Link>, src: bool| -> Vec<String> {
        links
            .into_iter()
            .map(|l| if src { l.src } else { l.dst })
            .collect()
    };
    Ok(Some(ScopedNode {
        node,
        links_from: ids(store.links_from(id).map_err(|e| e.to_string())?, false),
        links_to: ids(store.links_to(id).map_err(|e| e.to_string())?, true),
        anchor,
    }))
}

fn anchor_conflict(id: &str, nodes: &[String]) -> String {
    format!(
        "'{id}' is an anchor that more than one node claims ({}): it resolves to none of them",
        nodes.join(", ")
    )
}

/// A node read from one named KB by [`Editor::kb_get_in`], with the ids it
/// links to (`links_from`) and is linked from (`links_to`).
#[derive(Debug, Clone)]
pub struct ScopedNode {
    pub node: mae_kb::Node,
    pub links_from: Vec<String>,
    pub links_to: Vec<String>,
    /// The id asked for, when it names a place inside `node` rather than
    /// `node` itself.
    pub anchor: Option<String>,
}

/// Which KB tier a [`Editor::kb_resolve_anywhere`] lookup resolved through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KbResolution {
    /// Resolved via the CozoDB query layer (the common case when a daemon or
    /// local query layer is available).
    Query,
    /// Resolved via the in-memory primary `KnowledgeBase` (query-layer miss,
    /// or no query layer configured at all).
    Primary,
    /// Resolved via a federated instance, identified by its uuid.
    Instance(String),
}

impl Editor {
    /// What the watcher maps each file to: every id the file declares. The
    /// report lists only the ids a file was the first to declare, which
    /// depends on the platform's walk order, so a file whose ids were all
    /// declared first elsewhere would map to none and its deletion pass
    /// unseen. The store's record lists them all.
    pub(crate) fn kb_watcher_seed(
        &self,
        uuid: &str,
        first_declared: &[(std::path::PathBuf, Vec<String>)],
    ) -> Vec<(std::path::PathBuf, Vec<String>)> {
        let mut by_path: std::collections::BTreeMap<std::path::PathBuf, Vec<String>> =
            first_declared.iter().cloned().collect();
        let records = self
            .kb
            .instance_stores
            .get(uuid)
            .map(|s| s.source_file_records());
        match records {
            Some(Ok(records)) => {
                for (path, ids) in records {
                    let entry = by_path.entry(path.into()).or_default();
                    for id in ids {
                        if !entry.contains(&id) {
                            entry.push(id);
                        }
                    }
                }
            }
            Some(Err(e)) => {
                tracing::warn!(kb = %uuid, error = %e, "watcher seeded from this pass only: the store's file records were unreadable");
            }
            None => {}
        }
        by_path.into_iter().collect()
    }
}

#[cfg(test)]
mod scoped_owner_tests {
    use crate::editor::Editor;

    fn editor_with_a_registered_instance_sharing_an_id_with_primary() -> Editor {
        let mut editor = Editor::new();
        editor.kb.primary.insert(mae_kb::Node::new(
            "index",
            "Primary Index",
            mae_kb::NodeKind::Index,
            "primary body",
        ));
        let mut inst = mae_kb::KnowledgeBase::new();
        inst.insert(mae_kb::Node::new(
            "index",
            "Notes Index",
            mae_kb::NodeKind::Index,
            "instance body",
        ));
        editor.kb.instances.insert("uuid-notes".into(), inst);
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: "uuid-notes".into(),
                name: "notes".into(),
                org_dir: std::path::PathBuf::from("/tmp/notes"),
                db_path: std::path::PathBuf::from("/tmp/notes.db"),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });
        editor
    }

    #[test]
    fn kb_owner_of_scoped_prefers_the_named_instance_over_primary_when_both_contain_the_id() {
        let mut editor = editor_with_a_registered_instance_sharing_an_id_with_primary();
        // Default scope ("all") behaves exactly like the unscoped lookup —
        // primary wins, since kb_owner_of always checks primary first.
        assert_eq!(editor.kb_owner_of_scoped("index"), Some(None));

        editor.kb.search_scope = "notes".to_string();
        assert_eq!(
            editor.kb_owner_of_scoped("index"),
            Some(Some("uuid-notes".to_string())),
            "scoping to a named instance that also has this id must prefer it over primary"
        );
    }

    #[test]
    fn kb_owner_of_scoped_falls_back_to_unscoped_when_the_named_instance_lacks_the_id() {
        let mut editor = editor_with_a_registered_instance_sharing_an_id_with_primary();
        editor.kb.primary.insert(mae_kb::Node::new(
            "concept:only-in-primary",
            "Only In Primary",
            mae_kb::NodeKind::Concept,
            "",
        ));
        editor.kb.search_scope = "notes".to_string();
        // "notes" doesn't contain this id — must still resolve via the
        // normal primary-first search, not silently fail to resolve.
        assert_eq!(
            editor.kb_owner_of_scoped("concept:only-in-primary"),
            Some(None)
        );
    }

    #[test]
    fn kb_owner_of_scoped_matches_unscoped_for_keyword_scopes() {
        let mut editor = editor_with_a_registered_instance_sharing_an_id_with_primary();
        for scope in ["all", "local", "remote", ""] {
            editor.kb.search_scope = scope.to_string();
            assert_eq!(
                editor.kb_owner_of_scoped("index"),
                editor.kb_owner_of("index"),
                "keyword scope '{scope}' must behave identically to the unscoped lookup"
            );
        }
    }
}

#[cfg(test)]
mod partition_boundary_links_by_instance_tests {
    use crate::editor::Editor;
    use mae_kb::{KnowledgeBase, Node, NodeKind, SubgraphLink};

    fn link(source: &str, target: &str) -> SubgraphLink {
        SubgraphLink {
            source: source.to_string(),
            target: target.to_string(),
            rel_type: "references".to_string(),
            weight: 1.0,
        }
    }

    fn register_instance<'a>(
        editor: &'a mut Editor,
        uuid: &str,
        name: &str,
    ) -> &'a mut KnowledgeBase {
        editor
            .kb
            .registry
            .instances
            .push(mae_kb::federation::KbInstance {
                uuid: uuid.to_string(),
                name: name.to_string(),
                org_dir: std::path::PathBuf::from(format!("/tmp/{name}")),
                db_path: std::path::PathBuf::from(format!("/tmp/{name}.db")),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: mae_kb::federation::AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: mae_kb::federation::KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });
        editor.kb.instances.entry(uuid.to_string()).or_default()
    }

    /// Three registered instances (primary + two siblings, "alpha" and
    /// "beta"), fanning boundary links out to BOTH siblings from a primary
    /// seed — the adversarial N-way case (CLAUDE.md #14: not just a single
    /// cherry-picked sibling).
    fn three_instance_editor() -> Editor {
        let mut editor = Editor::new();
        editor.kb.primary.insert(Node::new(
            "concept:seed",
            "Seed",
            NodeKind::Concept,
            "seed body",
        ));
        editor.kb.primary.insert(Node::new(
            "concept:same-instance-truncated",
            "Truncated",
            NodeKind::Concept,
            "",
        ));
        let alpha = register_instance(&mut editor, "uuid-alpha", "alpha");
        alpha.insert(Node::new(
            "concept:alpha-target",
            "Alpha Target",
            NodeKind::Concept,
            "",
        ));
        let beta = register_instance(&mut editor, "uuid-beta", "beta");
        beta.insert(Node::new(
            "concept:beta-target",
            "Beta Target",
            NodeKind::Concept,
            "",
        ));
        editor
    }

    #[test]
    fn fans_out_to_two_distinct_sibling_instances_correctly_attributed() {
        let editor = three_instance_editor();
        let boundary = vec![
            link("concept:seed", "concept:alpha-target"),
            link("concept:seed", "concept:beta-target"),
        ];
        let (same_or_dead, cross) = editor.partition_boundary_links_by_instance(None, boundary);
        assert!(
            same_or_dead.is_empty(),
            "both links genuinely cross into a different instance"
        );
        assert_eq!(cross.len(), 2);
        let alpha = cross
            .iter()
            .find(|l| l.target == "concept:alpha-target")
            .expect("alpha-target link must survive");
        assert_eq!(alpha.target_instance.as_deref(), Some("uuid-alpha"));
        let beta = cross
            .iter()
            .find(|l| l.target == "concept:beta-target")
            .expect("beta-target link must survive");
        assert_eq!(beta.target_instance.as_deref(), Some("uuid-beta"));
    }

    #[test]
    fn same_instance_truncated_link_stays_in_the_boundary_bucket_unchanged() {
        let editor = three_instance_editor();
        let boundary = vec![link("concept:seed", "concept:same-instance-truncated")];
        let (same_or_dead, cross) =
            editor.partition_boundary_links_by_instance(None, boundary.clone());
        assert!(cross.is_empty());
        assert_eq!(same_or_dead.len(), 1);
        assert_eq!(same_or_dead[0].target, boundary[0].target);
    }

    #[test]
    fn dead_unresolvable_link_stays_in_the_boundary_bucket_not_dropped_not_misclassified() {
        let editor = three_instance_editor();
        let boundary = vec![link("concept:seed", "concept:nowhere")];
        let (same_or_dead, cross) = editor.partition_boundary_links_by_instance(None, boundary);
        assert!(
            cross.is_empty(),
            "an unresolvable target is never cross-instance"
        );
        assert_eq!(
            same_or_dead.len(),
            1,
            "an unresolvable target must not be silently dropped"
        );
    }

    #[test]
    fn federated_source_pointing_back_into_primary_resolves_the_none_direction() {
        // Adversarial (#14): verify the `target_instance: None` direction
        // specifically, not just the `Some(uuid)` direction exercised by
        // the other tests above — a federated instance's own boundary link
        // pointing back into PRIMARY must promote to `CrossInstanceLink`
        // with `target_instance: None`.
        let mut editor = three_instance_editor();
        let alpha = editor.kb.instances.get_mut("uuid-alpha").unwrap();
        alpha.insert(Node::new(
            "concept:alpha-seed",
            "Alpha Seed",
            NodeKind::Concept,
            "",
        ));
        let boundary = vec![link("concept:alpha-seed", "concept:seed")];
        let (same_or_dead, cross) =
            editor.partition_boundary_links_by_instance(Some("uuid-alpha"), boundary);
        assert!(same_or_dead.is_empty());
        assert_eq!(cross.len(), 1);
        assert_eq!(
            cross[0].target_instance, None,
            "a link resolving back to PRIMARY must carry target_instance: None, not be \
             mistaken for unresolvable"
        );
    }

    #[test]
    fn unregistering_the_target_instance_between_detection_and_a_later_render_never_panics() {
        // Simulates the narrow race the plan calls out: detect a
        // cross-instance link while the target instance is still
        // registered, then the instance is unregistered before a
        // hypothetical re-render reads the stale `CrossInstanceLink`.
        // Nothing in this crate dereferences `target_instance` back into
        // the registry without a fallible lookup, so this must simply not
        // panic — a live TOCTOU-shaped scenario, not just a static check.
        let mut editor = three_instance_editor();
        let boundary = vec![link("concept:seed", "concept:alpha-target")];
        let (_, cross) = editor.partition_boundary_links_by_instance(None, boundary);
        assert_eq!(cross.len(), 1);
        let stale_uuid = cross[0].target_instance.clone();

        // Unregister "alpha" entirely.
        editor.kb.instances.remove("uuid-alpha");
        editor
            .kb
            .registry
            .instances
            .retain(|i| i.uuid != "uuid-alpha");

        // A later lookup against the now-stale uuid must resolve to
        // nothing, not panic.
        assert!(editor
            .kb
            .registry
            .find(stale_uuid.as_deref().unwrap())
            .is_none());
        assert!(!editor
            .kb
            .instances
            .contains_key(stale_uuid.as_deref().unwrap()));
    }

    // --- kb_cross_instance_link_sources (Phase B1, #462 full-corpus retrieval) ---

    #[test]
    fn kb_cross_instance_link_sources_finds_a_node_with_a_real_cross_instance_link() {
        let mut editor = three_instance_editor();
        // Re-upsert "concept:seed" (primary) with a real link into alpha —
        // KnowledgeBase::insert overwrites in place, rebuilding indexes.
        editor.kb.primary.insert(Node::new(
            "concept:seed",
            "Seed",
            NodeKind::Concept,
            "see [[concept:alpha-target]]",
        ));
        let sources = editor.kb_cross_instance_link_sources(None);
        assert!(
            sources.contains("concept:seed"),
            "a node with a real cross-instance link must be in the protected set: {sources:?}"
        );
    }

    #[test]
    fn kb_cross_instance_link_sources_excludes_a_node_with_only_same_instance_links() {
        let mut editor = three_instance_editor();
        editor.kb.primary.insert(Node::new(
            "concept:seed",
            "Seed",
            NodeKind::Concept,
            "see [[concept:same-instance-truncated]]",
        ));
        let sources = editor.kb_cross_instance_link_sources(None);
        assert!(
            !sources.contains("concept:seed"),
            "a node whose only links stay within the SAME instance must not be \
             misclassified as a cross-instance bridge: {sources:?}"
        );
    }

    #[test]
    fn kb_cross_instance_link_sources_works_for_a_federated_instance_too_not_just_primary() {
        // Adversarial (#14): the pre-pass must work uniformly for a
        // federated instance's own KB, not only primary — the Multi-mode
        // wiring calls this for the seed AND every related instance.
        let mut editor = three_instance_editor();
        let alpha = editor.kb.instances.get_mut("uuid-alpha").unwrap();
        alpha.insert(Node::new(
            "concept:alpha-seed",
            "Alpha Seed",
            NodeKind::Concept,
            "see [[concept:seed]]", // points back into primary
        ));
        let sources = editor.kb_cross_instance_link_sources(Some("uuid-alpha"));
        assert!(
            sources.contains("concept:alpha-seed"),
            "a federated instance's own bridge node must be found too: {sources:?}"
        );
    }

    #[test]
    fn kb_cross_instance_link_sources_is_empty_for_an_unregistered_or_unloaded_instance() {
        let editor = three_instance_editor();
        let sources = editor.kb_cross_instance_link_sources(Some("uuid-does-not-exist"));
        assert!(
            sources.is_empty(),
            "an unloaded/unregistered instance must yield an empty protected set, not panic"
        );
    }
}

impl Editor {
    /// Set an instance's ingest policy, or the primary's (KB cutover, Phase 1).
    ///
    /// Detaching makes the STORE authoritative: no `.org` ingest may write it
    /// thereafter. Attaching restores the default, where the org directory is
    /// authoritative and overwrites the store on ingest.
    ///
    /// Persists immediately, deliberately. A policy that held only for the
    /// current session would be worse than none — the startup agenda ingest is
    /// one of the paths it exists to stop, and that runs before anything could
    /// re-apply an in-memory-only setting.
    ///
    /// Mirrors `kb_set_ai_residency`'s shape, including primary aliasing.
    pub fn kb_set_ingest_policy(
        &mut self,
        name_or_uuid: &str,
        policy: mae_kb::federation::IngestPolicy,
    ) -> Result<String, String> {
        // Attaching REMOVES a protection, so it is never a plain flag flip: it
        // is verified against the store and refused on any difference unless
        // confirmed (#825, `attach.rs`). Every route that attaches — the ex
        // command, Scheme `(kb-attach)` — comes through here, so the check
        // cannot be walked past by picking a different surface.
        if policy.allows_ingest() {
            return self.kb_attach(name_or_uuid, false);
        }
        self.kb_set_ingest_policy_unverified(name_or_uuid, policy)
    }

    /// The raw flag flip. Only `kb_attach` may call it with `FromOrgDir`, after
    /// verifying or being confirmed.
    pub(crate) fn kb_set_ingest_policy_unverified(
        &mut self,
        name_or_uuid: &str,
        policy: mae_kb::federation::IngestPolicy,
    ) -> Result<String, String> {
        // A system KB's truth is the binary, not an org dir — so "detached" is
        // not a state it can be in. It has no `KbInstance` and therefore nowhere
        // to record a policy, and the corpus is rebuilt from the embedded
        // sources on the next version bump regardless.
        //
        // Refused by name rather than falling through to "No such KB", which is
        // what it used to say — indistinguishable from a typo. `kb_is_system`'s
        // own doc asks that every lifecycle operation route through it "so a
        // fourth one cannot be added without the check"; this was that fourth
        // one, added without it.
        if let Some(name) = self.kb_is_system(name_or_uuid) {
            return Err(format!(
                "'{name}' is a MAE system KB — its content comes from the binary, \
                 not from an org directory, so there is nothing to detach from"
            ));
        }
        let changed = if let Some(data_dir) = self.mae_data_dir() {
            let (registry, changed) = mae_kb::federation::KbRegistry::update(&data_dir, |reg| {
                reg.set_ingest_policy(name_or_uuid, policy)
            })
            .map_err(registry_error)?;
            self.kb_adopt_registry(registry);
            changed
        } else {
            self.kb.registry.set_ingest_policy(name_or_uuid, policy)
        };
        if !changed {
            return Err(format!("No such KB: {name_or_uuid}"));
        }
        let became_truth = if policy.allows_ingest() {
            String::new()
        } else {
            self.kb_store_became_truth(name_or_uuid)
        };
        Ok(if policy.allows_ingest() {
            format!("'{name_or_uuid}' attached — its org directory is authoritative and will overwrite the store on ingest")
        } else {
            format!(
                "'{name_or_uuid}' detached — its store is now the source of truth; no org \
                 ingest will overwrite it. Re-attaching later verifies the directory against \
                 the store first (:kb-attach).{became_truth}"
            )
        })
    }

    /// The moment a KB's store becomes its truth while its files are still on
    /// disk (detach, ADR-110): what was read-only because a file held it
    /// becomes the node's to edit. Each node's continuation is folded into its
    /// body, and bodies still holding their own drawer are repaired even
    /// though their file exists (#1075). A failure is reported, not fatal:
    /// the detach itself already happened, and both steps are idempotent, so
    /// running `:kb-detach` again retries them.
    fn kb_store_became_truth(&mut self, name_or_uuid: &str) -> String {
        let Some(uuid) = self.kb.registry.find(name_or_uuid).map(|i| i.uuid.clone()) else {
            return String::new();
        };
        let Some(store) = self.kb.instance_stores.get(&uuid).cloned() else {
            return String::new();
        };
        let fold = store.fold_continuations();
        let repair = store.repair_own_drawers(false);
        match (fold, repair) {
            (Ok(f), Ok(r)) if f.folded == 0 && r.repaired == 0 => String::new(),
            (Ok(f), Ok(r)) => format!(
                " {} node(s) gained the text after their nested nodes; {} node body(ies) \
                 lost a duplicated drawer.",
                f.folded, r.repaired
            ),
            (f, r) => {
                let why = f
                    .err()
                    .or(r.err())
                    .map(|e| e.to_string())
                    .unwrap_or_default();
                tracing::warn!(error = %why, "kb-detach: folding continuations or repairing drawers failed");
                format!(" Warning: could not finish making the store the truth ({why}); run :kb-detach again.")
            }
        }
    }
}

/// Why `:kb-reimport` must not run on `instance`, if it must not.
///
/// #631: an empty `org_dir` is the documented convention for any instance whose
/// content does not come from disk — every joined collab KB uses it
/// (`federation.rs`). Walking "" yields nothing, and the empty result was then
/// written straight back over the live in-memory KB, silently emptying it until
/// restart. Every other org-dir consumer already filters these out
/// (`kb_reimport_file`, `kb_path_in_instance`, the watcher drain, the daemon
/// scheduler); reimport was the one that did not.
///
/// Phase 1 (KB cutover): a detached instance's store IS the truth. Re-importing
/// text over it is precisely the clobber the cutover exists to stop.
///
/// A directory that no longer exists (moved project, unmounted disk) would make
/// the Full ingest treat every tracked file as deleted and empty the store; the
/// ingest itself refuses too, but its error path falls back to an in-memory
/// import that would empty the mirror, so refuse here with a clear message.
fn kb_reimport_refusal(instance: &mae_kb::federation::KbInstance) -> Option<String> {
    if !instance.allows_ingest() {
        return Some(format!(
            "'{}' is detached — its store is the source of truth, so re-importing \
             would overwrite it. :kb-attach first checks what ingest would change.",
            instance.name
        ));
    }
    if instance.org_dir.as_os_str().is_empty() {
        return Some(format!(
            "'{}' has no org directory — its content lives in the store",
            instance.name
        ));
    }
    if !instance.org_dir.is_dir() {
        return Some(format!(
            "'{}': {} does not exist — not re-importing (a full ingest of a \
             missing directory would delete every node). Moved it? Register \
             the new location.",
            instance.name,
            instance.org_dir.display()
        ));
    }
    None
}

/// A failed [`mae_kb::federation::KbRegistry::update`] as a user-facing sentence.
/// Nothing was saved and the in-memory registry was not touched.
pub(super) fn registry_error(e: mae_kb::federation::RegistryUpdateError) -> String {
    format!("KB registry {e}")
}

impl Editor {
    /// Adopt the registry a successful `KbRegistry::update` returned — it is the
    /// freshest on-disk state plus this process's change — and note that this
    /// process wrote it (so the registry watcher does not treat it as foreign).
    pub(super) fn kb_adopt_registry(&mut self, registry: mae_kb::federation::KbRegistry) {
        self.kb.registry = registry;
        self.kb.last_local_registry_write = Some(std::time::Instant::now());
    }

    /// [`mae_kb::federation::KbRegistry::update`] and adopt the result. `Err` is
    /// a user-facing sentence ("KB registry …"): nothing was saved and the
    /// in-memory registry is unchanged.
    pub fn kb_registry_update<R>(
        &mut self,
        data_dir: &Path,
        mutate: impl FnOnce(&mut mae_kb::federation::KbRegistry) -> R,
    ) -> Result<R, String> {
        let (registry, r) =
            mae_kb::federation::KbRegistry::update(data_dir, mutate).map_err(registry_error)?;
        self.kb_adopt_registry(registry);
        Ok(r)
    }
}
