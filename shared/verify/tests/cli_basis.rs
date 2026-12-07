//! `mae-verify basis`: writes a tagged basis for a report, and writes
//! nothing, with exit status 3, for a report decided over another snapshot
//! or names the snapshot does not have.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value as Json;

fn example(name: &str) -> String {
    format!(
        "{}/examples/evidence/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn mae_verify(args: &[&str]) -> i32 {
    Command::new(env!("CARGO_BIN_EXE_mae-verify"))
        .args(args)
        .output()
        .expect("mae-verify runs")
        .status
        .code()
        .expect("an exit status")
}

#[test]
fn basis_writes_a_tagged_basis_or_nothing() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-basis");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let (snap, cat) = (example("snapshot"), example("catalogue"));
    let (report, out) = (p("report.json"), p("basis.json"));

    assert_eq!(mae_verify(&["run", &snap, &cat, &report]), 2);
    assert_eq!(mae_verify(&["basis", &snap, &report, &out]), 0);
    let b: Json = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(b["format"], "maeverify-basis/1");
    let mfa = b["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "mfa.servers")
        .unwrap();
    assert_eq!(mfa["class"], "measured");
    std::fs::remove_file(&out).unwrap();

    // Names the snapshot does not have: refused, nothing written.
    let names = p("names.json");
    std::fs::write(&names, r#"{"evidence": "record"}"#).unwrap();
    assert_eq!(
        mae_verify(&["basis", &snap, &report, &out, "--names", &names]),
        3
    );
    assert!(!dir.join("basis.json").exists());
    // A field the names do not have is refused too.
    std::fs::write(&names, r#"{"evidense": "evidence"}"#).unwrap();
    assert_eq!(
        mae_verify(&["basis", &snap, &report, &out, "--names", &names]),
        3
    );
    // The defaults, spelt out, are accepted.
    std::fs::write(
        &names,
        r#"{"evidence": "evidence", "verified": "verified"}"#,
    )
    .unwrap();
    assert_eq!(
        mae_verify(&["basis", &snap, &report, &out, "--names", &names]),
        0
    );
    std::fs::remove_file(&out).unwrap();

    // A report decided over another snapshot.
    let mut s: Json = serde_json::from_str(&std::fs::read_to_string(&snap).unwrap()).unwrap();
    s["instant"] = Json::from(s["instant"].as_i64().unwrap() + 1);
    let other = p("other.json");
    std::fs::write(&other, s.to_string()).unwrap();
    assert_eq!(mae_verify(&["basis", &other, &report, &out]), 3);
    assert!(!dir.join("basis.json").exists());

    // --names belongs to basis alone.
    assert_eq!(mae_verify(&["run", &snap, &cat, "--names", &names]), 3);
}
