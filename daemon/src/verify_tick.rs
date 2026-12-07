//! The scheduler's side of periodic checks (ADR-123 D11): which checks are
//! due, and what of each check's KB the daemon may read. The run itself is
//! `mae_daemon::verify_checks::run_check`.

use std::collections::HashMap;
use std::sync::Arc;

use mae_daemon::verify_checks::{run_check, CheckSettings, KbRead, VerifySettings};
use mae_kb::federation::IngestPolicy;
use mae_kb::CozoKbStore;
use tokio::sync::Mutex;
use tokio::time::{Duration, Instant};

use crate::handler::DaemonState;

/// How often the scheduler looks for due checks; no check's interval may
/// be shorter (`verify_checks::MIN_INTERVAL_SECS`).
pub(crate) const POLL: Duration = Duration::from_secs(mae_daemon::verify_checks::MIN_INTERVAL_SECS);

/// When each check is next due, and whether a run of it is under way.
#[derive(Clone)]
pub(crate) struct VerifyRunner {
    settings: Arc<VerifySettings>,
    daemon_state: Arc<Mutex<DaemonState>>,
    // A std mutex: held for a lookup only, never across an await, and
    // reachable from `Running`'s drop.
    due: Arc<std::sync::Mutex<HashMap<String, Due>>>,
}

struct Due {
    next: Instant,
    running: bool,
}

impl VerifyRunner {
    pub(crate) fn new(settings: VerifySettings, daemon_state: Arc<Mutex<DaemonState>>) -> Self {
        Self {
            settings: Arc::new(settings),
            daemon_state,
            due: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    /// Start every check that is due and not already running. Each is due
    /// first when the daemon starts, then every `interval_secs` after it
    /// last started; one still running when it falls due again is not
    /// started twice. Runs proceed on their own tasks, so a slow checker
    /// never holds up the scheduler.
    pub(crate) async fn tick(&self) -> Vec<tokio::task::JoinHandle<()>> {
        self.tick_at(Instant::now()).await
    }

    /// [`Self::tick`] as of `now`.
    pub(crate) async fn tick_at(&self, now: Instant) -> Vec<tokio::task::JoinHandle<()>> {
        let mut started = Vec::new();
        for check in &self.settings.check {
            let running = {
                let mut due = lock(&self.due);
                let d = due.entry(check.name.clone()).or_insert(Due {
                    next: now,
                    running: false,
                });
                if d.running || now < d.next {
                    continue;
                }
                d.running = true;
                d.next = now + Duration::from_secs(check.interval_secs);
                Running {
                    due: Arc::clone(&self.due),
                    name: check.name.clone(),
                }
            };
            let me = self.clone();
            let check = check.clone();
            started.push(tokio::spawn(async move {
                let _running = running;
                me.run_one(check).await
            }));
        }
        started
    }

    async fn run_one(&self, check: CheckSettings) {
        let read = kb_for(&self.daemon_state, &check.kb).await;
        let settings = Arc::clone(&self.settings);
        let name = check.name.clone();
        let instant = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        // Off the async executor (ADR-054): the store read and the checker
        // both block.
        let ran = tokio::task::spawn_blocking(move || {
            let kb = match &read {
                Ok((store, attached)) => KbRead::Store {
                    store: store.as_ref(),
                    attached: *attached,
                },
                Err(why) => KbRead::Refused(why.clone()),
            };
            run_check(&settings, &check, kb, instant)
        })
        .await;
        // The log names the run and its counts, never the reason a run did
        // not decide: that may quote the checker's output or the KB's
        // values, and is in the owner-only `run.json`.
        match ran {
            Ok(Ok(out)) if !out.decided() => tracing::error!(
                check = %name,
                dir = %out.dir.display(),
                "verify check did not decide; the reason is in its run.json"
            ),
            Ok(Ok(out)) if out.record["counts"]["kernel_disagreements"] != 0 => tracing::error!(
                check = %name,
                dir = %out.dir.display(),
                counts = %out.record["counts"],
                "verify check decided, but the kernels disagree: one of them has a defect"
            ),
            Ok(Ok(out)) => tracing::info!(
                check = %name,
                dir = %out.dir.display(),
                counts = %out.record["counts"],
                "verify check decided"
            ),
            Ok(Err(e)) => {
                tracing::error!(check = %name, error = %e, "verify check was not written")
            }
            Err(e) => tracing::error!(
                check = %name,
                panicked = e.is_panic(),
                "verify check did not finish"
            ),
        }
    }
}

/// A check under way: clears its `running` flag when dropped, so a run
/// that panics, or a task that is cancelled, never stops the check for good.
struct Running {
    due: Arc<std::sync::Mutex<HashMap<String, Due>>>,
    name: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(d) = lock(&self.due).get_mut(&self.name) {
            d.running = false;
        }
    }
}

/// The schedule, even after a panic elsewhere poisoned it: it holds only
/// times and flags, which a panic cannot leave half-written.
fn lock(
    due: &std::sync::Mutex<HashMap<String, Due>>,
) -> std::sync::MutexGuard<'_, HashMap<String, Due>> {
    due.lock().unwrap_or_else(|p| p.into_inner())
}

/// The store of the KB a check names, and whether it is attached to its org
/// files; or why the daemon does not read it. A KB shared through this
/// daemon is read only when its collection shows it is not end-to-end
/// encrypted (by its signed op-log or its own flag): the daemon holds no
/// key to such content, and a collection it cannot load leaves that
/// unknown, so it is not read either.
pub(crate) async fn kb_for(
    daemon_state: &Arc<Mutex<DaemonState>>,
    kb: &str,
) -> Result<(Arc<CozoKbStore>, bool), String> {
    let (store, attached, collab_id, doc_store) = {
        let st = daemon_state.lock().await;
        let inst = st
            .registry
            .find(kb)
            .or_else(|| st.registry.find_by_collab_id(kb))
            .ok_or("no KB of that name, uuid or collab id is registered")?;
        let store = st
            .instance_stores
            .get(&inst.uuid)
            .cloned()
            .ok_or("it has no open store")?;
        if inst.shared && inst.collab_id.is_none() {
            return Err(
                "it is marked shared without a collab id, so its encryption is unknown".into(),
            );
        }
        (
            store,
            inst.ingest_policy == IngestPolicy::FromOrgDir,
            inst.collab_id.clone(),
            st.doc_store.clone(),
        )
    };
    if let Some(id) = collab_id {
        let docs = doc_store
            .ok_or("it is shared, and without a document store its encryption is unknown")?;
        let coll = mae_daemon::collab_handler::load_collection(&docs, &id)
            .await
            .map_err(|r| format!("its encryption could not be established: {r}"))?;
        if docs.collection_is_e2e(&id, &coll).await {
            return Err("it is end-to-end encrypted, and the daemon holds no key to it".into());
        }
    }
    Ok((store, attached))
}

#[cfg(test)]
#[path = "verify_tick_tests.rs"]
mod tests;
