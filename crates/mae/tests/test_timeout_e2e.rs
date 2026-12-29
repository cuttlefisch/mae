//! `mae --test FILE --test-timeout SECS` ends a run that outlives SECS as
//! TAP's `Bail out!` with exit 1, even when a test loops in the VM and never
//! yields. The mutation tool's Scheme runner depends on it: without it, a
//! mutant that made a Scheme test hang held its queue slot for the job's
//! whole time limit.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the test waits for mae to end on its own before it kills it and
/// fails. This bounds liveness, not speed: the run under test has a 2 s limit,
/// and nothing here compares durations.
const GIVE_UP: Duration = Duration::from_secs(120);

fn probe(dir: &std::path::Path) -> std::path::PathBuf {
    let f = dir.join("timeout_probe.scm");
    std::fs::write(
        &f,
        r#"(describe-group "spin"
  (lambda ()
    (it-test "first" (lambda () (should-equal 1 1)))
    (it-test "forever" (lambda () (let loop () (loop))))))
"#,
    )
    .unwrap();
    f
}

#[test]
fn a_test_that_never_returns_is_bailed_out_at_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let f = probe(dir.path());
    let mut child = Command::new(env!("CARGO_BIN_EXE_mae"))
        .arg("--test")
        .arg(&f)
        .arg("--clean")
        .args(["--test-timeout", "2"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run mae --test");
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > GIVE_UP {
            let _ = child.kill();
            let _ = child.wait();
            panic!("--test-timeout 2 did not end a run that loops forever");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    assert_eq!(status.code(), Some(1), "{stdout}");
    assert!(
        stdout.contains("Bail out! the test run exceeded --test-timeout 2s"),
        "{stdout}"
    );
    // Not asserted: that "ok 1 - spin > first" precedes the bail-out. The
    // limit covers the whole run, startup included, and on a loaded runner
    // startup alone can pass 2 s, so that order is timing, not behaviour.
    assert!(
        !stdout.contains("not ok"),
        "a hang is not a failure: {stdout}"
    );
}

#[test]
fn a_timeout_that_is_not_a_positive_number_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let f = probe(dir.path());
    for bad in ["0", "-1", "soon"] {
        let tmpdir = tempfile::tempdir().unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mae"))
            .env("TMPDIR", tmpdir.path())
            .arg("--test")
            .arg(&f)
            .arg("--clean")
            .args(["--test-timeout", bad])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "--test-timeout {bad}");
        let left: Vec<_> = std::fs::read_dir(tmpdir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(
            left.is_empty(),
            "a refused run left its sandbox behind: {left:?}"
        );
    }
}
