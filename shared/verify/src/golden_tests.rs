//! Golden fixtures both kernels are held to (ADR-123 D6).
//!
//! Each file in `fixtures/golden/` (`maeverify-golden/1`) is a snapshot, a
//! closure policy and a formula, the verdict ADR-123's semantics give it,
//! and certificates, each marked accepted or not. The verdicts and marks
//! were stated from the ADR, not read off either kernel: the prover must
//! reach the verdict, and the Rust kernel and the Lean checker must each
//! accept exactly the certificates marked accepted. They cover the ADR's
//! adversarial tests and the closure age's inclusive bound.

use std::path::PathBuf;

use serde_json::Value as Json;

use crate::cert::Cert;
use crate::formula::{parse, typecheck, Formula};
use crate::kernel::{check, Policy};
use crate::model::{exact, strict_json, Snapshot};
use crate::prove::{prove, Outcome};

const FORMAT: &str = "maeverify-golden/1";

struct Golden {
    file: String,
    snap: Snapshot,
    policy: Policy,
    formula: Formula,
    verdict: String,
    certs: Vec<(String, bool, Cert, bool)>,
}

fn goldens() -> Vec<Golden> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/golden");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.expect("a directory entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let file = p.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&p).unwrap();
            let j: Json = strict_json(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
            assert_eq!(j["format"], FORMAT, "{file}");
            let snap =
                Snapshot::from_value(&j["snapshot"]).unwrap_or_else(|e| panic!("{file}: {e}"));
            let formula = parse(j["formula"].as_str().expect("a formula")).unwrap();
            typecheck(&snap.kinds, &formula).unwrap_or_else(|e| panic!("{file}: {e}"));
            let certs = j["certificates"]
                .as_array()
                .expect("certificates")
                .iter()
                .map(|c| {
                    let cert: Cert =
                        exact(c["cert"].clone()).unwrap_or_else(|e| panic!("{file}: {e}"));
                    (
                        c["name"].as_str().unwrap().to_string(),
                        c["claim"].as_bool().unwrap(),
                        cert,
                        c["accepted"].as_bool().unwrap(),
                    )
                })
                .collect();
            Golden {
                policy: Policy {
                    max_closure_age: j["max_closure_age"].as_i64().unwrap(),
                },
                verdict: j["verdict"].as_str().unwrap().to_string(),
                file,
                snap,
                formula,
                certs,
            }
        })
        .collect()
}

#[test]
fn the_rust_kernel_and_prover_meet_every_golden_fixture() {
    let all = goldens();
    // Fewer files than written would be a vacuous pass.
    assert!(all.len() >= 21, "only {} fixtures", all.len());
    let (mut accepted, mut refused) = (0, 0);
    let mut verdicts = std::collections::BTreeSet::new();
    for g in &all {
        let got = match prove(&g.snap, g.policy, &g.formula) {
            Outcome::True(_) => "pass",
            Outcome::False(_) => "fail",
            Outcome::Unknown(_) => "unknown",
        };
        assert_eq!(got, g.verdict, "{}: the verdict", g.file);
        verdicts.insert(got);
        for (name, claim, cert, want) in &g.certs {
            let ok = check(&g.snap, g.policy, &g.formula, *claim, cert).is_ok();
            assert_eq!(ok, *want, "{} / {name}: accepted", g.file);
            if ok {
                accepted += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert_eq!(verdicts.len(), 3, "every verdict is met: {verdicts:?}");
    assert!(
        accepted >= 10 && refused >= 10,
        "{accepted} accepted, {refused} refused"
    );
}

/// The Lean checker gives every fixture's certificates the same answers.
/// Named so the Lean CI job's `lean_twin` filter runs it.
#[cfg(unix)]
#[test]
#[ignore = "needs the Lean twin: MAE_VERIFY_LEAN=lean/.lake/build/bin/maeverify-check"]
fn lean_twin_meets_every_golden_fixture() {
    use crate::lean::{case, Answer, LeanChecker};

    let exe =
        std::env::var("MAE_VERIFY_LEAN").expect("MAE_VERIFY_LEAN names the Lean twin's executable");
    let lean = LeanChecker::open(std::path::Path::new(&exe)).expect("the twin opens");
    let all = goldens();
    let mut lines = Vec::new();
    let mut want = Vec::new();
    for g in &all {
        for (name, claim, cert, accepted) in &g.certs {
            lines.push(case(&g.snap, g.policy, &g.formula, *claim, cert));
            want.push((format!("{} / {name}", g.file), *accepted));
        }
    }
    let answers = lean.answers(&lines).expect("the twin answers");
    for ((what, accepted), a) in want.iter().zip(&answers) {
        match a {
            Answer::Accept => assert!(accepted, "{what}: the twin accepts"),
            // A refusal must be a plain `reject`: an `error: …` means the
            // twin could not read a case this kernel loaded.
            Answer::Refuse(l) => {
                assert!(!accepted, "{what}: the twin answers {l}");
                assert_eq!(l, "reject", "{what}");
            }
        }
    }
    eprintln!(
        "{} fixtures, {} certificates: the twin agrees",
        all.len(),
        lines.len()
    );
}
