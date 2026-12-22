//! The activity record's place in the daemon's life (ADR-120 D10, D11) and
//! its operator commands (D8, D13):
//!
//! ```text
//! mae-daemon activity status [--json]
//! mae-daemon activity export [--principal ID] [--kb ID] [--kind K]
//!                            [--outcome ok|refused|error|KIND] [--session ID]
//!                            [--since T] [--until T] [--no-proof] --out FILE
//! mae-daemon activity verify [--in FILE --key KEY] [--key KEY] [--against FILE]
//! mae-daemon activity head
//! ```
//!
//! `verify` without `--in` checks the stored record itself, indexed columns
//! included, and its heads under `--key` or else the daemon's own key; with
//! `--in`, an export, with no daemon configuration or database, under the
//! `--key` it must be given (D8). `--against` checks the record against head
//! lines kept off the host (D13). `head` signs a head if any event is newer
//! than the latest, and prints the latest head's line for each chain.
//!
//! `verify` exits 0 verified; 1 when a chain, a row or a head fails, or a kept
//! head disagrees; 2 on a usage error; 3 when nothing failed and the record is
//! still not verified: no key, or events past the latest head by more than
//! twice `head_interval_secs` (D7's accepted window is one interval and a
//! batch), which a rewrite after deleting the heads would also look like.
//!
//! @ai-caution: [security] Principle #16: these are the only readers, and
//! they run on the host as the operator. No editor tool, Scheme primitive,
//! command or MCP method reaches them, and `daemon/activity_status` on the KB
//! socket reports counters and chain tips only, never an event.

use std::path::PathBuf;
use std::sync::Arc;

use mae_daemon::activity as act;
use mae_daemon::activity::event::Chain;
use mae_daemon::activity::event::{Event, EventKind, Principal, Transport};
use mae_daemon::activity::export::{self, Filter, Keys};
use mae_daemon::activity::head::{self, SignedHead};
use mae_daemon::activity::session::{self, SessionKey};
use mae_daemon::activity::store::{ActivityDb, Entry};
use mae_daemon::activity::writer::{self, ActivityRecord};
use serde_json::{json, Value};

use crate::config::DaemonConfig;

/// `activity.db`'s path for this instance (D3: beside `state.db`).
pub(crate) fn db_path(config: &DaemonConfig) -> PathBuf {
    config.collab_data_dir().join(act::DB_FILE)
}

/// What `--check-config` reports about `[activity]`: problems stop the daemon.
pub(crate) fn check(config: &DaemonConfig) -> (Vec<String>, Vec<String>) {
    let a = &config.activity;
    let mut warnings = Vec::new();
    if config.oauth.enabled && !a.enabled {
        warnings.push(
            "the HTTPS listener is on and [activity] enabled is false: requests are not recorded"
                .to_string(),
        );
    }
    let key = config
        .collab
        .auth
        .identity_dir()
        .map(|d| d.join("id_ed25519"));
    if a.enabled && !key.as_ref().is_some_and(|k| k.is_file()) {
        warnings.push(format!(
            "[activity] is on and there is no daemon identity key{}: its heads will not be \
             signed (ADR-120 D7); create one with `mae-daemon identity`",
            key.map(|k| format!(" at {}", k.display()))
                .unwrap_or_default()
        ));
    }
    (a.problems(), warnings)
}

/// Start the record when enabled (D11). A setting under its floor stops the
/// daemon. With the record off and a record on disk, one `record_disabled`
/// event is appended and nothing more. `None` when the record is off.
pub(crate) async fn start(config: &DaemonConfig) -> Option<Arc<ActivityRecord>> {
    let settings = config.activity.clone();
    let path = db_path(config);
    let identity = signing_identity(config);
    if !settings.enabled {
        if path.is_file() {
            append_once(
                &path,
                Event::daemon(EventKind::RecordDisabled, act::now_us()),
                identity.as_deref(),
            );
        }
        return None;
    }
    let problems = settings.problems();
    if !problems.is_empty() {
        for p in &problems {
            tracing::error!(problem = %p, "activity configuration error");
            eprintln!("Error: {p}");
        }
        std::process::exit(1);
    }
    let key_path = config.collab_data_dir().join(act::SESSION_KEY_FILE);
    let key = match SessionKey::load_or_create(&key_path) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("Error: activity session key: {e}");
            tracing::error!(error = %e, "activity session key unusable; not starting");
            std::process::exit(1);
        }
    };
    let previous = read_previous(&path);
    let signing = identity.map(|identity| writer::Signing {
        identity,
        // D13: outside the log formatter, so a collector reads it as is.
        lines: Box::new(std::io::stdout()),
    });
    let record = ActivityRecord::start_with(
        &path,
        settings.clone(),
        key,
        writer::json_sink(&settings),
        writer::SINK_QUEUE_BATCHES,
        signing,
    );
    let mut opening = vec![Entry::of(writer::daemon_start_event(
        &settings,
        crate::VERSION,
        record.status().tips.as_ref(),
    ))];
    if let Some(prev) = previous.retention.filter(|r| *r != settings.retention()) {
        let mut ev = Event::daemon(EventKind::ConfigChanged, act::now_us());
        ev.detail = json!({"retention": {"from": prev, "to": settings.retention()}});
        opening.push(Entry::of(ev));
    }
    // Queued, not awaited: a record that cannot open yet commits these once
    // it can, and never stores them as refused.
    for entry in opening {
        let _ = record.submit(entry).await;
    }
    if previous
        .oldest_days
        .is_some_and(|d| d >= act::DISPOSAL_WARNING_DAYS)
    {
        tracing::error!(
            days = previous.oldest_days,
            "activity record: the oldest event is near the end of its 365-day retention and \
             disposal (ADR-120 P3) is not built"
        );
    }
    spawn_coalesce_flush(Arc::clone(&record));
    tracing::info!(path = %path.display(), "activity record enabled");
    Some(record)
}

/// The daemon's identity key, which signs the record's heads (D7): the one at
/// `collab.auth.identity_dir`, never generated here. Without it the record
/// still records and chains every event, and says once that it is unsigned.
fn signing_identity(config: &DaemonConfig) -> Option<Arc<mae_mcp::identity::Identity>> {
    match crate::token_cli::load_identity(config) {
        Ok(id) => Some(Arc::new(id)),
        Err(e) => {
            if config.activity.enabled {
                tracing::error!(reason = %e, "{}", writer::LOG_UNSIGNED);
            }
            None
        }
    }
}

/// Clean shutdown (D10): flush the coalesced windows, then `daemon_stop`.
pub(crate) async fn stop(record: &ActivityRecord) {
    record
        .shutdown(Event::daemon(EventKind::DaemonStop, act::now_us()))
        .await;
}

/// D6: each window's count is queued as it ends, each sweep bounded by the
/// commit timeout (`ActivityRecord::flush_coalesced`).
fn spawn_coalesce_flush(record: Arc<ActivityRecord>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            tick.tick().await;
            record.flush_coalesced(act::now_us()).await;
            // D7: an idle record still signs its last events.
            record.tick();
        }
    });
}

#[derive(Default)]
struct Previous {
    retention: Option<Value>,
    oldest_days: Option<i64>,
}

fn read_previous(path: &std::path::Path) -> Previous {
    let Ok(db) = ActivityDb::open_read_only(path) else {
        return Previous::default();
    };
    let retention = db
        .latest_body_of(EventKind::DaemonStart)
        .ok()
        .flatten()
        .map(|b| b["detail"]["retention"].clone());
    let oldest_days = db
        .oldest_at()
        .ok()
        .flatten()
        .and_then(|a| act::parse_at(&a))
        .map(|us| (act::now_us() - us) / 86_400_000_000);
    Previous {
        retention,
        oldest_days,
    }
}

/// D11: `record_disabled`, then a head over it, and nothing more. The head's
/// lines go to stdout, as every head the daemon signs (D13).
fn append_once(path: &std::path::Path, ev: Event, signer: Option<&mae_mcp::identity::Identity>) {
    let sign = signer.map(|s| (s, act::now_us()));
    match ActivityDb::open(path).and_then(|db| db.append_signed(|| vec![Entry::of(ev)], sign)) {
        Ok((_, head)) => {
            match (head, signer) {
                (Ok(Some(head)), Some(s)) => {
                    for l in head.lines(&Chain::ALL, s) {
                        println!("{l}");
                    }
                }
                (Err(e), _) => tracing::error!(error = %e, "record_disabled has no head"),
                _ => {}
            }
            tracing::warn!("[activity] enabled is false: recorded record_disabled");
        }
        Err(e) => tracing::error!(error = %e, "could not record record_disabled"),
    }
}

/// Before a backup (D7: every backup includes a head): sign a head over the
/// record if any event is newer than the latest. Reports, never fails it.
pub(crate) fn sign_before_backup(config: &DaemonConfig) {
    let path = db_path(config);
    if !path.is_file() {
        return;
    }
    let identity = match crate::token_cli::load_identity(config) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("activity head: not signed (no daemon identity: {e})");
            return;
        }
    };
    let signed = ActivityDb::open(&path)
        .and_then(|db| db.append_signed(Vec::new, Some((&identity, act::now_us()))));
    match signed.and_then(|(_, head)| head) {
        Ok(Some(h)) => eprintln!("activity head: signed at gseq {}", h.head.gseq),
        Ok(None) => eprintln!("activity head: no event since the latest head"),
        Err(e) => eprintln!("activity head: not signed ({e})"),
    }
}

const USAGE: &str = "usage: mae-daemon activity status [--json]
       mae-daemon activity export [--principal ID] [--kb ID] [--kind K] [--outcome ok|refused|error|KIND]
                                  [--session ID] [--since T] [--until T] [--no-proof] --out FILE
       mae-daemon activity verify [--in FILE] [--key KEY] [--against FILE]
       mae-daemon activity head
--in needs --key: the daemon's public key (its id_ed25519.pub, or base64), from outside the file.
verify exits 0 verified; 1 a chain, a row or a head fails, or a kept head disagrees; 2 usage;
3 not verified: no key, or events no signed head covers beyond twice head_interval_secs.";

/// Whether this is `activity verify --in FILE`, which needs no configuration.
pub(crate) fn is_offline_verify(sub: Option<&str>, rest: &[String]) -> bool {
    sub == Some("activity")
        && rest.first().map(String::as_str) == Some("verify")
        && rest.iter().any(|a| a == "--in")
}

/// `mae-daemon activity …`. `config` is `None` only for an offline verify.
pub(crate) fn run(config: Option<&DaemonConfig>, rest: &[String]) -> i32 {
    let args = &rest[1.min(rest.len())..];
    match (rest.first().map(String::as_str), config) {
        (Some("verify"), _) if args.iter().any(|a| a == "--in") => verify_cmd(None, args),
        (Some("verify"), Some(c)) => verify_cmd(Some(c), args),
        (Some("head"), Some(c)) => head_cmd(c),
        (Some("status"), Some(c)) => status(c, args.iter().any(|a| a == "--json")),
        (Some("export"), Some(c)) => export_cmd(c, args),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// D13: exit 0 healthy, 1 unhealthy, 2 when the running daemon cannot be
/// reached. `--json` prints one object.
fn status(config: &DaemonConfig, as_json: bool) -> i32 {
    let mut client = mae_mcp::daemon_client::DaemonClient::new(&config.socket);
    client.set_timeout(std::time::Duration::from_secs(3));
    let answer = client.connect().map_err(|e| e.to_string()).and_then(|()| {
        client
            .call("daemon/activity_status", json!({}))
            .map_err(|e| e.to_string())
    });
    let s = match answer {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "activity status: the daemon is not answering on {}: {e}",
                config.socket.display()
            );
            return 2;
        }
    };
    let healthy = s["healthy"].as_bool() == Some(true);
    if as_json {
        println!("{s}");
    } else {
        let health = if healthy { "healthy" } else { "UNHEALTHY" };
        println!("activity record: {health} (enabled: {})", s["enabled"]);
        println!("  unavailable_total: {}", s["unavailable_total"]);
        println!("  queue_depth: {}", s["queue_depth"]);
        println!("  last_commit_age_ms: {}", s["last_commit_age_ms"]);
        println!("  last_head_age_s: {}", s["last_head_age_s"]);
        for k in STATUS_COUNTERS {
            println!("  {k}: {}", s[k]);
        }
        for c in ["long", "short"] {
            println!(
                "  {c}: seq {} {}",
                s["chains"][c]["seq"], s["chains"][c]["entry_hash"]
            );
        }
    }
    i32::from(!healthy)
}

/// The counters beside D13's fields: what the record's copies (heads, head
/// lines, the JSON-lines stream) failed to write. Each is still in the record.
const STATUS_COUNTERS: [&str; 4] = [
    "heads_failed",
    "head_lines_lost",
    "json_lines_failed",
    "json_lines_dropped",
];

/// The `daemon/activity_status` answer (D13's fields). `last_head_age_s` is
/// null before the first head, and always when the record has no key.
pub(crate) fn status_value(record: Option<&ActivityRecord>) -> Value {
    let Some(record) = record else {
        return json!({
            "enabled": false, "healthy": true, "unavailable_total": 0, "queue_depth": 0,
            "last_commit_age_ms": null, "last_head_age_s": null,
            "heads_failed": 0, "head_lines_lost": 0,
            "json_lines_failed": 0, "json_lines_dropped": 0,
            "chains": {"long": {"seq": null, "entry_hash": null},
                       "short": {"seq": null, "entry_hash": null}},
        });
    };
    let mut v = record.status().to_value();
    v["enabled"] = json!(true);
    v
}

/// D8: the export records its own run first, as a `read` by the operator,
/// then reads the record and writes the file.
fn export_cmd(config: &DaemonConfig, args: &[String]) -> i32 {
    let (filter, no_proof, out) = match parse_export(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("activity export: {e}\n{USAGE}");
            return 2;
        }
    };
    let path = db_path(config);
    if !path.is_file() {
        eprintln!("activity export: no record at {}", path.display());
        return 1;
    }
    let mut ev = Event::new(EventKind::Read, act::now_us(), Transport::Cli);
    ev.principal = Principal::operator(&mae_daemon::operator_user::name());
    ev.session = Some(session::random_id());
    ev.route = Some("activity export".into());
    ev.detail = json!({"filter": filter.to_value(), "no_proof": no_proof});
    // D7: a fresh head, in the transaction that records this run, so the
    // file ends at a head even while the daemon keeps appending.
    let identity = crate::token_cli::load_identity(config).ok();
    let sign = identity.as_ref().map(|i| (i, act::now_us()));
    let head = match ActivityDb::open(&path)
        .and_then(|db| db.append_signed(|| vec![Entry::of(ev)], sign))
    {
        Ok((_, Ok(head))) => head,
        // With a key the file is a keyed export, and verify holds it to end
        // at a fresh head (a cut one fails): so none is written without it.
        Ok((_, Err(e))) if identity.is_some() => {
            eprintln!("activity export: could not sign its fresh head, so it does not run: {e}");
            return 1;
        }
        // No identity: an unkeyed export, whose unsigned tail `verify --key`
        // refuses as not verified.
        Ok((_, Err(e))) => {
            eprintln!("activity export: no fresh head ({e}): `verify --key` will refuse this file's unsigned tail");
            None
        }
        Err(e) => {
            eprintln!("activity export: could not record this export, so it does not run: {e}");
            return 1;
        }
    };
    if identity.is_none() {
        eprintln!(
            "activity export: no daemon identity key, so no fresh head: `verify --key` will \
             refuse this file's unsigned tail"
        );
    }
    let opts = export::Options {
        no_proof,
        through: head.map(|h| h.head.gseq),
        daemon_key: identity.as_ref().map(|i| i.public().to_bytes()),
    };
    let written = ActivityDb::open_read_only(&path)
        .map_err(|e| e.to_string())
        .and_then(|db| export::export_to_file(&db, &filter, &opts, &out));
    match written {
        Ok(w) => {
            println!(
                "exported gseq {}..={}: {} event(s), {} omitted, to {}",
                w.from_gseq,
                w.to_gseq,
                w.events,
                w.omitted,
                out.display()
            );
            0
        }
        Err(e) => {
            eprintln!("activity export: {e}");
            1
        }
    }
}

fn parse_export(args: &[String]) -> Result<(Filter, bool, PathBuf), String> {
    let mut f = Filter::default();
    let mut no_proof = false;
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--principal" => f.principal = Some(value()?),
            "--kb" => f.kb = Some(value()?),
            "--kind" => {
                let k = value()?;
                EventKind::parse(&k).ok_or(format!("unknown kind {k:?}"))?;
                f.kind = Some(k);
            }
            "--outcome" => f.outcome = Some(value()?),
            "--session" => f.session = Some(value()?),
            "--since" => {
                let t = value()?;
                f.since = Some(export::parse_time(&t).ok_or(format!("not a time: {t:?}"))?);
            }
            "--until" => {
                let t = value()?;
                f.until = Some(export::parse_time(&t).ok_or(format!("not a time: {t:?}"))?);
            }
            "--no-proof" => no_proof = true,
            "--out" => out = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok((f, no_proof, out.ok_or("--out FILE is required")?))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct VerifyArgs {
    input: Option<PathBuf>,
    key: Option<String>,
    against: Option<PathBuf>,
}

/// `verify`'s arguments. `--in` needs `--key`: an export is checked only
/// under a key from outside it (D8).
fn parse_verify(args: &[String]) -> Result<VerifyArgs, String> {
    let mut a = VerifyArgs::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--in" => a.input = Some(value()?.into()),
            "--key" => a.key = Some(value()?),
            "--against" => a.against = Some(value()?.into()),
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    if a.input.is_some() && a.key.is_none() {
        return Err("--in needs --key".into());
    }
    Ok(a)
}

/// `verify`: an export (`--in`, offline) or the stored record. Exit 0 only
/// when the heads were checked under a key and everything held; the codes are
/// `export::exit_code`'s, listed in [`USAGE`].
fn verify_cmd(config: Option<&DaemonConfig>, args: &[String]) -> i32 {
    match verify_inner(config, args) {
        Ok(code) => code,
        Err((code, e)) => {
            eprintln!("activity verify: {e}");
            if code == export::VERIFY_USAGE {
                eprintln!("{USAGE}");
            }
            code
        }
    }
}

fn verify_inner(config: Option<&DaemonConfig>, args: &[String]) -> Result<i32, (i32, String)> {
    let a = parse_verify(args).map_err(|e| (export::VERIFY_USAGE, e))?;
    let key = match (&a.key, config) {
        (Some(k), _) => Some(head::parse_key(k).map_err(|e| (export::VERIFY_USAGE, e))?),
        // The stored record, checked under the daemon's own key.
        (None, Some(c)) => crate::token_cli::load_identity(c).ok().map(|i| i.public()),
        (None, None) => None,
    };
    let kept = match (&a.against, &key) {
        (None, _) => None,
        (Some(_), None) => {
            return Err((export::VERIFY_USAGE, "--against needs a key (--key)".into()))
        }
        (Some(p), Some(k)) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| (export::VERIFY_FAILED, format!("{}: {e}", p.display())))?;
            Some(
                head::read_kept(&text, k)
                    .map_err(|e| (export::VERIFY_FAILED, format!("{}: {e}", p.display())))?,
            )
        }
    };
    let keys = key.as_ref().map(|k| Keys {
        key: k,
        kept: kept.as_ref(),
    });
    let result = match (&a.input, config) {
        (Some(path), _) => {
            let f = std::fs::File::open(path)
                .map_err(|e| (export::VERIFY_FAILED, format!("{}: {e}", path.display())))?;
            export::verify_export(&mut std::io::BufReader::new(f), keys)
        }
        (None, Some(c)) => match ActivityDb::open_read_only(&db_path(c)) {
            Ok(db) => {
                let window = export::Window {
                    interval_secs: c.activity.head_interval_secs,
                    now_us: act::now_us(),
                };
                export::verify_db_within(&db, keys, window)
            }
            Err(e) => return Err((export::VERIFY_FAILED, e.to_string())),
        },
        (None, None) => return Err((export::VERIFY_USAGE, "nothing to verify".into())),
    };
    Ok(report(result, key.as_ref(), kept.is_some()))
}

fn report(
    r: Result<export::Verified, export::VerifyError>,
    key: Option<&mae_mcp::identity::PublicKey>,
    against: bool,
) -> i32 {
    let code = export::exit_code(&r, key.is_some());
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            let verdict = match code {
                export::NOT_VERIFIED => "NOT VERIFIED",
                _ => "FAILED",
            };
            eprintln!("{verdict}: {e}");
            return code;
        }
    };
    println!(
        "chains linear through gseq {} (long seq {}, short seq {}); {} event(s), {} stub(s)",
        v.last_gseq, v.long_seq, v.short_seq, v.events, v.omitted
    );
    let Some(key) = key else {
        println!("NOT VERIFIED: no key, so the heads were not checked (pass --key)");
        return code;
    };
    println!(
        "{} signed head(s) verify under key {}, the last at gseq {}",
        v.heads,
        head::key_id(&key.to_bytes()),
        v.last_head_gseq.map_or("-".into(), |g| g.to_string())
    );
    if let Some(g) = v.last_head_gseq.filter(|g| *g < v.last_gseq) {
        println!(
            "  gseq {}..={} are after the latest head: the chain alone covers them until the next",
            g + 1,
            v.last_gseq
        );
    }
    if against {
        println!("the record holds every tip the kept head lines name");
    } else {
        println!("not checked against a kept head (--against): a re-signed rewrite would pass");
    }
    println!("OK");
    code
}

/// `head`: sign a head if an event is newer than the latest, then print the
/// latest head's line for each chain (D7, D13), for the operator to keep off
/// the host. A stored head is printed only once it verifies under the key.
fn head_cmd(config: &DaemonConfig) -> i32 {
    let run = || -> Result<Vec<String>, String> {
        let identity = crate::token_cli::load_identity(config)?;
        let path = db_path(config);
        if !path.is_file() {
            return Err(format!("no record at {}", path.display()));
        }
        let db = ActivityDb::open(&path).map_err(|e| e.to_string())?;
        let signed = db
            .append_signed(Vec::new, Some((&identity, act::now_us())))
            .and_then(|(_, head)| head)
            .map_err(|e| e.to_string())?;
        let signed = match signed {
            Some(h) => h,
            None => {
                let s = db
                    .latest_head()
                    .map_err(|e| e.to_string())?
                    .ok_or("the record holds no event to sign")?;
                SignedHead::open(&s.canonical, &s.sig, &identity.public())
                    .map_err(|e| format!("the latest stored head: {e}"))?
            }
        };
        Ok(signed.lines(&Chain::ALL, &identity))
    };
    match run() {
        Ok(lines) => {
            for l in lines {
                println!("{l}");
            }
            0
        }
        Err(e) => {
            eprintln!("activity head: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// D8: an export is verified only under a key from outside it, so `--in`
    /// without `--key` is a usage error, never a chain-only pass.
    #[test]
    fn verify_arguments_are_parsed_strictly() {
        let a = parse_verify(&v(&["--in", "f", "--key", "k", "--against", "h"])).unwrap();
        assert_eq!(
            a,
            VerifyArgs {
                input: Some("f".into()),
                key: Some("k".into()),
                against: Some("h".into()),
            }
        );
        assert!(
            parse_verify(&v(&["--in", "f"])).is_err(),
            "--in needs --key"
        );
        assert!(
            parse_verify(&v(&["--key"])).is_err(),
            "a flag needs its value"
        );
        assert!(parse_verify(&v(&["--out", "x"])).is_err(), "unknown flags");
        assert_eq!(parse_verify(&[]).unwrap(), VerifyArgs::default());
        let code = verify_cmd(None, &v(&["--in", "f"]));
        assert_eq!(code, 2);
    }

    /// The counters beside D13's fields are in the answer whether or not the
    /// record is on, so a collector reads one shape.
    #[test]
    fn the_status_answer_carries_the_copy_counters() {
        let off = status_value(None);
        for k in STATUS_COUNTERS {
            assert_eq!(off[k], 0, "{k}: {off}");
        }
        assert!(USAGE.contains("3 not verified"), "{USAGE}");
    }

    /// A keyed export ends at a fresh head, and verify counts a keyed export
    /// without one as cut (a failure). So with a daemon identity loaded, an
    /// export whose fresh head cannot be stored does not run and writes no
    /// file; with no identity it is an unkeyed export, as before.
    #[test]
    fn an_export_whose_fresh_head_cannot_be_stored_does_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = DaemonConfig::default();
        config.collab.storage.data_dir = Some(dir.path().join("collab"));
        config.collab.auth.identity_dir = Some(dir.path().join("id").display().to_string());
        std::fs::create_dir_all(dir.path().join("collab")).unwrap();
        std::fs::create_dir_all(dir.path().join("id")).unwrap();
        let db = ActivityDb::open(&db_path(&config)).unwrap();
        db.append(&[Entry::of(Event::new(
            EventKind::Read,
            act::now_us(),
            Transport::Cli,
        ))])
        .unwrap();
        db.connection()
            .execute(
                "CREATE TRIGGER fail BEFORE INSERT ON heads \
                 BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
            )
            .unwrap();
        let out = dir.path().join("keyed.jsonl");
        let args = v(&["--out", out.to_str().unwrap()]);
        // No identity yet: an unkeyed export, written.
        assert_eq!(export_cmd(&config, &args), 0);
        assert!(out.exists());
        std::fs::remove_file(&out).unwrap();
        mae_mcp::identity::Identity::generate("daemon")
            .save(&dir.path().join("id"))
            .unwrap();
        assert_eq!(export_cmd(&config, &args), 1);
        assert!(!out.exists(), "no file without its fresh head");
    }
}
