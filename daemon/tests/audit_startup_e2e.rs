#![cfg(unix)]
//! An `[audit]` that names an auditor the daemon cannot record, or a blank
//! group, refuses to start the daemon and fails `--check-config` (ADR-117 D9):
//! the real binary, against real configuration files. Kills: dropping either
//! call of the check.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

fn config(dir: &Path, groups: &str, activity: bool) -> String {
    let path: PathBuf = dir.join("daemon.toml");
    std::fs::write(
        &path,
        format!(
            "socket = \"{d}/kb.sock\"\ndata_dir = \"{d}/data\"\n\n\
             [collab]\nbind = \"127.0.0.1:0\"\n\n\
             [audit]\ngroups = {groups}\n\n\
             [activity]\nenabled = {activity}\n",
            d = dir.display(),
        ),
    )
    .unwrap();
    path.display().to_string()
}

fn daemon(dir: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .args(args)
        .env("HOME", dir)
        .env("XDG_RUNTIME_DIR", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data-home"))
        .env_remove("MAE_DAEMON_CONFIG")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

/// Run to exit, failing rather than hanging if the daemon starts serving.
fn run_to_exit(mut child: Child) -> Output {
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the daemon kept running with an [audit] it must refuse");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

fn refused(dir: &Path, args: &[&str], heading: &str, problem: &str) {
    let out = run_to_exit(daemon(dir, args));
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{args:?}: {err}");
    assert!(err.contains(heading), "{args:?}: {err}");
    assert!(err.contains(problem), "{args:?}: {err}");
}

fn refused_by_both(groups: &str, activity: bool, problem: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path(), groups, activity);
    let start = ["--config", &cfg];
    refused(tmp.path(), &start, "Error: invalid [audit]", problem);
    // Refused before anything was served.
    assert!(!tmp.path().join("kb.sock").exists());
    let check = ["--check-config", "--config", &cfg];
    refused(tmp.path(), &check, "Audit configuration issues", problem);
}

#[test]
fn an_auditor_without_the_activity_record_refuses_the_daemon() {
    refused_by_both("[\"mae-auditors\"]", false, "[activity]");
}

#[test]
fn a_blank_audit_group_refuses_the_daemon() {
    for groups in ["[\"\"]", "[\"mae-auditors\", \"  \"]"] {
        refused_by_both(groups, true, "blank group name");
    }
}

/// The control: with the record on, the same group passes the check and the
/// daemon serves, so the refusals above are the `[audit]` check's.
#[test]
fn an_auditor_with_the_activity_record_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path(), "[\"mae-auditors\"]", true);
    let out = run_to_exit(daemon(tmp.path(), &["--check-config", "--config", &cfg]));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");

    let mut child = daemon(tmp.path(), &["--config", &cfg]);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut up = false;
    while !up && Instant::now() < deadline && child.try_wait().unwrap().is_none() {
        up = std::os::unix::net::UnixStream::connect(tmp.path().join("kb.sock")).is_ok();
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    assert!(up, "{}", String::from_utf8_lossy(&out.stderr));
}
