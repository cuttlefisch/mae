//! `mae --test FILE --test-filter TEXT` runs only the tests whose
//! `group > step` name contains TEXT, reports the others as TAP skips, and
//! exits 2 when nothing matches. The flag used to be accepted and ignored,
//! so every filtered run ran everything.

use std::process::{Command, Output};

fn run(file: &std::path::Path, filter: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mae"))
        .arg("--test")
        .arg(file)
        .arg("--clean")
        .args(["--test-filter", filter])
        .output()
        .expect("run mae --test")
}

fn probe(dir: &std::path::Path) -> std::path::PathBuf {
    let f = dir.join("filter_probe.scm");
    std::fs::write(
        &f,
        r#"(describe-group "alpha"
  (lambda ()
    (it-test "one" (lambda () (should-equal 1 1)))
    (it-test "two" (lambda () (should-equal 2 2)))))
(describe-group "beta"
  (lambda ()
    (it-test "fails" (lambda () (should-equal 1 2)))))
"#,
    )
    .unwrap();
    f
}

#[test]
fn a_filter_runs_only_the_matching_tests_and_skips_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let f = probe(dir.path());
    let out = run(&f, "alpha");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the failing beta test ran:\n{stdout}");
    assert!(
        stdout.contains("# 2 passed, 0 failed, 1 skipped"),
        "{stdout}"
    );
    assert!(stdout.contains("ok 3 - beta > fails # SKIP"), "{stdout}");
    let out = run(&f, "beta > fails");
    assert_eq!(
        out.status.code(),
        Some(1),
        "the selected failing test must fail the run"
    );
}

#[test]
fn a_filter_that_matches_nothing_is_an_error_not_a_pass() {
    let dir = tempfile::tempdir().unwrap();
    let f = probe(dir.path());
    let out = run(&f, "no-such-test-xyz");
    assert_eq!(out.status.code(), Some(2));
}
