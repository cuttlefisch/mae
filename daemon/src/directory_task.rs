//! The directory sync's schedule (G5.7): one pass at startup, then one every
//! `interval_secs`, each recorded in the activity record.
//!
//! The grants are read only by the HTTPS listener, so the sync starts with
//! it. A grants file that cannot be opened leaves no grant store attached:
//! no directory principal then reads anything (fail closed).

use std::sync::Arc;

use mae_daemon::activity::event::{ActorKind, Event, EventKind, OutcomeResult, Principal};
use mae_daemon::activity::store::Entry;
use mae_daemon::activity::writer::ActivityRecord;
use mae_daemon::directory::{self, GrantStore, PassOutcome};
use mae_daemon::doc_store::DocStore;
use serde_json::json;
use tracing::{error, info, warn};

use crate::config::DaemonConfig;

/// Open the grants, attach them to `store` and start the passes, when
/// `[directory]` is configured.
pub(crate) fn start(
    config: &DaemonConfig,
    store: &Arc<DocStore>,
    activity: Option<Arc<ActivityRecord>>,
) {
    let settings = config.directory.clone();
    if !settings.configured() {
        return;
    }
    // ADR-117 Amendment 2: the sign-in's own claim, per request; no file,
    // no grants, no passes.
    if settings.source == directory::ReaderSource::Claims {
        info!(
            kbs = settings.kbs.len(),
            "directory: readers from the sign-in's group claim"
        );
        store.set_directory_claims(settings.kbs);
        return;
    }
    let path = config
        .resolve_collab_data_dir()
        .join(directory::GRANTS_FILE);
    let grants = match GrantStore::open(&path) {
        Ok(g) => Arc::new(g),
        Err(e) => {
            error!(error = %e, path = %path.display(),
                   "cannot open the directory grants: no directory reader will read anything");
            return;
        }
    };
    store.set_directory_grants(Arc::clone(&grants));
    let interval = settings
        .interval_secs
        .unwrap_or(directory::MIN_INTERVAL_SECS);
    info!(
        interval_secs = interval,
        max_source_age_secs = settings.max_source_age_secs,
        kbs = settings.kbs.len(),
        "directory sync: reader grants from the directory file"
    );
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(interval));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut was_healthy = None;
        loop {
            tick.tick().await;
            let (g, s) = (Arc::clone(&grants), settings.clone());
            let now = directory::unix_now();
            let pass = tokio::task::spawn_blocking(move || {
                let out = directory::run_pass(&g, &s, now);
                let health = g.health(now).map(|mut h| {
                    // What requests see: a pass whose record could not be
                    // written leaves it stricter than the record.
                    h.healthy = g.serving(now);
                    h
                });
                (out, health)
            })
            .await;
            let failed = match pass {
                Ok((Ok(o), Ok(h))) => Ok((o, h)),
                Ok((Err(e), _)) | Ok((_, Err(e))) => Err(("store_failed", e.to_string())),
                Err(e) => Err(("pass_panicked", e.to_string())),
            };
            let (outcome, health) = match failed {
                Ok(pass) => pass,
                Err((kind, error)) => {
                    let flipped = was_healthy.replace(false) != Some(false);
                    record_failed_pass(activity.as_deref(), kind, &error, flipped).await;
                    continue;
                }
            };
            log_pass(&outcome, &health);
            let flipped = was_healthy.replace(health.healthy) != Some(health.healthy);
            if let Some(record) = activity.as_ref() {
                record_pass(record, &outcome, &health, flipped).await;
            }
        }
    });
}

fn log_pass(o: &PassOutcome, h: &directory::Health) {
    match &o.error {
        Some(e) => error!(
            run_id = %o.run_id, refusal = e.kind(), error = %e,
            "directory sync: the file was refused; no directory grant counts until a good pass"
        ),
        None => info!(
            run_id = %o.run_id,
            changes = o.changes.len(),
            source_age_secs = h.source_age_secs,
            "directory sync: pass applied"
        ),
    }
    for g in &o.absent_groups {
        warn!(run_id = %o.run_id, group = %g,
              "directory sync: a mapped group is absent from the file; its readers are unchanged");
    }
}

/// The actor every directory event is recorded under.
fn actor() -> Principal {
    Principal {
        id: Some(directory::ACTOR.to_string()),
        kind: ActorKind::Service,
        iss: None,
        sub: None,
        on_behalf_of: None,
        grant: None,
    }
}

/// Commit the pass's events ([`pass_events`]), if it has any.
async fn record_pass(
    record: &ActivityRecord,
    o: &PassOutcome,
    h: &directory::Health,
    flipped: bool,
) {
    let mut events = pass_events(o, h, flipped, mae_daemon::activity::now_us());
    if events.is_empty() {
        return;
    }
    let mut entry = Entry::of(events.remove(0));
    entry.events.extend(events);
    if record.commit(entry).await.is_err() {
        warn!(run_id = %o.run_id, "directory sync: the activity record refused the pass's events");
    }
}

/// Log and record a pass that ended before its outcome existed. The grants
/// have already ended (run_pass's guard), though the grants store may hold
/// no record of it: the activity record and the flip say so.
async fn record_failed_pass(
    activity: Option<&ActivityRecord>,
    kind: &str,
    error: &str,
    flipped: bool,
) {
    error!(error = %error, kind, "directory sync: the pass failed; \
           no directory grant counts until a good pass");
    let Some(record) = activity else {
        return;
    };
    let ev = failure_event(kind, error, flipped, mae_daemon::activity::now_us());
    if record.commit(Entry::of(ev)).await.is_err() {
        warn!("directory sync: the activity record refused a failed pass");
    }
}

/// A `directory.pass` refused as `kind` (`store_failed` or `pass_panicked`):
/// a pass that ended before its outcome existed. Recorded on every such
/// pass, like a refused file.
fn failure_event(kind: &str, error: &str, flipped: bool, now: i64) -> Event {
    let mut ev = Event::daemon(EventKind::Admin, now);
    ev.principal = actor();
    ev.result = OutcomeResult::Refused;
    ev.outcome_kind = Some(kind.to_string());
    ev.detail = json!({
        "action": "directory.pass",
        "healthy": false,
        "flipped": flipped,
        "error": error,
    });
    ev
}

/// One `member.grant` or `member.revoke` per change, and a
/// `directory.pass` whenever the pass changed something, was refused, left
/// a group out, or the grants started or stopped counting; all as
/// [`directory::ACTOR`].
fn pass_events(o: &PassOutcome, h: &directory::Health, flipped: bool, now: i64) -> Vec<Event> {
    let mut events = Vec::new();
    for c in &o.changes {
        let mut ev = Event::daemon(EventKind::Admin, now);
        ev.principal = actor();
        ev.kb_id = Some(c.grant.kb_id.clone());
        ev.detail = json!({
            "action": if c.action == "grant" { "member.grant" } else { "member.revoke" },
            "iss": c.grant.issuer,
            "sub": c.grant.subject,
            "group": c.grant.group_id,
            "role": "viewer",
            "run_id": o.run_id,
            "source_sha256": o.source_sha256,
        });
        events.push(ev);
    }
    if !o.changes.is_empty() || o.error.is_some() || !o.absent_groups.is_empty() || flipped {
        let mut ev = Event::daemon(EventKind::Admin, now);
        ev.principal = actor();
        if let Some(e) = &o.error {
            ev.result = OutcomeResult::Refused;
            ev.outcome_kind = Some(e.kind().to_string());
        }
        ev.detail = json!({
            "action": "directory.pass",
            "run_id": o.run_id,
            "healthy": h.healthy,
            "error": o.error.as_ref().map(ToString::to_string),
            "source_sha256": o.source_sha256,
            "source_age_secs": h.source_age_secs,
            "since_last_ok_secs": h.since_last_ok_secs,
            "granted": o.changes.iter().filter(|c| c.action == "grant").count(),
            "revoked": o.changes.iter().filter(|c| c.action == "revoke").count(),
            "absent_groups": o.absent_groups,
        });
        events.push(ev);
    }
    events
}

/// `mae-daemon directory status`: the source's health as the serving daemon
/// last recorded it, the grants per KB, and a check of the grant log. Exit
/// code 0 while the grants count and the log checks, 1 otherwise, 2 usage;
/// so a monitor can alert on it. Reads only.
pub(crate) fn run_cli(config: &DaemonConfig, rest: &[String]) -> i32 {
    if rest.first().map(String::as_str) != Some("status") || rest.len() != 1 {
        eprintln!("usage: mae-daemon directory status");
        return 2;
    }
    let path = config
        .resolve_collab_data_dir()
        .join(directory::GRANTS_FILE);
    // Never created here: a file made by whoever runs this command could be
    // one the daemon's account cannot open.
    if !path.is_file() {
        eprintln!(
            "error: {} does not exist: the sync has never run here",
            path.display()
        );
        return 1;
    }
    let grants = match GrantStore::open(&path) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("error: {}: {e}", path.display());
            return 1;
        }
    };
    let now = directory::unix_now();
    let (health, rows) = match (grants.health(now), grants.grants()) {
        (Ok(h), Ok(r)) => (h, r),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("error: {}: {e}", path.display());
            return 1;
        }
    };
    let mut per_kb = std::collections::BTreeMap::<String, usize>::new();
    for g in &rows {
        *per_kb.entry(g.kb_id.clone()).or_default() += 1;
    }
    let log = grants.check();
    let out = json!({
        "configured": config.directory.configured(),
        "healthy": health.healthy,
        "last_run_id": health.last_run_id,
        "last_pass_at": health.last_pass_at,
        "last_ok": health.last_ok,
        "last_error": health.last_error,
        "since_last_ok_secs": health.since_last_ok_secs,
        "source_age_secs": health.source_age_secs,
        "source_sha256": health.source_sha256,
        "grants": per_kb,
        "log": match &log {
            Ok(n) => json!({"entries": n, "ok": true}),
            Err(e) => json!({"ok": false, "error": e}),
        },
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    i32::from(!(health.healthy && log.is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mae_daemon::directory::store::Grant;
    use mae_daemon::directory::{Change, SourceError};

    fn health(healthy: bool) -> directory::Health {
        directory::Health {
            healthy,
            last_run_id: Some("r".into()),
            last_pass_at: Some(1),
            last_ok: healthy,
            last_error: None,
            since_last_ok_secs: Some(5),
            source_age_secs: Some(30),
            source_sha256: Some("ab".into()),
        }
    }

    fn change(action: &'static str, sub: &str) -> Change {
        Change {
            action,
            grant: Grant {
                kb_id: "kb-a".into(),
                issuer: "https://idp.example/".into(),
                subject: sub.into(),
                group_id: "readers".into(),
            },
        }
    }

    fn outcome(changes: Vec<Change>, error: Option<SourceError>) -> PassOutcome {
        PassOutcome {
            run_id: "run-1".into(),
            at: 1,
            error,
            source_sha256: Some("ab".into()),
            source_mtime: Some(1),
            changes,
            absent_groups: Vec::new(),
        }
    }

    /// Each grant and revocation is its own event, by the sync's actor, on
    /// its KB, naming the run and the file it came from.
    #[test]
    fn every_change_is_an_event_by_the_sync() {
        let o = outcome(
            vec![change("grant", "alice"), change("revoke", "bob")],
            None,
        );
        let evs = pass_events(&o, &health(true), false, 7);
        let actions: Vec<_> = evs.iter().map(|e| e.detail["action"].clone()).collect();
        assert_eq!(
            actions,
            vec!["member.grant", "member.revoke", "directory.pass"]
        );
        for ev in &evs {
            assert_eq!(ev.kind, EventKind::Admin);
            assert_eq!(ev.principal.id.as_deref(), Some(directory::ACTOR));
            assert_eq!(ev.detail["run_id"], "run-1");
            assert_eq!(ev.detail["source_sha256"], "ab");
        }
        assert_eq!(evs[0].kb_id.as_deref(), Some("kb-a"));
        assert_eq!(evs[0].detail["sub"], "alice");
        assert_eq!(evs[2].detail["source_age_secs"], 30);
        assert_eq!(evs[2].detail["since_last_ok_secs"], 5);
    }

    /// A quiet pass records nothing; a refused one, or one that flips the
    /// grants on or off, records its pass.
    /// `directory status` exits 1 on a row the log does not account for, so
    /// a monitor alerting on its exit pages someone for an injected grant;
    /// and 0 on the same store before the row was written.
    #[test]
    fn status_fails_on_a_row_the_log_does_not_account_for() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let file = dir.path().join("groups.json");
        let body = json!({"schema": 1, "groups": {"readers": [{"iss": "https://idp.example", "sub": "alice"}]}});
        std::fs::write(&file, body.to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut config = DaemonConfig::default();
        config.collab.storage.data_dir = Some(dir.path().join("collab"));
        config.directory = directory::DirectorySettings {
            source: Default::default(),
            file: Some(file),
            interval_secs: Some(60),
            max_source_age_secs: Some(3600),
            kbs: [("kb-a".to_string(), vec!["readers".to_string()])].into(),
        };
        let db = config
            .resolve_collab_data_dir()
            .join(directory::GRANTS_FILE);
        let store = GrantStore::open(&db).unwrap();
        directory::run_pass(&store, &config.directory, directory::unix_now()).unwrap();
        let status = || run_cli(&config, &["status".to_string()]);
        assert_eq!(status(), 0, "a good pass and a consistent log");

        let raw = sqlite::Connection::open(&db).unwrap();
        raw.execute(
            "INSERT INTO directory_readers (kb_id, issuer, subject, group_id, run_id, granted_at) \
             VALUES ('kb-a', 'https://idp.example', 'mallory', 'readers', 'forged', 0)",
        )
        .unwrap();
        assert_eq!(status(), 1, "a row the log does not account for");
    }

    #[test]
    fn a_pass_that_failed_before_its_outcome_is_still_an_event() {
        let ev = failure_event("store_failed", "disk full", true, 7);
        assert_eq!(ev.detail["action"], "directory.pass");
        assert_eq!(ev.detail["healthy"], false);
        assert_eq!(ev.outcome_kind.as_deref(), Some("store_failed"));
        assert!(matches!(ev.result, OutcomeResult::Refused));
        assert_eq!(ev.principal.id.as_deref(), Some(directory::ACTOR));
    }

    #[test]
    fn only_a_pass_worth_recording_is_recorded() {
        assert!(pass_events(&outcome(vec![], None), &health(true), false, 7).is_empty());
        let flipped = pass_events(&outcome(vec![], None), &health(true), true, 7);
        assert_eq!(flipped.len(), 1);
        let refused = pass_events(
            &outcome(vec![], Some(SourceError::NotRegular)),
            &health(false),
            false,
            7,
        );
        assert_eq!(refused[0].result, OutcomeResult::Refused);
        assert_eq!(refused[0].outcome_kind.as_deref(), Some("not_regular"));
        assert_eq!(refused[0].detail["healthy"], false);
    }
}
