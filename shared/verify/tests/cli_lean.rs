//! `mae-verify --lean` (ADR-123 D1): the Lean checker gates the report, the
//! report says so, and a checker that cannot be used gives exit status 3 and
//! writes nothing, never a report checked by the Rust kernel alone.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value as Json;

fn example(name: &str) -> String {
    format!(
        "{}/examples/evidence/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn stub(dir: &Path, name: &str, answer: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\nwhile IFS= read -r l; do echo {answer}; done\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn mae_verify(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mae-verify"))
        .args(args)
        .output()
        .expect("mae-verify runs");
    (
        out.status.code().expect("an exit status"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn report(path: &Path) -> Json {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

// One test, so no stub is written while another test's child is forking.
#[test]
fn the_lean_flag_gates_the_report_or_writes_nothing() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-lean");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let accept = stub(&dir, "accept", "accept");
    let reject = stub(&dir, "reject", "reject");
    let (snap, cat) = (example("snapshot"), example("catalogue"));
    let out = dir.join("report.json");
    let o = out.to_str().unwrap();

    // Without the flag: the Rust kernel alone, and the report says so.
    let (code, _) = mae_verify(&["run", &snap, &cat, o]);
    assert_eq!(
        code, 2,
        "the example has a requirement that is not machine-checkable"
    );
    let r = report(&out);
    assert_eq!(r["format"], "maeverify-report/2");
    assert_eq!(r["gate"]["kernels"], serde_json::json!(["rust"]));
    assert_eq!(r["gate"]["lean_checker_sha256"], Json::Null);
    let passes = r["counts"]["pass"].as_u64().unwrap();
    assert!(passes > 0);
    std::fs::remove_file(&out).unwrap();

    // A checker that accepts: the same verdicts, gated.
    let (code, err) = mae_verify(&["run", &snap, &cat, o, "--lean", accept.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert!(err.contains("checked by rust and lean"), "{err}");
    let r = report(&out);
    assert_eq!(r["gate"]["kernels"], serde_json::json!(["rust", "lean"]));
    assert_eq!(r["counts"]["pass"].as_u64(), Some(passes));
    std::fs::remove_file(&out).unwrap();

    // A checker that refuses: nothing decided, each disagreement counted.
    let (code, err) = mae_verify(&["--lean", reject.to_str().unwrap(), "run", &snap, &cat, o]);
    assert_eq!(code, 2);
    assert!(
        err.contains(&format!("{passes} verdicts the kernels disagree on")),
        "{err}"
    );
    let r = report(&out);
    assert_eq!(r["counts"]["pass"], 0);
    assert_eq!(r["counts"]["kernel_disagreements"].as_u64(), Some(passes));
    std::fs::remove_file(&out).unwrap();

    // A checker that cannot be used: exit 3, and no report at all.
    let absent = dir.join("absent");
    for args in [
        vec!["run", &snap, &cat, o, "--lean", absent.to_str().unwrap()],
        vec!["oscal", &snap, &cat, o, "--lean", absent.to_str().unwrap()],
        vec!["run", &snap, &cat, o, "--lean"],
        vec![
            "run",
            &snap,
            &cat,
            o,
            "--lean",
            accept.to_str().unwrap(),
            "--lean",
            accept.to_str().unwrap(),
        ],
        vec![
            "check",
            &snap,
            "f",
            "true",
            "c",
            "0",
            "--lean",
            accept.to_str().unwrap(),
        ],
    ] {
        let (code, err) = mae_verify(&args);
        assert_eq!(code, 3, "{args:?}: {err}");
        assert!(!out.exists(), "{args:?} wrote a report");
    }
}
