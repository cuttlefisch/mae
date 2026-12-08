//! Periodic checks (ADR-123 D11). Stub checkers stand in for Lean, since
//! only a stub can refuse, hang or change on demand; `mae-verify`'s own
//! tests hold the gate itself to the real checker.

use super::*;
use std::os::unix::fs::PermissionsExt;
use std::sync::OnceLock;

use mae_kb::{CozoKbStore, Node};

/// The stubs, written once: writing an executable while another test runs
/// one is ETXTBSY.
pub(super) fn stubs() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("mae-daemon-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in [
            ("accept", "while IFS= read -r l; do echo accept; done"),
            ("reject", "while IFS= read -r l; do echo reject; done"),
            ("hangs", "sleep 30 & wait"),
        ] {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    })
}

pub(super) fn sha_of(path: &Path) -> String {
    Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(super) fn node(id: &str, tags: &[&str], props: &[(&str, &str)]) -> Node {
    let mut n = Node::new(id, id, mae_kb::NodeKind::Note, "");
    n.tags = tags.iter().map(|t| t.to_string()).collect();
    n.properties = props
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    n
}

pub(super) const NOW: i64 = 1_796_000_000;

/// Two hosts, one without MFA, and a reconciliation a minute old that
/// counted both: the catalogue's requirement is a decided fail.
fn store() -> CozoKbStore {
    let s = CozoKbStore::open_mem().unwrap();
    let as_of = (NOW - 60).to_string();
    for n in [
        node("h1", &["host"], &[("MFA", "true")]),
        node("h2", &["host"], &[("MFA", "false")]),
        node("r", &["recon"], &[("AS_OF", &as_of), ("HOSTS", "2")]),
    ] {
        s.insert_node(&n).unwrap();
    }
    s
}

const MAP: &str = r#"{"format":"maeverify-map/1",
  "kinds":{"host":{"select":{"tag":"host"},"attrs":{"mfa":{"type":"bool","property":"MFA"}}},
           "recon":{"select":{"tag":"recon"}}},
  "closed":[{"kind":"host","basis":["r"],"as_of_property":"AS_OF","count_property":"HOSTS"}]}"#;
const CAT: &str = r#"{"format":"maeverify-catalogue/1","max_closure_age":100,
  "requirements":[{"id":"mfa","formula":"(forall (h host) (= (attr h mfa) #t))"},
                  {"id":"some","formula":"(exists (h host) (= (attr h mfa) #t))"}]}"#;

struct Env {
    _tmp: tempfile::TempDir,
    settings: VerifySettings,
    check: CheckSettings,
}

fn env(checker: &str) -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let mapping = tmp.path().join("mapping.json");
    let catalogue = tmp.path().join("catalogue.json");
    std::fs::write(&mapping, MAP).unwrap();
    std::fs::write(&catalogue, CAT).unwrap();
    let settings = VerifySettings {
        lean_checker: Some(stubs().join(checker)),
        lean_checker_sha256: None,
        lean_timeout_secs: Some(1),
        results_dir: Some(tmp.path().join("results")),
        check: Vec::new(),
    };
    let check = CheckSettings {
        name: "mfa".into(),
        kb: "map".into(),
        mapping,
        catalogue,
        level: None,
        interval_secs: 3600,
        evidence: None,
    };
    Env {
        _tmp: tmp,
        settings,
        check,
    }
}

impl Env {
    fn run(&self, s: &CozoKbStore, attached: bool, at: i64) -> RunOutcome {
        let kb = KbRead::Store { store: s, attached };
        run_check(&self.settings, &self.check, kb, at).expect("written")
    }
    fn results(&self) -> PathBuf {
        self.settings.results_dir.clone().unwrap()
    }
}

pub(super) fn read(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

pub(super) fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn a_decided_run_writes_what_it_decided_through_lean() {
    let e = env("accept");
    let out = e.run(&store(), false, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_eq!(out.dir, e.results().join("mfa").join("20261130T005320Z"));
    assert_eq!(
        files(&out.dir),
        [
            "coverage.json",
            "oscal.json",
            "projection.json",
            "report.json",
            "run.json",
            "snapshot.json"
        ]
    );
    let run = read(&out.dir.join("run.json"));
    assert_eq!(run, out.record);
    assert_eq!(run["format"], RUN_FORMAT);
    assert_eq!(run["gate"]["kernels"], json!(["rust", "lean"]));
    let lean = stubs().join("accept");
    assert_eq!(run["gate"]["lean_checker_sha256"], json!(sha_of(&lean)));
    // Every input is named by the hash of the bytes used, and the snapshot
    // written is exactly the one hashed: a reader can re-check a verdict.
    assert_eq!(
        run["inputs"]["mapping_sha256"],
        json!(sha_of(&e.check.mapping))
    );
    assert_eq!(
        run["inputs"]["catalogue_sha256"],
        json!(sha_of(&e.check.catalogue))
    );
    assert_eq!(
        run["inputs"]["snapshot_sha256"],
        json!(sha_of(&out.dir.join("snapshot.json")))
    );
    let report = read(&out.dir.join("report.json"));
    let verdicts: Vec<&str> = report["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["fail", "pass"]);
    assert_eq!(run["counts"], report["counts"]);
    assert_eq!(run["counts"]["kernel_disagreements"], 0);
    assert_eq!(read(&e.results().join("mfa/latest.json")), run);
    // Owner-only: a run holds the KB's facts.
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&e.results()), 0o700);
    assert_eq!(mode(&out.dir), 0o700);
    for f in files(&out.dir) {
        assert_eq!(mode(&out.dir.join(&f)), 0o600, "{f}");
    }
}

/// The checker is the gate: a verdict it does not accept is not decided,
/// and the run counts the disagreement rather than reporting the Rust
/// kernel's verdict.
#[test]
fn a_verdict_lean_refuses_is_not_decided() {
    let e = env("reject");
    let out = e.run(&store(), false, NOW);
    assert!(out.decided(), "{}", out.record);
    let report = read(&out.dir.join("report.json"));
    for r in report["results"].as_array().unwrap() {
        assert_eq!(r["verdict"], "unknown", "{r}");
    }
    assert_eq!(out.record["counts"]["kernel_disagreements"], 2);
}

/// A change made to a fresh environment before a run.
type Change = Box<dyn Fn(&mut Env)>;

/// Every way a run cannot decide through Lean is written as an error, with
/// no report: never a Rust-only result in its place.
#[test]
fn a_run_that_cannot_decide_through_lean_records_why_and_reports_nothing() {
    let s = store();
    let cases: Vec<(&str, Change, &str)> = vec![
        ("hangs", Box::new(|_| {}), "did not finish within 1 s"),
        (
            "absent",
            Box::new(|e| e.settings.lean_checker = Some(stubs().join("absent"))),
            "the Lean checker",
        ),
        (
            "pin",
            Box::new(|e| e.settings.lean_checker_sha256 = Some("0".repeat(64))),
            "not the pinned",
        ),
        (
            "mapping",
            Box::new(|e| e.check.mapping = e.check.mapping.with_extension("gone")),
            "the mapping",
        ),
        (
            "catalogue",
            Box::new(|e| std::fs::write(&e.check.catalogue, "{}").unwrap()),
            "catalogue",
        ),
    ];
    for (name, change, why) in cases {
        let mut e = env(if name == "hangs" { "hangs" } else { "accept" });
        change(&mut e);
        let out = e.run(&s, false, NOW);
        assert!(!out.decided(), "{name}: {}", out.record);
        let err = out.record["error"].as_str().unwrap();
        assert!(err.contains(why), "{name}: {err}");
        assert_eq!(files(&out.dir), ["run.json"], "{name}");
        assert!(out.record.get("counts").is_none(), "{name}");
        assert_eq!(read(&e.results().join("mfa/latest.json")), out.record);
    }
}

/// The pin admits exactly the build it names.
#[test]
fn a_pinned_checker_runs_only_as_the_build_pinned() {
    let mut e = env("accept");
    e.settings.lean_checker_sha256 = Some(sha_of(&stubs().join("accept")));
    assert!(e.run(&store(), false, NOW).decided());
    e.settings.lean_checker = Some(stubs().join("reject"));
    let out = e.run(&store(), false, NOW + 60);
    assert!(out.record["error"]
        .as_str()
        .unwrap()
        .contains("not the pinned"));
}

/// A KB the daemon will not read (end-to-end encrypted, say) is an error
/// naming why, before anything of it is projected.
#[test]
fn a_kb_that_is_not_read_is_an_error() {
    let e = env("accept");
    let kb = KbRead::Refused("it is end-to-end encrypted".into());
    let out = run_check(&e.settings, &e.check, kb, NOW).unwrap();
    let err = out.record["error"].as_str().unwrap();
    assert!(
        err.contains("KB 'map' is not read: it is end-to-end encrypted"),
        "{err}"
    );
    assert_eq!(files(&out.dir), ["run.json"]);
}

/// A KB whose org files are its truth may be ahead of its store: no
/// closure claim stands, so "every host" is not decided by closure.
#[test]
fn an_attached_kb_keeps_every_kind_open() {
    let e = env("accept");
    let out = e.run(&store(), true, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_eq!(out.record["closures_dropped"], 1);
    let p = read(&out.dir.join("projection.json"));
    assert!(
        p["closures_dropped"].to_string().contains("attached"),
        "{p}"
    );
}

/// Each run is its own directory and is never overwritten; `latest.json`
/// follows the newest. A directory a crashed run left is replaced.
#[test]
fn runs_accumulate_and_none_is_overwritten() {
    let e = env("accept");
    let first = e.run(&store(), false, NOW);
    let partial = e.results().join("mfa/.20261130T005420Z.partial");
    std::fs::create_dir_all(&partial).unwrap();
    std::fs::write(partial.join("report.json"), "left by a crash").unwrap();
    let second = e.run(&store(), false, NOW + 60);
    assert_ne!(first.dir, second.dir);
    assert!(first.dir.join("report.json").exists());
    assert_eq!(
        read(&second.dir.join("report.json"))["results"][0]["verdict"],
        "fail"
    );
    assert_eq!(
        read(&e.results().join("mfa/latest.json"))["instant"],
        NOW + 60
    );
    assert!(!partial.exists());
    let kb = KbRead::Store {
        store: &store(),
        attached: false,
    };
    let again = run_check(&e.settings, &e.check, kb, NOW).unwrap_err();
    assert!(again.contains("already exists"), "{again}");
    // A name is a path component: one that is not a check name writes nothing.
    let mut bad = e.check.clone();
    bad.name = "../escape".into();
    let kb = KbRead::Refused("unused".into());
    let err = run_check(&e.settings, &bad, kb, NOW + 120).unwrap_err();
    assert!(err.contains("is not a check name"), "{err}");
    assert!(!e.results().join("escape").exists());
    assert!(!e.results().parent().unwrap().join("escape").exists());
    assert_eq!(read(&first.dir.join("run.json")), first.record);
}

#[test]
fn settings_are_refused_unless_every_check_can_run() {
    assert_eq!(VerifySettings::default().issues(), Vec::<String>::new());
    let e = env("accept");
    let mut ok = e.settings.clone();
    ok.check = vec![e.check.clone()];
    assert_eq!(ok.issues(), Vec::<String>::new());

    let says = |s: &VerifySettings, what: &str| {
        let issues = s.issues();
        assert!(
            issues.iter().any(|i| i.contains(what)),
            "{what}: {issues:?}"
        );
    };
    let with = |f: &dyn Fn(&mut VerifySettings)| {
        let mut s = ok.clone();
        f(&mut s);
        s
    };
    says(
        &with(&|s| s.lean_checker = None),
        "verify.lean_checker is required",
    );
    says(
        &with(&|s| s.results_dir = None),
        "verify.results_dir is required",
    );
    says(
        &with(&|s| s.lean_timeout_secs = None),
        "lean_timeout_secs is required",
    );
    says(
        &with(&|s| s.lean_timeout_secs = Some(0)),
        "lean_timeout_secs must be > 0",
    );
    says(
        &with(&|s| s.lean_checker = Some("maeverify-check".into())),
        "lean_checker must be absolute",
    );
    says(
        &with(&|s| s.lean_checker_sha256 = Some("AB".repeat(32))),
        "64 lowercase hex",
    );
    says(
        &with(&|s| s.check[0].mapping = "m.json".into()),
        "mapping must be absolute",
    );
    says(
        &with(&|s| s.check[0].interval_secs = MIN_INTERVAL_SECS - 1),
        "interval_secs must be at least 60",
    );
    for bad in ["", "MFA", "-x", "a/b", "..", &"a".repeat(65)] {
        says(&with(&|s| s.check[0].name = bad.to_string()), "a name is");
    }
    says(
        &with(&|s| s.check.push(s.check[0].clone())),
        "the name is used twice",
    );
    says(
        &with(&|s| s.check[0].level = Some(" ".into())),
        "level is empty",
    );
}

/// `--check-config` opens what a run opens.
#[test]
fn preflight_opens_what_a_run_opens() {
    let e = env("accept");
    let mut s = e.settings.clone();
    assert_eq!(s.preflight(), Vec::<String>::new());
    s.check = vec![e.check.clone()];
    assert_eq!(s.preflight(), Vec::<String>::new());
    s.lean_checker_sha256 = Some("0".repeat(64));
    s.check[0].catalogue = s.check[0].catalogue.with_extension("gone");
    let issues = s.preflight();
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues[0].contains("not the pinned"), "{issues:?}");
    assert!(issues[1].contains("the catalogue"), "{issues:?}");
    s.lean_checker = Some(stubs().join("absent"));
    assert!(s.preflight()[0].contains("the Lean checker"));
}

/// The section parses from `daemon.toml` as written, and a misspelt key is
/// refused rather than ignored.
#[test]
fn the_section_parses_and_refuses_unknown_keys() {
    let text = r#"
        lean_checker = "/opt/lean/maeverify-check"
        lean_timeout_secs = 120
        results_dir = "/var/lib/mae/verify"
        [[check]]
        name = "mfa"
        kb = "map"
        mapping = "/etc/mae/verify/mapping.json"
        catalogue = "/etc/mae/verify/catalogue.json"
        interval_secs = 86400
    "#;
    let s: VerifySettings = toml::from_str(text).unwrap();
    assert_eq!(s.check.len(), 1);
    assert_eq!(s.issues(), Vec::<String>::new());
    let typo = text.replace("lean_timeout_secs", "lean_timout_secs");
    assert!(toml::from_str::<VerifySettings>(&typo).is_err());
    let no_interval = text.replace("interval_secs = 86400", "");
    assert!(toml::from_str::<VerifySettings>(&no_interval).is_err());
}

/// The real checker, through a run: the same verdicts as the stubs that
/// accept, decided by both kernels and named by the build's hash.
#[test]
#[ignore = "needs the Lean twin: MAE_VERIFY_LEAN=<shared/verify/lean>/.lake/build/bin/maeverify-check"]
fn lean_twin_decides_a_run() {
    let lean = PathBuf::from(std::env::var("MAE_VERIFY_LEAN").expect("MAE_VERIFY_LEAN"));
    let mut e = env("accept");
    e.settings.lean_checker = Some(std::fs::canonicalize(&lean).unwrap());
    e.settings.lean_timeout_secs = Some(120);
    let out = e.run(&store(), false, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_eq!(out.record["gate"]["kernels"], json!(["rust", "lean"]));
    assert_eq!(
        out.record["gate"]["lean_checker_sha256"],
        json!(sha_of(&lean))
    );
    assert_eq!(out.record["counts"]["kernel_disagreements"], 0);
    let report = read(&out.dir.join("report.json"));
    assert_eq!(report["results"][0]["verdict"], "fail");
    assert_eq!(report["results"][1]["verdict"], "pass");
}
