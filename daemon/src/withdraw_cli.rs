//! `mae-daemon kb withdraw|restore --kb-id <id> --reason <text>` (G3.3): the
//! operator takes a KB off this server, or puts it back. While withdrawn,
//! every request that reaches it is refused `kb_withdrawn`, over HTTPS, the
//! WebSocket and the collab socket alike; a caller who could not read it
//! before gets the same answer as before.
//!
//! Each act is recorded in the activity record (ADR-120) BEFORE it runs, so
//! an act the record cannot hold does not run, as `activity export` records
//! itself; its outcome is recorded after. With `[activity]` disabled there is
//! no record to write, and the act runs.
//!
//! @ai-caution: [security] Operator-only, like `kb set-writers`. Never an MCP
//! tool or an agent-reachable RPC (CLAUDE.md principle #16).

use mae_daemon::activity as act;
use mae_daemon::activity::event::{Event, EventKind, OutcomeResult, Principal, Transport};
use mae_daemon::activity::store::{ActivityDb, Entry};
use serde_json::json;

use crate::config::DaemonConfig;

const USAGE: &str = "usage: mae-daemon kb withdraw --kb-id <id> --reason <text>\n\
     \x20      mae-daemon kb restore  --kb-id <id> --reason <text>\n\
     withdraw takes the KB off this server: every request that reaches it is refused (kind\n\
     kb_withdrawn), by its owner and members alike, over HTTPS, the WebSocket and the collab\n\
     socket; one who could not read it gets the answer it got before. Its documents, history,\n\
     attachments and backups are untouched. restore serves it again at once. The reason (at\n\
     most 500 characters) is recorded with the change and in the activity record, which must\n\
     accept the act before it runs.";

#[derive(Debug, PartialEq, Eq)]
struct Args {
    kb_id: String,
    withdrawn: bool,
    reason: String,
}

/// Parse strictly: `--kb-id` and `--reason` once each, unknown flags refused.
fn parse(withdrawn: bool, rest: &[String]) -> Result<Args, String> {
    let (mut kb_id, mut reason) = (None, None);
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let slot = match name {
            "--kb-id" => &mut kb_id,
            "--reason" => &mut reason,
            _ => return Err(format!("unknown argument '{arg}'")),
        };
        let value = match inline {
            Some(v) => v,
            None => it.next().cloned().ok_or(format!("{name} needs a value"))?,
        };
        if slot.replace(value).is_some() {
            return Err(format!("{name} is given more than once"));
        }
    }
    let kb_id = kb_id
        .filter(|k| !k.is_empty())
        .ok_or("--kb-id is required")?;
    let reason = reason.ok_or("--reason is required")?;
    if !mae_daemon::collab_handler::valid_reason(&reason) {
        return Err(format!(
            "--reason must be text of at most {} characters, with no control characters",
            mae_daemon::collab_handler::MAX_REASON_CHARS
        ));
    }
    Ok(Args {
        kb_id,
        withdrawn,
        reason,
    })
}

/// Exit code: 0 OK, 1 refused or failed, 2 usage.
pub(crate) async fn run(config: &DaemonConfig, withdrawn: bool, rest: &[String]) -> i32 {
    let args = match parse(withdrawn, rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n{USAGE}");
            return 2;
        }
    };
    let os_user = mae_daemon::operator_user::name();
    let record = match Record::open(config) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}; nothing was changed");
            return 1;
        }
    };
    if let Err(e) = record.append(event(&args, &os_user, None)) {
        eprintln!("error: the activity record did not accept this act, so it does not run: {e}");
        return 1;
    }
    let outcome = execute(config, &args, &os_user).await;
    if let Err(e) = record.append(event(&args, &os_user, Some(&outcome))) {
        eprintln!("warning: the outcome was not recorded in the activity record: {e}");
    }
    match outcome {
        Ok(out) => {
            println!("{out}");
            0
        }
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}

/// `kb export` of a withdrawn KB: the operator's own tools still read it
/// (withdrawal is about readers, not erasure), but the export is recorded in
/// the activity record before it runs, and refused if it cannot be. Returns
/// the note the export prints.
pub(crate) fn record_withdrawn_export(
    config: &DaemonConfig,
    kb_id: &str,
    out: &std::path::Path,
) -> Result<String, String> {
    let record = Record::open(config)?;
    let mut ev = Event::new(EventKind::Admin, act::now_us(), Transport::Cli);
    ev.principal = Principal::operator(&mae_daemon::operator_user::name());
    ev.kb_id = Some(kb_id.to_string());
    ev.route = Some("kb export".into());
    ev.detail = json!({"action": "kb.export", "withdrawn": true, "out": out.display().to_string()});
    record.append(ev).map_err(|e| {
        format!("the activity record did not accept this export, so it does not run: {e}")
    })?;
    Ok(format!(
        "KB '{kb_id}' is withdrawn from this server: no client may read it (`mae-daemon kb \
         restore` serves it again); this export is recorded in the activity record"
    ))
}

/// The activity record this act goes in, or none when `[activity]` is off.
struct Record(Option<std::path::PathBuf>);

impl Record {
    fn open(config: &DaemonConfig) -> Result<Self, String> {
        if !config.activity.enabled {
            return Ok(Record(None));
        }
        let path = crate::activity_cli::db_path(config);
        if !path.is_file() {
            return Err(format!(
                "the activity record is enabled but does not exist at {}; start the daemon once",
                path.display()
            ));
        }
        Ok(Record(Some(path)))
    }

    fn append(&self, ev: Event) -> Result<(), String> {
        let Some(path) = &self.0 else {
            return Ok(());
        };
        ActivityDb::open(path)
            .and_then(|db| db.append(&[Entry::of(ev)]))
            .map(drop)
            .map_err(|e| e.to_string())
    }
}

/// The act (`outcome` `None`, recorded before it runs) or its outcome.
fn event(a: &Args, os_user: &str, outcome: Option<&Result<String, String>>) -> Event {
    let action = if a.withdrawn {
        "kb.withdraw"
    } else {
        "kb.restore"
    };
    let mut ev = Event::new(EventKind::Admin, act::now_us(), Transport::Cli);
    ev.principal = Principal::operator(os_user);
    ev.kb_id = Some(a.kb_id.clone());
    ev.route = Some(format!("kb {}", action.trim_start_matches("kb.")));
    let phase = match outcome {
        None => "requested",
        Some(Ok(_)) => "done",
        Some(Err(_)) => "failed",
    };
    if let Some(Err(e)) = outcome {
        ev.result = OutcomeResult::Refused;
        ev.outcome_kind = Some("not_changed".into());
        ev.detail = json!({"action": action, "phase": phase, "reason": a.reason, "error": e});
    } else {
        let changed = outcome
            .and_then(|o| o.as_ref().ok())
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .map(|v| v["changed"].clone());
        ev.detail =
            json!({"action": action, "phase": phase, "reason": a.reason, "changed": changed});
    }
    ev
}

/// Through the running daemon's operator socket, or, with it stopped, in the
/// store directly.
async fn execute(config: &DaemonConfig, a: &Args, os_user: &str) -> Result<String, String> {
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let params = json!({
        "kb_id": a.kb_id,
        "withdrawn": a.withdrawn,
        "reason": a.reason,
        "os_user": os_user,
    });
    if let Some(r) = mae_daemon::operator_socket::request(&path, "kb.withdraw", params).await? {
        return Ok(r.to_string());
    }
    let store = crate::seed_apply_cli::open_exclusive(config)?;
    let r = mae_daemon::collab_handler::operator_set_withdrawn(
        &store.doc_store,
        &a.kb_id,
        a.withdrawn,
        os_user,
        &a.reason,
    )
    .await?;
    Ok(r.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn arguments_are_parsed_strictly() {
        let a = parse(true, &v(&["--kb-id", "k", "--reason=legal hold"])).unwrap();
        assert_eq!(
            a,
            Args {
                kb_id: "k".into(),
                withdrawn: true,
                reason: "legal hold".into()
            }
        );
        for bad in [
            &["--kb-id", "k"][..],
            &["--reason", "r"],
            &["--kb-id", "k", "--reason", "r", "--force"],
            &["--kb-id", "k", "--kb-id", "j", "--reason", "r"],
            &["--kb-id", "k", "--reason", "  "],
            &["--kb-id", "k", "--reason", "a\nb"],
            &["--kb-id", "", "--reason", "r"],
        ] {
            assert!(parse(false, &v(bad)).is_err(), "{bad:?}");
        }
        let long = "x".repeat(501);
        assert!(parse(true, &v(&["--kb-id", "k", "--reason", &long])).is_err());
        assert!(parse(true, &v(&["--kb-id", "k", "--reason", &long[..500]])).is_ok());
    }
}
