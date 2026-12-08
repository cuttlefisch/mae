//! Periodic checks over assembled evidence (ADR-123 D7, D11): what the
//! procedures left is assembled into the projected map on every run, so a
//! done condition is re-decided against records as they age, and each run
//! says whether the records its requirements list are there.

use super::tests::{files, node, read, sha_of, stubs, NOW};
use super::*;

use mae_kb::CozoKbStore;

/// Two hosts named by `HOSTNAME`, the reader that captured them, and a
/// reconciliation that counted both.
fn store() -> CozoKbStore {
    let s = CozoKbStore::open_mem().unwrap();
    let as_of = (NOW - 60).to_string();
    for n in [
        node("h1", &["host"], &[("HOSTNAME", "alpha")]),
        node("h2", &["host"], &[("HOSTNAME", "beta")]),
        node("reader", &["source"], &[("NAME", "reader")]),
        node("r", &["recon"], &[("AS_OF", &as_of), ("HOSTS", "2")]),
    ] {
        s.insert_node(&n).unwrap();
    }
    s
}

const MAP: &str = r#"{"format":"maeverify-map/1",
  "kinds":{"host":{"select":{"tag":"host"},"attrs":{"hostname":{"type":"sym","property":"HOSTNAME"}}},
           "source":{"select":{"tag":"source"},"attrs":{"name":{"type":"sym","property":"NAME"}}},
           "recon":{"select":{"tag":"recon"}}},
  "closed":[{"kind":"host","basis":["r"],"as_of_property":"AS_OF","count_property":"HOSTS"}]}"#;

/// Done: every host has a verified MFA reading at most a day old, and the
/// reading is listed as what the procedure leaves.
const CAT: &str = r#"{"format":"maeverify-catalogue/1","max_closure_age":31536000,
  "requirements":[{"id":"mfa.read",
    "formula":"(forall (h host) (exists (e evidence-host/mfa) (and (same (to e) h) (= (attr e verified) #t) (<= (- instant (attr e collected_at)) 86400))))",
    "evidence":[{"procedure":"reader","step":"read","kind":"evidence-host/mfa","max_age":86400}]}]}"#;

const CLAIMS: &str = r#"{"format":"maeverify-claims/1","claims":{"mfa":{"value":"token"}}}"#;

struct Env {
    tmp: tempfile::TempDir,
    settings: VerifySettings,
    check: CheckSettings,
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A store with one capture, made an hour before `NOW`, reading MFA on
/// both hosts, listed in the store's `SHA256SUMS`.
fn evidence_store(root: &Path) {
    let cap = root.join("read-1");
    std::fs::create_dir_all(&cap).unwrap();
    let at = crate::rfc3339::utc(NOW - 3600);
    let manifest = json!({
        "format": "maeverify-capture/1", "source": "reader", "method": "observed",
        "collected_at": at,
        "records": [
            {"file": "out.txt", "asset_ref": {"hostname": "alpha"}, "claim": "mfa", "value": "on", "holds": true},
            {"file": "out.txt", "asset_ref": {"hostname": "beta"}, "claim": "mfa", "value": "on", "holds": true}
        ]
    })
    .to_string();
    std::fs::write(cap.join("manifest.json"), &manifest).unwrap();
    std::fs::write(cap.join("out.txt"), b"alpha on\nbeta on\n").unwrap();
    std::fs::write(
        root.join("SHA256SUMS"),
        format!(
            "{}  read-1/manifest.json\n{}  read-1/out.txt\n",
            sha(manifest.as_bytes()),
            sha(b"alpha on\nbeta on\n")
        ),
    )
    .unwrap();
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let p = |n: &str| tmp.path().join(n);
    std::fs::write(p("mapping.json"), MAP).unwrap();
    std::fs::write(p("catalogue.json"), CAT).unwrap();
    std::fs::write(p("claims.json"), CLAIMS).unwrap();
    evidence_store(&p("store"));
    let settings = VerifySettings {
        lean_checker: Some(stubs().join("accept")),
        lean_checker_sha256: None,
        lean_timeout_secs: Some(5),
        results_dir: Some(p("results")),
        check: Vec::new(),
    };
    let check = CheckSettings {
        name: "done".into(),
        kb: "map".into(),
        mapping: p("mapping.json"),
        catalogue: p("catalogue.json"),
        level: None,
        interval_secs: 86_400,
        evidence: Some(EvidenceSettings {
            claims: p("claims.json"),
            stores: vec![p("store")],
            source_kind: "source".into(),
            collectors: None,
        }),
    };
    Env {
        tmp,
        settings,
        check,
    }
}

impl Env {
    fn run(&self, s: &CozoKbStore, at: i64) -> RunOutcome {
        let kb = KbRead::Store {
            store: s,
            attached: false,
        };
        run_check(&self.settings, &self.check, kb, at).expect("written")
    }
    fn store_root(&self) -> PathBuf {
        self.tmp.path().join("store")
    }
}

fn verdict(out: &RunOutcome) -> String {
    let report = read(&out.dir.join("report.json"));
    report["results"][0]["verdict"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The decision is over the map with the evidence in it, and every input
/// is named by the hash of the bytes used: the map as projected, the
/// claims, and the snapshot decided, which is the assembled one.
#[test]
fn evidence_is_assembled_into_the_map_before_the_decision() {
    let e = env();
    let s = store();
    let out = e.run(&s, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_eq!(
        files(&out.dir),
        [
            "assembly.json",
            "coverage.json",
            "map.json",
            "oscal.json",
            "projection.json",
            "report.json",
            "run.json",
            "snapshot.json"
        ]
    );
    let run = &out.record;
    assert_eq!(
        run["inputs"]["map_sha256"],
        json!(sha_of(&out.dir.join("map.json")))
    );
    assert_eq!(
        run["inputs"]["claims_sha256"],
        json!(sha_of(&e.check.evidence.as_ref().unwrap().claims))
    );
    let decided = sha_of(&out.dir.join("snapshot.json"));
    assert_eq!(run["inputs"]["snapshot_sha256"], json!(decided));
    assert_ne!(
        run["inputs"]["map_sha256"],
        run["inputs"]["snapshot_sha256"]
    );
    let log = read(&out.dir.join("assembly.json"));
    assert_eq!(
        log["snapshot_sha256"],
        json!(decided),
        "the log names its snapshot"
    );
    assert_eq!(run["assembly"]["captures"], 1);
    assert_eq!(run["assembly"]["evidence"], 2);
    assert_eq!(run["assembly"]["verified"], 2);
    assert_eq!(verdict(&out), "pass");
    assert_eq!(run["coverage"]["gaps"], false, "{}", run["coverage"]);

    // The oracle: the same check without its evidence cannot pass.
    let mut bare = env();
    bare.check.evidence = None;
    let out = bare.run(&s, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_ne!(verdict(&out), "pass");
    assert!(out.record.get("assembly").is_none());
    assert_eq!(out.record["coverage"]["gaps"], true);
}

/// The point of running every night: the same records, re-read two days
/// later, are too old, and the requirement no longer passes, with the
/// coverage naming the gap.
#[test]
fn a_record_that_was_enough_yesterday_ages_out() {
    let e = env();
    let s = store();
    assert_eq!(verdict(&e.run(&s, NOW)), "pass");
    let later = e.run(&s, NOW + 2 * 86_400);
    assert!(later.decided(), "{}", later.record);
    assert_ne!(verdict(&later), "pass");
    assert_eq!(later.record["coverage"]["gaps"], true);
    assert_eq!(later.record["coverage"]["summary"]["entries"]["stale"], 1);
}

/// The store is read again on every run: a file changed after it was
/// listed leaves its records unverified, and they count for nothing.
#[test]
fn a_record_whose_file_changed_is_unverified_and_does_not_count() {
    let e = env();
    let s = store();
    std::fs::write(e.store_root().join("read-1/out.txt"), b"alpha off\n").unwrap();
    let out = e.run(&s, NOW);
    assert!(out.decided(), "{}", out.record);
    assert_eq!(out.record["assembly"]["evidence"], 2);
    assert_eq!(out.record["assembly"]["verified"], 0);
    assert_eq!(out.record["assembly"]["unverified"], 2);
    assert_ne!(verdict(&out), "pass");
}

/// A change made to a fresh environment before a run.
type Change = Box<dyn Fn(&mut Env)>;

/// When nothing can be assembled the run is an error with no report: a
/// decision over the bare map would read as one over the evidence.
#[test]
fn evidence_that_cannot_be_assembled_is_an_error_not_a_bare_decision() {
    let s = store();
    let cases: Vec<(&str, Change, &str)> = vec![
        (
            "claims",
            Box::new(|e| {
                e.check.evidence.as_mut().unwrap().claims = PathBuf::from("/nonexistent/c.json")
            }),
            "the claims",
        ),
        (
            "store",
            Box::new(|e| {
                e.check.evidence.as_mut().unwrap().stores =
                    vec![PathBuf::from("/nonexistent/store")]
            }),
            "/nonexistent/store",
        ),
        (
            "source kind",
            Box::new(|e| e.check.evidence.as_mut().unwrap().source_kind = "collector".into()),
            "no source kind",
        ),
    ];
    for (what, change, why) in cases {
        let mut e = env();
        change(&mut e);
        let out = e.run(&s, NOW);
        assert_eq!(out.record["outcome"], "error", "{what}: {}", out.record);
        let err = out.record["error"].as_str().unwrap();
        assert!(err.contains(why), "{what}: {err}");
        assert_eq!(files(&out.dir), ["run.json"], "{what}");
    }
}

/// A store that goes away after a good run (a mount down) makes the
/// failed run the check's current state: the last pass does not outlive
/// the evidence it rested on.
#[test]
fn a_store_gone_after_a_pass_leaves_the_error_current() {
    let e = env();
    let s = store();
    let latest = e
        .settings
        .results_dir
        .clone()
        .unwrap()
        .join("done/latest.json");
    assert_eq!(verdict(&e.run(&s, NOW)), "pass");
    assert_eq!(read(&latest)["outcome"], "decided");
    std::fs::remove_dir_all(e.store_root()).unwrap();
    let out = e.run(&s, NOW + 86_400);
    assert_eq!(out.record["outcome"], "error", "{}", out.record);
    assert_eq!(read(&latest), out.record);
    assert!(read(&latest).get("counts").is_none());
}

/// A store that moves while a run reads it (a copy still being written)
/// gives an inconsistent run that decides nothing, not a verdict over
/// records the half-written copy left unverified; the next run reads again.
#[test]
fn a_store_that_moves_while_read_is_inconsistent_not_unverified() {
    let e = env();
    let s = store();
    let out_txt = e.store_root().join("read-1/out.txt");
    super::tests_hook::set_after_read(Box::new(move || {
        std::fs::write(&out_txt, b"alpha on\nbeta o").unwrap();
    }));
    let out = e.run(&s, NOW);
    super::tests_hook::set_after_read(Box::new(|| {}));
    assert_eq!(out.record["outcome"], "error", "{}", out.record);
    assert_eq!(out.record["inconsistent"], true);
    assert!(out.record["error"]
        .as_str()
        .unwrap()
        .contains("changed while"));
    assert_eq!(files(&out.dir), ["run.json"]);
    // Restored, the next run decides.
    evidence_store(&e.store_root());
    assert_eq!(verdict(&e.run(&s, NOW + 60)), "pass");
}

/// `[check.evidence]` parses as written, refuses a misspelt key, and is
/// checked like the rest of a check.
#[test]
fn evidence_settings_are_checked_like_the_rest_of_a_check() {
    let text = r#"
        lean_checker = "/opt/lean/maeverify-check"
        lean_timeout_secs = 120
        results_dir = "/var/lib/mae/verify"
        [[check]]
        name = "done"
        kb = "map"
        mapping = "/etc/mae/verify/mapping.json"
        catalogue = "/etc/mae/verify/catalogue.json"
        interval_secs = 86400
        [check.evidence]
        claims = "/etc/mae/verify/claims.json"
        stores = ["/srv/evidence"]
    "#;
    let s: VerifySettings = toml::from_str(text).unwrap();
    assert_eq!(s.issues(), Vec::<String>::new());
    // The default is the command line's, so a check reads a map as
    // `mae-verify assemble` does.
    let ev = s.check[0].evidence.as_ref().unwrap();
    assert_eq!(ev.source_kind, mae_verify::assemble::DEFAULT_SOURCE_KIND);
    let typo = text.replace("stores =", "store =");
    assert!(toml::from_str::<VerifySettings>(&typo).is_err());

    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "claims = \"/etc/mae/verify/claims.json\"",
            "claims = \"claims.json\"",
            "evidence.claims must be absolute",
        ),
        (
            "stores = [\"/srv/evidence\"]",
            "stores = []",
            "names no store",
        ),
        (
            "stores = [\"/srv/evidence\"]",
            "stores = [\"evidence\"]",
            "evidence.stores must be absolute",
        ),
        (
            "stores = [\"/srv/evidence\"]",
            "stores = [\"/srv/evidence\"]\nsource_kind = \" \"",
            "source_kind is empty",
        ),
        (
            "stores = [\"/srv/evidence\"]",
            "stores = [\"/srv/evidence\"]\ncollectors = \"collectors.json\"",
            "evidence.collectors must be absolute",
        ),
    ];
    for (from, to, why) in cases {
        let s: VerifySettings = toml::from_str(&text.replace(from, to)).unwrap();
        let issues = s.issues();
        assert!(issues.iter().any(|i| i.contains(why)), "{to}: {issues:?}");
    }

    // Preflight reads what a run reads.
    let mut e = env();
    e.settings.check = vec![e.check.clone()];
    assert_eq!(e.settings.preflight(), Vec::<String>::new());
    e.settings.check[0].evidence.as_mut().unwrap().stores =
        vec![PathBuf::from("/nonexistent/store")];
    let pre = e.settings.preflight();
    assert!(
        pre.iter().any(|i| i.contains("/nonexistent/store")),
        "{pre:?}"
    );
}

/// Sign the capture's own SHA256SUMS with the key from `seed`, and write a
/// collector list naming the key from `listed` for the source `reader`.
fn sign_store(e: &mut Env, seed: u8, listed: u8) {
    use ssh_key::{private::Ed25519Keypair, HashAlg, LineEnding, PrivateKey};
    let key = |s: u8| PrivateKey::from(Ed25519Keypair::from_seed(&[s; 32]));
    let cap = e.store_root().join("read-1");
    let sums: String = ["manifest.json", "out.txt"]
        .iter()
        .map(|n| format!("{}  {n}\n", sha(&std::fs::read(cap.join(n)).unwrap())))
        .collect();
    std::fs::write(cap.join("SHA256SUMS"), &sums).unwrap();
    let sig = key(seed)
        .sign("maeverify-capture", HashAlg::Sha512, sums.as_bytes())
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap();
    std::fs::write(cap.join("SHA256SUMS.sig"), sig).unwrap();
    let list = json!({"format": "maeverify-collectors/1", "collectors": {
        "reader@host-1": {"key": key(listed).public_key().to_openssh().unwrap(), "sources": ["reader"]}
    }});
    let path = e.tmp.path().join("collectors.json");
    std::fs::write(&path, list.to_string()).unwrap();
    e.check.evidence.as_mut().unwrap().collectors = Some(path);
}

/// A catalogue that requires signed readings passes only when a listed
/// collector signed them; the run record counts the signatures and names
/// the collector list by its hash; a list that cannot be read is an error,
/// never a run that quietly signs nothing.
#[test]
fn a_catalogue_can_require_a_collectors_signature() {
    let signed = CAT.replace(
        "(= (attr e verified) #t)",
        r#"(= (attr e verified) #t) (= (attr e integrity) \"collector-sshsig\")"#,
    );
    for (name, seed, listed, pass) in [("listed", 3, 3, true), ("unlisted", 3, 4, false)] {
        let mut e = env();
        std::fs::write(e.tmp.path().join("catalogue.json"), &signed).unwrap();
        sign_store(&mut e, seed, listed);
        let s = store();
        let out = e.run(&s, NOW);
        assert!(out.decided(), "{name}: {}", out.record);
        assert_eq!(verdict(&out) == "pass", pass, "{name}: {}", verdict(&out));
        let a = &out.record["assembly"];
        assert_eq!(a["signed"], json!(if pass { 2 } else { 0 }), "{name}");
        assert_eq!(a["signatures_signed"], json!(usize::from(pass)), "{name}");
        assert_eq!(a["signatures_refused"], json!(usize::from(!pass)), "{name}");
        let list = e
            .check
            .evidence
            .as_ref()
            .unwrap()
            .collectors
            .clone()
            .unwrap();
        assert_eq!(
            out.record["inputs"]["collectors_sha256"],
            json!(sha_of(&list)),
            "{name}"
        );
    }
    let mut e = env();
    sign_store(&mut e, 3, 3);
    std::fs::write(e.tmp.path().join("collectors.json"), "{").unwrap();
    let out = e.run(&store(), NOW);
    assert!(!out.decided(), "{}", out.record);
    assert!(
        out.record["error"]
            .as_str()
            .unwrap()
            .contains("the collectors"),
        "{}",
        out.record
    );
}
