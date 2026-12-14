//! Watching registered KBs from startup, and catching up with what changed on
//! disk while no editor was running (research 126, R1).
//!
//! Before this, a KB's watcher was attached only when the KB was registered
//! *in this process*. After a restart no KB was watched (`kb_sync_status`
//! showed `watcher_attached: false` for every instance), and an edit made
//! while the editor was down was never read until someone ran `:kb-reimport`.
//!
//! Order matters, and is the whole correctness argument:
//! 1. attach the watcher — from here on every change is queued;
//! 2. start the catch-up import (`IngestMode::Sync`) off-thread — it reads disk
//!    as it is now, so it covers everything before step 1;
//! 3. hold that instance's queued changes until the import lands, then apply
//!    them — each re-reads its file, so a change the import may have missed or
//!    read half-way is applied after it, never overwritten by it.
//!
//! @ai-caution: [kb-watch] Do not apply an instance's watcher backlog while it
//! is in `catching_up`: the import's result replaces the in-memory mirror
//! wholesale when it lands, so anything applied before that is lost from the
//! mirror (the store keeps it, the mirror and the store then disagree).

use super::*;
use std::collections::HashMap;

/// One instance's catch-up, sent back by the import thread.
pub struct CatchUpResult {
    pub uuid: String,
    pub outcome: Result<(mae_kb::KnowledgeBase, mae_kb::federation::ImportReport), String>,
}

/// Whether a registered instance is a live, file-backed KB this editor should
/// watch: enabled, an ingest policy that lets files write the store, and a
/// source directory that exists. Native and migrating KBs (`StoreIsTruth`)
/// are not watched — their files are not the KB.
pub fn is_watchable(inst: &mae_kb::federation::KbInstance) -> bool {
    inst.enabled
        && inst.allows_ingest()
        && !inst.org_dir.as_os_str().is_empty()
        && inst.org_dir.is_dir()
}

impl Editor {
    /// Queue every watchable registered instance that was loaded into memory
    /// for a watcher and a catch-up. Called once by startup, after the
    /// registry's instances are loaded; the work itself waits for the first
    /// KB tick, so options set in `init.scm` (`kb_watcher_enabled`,
    /// `kb_startup_catch_up`) decide it.
    pub fn kb_queue_startup_watch(&mut self) {
        let uuids: Vec<String> = self
            .kb
            .registry
            .instances
            .iter()
            .filter(|i| is_watchable(i))
            .filter(|i| self.kb.instances.contains_key(&i.uuid))
            .filter(|i| !self.kb.watchers.contains_key(&i.uuid))
            .map(|i| i.uuid.clone())
            .collect();
        self.kb.pending_catch_up.extend(uuids);
    }

    /// Attach the queued instances' watchers, then start their catch-up.
    pub(crate) fn drain_kb_startup_watch(&mut self) {
        if self.kb.pending_catch_up.is_empty() {
            return;
        }
        let queued: Vec<String> = self.kb.pending_catch_up.drain(..).collect();
        let mut jobs = Vec::new();
        for uuid in queued {
            let Some(inst) = self.kb.registry.find_by_uuid(&uuid).cloned() else {
                continue;
            };
            if !is_watchable(&inst) || self.kb.watchers.contains_key(&uuid) {
                continue;
            }
            if self.kb.watcher_enabled {
                let seed = self.kb_seed_from_mirror(&uuid);
                self.kb_attach_org_watcher(&uuid, &inst.org_dir, seed);
            }
            if !self.kb.startup_catch_up {
                continue;
            }
            // Only a store-backed instance: an in-memory one was just imported
            // from disk at startup, so it is already current.
            if let Some(store) = self.kb.instance_stores.get(&uuid).cloned() {
                self.kb.catching_up.insert(uuid.clone());
                jobs.push((uuid, inst.org_dir.clone(), store));
            }
        }
        self.kb_spawn_catch_up(jobs);
    }

    /// Re-read an instance's whole directory because its watcher lost events
    /// (`OrgChange::Rescan`: the OS queue overflowed). Same off-thread catch-up
    /// as startup, and the same hold on the instance's backlog.
    pub(crate) fn kb_request_rescan(&mut self, uuid: &str) {
        if self.kb.catching_up.contains(uuid) {
            // The running catch-up started before the lost events, so it may
            // not cover them: run again once it lands.
            self.kb.rescan_after_catch_up.insert(uuid.to_string());
            return;
        }
        let Some(inst) = self.kb.registry.find_by_uuid(uuid).cloned() else {
            return;
        };
        let Some(store) = self.kb.instance_stores.get(uuid).cloned() else {
            self.set_status(format!(
                "KB '{}' missed file changes (the watcher's queue overflowed): run :kb-reimport {}",
                inst.name, inst.name
            ));
            return;
        };
        tracing::warn!(kb = %inst.name, "KB watcher lost events; re-reading the directory");
        self.kb.catching_up.insert(uuid.to_string());
        self.kb_spawn_catch_up(vec![(uuid.to_string(), inst.org_dir.clone(), store)]);
    }

    /// Run catch-up jobs on a worker thread, results to the one channel.
    ///
    /// The channel lives as long as the editor, so a second catch-up never
    /// orphans the first's results. A job that panics still reports, as an
    /// error, so its instance's hold is always released.
    fn kb_spawn_catch_up(
        &mut self,
        jobs: Vec<(
            String,
            std::path::PathBuf,
            std::sync::Arc<mae_kb::CozoKbStore>,
        )>,
    ) {
        if jobs.is_empty() {
            return;
        }
        if self.kb.catch_up_tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.kb.catch_up_tx = Some(tx);
            self.kb.catch_up_rx = Some(rx);
        }
        let tx = self.kb.catch_up_tx.clone().expect("set above");
        std::thread::spawn(move || {
            for (uuid, org_dir, store) in jobs {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    catch_up_one(&org_dir, &store)
                }))
                .unwrap_or_else(|_| Err("the catch-up import panicked".to_string()));
                // A closed receiver means the editor shut down first.
                if tx.send(CatchUpResult { uuid, outcome }).is_err() {
                    return;
                }
            }
        });
    }

    /// Adopt finished catch-ups: replace the instance's mirror with the
    /// import's, re-derive the watcher's path→ids map, release the held
    /// backlog, and make the result searchable.
    pub(crate) fn drain_kb_catch_up(&mut self) {
        let Some(rx) = self.kb.catch_up_rx.as_ref() else {
            return;
        };
        // The editor holds the sender, so the channel never disconnects; a
        // job that panicked still sent its (error) result.
        let landed: Vec<CatchUpResult> = rx.try_iter().collect();
        if landed.is_empty() {
            return;
        }
        let mut changed = 0usize;
        for CatchUpResult { uuid, outcome } in landed {
            self.kb.catching_up.remove(&uuid);
            // The instance may have been unregistered or detached while the
            // import ran: its result must not resurrect or overwrite it.
            let still_live = self
                .kb
                .registry
                .find_by_uuid(&uuid)
                .is_some_and(|i| i.allows_ingest())
                && self.kb.instance_stores.contains_key(&uuid);
            if !still_live {
                self.kb.watch_backlog.remove(&uuid);
                continue;
            }
            let name = self
                .kb
                .registry
                .find_by_uuid(&uuid)
                .map(|i| i.name.clone())
                .unwrap_or_else(|| uuid.clone());
            match outcome {
                Ok((kb, report)) => {
                    self.kb.instances.insert(uuid.clone(), kb);
                    let seed = self.kb_seed_from_mirror(&uuid);
                    if let Some(w) = self.kb.watchers.get(&uuid) {
                        w.reseed(seed);
                    }
                    self.kb_stamp_last_import(&uuid);
                    tracing::info!(
                        kb = %name,
                        imported = report.nodes_imported,
                        removed = report.nodes_removed,
                        "KB caught up with its files"
                    );
                    if let Some(why) = &report.removal_skipped {
                        self.set_status(format!(
                            "KB '{name}' caught up, but removed nothing: {why}. \
                             Run :kb-reimport {name} once the directory is readable"
                        ));
                    } else if report.nodes_removed > 0 {
                        self.set_status(format!(
                            "KB '{name}' caught up with its files: {} node(s) removed \
                             (deleted, or now outside the KB's scope — see .maeignore)",
                            report.nodes_removed
                        ));
                    }
                    changed += 1;
                }
                Err(e) => {
                    tracing::warn!(kb = %name, error = %e, "KB catch-up failed");
                    self.set_status(format!(
                        "KB '{name}' could not catch up with its files: {e}. \
                         Run :kb-reimport {name}"
                    ));
                }
            }
        }
        if changed > 0 {
            self.kb.rebuild_query_layer();
            self.fire_hook("after-kb-change");
        }
        let again: Vec<String> = self.kb.rescan_after_catch_up.drain().collect();
        for uuid in again {
            self.kb_request_rescan(&uuid);
        }
    }

    /// The path→ids map a watcher needs, rebuilt from an instance's loaded
    /// nodes (each carries its `source_file`). Without a seed, deleting a file
    /// reports no ids and its nodes linger.
    fn kb_seed_from_mirror(&self, uuid: &str) -> Vec<(std::path::PathBuf, Vec<String>)> {
        let mut map: HashMap<std::path::PathBuf, Vec<String>> = HashMap::new();
        if let Some(kb) = self.kb.instances.get(uuid) {
            for (id, node) in kb.iter() {
                if let Some(src) = &node.source_file {
                    map.entry(src.clone()).or_default().push(id.clone());
                }
            }
        }
        map.into_iter().collect()
    }
}

/// The catch-up for one instance: a `Sync` import, then the whole store read
/// back as the new mirror. The import's own mirror is not used: an unchanged
/// file's nodes come from `get_node`, which carries no `source_file`, and the
/// watcher's removal map and `kb_get` both need it. `load_all` reconstructs it,
/// as at startup.
fn catch_up_one(
    org_dir: &std::path::Path,
    store: &mae_kb::CozoKbStore,
) -> Result<(mae_kb::KnowledgeBase, mae_kb::federation::ImportReport), String> {
    let (_, report) = mae_kb::federation::import_org_dir_to_store(
        org_dir,
        store,
        &mae_kb::federation::IngestMode::Sync,
    )
    .map_err(|e| e.to_string())?;
    let nodes = store.load_all().map_err(|e| e.to_string())?;
    let mut kb = mae_kb::KnowledgeBase::new();
    for node in nodes {
        kb.insert(node);
    }
    Ok((kb, report))
}
