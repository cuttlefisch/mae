//! The Lean checker gates the report (ADR-123 D1).
//!
//! A pass or a fail stands only if the Lean checker accepts its
//! certificate. These tests stand stub checkers in for it, since only a
//! stub can refuse on demand: one that accepts everything (nothing may
//! change), one that refuses everything (nothing may stay decided), one
//! that refuses only the k-th case for every k (each answer reaches its own
//! verdict), one that records what it is sent (each case carries its
//! verdict's own claim and certificate), and one for each way out of the
//! protocol (no report at all), including one past its time limit. The real checker is run against the same
//! reports by `lean_twin_tests`.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use crate::lean::LeanChecker;
use crate::model::{strict_json, Snapshot};
use crate::report::{run, run_gated, Catalogue, Report, Requirement, Verdict};

const SNAPSHOT: &str = include_str!("../examples/evidence/snapshot.json");
const CATALOGUE: &str = include_str!("../examples/evidence/catalogue.json");

/// How many `nthK` stubs exist; the test catalogue decides fewer verdicts.
const NTH: usize = 16;

fn snapshot() -> Snapshot {
    Snapshot::from_json(SNAPSHOT).expect("the example snapshot loads")
}

/// The worked example's catalogue, plus requirements that fail, stay
/// unknown and are refused, so the gate meets every verdict.
fn catalogue() -> Catalogue {
    let mut c: Catalogue =
        serde_json::from_value(strict_json(CATALOGUE).unwrap()).expect("the example catalogue");
    let negated: Vec<(String, String)> = c
        .requirements
        .iter()
        .filter_map(|r| {
            r.formula
                .as_ref()
                .map(|f| (format!("{}.negated", r.id), format!("(not {f})")))
        })
        .collect();
    let more = [
        (
            "reconciliations.open".to_string(),
            "(forall (r reconciliation) (<= 0 (attr r inventories)))".to_string(),
        ),
        (
            "unknown-kind".to_string(),
            "(forall (z no-such-kind) #t)".to_string(),
        ),
    ];
    for (id, formula) in negated.into_iter().chain(more) {
        c.requirements.push(Requirement {
            id,
            formula: Some(formula),
            ..Requirement::default()
        });
    }
    c
}

fn stubs_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    // Every stub is written here, once, before any test runs one: a file
    // still open for writing in one thread when another thread forks makes
    // exec fail with "text file busy".
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("mae-verify-lean-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory for the stubs");
        let each = |answer: &str| format!("while IFS= read -r l; do {answer}; done");
        let mut stubs = vec![
            ("accept", each("echo accept")),
            ("reject", each("echo reject")),
            ("error", each("echo 'error: an edge end is not an object'")),
            (
                "short",
                "n=0; while IFS= read -r l; do n=$((n+1)); done; i=1; while [ $i -lt $n ]; do echo accept; i=$((i+1)); done".to_string(),
            ),
            ("extra", format!("{}; echo accept", each("echo accept"))),
            ("garbage", each("echo yes")),
            ("fails", format!("{}; exit 1", each("echo accept"))),
            // Past any limit: one reads nothing, one answers every case and then
            // stays, and both leave a process holding their output.
            ("hangs", "sleep 30 & wait".to_string()),
            ("lingers", format!("{}; sleep 30 & wait", each("echo accept"))),
            // Answers every case and exits, leaving a process that holds its
            // output: inside its group, and (where `setsid` exists) outside.
            ("leaves", format!("{}; sleep 30 & exit 0", each("echo accept"))),
            (
                "escapes",
                format!("{}; setsid sleep 30 & exit 0", each("echo accept")),
            ),
            (
                "record",
                "cat > \"$0.cases\"; while IFS= read -r l; do echo accept; done < \"$0.cases\"".to_string(),
            ),
        ];
        for k in 1..=NTH {
            stubs.push((
                Box::leak(format!("nth{k}").into_boxed_str()),
                format!("n=0; while IFS= read -r l; do n=$((n+1)); if [ $n -eq {k} ]; then echo reject; else echo accept; fi; done"),
            ));
        }
        for (name, body) in stubs {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write a stub");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("make it executable");
        }
        let noexec = dir.join("noexec");
        std::fs::write(&noexec, "#!/bin/sh\n").expect("write a stub");
        std::fs::set_permissions(&noexec, std::fs::Permissions::from_mode(0o644)).unwrap();
        dir
    })
}

fn stub(name: &str) -> PathBuf {
    stubs_dir().join(name)
}

fn rust_only() -> Report {
    run(&snapshot(), &catalogue(), None).expect("decides")
}

fn gated(name: &str) -> Result<Report, String> {
    let lean = LeanChecker::open(&stub(name))?;
    run_gated(&snapshot(), &catalogue(), None, Some(&lean))
}

fn decided(r: &Report) -> Vec<usize> {
    r.results
        .iter()
        .enumerate()
        .filter(|(_, x)| matches!(x.verdict, Verdict::Pass | Verdict::Fail))
        .map(|(i, _)| i)
        .collect()
}

/// `after` is `before` with each result at `demoted` made unknown by a
/// kernel disagreement, and every other result unchanged.
fn assert_demoted(before: &Report, after: &Report, demoted: &[usize]) {
    assert_eq!(before.results.len(), after.results.len());
    for (i, (x, y)) in before.results.iter().zip(&after.results).enumerate() {
        if !demoted.contains(&i) {
            assert_eq!(x, y, "{} changed", x.id);
            continue;
        }
        assert_eq!(y.verdict, Verdict::Unknown, "{} still decided", y.id);
        assert!(y.certificate.is_none(), "{} keeps a certificate", y.id);
        assert!(y.closures.is_empty() && !y.vacuous, "{}", y.id);
        let why = y.blockers.last().expect("a blocker");
        assert!(why.starts_with("the kernels disagree"), "{}: {why}", y.id);
        assert_eq!(x.formula, y.formula);
        assert_eq!(x.formula_sha256, y.formula_sha256);
    }
    let n = demoted.len();
    let (b, a) = (&before.counts, &after.counts);
    assert_eq!(a.kernel_disagreements, n);
    assert_eq!(a.pass + a.fail + n, b.pass + b.fail);
    assert_eq!(a.unknown, b.unknown + n);
    assert_eq!((a.refused, a.not_checkable), (b.refused, b.not_checkable));
}

#[test]
fn the_test_catalogue_meets_every_verdict() {
    let r = rust_only();
    let n = &r.counts;
    assert!(n.pass >= 2 && n.fail >= 2, "{n:?}");
    assert!(
        n.unknown >= 1 && n.refused >= 1 && n.not_checkable >= 1,
        "{n:?}"
    );
    assert!(decided(&r).len() <= NTH);
    assert_eq!(r.gate.kernels, ["rust"]);
    assert_eq!(r.gate.lean_checker_sha256, None);
    assert_eq!(n.kernel_disagreements, 0);
}

#[test]
fn a_checker_that_accepts_everything_changes_no_verdict() {
    let (a, b) = (rust_only(), gated("accept").expect("gated"));
    assert_eq!(a.results, b.results);
    assert_eq!(a.counts, b.counts);
    assert_eq!(b.gate.kernels, ["rust", "lean"]);
    let bytes = std::fs::read(stub("accept")).unwrap();
    let hex: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(b.gate.lean_checker_sha256.as_deref(), Some(hex.as_str()));
}

#[test]
fn a_checker_that_refuses_everything_leaves_nothing_decided() {
    let a = rust_only();
    for name in ["reject", "error"] {
        let b = gated(name).expect("gated");
        assert_demoted(&a, &b, &decided(&a));
        assert_eq!(b.counts.pass + b.counts.fail, 0, "{name}");
    }
}

#[test]
fn each_answer_reaches_its_own_verdict() {
    let a = rust_only();
    let d = decided(&a);
    for (k, &i) in d.iter().enumerate() {
        let b = gated(&format!("nth{}", k + 1)).expect("gated");
        assert_demoted(&a, &b, &[i]);
    }
}

#[test]
fn the_checker_is_sent_each_verdicts_own_claim_and_certificate() {
    let a = rust_only();
    let b = gated("record").expect("gated");
    assert_eq!(a.results, b.results);
    let sent = std::fs::read_to_string(stubs_dir().join("record.cases")).unwrap();
    let lines: Vec<&str> = sent.lines().collect();
    let d = decided(&a);
    assert_eq!(lines.len(), d.len(), "one case per decided verdict");
    let snap = snapshot();
    for (line, &i) in lines.iter().zip(&d) {
        let r = &a.results[i];
        let case: Json = serde_json::from_str(line).expect("a case is JSON");
        assert_eq!(
            case["claim"],
            Json::Bool(r.verdict == Verdict::Pass),
            "{}",
            r.id
        );
        assert_eq!(case["formula"], serde_json::to_value(&r.formula).unwrap());
        assert_eq!(case["cert"], serde_json::to_value(&r.certificate).unwrap());
        assert_eq!(case["max_closure_age"], catalogue().max_closure_age);
        assert_eq!(case["instant"], snap.instant);
        assert_eq!(
            case["objects"].as_array().map(Vec::len),
            Some(snap.objects.len())
        );
    }
}

#[test]
fn a_checker_outside_its_protocol_gives_no_report() {
    let n = decided(&rust_only()).len();
    for (name, why) in [
        ("short", format!("answered {} of {n} cases", n - 1)),
        ("extra", format!("answered {} of {n} cases", n + 1)),
        (
            "garbage",
            "\"yes\", which is not in its protocol".to_string(),
        ),
        ("fails", "exited with".to_string()),
        ("noexec", "Permission denied".to_string()),
    ] {
        let e = gated(name).expect_err(name);
        assert!(e.contains(&why), "{name}: {e}");
    }
    let e = LeanChecker::open(&stub("absent")).expect_err("absent");
    assert!(e.contains("the Lean checker"), "{e}");
}

/// A relative path is resolved once, so what is hashed is what is run: a
/// bare name would be read from the working directory and run from `PATH`.
#[test]
fn the_path_hashed_is_the_path_run() {
    // Tests run in the crate's directory.
    let rel = std::path::Path::new("examples/evidence/snapshot.json");
    let l = LeanChecker::open(rel).expect("opens");
    assert!(l.exe().is_absolute(), "{}", l.exe().display());
    assert_eq!(l.exe(), std::fs::canonicalize(rel).unwrap());
}

/// The real checker, through the gate, leaves every report exactly as the
/// Rust kernel decided it: the test catalogue, and random catalogues over
/// random snapshots. Named so the Lean CI job's `lean_twin` filter runs it.
#[test]
#[ignore = "needs the Lean twin: MAE_VERIFY_LEAN=lean/.lake/build/bin/maeverify-check"]
fn lean_twin_gates_every_report_as_the_rust_kernel_decided_it() {
    use crate::oracle::Rng;
    use crate::tests::{random_formula, random_snapshot, POLICY};

    let exe =
        std::env::var("MAE_VERIFY_LEAN").expect("MAE_VERIFY_LEAN names the Lean twin's executable");
    let lean = LeanChecker::open(std::path::Path::new(&exe)).expect("the twin opens");
    let mut pairs = vec![(snapshot(), catalogue())];
    for seed in 0..300u64 {
        let mut rng = Rng::new(seed ^ 0x6a7e);
        let s = random_snapshot(&mut rng);
        let mut requirements: Vec<Requirement> = (0..6)
            .map(|i| Requirement {
                id: format!("r{i}"),
                formula: Some(random_formula(&mut rng, 3)),
                ..Requirement::default()
            })
            .collect();
        // "Any of" groups: each is decided as the disjunction of its
        // alternatives, and that pass or fail goes through the twin too.
        for (g, alternatives) in [("g0", &["r0", "r1", "r2"][..]), ("g1", &["r3", "r4"][..])] {
            requirements.push(Requirement {
                id: g.to_string(),
                any_of: alternatives.iter().map(|a| a.to_string()).collect(),
                ..Requirement::default()
            });
        }
        let c = Catalogue {
            format: crate::report::CATALOGUE_FORMAT.to_string(),
            max_closure_age: POLICY.max_closure_age,
            levels: Vec::new(),
            definitions: Vec::new(),
            requirements,
        };
        pairs.push((s, c));
    }
    let mut decided_total = 0;
    for (s, c) in &pairs {
        let a = run(s, c, None).expect("decides");
        let b = run_gated(s, c, None, Some(&lean)).expect("the twin answers");
        assert_eq!(b.counts.kernel_disagreements, 0, "{:?}", b.results);
        assert_eq!(a.results, b.results);
        assert_eq!(b.gate.kernels, ["rust", "lean"]);
        decided_total += decided(&a).len();
    }
    eprintln!(
        "{} reports, {decided_total} verdicts checked by the twin",
        pairs.len()
    );
    // Agreement on few decided verdicts would prove little.
    assert!(
        decided_total >= 500,
        "only {decided_total} decided verdicts"
    );
}

/// A checker past its limit is stopped, with the process it left holding its
/// output, and gives no report: whether it read nothing or answered every
/// case first. Each stub sleeps 30 s, so finishing well inside that shows
/// it was stopped, not waited out. A checker inside its limit gates exactly
/// as it does without one.
#[test]
fn a_checker_past_its_time_limit_is_stopped_with_what_it_started() {
    use std::time::{Duration, Instant};
    for name in ["hangs", "lingers"] {
        let lean = LeanChecker::open(&stub(name))
            .unwrap()
            .with_timeout(Duration::from_millis(500));
        let started = Instant::now();
        let e = run_gated(&snapshot(), &catalogue(), None, Some(&lean)).expect_err(name);
        assert!(e.contains("did not finish within 0.5 s"), "{name}: {e}");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{name}: waited {:?}",
            started.elapsed()
        );
    }
    let lean = LeanChecker::open(&stub("accept"))
        .unwrap()
        .with_timeout(Duration::from_secs(600));
    let (a, b) = (
        gated("accept").expect("gated"),
        run_gated(&snapshot(), &catalogue(), None, Some(&lean)).expect("gated in time"),
    );
    assert_eq!(a.results, b.results);
    assert_eq!(a.counts, b.counts);
}

/// A checker that answers and exits, leaving a process that holds its
/// output, is not waited on past its limit: a process in its group is
/// stopped and the answers stand; one that left the group cannot be
/// reached, and the run has no answers. Each stub's leftover sleeps 30 s.
#[test]
fn a_checker_that_leaves_its_output_open_is_not_waited_on() {
    use std::time::{Duration, Instant};
    let limited = |name: &str| {
        LeanChecker::open(&stub(name))
            .unwrap()
            .with_timeout(Duration::from_secs(5))
    };
    let started = Instant::now();
    let b = run_gated(&snapshot(), &catalogue(), None, Some(&limited("leaves")))
        .expect("its answers stand once what it left is stopped");
    assert_eq!(b.results, gated("accept").expect("gated").results);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    let has_setsid = std::process::Command::new("sh")
        .args(["-c", "command -v setsid"])
        .output()
        .is_ok_and(|o| o.status.success());
    if has_setsid {
        let started = Instant::now();
        let e = run_gated(&snapshot(), &catalogue(), None, Some(&limited("escapes")))
            .expect_err("abandoned");
        assert!(e.contains("its output stayed open"), "{e}");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
    }
}
