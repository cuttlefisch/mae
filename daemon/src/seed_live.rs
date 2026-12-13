//! `kb seed --update` against a RUNNING daemon (G1.1a): the command hands its
//! arguments to the daemon over the operator socket, and the daemon runs the
//! update itself, so a mirror KB is refreshed without stopping the daemon and
//! every connected reader with it.
//!
//! - **One parser.** The CLI sends the arguments it was given, `--git` and
//!   `--attachments-manifest` made absolute; the daemon parses them with the command's own parser and
//!   checks, against its own configuration.
//! - **Only an update, and only on a read-only KB.** A first seed still runs
//!   with the daemon stopped. A live update needs the KB read-only (`kb
//!   set-writers --none`): nothing then edits a node between the update's
//!   check for edits outside the seed and its write. A dry run needs neither.
//! - **One at a time** per daemon.
//! - **Readers** read the store, so the next `kb/query` read answers from
//!   the new content. A connected collab session is sent nothing; it gets the
//!   new content when it next syncs.
//!
//! @ai-caution: [security] Operator-only, like every command on the operator
//! socket (CLAUDE.md principle #16): never reachable from the KB socket, a
//! listener, an MCP tool or a Scheme primitive.

use std::sync::Arc;

use mae_daemon::operator_socket::{SeedCall, SeedRunner};
use serde_json::{json, Value};

use crate::config::DaemonConfig;
use crate::seed_apply_cli::{update_dry_run_on, update_on, Report, StoreAt};

/// One live seed update per daemon.
static LIVE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The runner the daemon gives its operator socket.
pub(crate) fn live_runner(config: DaemonConfig) -> SeedRunner {
    let config = Arc::new(config);
    Arc::new(move |call: SeedCall| {
        let config = Arc::clone(&config);
        Box::pin(async move {
            let r = run_live(&LIVE, &config, call).await;
            json!({"exit": r.exit, "stdout": r.stdout, "stderr": r.stderr})
        })
    })
}

/// Run `kb seed` with `call.args` (what follows `seed`) inside the daemon,
/// unless `one` says another is running.
pub(crate) async fn run_live(
    one: &tokio::sync::Mutex<()>,
    config: &DaemonConfig,
    call: SeedCall,
) -> Report {
    let Ok(_one) = one.try_lock() else {
        return Report::error(1, "another seed update is running on this daemon");
    };
    let args = match crate::seed_cli::parse(&call.args) {
        Ok(a) => a,
        Err(e) => return Report::error(2, &e),
    };
    if !args.update {
        return Report::error(
            1,
            "only `kb seed --update` runs on a running daemon; a first seed runs with it stopped",
        );
    }
    if args.dry_run {
        return Report::of_dry_run(
            update_dry_run_on(config, &args, StoreAt::Live(&call.store)).await,
        );
    }
    let kb = args.kb_id.as_deref().unwrap_or_default();
    // The update writes through the pin, so it holds until the update
    // returns: nothing makes the KB writable meanwhile.
    let pin = match call.store.pin_read_only(kb).await {
        Ok(Some(pin)) => pin,
        Ok(None) => {
            return Report::error(
                1,
                &format!(
                    "KB '{kb}' is not read-only: a running daemon updates only a read-only KB, \
                     so nothing edits it during the update (`mae-daemon kb set-writers \
                     --kb-id {kb} --none`), or stop the daemon"
                ),
            )
        }
        Err(e) => return Report::error(1, &format!("whether KB '{kb}' is read-only: {e}")),
    };
    let result = update_on(config, &args, StoreAt::Pinned(&pin), &call.os_user).await;
    Report::of_update(kb, result)
}

/// Run `kb seed` (its arguments `raw`) on the daemon that is running, if one
/// is: the exit code, or `None` when no daemon answers on the operator
/// socket, so the command runs here instead.
pub(crate) async fn run_on_daemon(config: &DaemonConfig, raw: &[String]) -> Option<i32> {
    let args = match absolute_git(raw) {
        Ok(a) => a,
        Err(e) => return Some(Report::error(2, &e).print()),
    };
    let path = mae_daemon::operator_socket::path(&config.effective_data_dir());
    let params = json!({"args": args, "os_user": mae_daemon::operator_user::name()});
    let wait = mae_daemon::operator_socket::SEED_WAIT;
    match mae_daemon::operator_socket::request_waiting(&path, "kb.seed_update", params, wait).await
    {
        Ok(None) => None,
        Ok(Some(v)) => Some(report_of(&v).print()),
        Err(e) => Some(Report::error(1, &e).print()),
    }
}

/// The daemon's answer as a report; an answer of another shape is an error.
fn report_of(v: &Value) -> Report {
    let text = |k: &str| v[k].as_str().map(str::to_string);
    match (v["exit"].as_i64(), text("stdout"), text("stderr")) {
        (Some(exit), Some(stdout), Some(stderr)) => Report {
            exit: i32::try_from(exit).unwrap_or(1),
            stdout,
            stderr,
        },
        _ => Report::error(1, "the daemon answered something other than a report"),
    }
}

/// The arguments that name a path the daemon reads.
const PATH_FLAGS: &[&str] = &["--git", "--attachments-manifest"];

/// `raw` with every path argument ([`PATH_FLAGS`]) made absolute against
/// this process's directory, which the daemon's is not.
pub(crate) fn absolute_git(raw: &[String]) -> Result<Vec<String>, String> {
    let abs = |flag: &str, v: &str| {
        std::path::absolute(v)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| format!("{flag} {v}: {e}"))
    };
    let mut out = Vec::with_capacity(raw.len());
    let mut it = raw.iter();
    while let Some(a) = it.next() {
        let joined = PATH_FLAGS
            .iter()
            .find_map(|f| a.strip_prefix(&format!("{f}=")).map(|v| (*f, v)));
        if PATH_FLAGS.contains(&a.as_str()) {
            out.push(a.clone());
            if let Some(v) = it.next() {
                out.push(abs(a, v)?);
            }
        } else if let Some((flag, v)) = joined {
            out.push(format!("{flag}={}", abs(flag, v)?));
        } else {
            out.push(a.clone());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(store: &Arc<mae_daemon::doc_store::DocStore>, a: &[&str]) -> SeedCall {
        SeedCall {
            args: args(a),
            os_user: "op".into(),
            store: Arc::clone(store),
        }
    }

    /// What the daemon refuses before it reads anything: a second update
    /// while one runs, a first seed (the CLI never sends one, but the socket
    /// takes any arguments), and arguments the command would refuse.
    #[tokio::test]
    async fn the_daemon_refuses_a_second_update_a_first_seed_and_bad_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        let config = crate::tests::isolated(tmp.path());
        let store = Arc::new(mae_daemon::doc_store::DocStore::new(
            Arc::new(mae_daemon::storage::SqliteBackend::open_memory().unwrap()),
            500,
        ));
        let update = ["--update", "--git", "/r", "--rev", "v1", "--kb-id", "k"];
        let first = [
            "--git",
            "/r",
            "--rev",
            "v1",
            "--kb-id",
            "k",
            "--plan-hash",
            "h",
        ];
        let one = tokio::sync::Mutex::new(());
        let held = one.lock().await;
        let r = run_live(&one, &config, call(&store, &update)).await;
        assert!(
            r.exit == 1 && r.stderr.contains("another seed update"),
            "{}",
            r.stderr
        );
        drop(held);
        let r = run_live(&one, &config, call(&store, &first)).await;
        assert!(
            r.exit == 1 && r.stderr.contains("first seed"),
            "{}",
            r.stderr
        );
        let r = run_live(&one, &config, call(&store, &["--update", "--bogus"])).await;
        assert_eq!(r.exit, 2, "{}", r.stderr);
    }

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Both forms of `--git` and `--attachments-manifest` become absolute,
    /// against this process's directory; every other argument, a
    /// `--git`-like value among them, is sent as given.
    #[test]
    fn git_paths_are_made_absolute_and_nothing_else_changes() {
        let here = std::env::current_dir().unwrap();
        let rel = here.join("repo").to_string_lossy().into_owned();
        let out = absolute_git(&args(&[
            "--update", "--git", "repo", "--rev", "--git=x", "--kb-id", "k",
        ]))
        .unwrap();
        assert_eq!(
            out,
            args(&["--update", "--git", &rel, "--rev", "--git=x", "--kb-id", "k"])
                .into_iter()
                .map(|a| match a.as_str() {
                    "--git=x" => format!("--git={}", here.join("x").to_string_lossy()),
                    _ => a,
                })
                .collect::<Vec<_>>()
        );
        let out = absolute_git(&args(&["--git=/abs/repo", "--rev", "v1"])).unwrap();
        assert_eq!(out, args(&["--git=/abs/repo", "--rev", "v1"]));
        let out = absolute_git(&args(&[
            "--attachments-manifest",
            "reg.json",
            "--attachments-manifest=r2.json",
        ]))
        .unwrap();
        let at = |p: &str| here.join(p).to_string_lossy().into_owned();
        assert_eq!(
            out,
            vec![
                "--attachments-manifest".to_string(),
                at("reg.json"),
                format!("--attachments-manifest={}", at("r2.json")),
            ]
        );
    }
}
