//! `mae-verify coverage`: status 0 with no gap, 2 with one, 3 when an input
//! cannot be read; the headline names the counts and never says
//! "compliant".

use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value as Json};

fn mae_verify(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mae-verify"))
        .arg("coverage")
        .args(args)
        .output()
        .expect("mae-verify runs");
    (
        out.status.code().expect("an exit status"),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn write(name: &str, v: &Json) -> String {
    let d = std::env::temp_dir().join(format!("mae-verify-cli-coverage-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p: PathBuf = d.join(name);
    std::fs::write(&p, v.to_string()).unwrap();
    p.to_string_lossy().into_owned()
}

fn catalogue(requirements: Json) -> Json {
    json!({"format": "maeverify-catalogue/1", "max_closure_age": 86_400, "requirements": requirements})
}

#[test]
fn the_exit_status_says_whether_anything_is_short() {
    let snap = write(
        "snap.json",
        &json!({
            "format": "maeverify/1", "instant": 1_000_000,
            "schema": {"kinds": {"log": {"attrs": {"collected_at": "int"}}}},
            "closed": [],
            "objects": [{"id": "l1", "kind": "log", "attrs": {"collected_at": 999_000}}]
        }),
    );
    let full = write(
        "full.json",
        &catalogue(json!([
            {"id": "a", "formula": "#t"},
            {"id": "b", "evidence": [{"kind": "log", "max_age": 3600}]}
        ])),
    );
    let (code, out, err) = mae_verify(&[&full, "--snapshot", &snap]);
    assert_eq!(code, 0, "{err}");
    let report: Json = serde_json::from_str(&out).unwrap();
    assert_eq!(report["format"], "maeverify-coverage/1");
    assert_eq!(
        report["requirements"][1]["evidence"][0]["status"],
        "present"
    );
    assert!(
        err.contains("1 of 2 applicable requirements machine-checked"),
        "{err}"
    );
    assert!(!err.to_lowercase().contains("compliant"), "{err}");

    // Too old for a tighter window: a gap.
    let stale = write(
        "stale.json",
        &catalogue(json!([{"id": "b", "evidence": [{"kind": "log", "max_age": 60}]}])),
    );
    let (code, _, err) = mae_verify(&[&stale, "--snapshot", &snap]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("1 stale"), "{err}");

    // An uncovered requirement is a gap without any snapshot.
    let bare = write("bare.json", &catalogue(json!([{"id": "u"}])));
    assert_eq!(mae_verify(&[&bare]).0, 2);

    // Unreadable inputs, or a level the catalogue lacks: 3.
    assert_eq!(mae_verify(&["/nonexistent/cat.json"]).0, 3);
    assert_eq!(
        mae_verify(&[&full, "--snapshot", "/nonexistent/s.json"]).0,
        3
    );
    assert_eq!(mae_verify(&[&full, "--level", "top"]).0, 3);
    assert_eq!(mae_verify(&[]).0, 3);
}
