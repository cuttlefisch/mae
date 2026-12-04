//! ADR-113's publication review end to end, on the real binary, against a KB
//! configured the way an operator configures one: seeded from a git tag
//! (`kb seed`), its review policy set by `kb review set-policy`, its people
//! added by `kb member add`, bound as persons by `binding bind` and
//! `binding set-kind`. Then, over the real HTTPS listener, with real RS256
//! tokens from a mock identity provider:
//!
//! - request → approve → upload a PDF → attach the signed PDF, which puts the
//!   document in force under `in_force_on_approval`; status shows it;
//! - reject; withdraw;
//! - a two-document set where rejecting one member ends the set, and the other
//!   member can no longer be approved;
//! - the event chain: no person may read it over the network on a KB the
//!   daemon owns (owner and auditor only), and the operator's export of it
//!   verifies.
//!
//! Set `MAE_REVIEW_TRANSCRIPT=<file>` to write every call as a
//! method → result pair.

mod daemon_harness;
mod idp_common;
mod ws_common;

use std::path::Path;
use std::process::Command;

use idp_common::{idp_keys, idp_token, spawn_jwks, ISS};
use mae_mcp::identity::Identity;
use serde_json::{json, Value};
use ws_common::*;

const KB: &str = "7f3e2a10-4c5b-4d6e-8f70-112233445566";
const GROUP: &str = "mae-pilot";
const APPROVERS: &str = "quality-approvers";
const DOCS: [(&str, &str); 6] = [
    ("0a000000-0000-4000-8000-0000000000d1", "Purchasing"),
    ("0a000000-0000-4000-8000-0000000000d2", "Receiving"),
    ("0a000000-0000-4000-8000-0000000000d3", "Returns"),
    ("0a000000-0000-4000-8000-0000000000d4", "Supplier audit"),
    ("0a000000-0000-4000-8000-0000000000d5", "Supplier rating"),
    // Only imported: its approved history predates MAE.
    ("0a000000-0000-4000-8000-0000000000d6", "Calibration"),
];

/// `mae-daemon <args>` against `d`'s config and data, as its operator:
/// `(success, stdout, stderr)`.
fn cli(d: &Daemon, args: &[&str]) -> (bool, String, String) {
    let root = d.root();
    let out = Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .arg("--config")
        .arg(d.config())
        .arg("--data-dir")
        .arg(root)
        .args(args)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_RUNTIME_DIR", root)
        .env("USER", "ops-e2e")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn cli_ok(d: &Daemon, args: &[&str]) -> String {
    let (ok, out, err) = cli(d, args);
    assert!(ok, "mae-daemon {args:?}:\n{out}\n{err}");
    out
}

fn git(repo: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=e2e",
            "-c",
            "user.email=e2e@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(st.status.success(), "git {args:?}: {st:?}");
}

/// A git repository holding [`DOCS`] as org files, tagged `v1`.
fn docs_repo(dir: &Path) {
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    git(dir, &["init", "-q"]);
    for (i, (id, title)) in DOCS.iter().enumerate() {
        let text = format!(
            ":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\n\n* Purpose\nProcedure {i} body.\n"
        );
        std::fs::write(dir.join(format!("docs/p{i}.org")), text).unwrap();
    }
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "procedures"]);
    git(dir, &["tag", "v1"]);
}

/// Every network call, for the transcript.
struct Calls {
    client: reqwest::Client,
    base: String,
    log: Vec<Value>,
}

impl Calls {
    async fn rpc(&mut self, who: (&str, &str), method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": self.log.len() + 1, "method": method,
            "params": params});
        let resp: Value = self
            .client
            .post(&self.base)
            .bearer_auth(who.1)
            .json(&body)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let mut entry = json!({"as": who.0, "method": method, "params": params});
        match resp.get("error") {
            Some(e) => entry["error"] = e.clone(),
            None => entry["result"] = resp["result"].clone(),
        }
        self.log.push(entry);
        resp
    }

    /// [`Self::rpc`] that must succeed: its result.
    async fn ok(&mut self, who: (&str, &str), method: &str, params: Value) -> Value {
        let resp = self.rpc(who, method, params).await;
        assert!(resp["error"].is_null(), "{method}: {resp}");
        resp["result"].clone()
    }

    /// `POST /kb/<kb>/blobs`: the HTTP status and the answer.
    async fn upload_pdf(&mut self, who: (&str, &str), bytes: &[u8]) -> (u16, Value) {
        use base64::Engine as _;
        use sha2::Digest as _;
        let digest = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(bytes));
        let resp = self
            .client
            .post(format!("{}kb/{KB}/blobs", self.base))
            .bearer_auth(who.1)
            .header("Content-Type", "application/pdf")
            .header("Content-Digest", format!("sha-256=:{digest}:"))
            .body(bytes.to_vec())
            .send()
            .await
            .unwrap();
        let status = resp.status().as_u16();
        let body: Value = resp.json().await.unwrap_or_default();
        self.log.push(
            json!({"as": who.0, "method": format!("POST /kb/{KB}/blobs"),
            "params": {"bytes": bytes.len()}, "status": status, "result": body}),
        );
        (status, body)
    }
}

fn revision_in(status: &Value, revision_id: &str) -> Value {
    status["revisions"]
        .as_array()
        .unwrap_or_else(|| panic!("no revisions in {status}"))
        .iter()
        .find(|r| r["revision_id"] == json!(revision_id))
        .unwrap_or_else(|| panic!("{revision_id} not in {status}"))
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_configured_kb_goes_through_the_whole_review_lifecycle() {
    let (pem, jwks) = idp_keys();
    let jwks_port = spawn_jwks(&jwks).await.port();
    let mut d = spawn(Opts {
        idp: Some(IdpOpts {
            jwks_port,
            issuer: ISS.to_string(),
            allowed_groups: vec![GROUP.to_string()],
            accept_bound_idp: true,
            max_session_secs: None,
        }),
        oauth_extra: "attachments_enabled = true\n".into(),
        ..Opts::default()
    })
    .await;

    // The operator's side, with the daemon stopped where a command needs it.
    d.stop().await;
    let repo = tempfile::tempdir().unwrap();
    docs_repo(repo.path());
    let git_dir = repo.path().display().to_string();
    let seed = ["kb", "seed", "--git", &git_dir, "--rev", "v1"];
    let plan: Value =
        serde_json::from_str(&cli_ok(&d, &[&seed[..], &["--dry-run", "--json"]].concat())).unwrap();
    let hash = plan["plan_hash"].as_str().unwrap().to_string();
    let (author, approver) = (
        Identity::generate("author").fingerprint(),
        Identity::generate("approver").fingerprint(),
    );
    // Seeded under its author: without `--author`, a seeded document's
    // authors are unknown and every approval must acknowledge that.
    let apply = ["--kb-id", KB, "--plan-hash", &hash, "--author", &author];
    cli_ok(&d, &[&seed[..], &apply].concat());
    for (sub, fp, role) in [("ana", &author, "editor"), ("luis", &approver, "viewer")] {
        let member = [
            "kb", "member", "add", "--kb-id", KB, "--member", fp, "--role", role,
        ];
        cli_ok(&d, &member);
        let bind = [
            "binding",
            "bind",
            "--issuer",
            ISS,
            "--subject",
            sub,
            "--fingerprint",
            fp,
        ];
        cli_ok(&d, &bind);
        cli_ok(
            &d,
            &[
                "binding",
                "set-kind",
                "--fingerprint",
                fp,
                "--kind",
                "person",
            ],
        );
    }
    let policy = json!({"review_enabled": true, "approval_record": "signed_pdf",
        "reason": "signed originals are the record", "in_force_on_approval": true,
        "approvers": [{"group": APPROVERS}]});
    let set = cli_ok(
        &d,
        &[
            "kb",
            "review",
            "set-policy",
            "--kb-id",
            KB,
            "--json",
            &policy.to_string(),
        ],
    );
    let set: Value = serde_json::from_str(&set).unwrap();
    assert_eq!(
        set["policy"]["approval_record"],
        json!("signed_pdf"),
        "{set}"
    );
    import_history(&d);
    d.start().await;

    let ana = idp_token(&pem, "ana", &[GROUP]);
    let luis = idp_token(&pem, "luis", &[GROUP, APPROVERS]);
    let (ana, luis) = (("author", ana.as_str()), ("approver", luis.as_str()));
    let mut c = Calls {
        client: reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
        base: format!("https://{}/", d.addr),
        log: Vec::new(),
    };
    let node = |i: usize| DOCS[i].0;
    let version = |s: &Value| s["working_version"].as_str().unwrap().to_string();

    // 1. Request, approve, attach the signed PDF: in force.
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(0)}),
        )
        .await;
    let req = c
        .ok(
            ana,
            "kb/review.request",
            json!({"kb_id": KB, "reason": "first issue",
            "nodes": [{"node_id": node(0), "version": version(&s)}]}),
        )
        .await;
    assert_eq!(req["state"], json!("in_review"), "{req}");
    let rev = req["revisions"][0]["revision_id"]
        .as_str()
        .unwrap()
        .to_string();
    let approved = c
        .ok(
            luis,
            "kb/review.approve",
            json!({"kb_id": KB, "revision_id": rev}),
        )
        .await;
    assert_eq!(approved["revision_state"], json!("approved"), "{approved}");
    assert_eq!(
        approved["in_force_since"],
        Value::Null,
        "the signed PDF puts it in force"
    );
    let pdf = b"%PDF-1.7\n% signed original, e2e\n%%EOF\n";
    // ADR-113 D6 says only an approver uploads the signed PDF, but ADR-115's
    // blob route admits editors only, so an approver who is a viewer cannot:
    // pinned here as it stands. The bytes go up through an editor, and the
    // approver binds them to the revision by hash.
    let (status, refused) = c.upload_pdf(luis, pdf).await;
    assert_eq!(
        (status, refused["kind"].clone()),
        (403, json!("role_forbidden"))
    );
    let (status, up) = c.upload_pdf(ana, pdf).await;
    assert_eq!(status, 200, "{up}");
    let sha = up["sha256"].as_str().unwrap().to_string();
    let attached = c
        .ok(
            luis,
            "kb/review.attach_signed_pdf",
            json!({"kb_id": KB, "revision_id": rev, "blob_sha256": sha}),
        )
        .await;
    assert!(attached["in_force_since"].is_string(), "{attached}");
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(0)}),
        )
        .await;
    assert_eq!(s["in_force"]["revision_id"], json!(rev), "{s}");
    assert_eq!(s["in_review"], Value::Null, "{s}");

    // 2. Reject.
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(1)}),
        )
        .await;
    let req = c
        .ok(
            ana,
            "kb/review.request",
            json!({"kb_id": KB, "reason": "first issue",
            "nodes": [{"node_id": node(1), "version": version(&s)}]}),
        )
        .await;
    let (rq, rev) = (
        req["request_id"].as_str().unwrap().to_string(),
        req["revisions"][0]["revision_id"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    c.ok(
        luis,
        "kb/review.reject",
        json!({"kb_id": KB, "request_id": rq,
        "revision_id": rev, "reason": "Section 2 is missing."}),
    )
    .await;
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(1)}),
        )
        .await;
    assert_eq!(revision_in(&s, &rev)["state"], json!("rejected"), "{s}");

    // 3. Withdraw.
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(2)}),
        )
        .await;
    let req = c
        .ok(
            ana,
            "kb/review.request",
            json!({"kb_id": KB, "reason": "first issue",
            "nodes": [{"node_id": node(2), "version": version(&s)}]}),
        )
        .await;
    let (rq, rev) = (
        req["request_id"].as_str().unwrap().to_string(),
        req["revisions"][0]["revision_id"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    c.ok(
        ana,
        "kb/review.withdraw",
        json!({"kb_id": KB, "request_id": rq,
        "reason": "Superseded."}),
    )
    .await;
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(2)}),
        )
        .await;
    assert_eq!(revision_in(&s, &rev)["state"], json!("withdrawn"), "{s}");

    // 4. A two-document set: rejecting one member ends the set.
    let (s3, s4) = (
        c.ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(3)}),
        )
        .await,
        c.ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(4)}),
        )
        .await,
    );
    let req = c
        .ok(
            ana,
            "kb/review.request",
            json!({"kb_id": KB, "reason": "supplier set",
            "set_name": "Supplier procedures",
            "nodes": [{"node_id": node(3), "version": version(&s3)},
                      {"node_id": node(4), "version": version(&s4)}]}),
        )
        .await;
    let rq = req["request_id"].as_str().unwrap().to_string();
    let revs: Vec<String> = req["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["revision_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(revs.len(), 2, "{req}");
    c.ok(
        luis,
        "kb/review.reject",
        json!({"kb_id": KB, "request_id": rq,
        "revision_id": revs[0], "reason": "Wrong template."}),
    )
    .await;
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(4)}),
        )
        .await;
    let other = revision_in(&s, &revs[1]);
    assert_eq!(
        (other["state"].clone(), other["rejected_with"].clone()),
        (json!("rejected"), json!(revs[0])),
        "{s}"
    );
    let again = c
        .rpc(
            luis,
            "kb/review.approve",
            json!({"kb_id": KB, "revision_id": revs[1]}),
        )
        .await;
    assert_eq!(kind(&again), "invalid_transition", "{again}");

    // 5. The imported document's history: its last revision is in force.
    let s = c
        .ok(
            ana,
            "kb/review.status",
            json!({"kb_id": KB, "node_id": node(5)}),
        )
        .await;
    assert_eq!(s["in_force"]["rev"], json!(1), "{s}");
    assert_eq!(s["in_force"]["approval_record"], json!("signed_pdf"), "{s}");

    // 6. The chain names principals: on a KB the daemon owns, no person reads
    // it over the network; the operator exports it, and it verifies.
    for who in [ana, luis] {
        let r = c.rpc(who, "kb/review.events", json!({"kb_id": KB})).await;
        assert_eq!(kind(&r), "role_forbidden", "{r}");
    }
    write_transcript(&c.log);
    d.stop().await;
    let export = d.root().join("chain.jsonl");
    let out = cli_ok(
        &d,
        &[
            "kb",
            "review",
            "export",
            "--kb-id",
            KB,
            "--out",
            &export.display().to_string(),
        ],
    );
    let lines: Vec<Value> = std::fs::read_to_string(&export)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let key = d.identity.public().encoded();
    assert_eq!(lines[0]["daemon_key"], json!(key));
    let verified = cli_ok(
        &d,
        &[
            "kb",
            "review",
            "verify",
            "--in",
            &export.display().to_string(),
            "--key",
            &key,
        ],
    );
    assert!(
        verified.trim_end().ends_with("verified"),
        "{out}\n{verified}"
    );
    let kinds: Vec<String> = lines
        .iter()
        .filter(|l| l["type"] == "event")
        .map(|l| {
            let b = mae_sync::encoding::base64_to_update(l["canonical"].as_str().unwrap()).unwrap();
            let e: Value = serde_json::from_slice(&b).unwrap();
            e["kind"].as_str().unwrap().to_string()
        })
        .collect();
    // Exactly the lifecycle, in order: the seed's attested authorship, the
    // operator's policy, then each call above; the set's one rejection is one
    // event that ends both members.
    let mut expected = vec!["authorship_attested"; DOCS.len()];
    expected.extend([
        "policy_changed",
        "import",
        "request",
        "approve",
        "attach",
        "enter_into_force",
        "request",
        "reject",
        "request",
        "withdraw",
        "request",
        "reject",
    ]);
    assert_eq!(kinds, expected);
}

/// The calls as method → result pairs, where `MAE_REVIEW_TRANSCRIPT` names.
fn write_transcript(log: &[Value]) {
    if let Ok(path) = std::env::var("MAE_REVIEW_TRANSCRIPT") {
        std::fs::write(path, serde_json::to_string_pretty(log).unwrap()).unwrap();
    }
}

/// `kb import`, as an operator runs it on a stopped daemon: a set whose PDF
/// does not match its manifest line is refused whole, then the dry run's
/// `import_hash` is what the real run must name. Synthetic documents only.
fn import_history(d: &Daemon) {
    use sha2::Digest as _;
    let (id, _) = DOCS[5];
    let dir = d.root().join("import");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("signed")).unwrap();
    let source = format!(
        ":PROPERTIES:\n:ID: {id}\n:END:\n#+title: Calibration\n\n* Purpose\nProcedure 5 body.\n"
    );
    let files: [(&str, Vec<u8>); 3] = [
        ("src/cal.org", source.into_bytes()),
        (
            "signed/cal_rev00.pdf",
            b"%PDF-1.4\n% rev 0, signed on paper\n%%EOF\n".to_vec(),
        ),
        (
            "signed/cal_rev01.pdf",
            b"%PDF-1.4\n% rev 1, signed on paper\n%%EOF\n".to_vec(),
        ),
    ];
    let mut sums = String::new();
    for (path, bytes) in &files {
        std::fs::write(dir.join(path), bytes).unwrap();
        sums += &format!("{}  {path}\n", hex::encode(sha2::Sha256::digest(bytes)));
    }
    let rev = |n: u32, state: &str, from: &str, to: Option<&str>| {
        json!({"rev": n, "state": state, "source": "src/cal.org",
            "signed_pdf": format!("signed/cal_rev{n:02}.pdf"), "rendered_pdf": null,
            "approved_by_name": "Synthetic Approver", "approved_on": &from[..10],
            "effective_at": from, "ended_at": to})
    };
    let manifest = json!({"format": "mae-import/1", "kb_id": KB, "pages": [{"node_id": id,
        "revisions": [
            rev(0, "superseded", "2019-01-01T00:00:00.000Z", Some("2021-01-01T00:00:00.000Z")),
            rev(1, "in_force", "2021-01-01T00:00:00.000Z", None)]}]});
    std::fs::write(dir.join("import.json"), manifest.to_string()).unwrap();
    let dir_s = dir.display().to_string();
    let run = ["kb", "import", "--kb-id", KB, "--dir", &dir_s, "--json"];

    // A PDF that is not the one its manifest line names: refused, nothing written.
    std::fs::write(dir.join("SHA256SUMS"), &sums).unwrap();
    let pdf = dir.join("signed/cal_rev01.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n% a different file\n%%EOF\n").unwrap();
    let (ok, out, _) = cli(d, &[&run[..], &["--dry-run"]].concat());
    let refused: Value = serde_json::from_str(&out).unwrap();
    assert!(!ok, "{out}");
    assert_eq!(
        (
            refused["error"]["kind"].clone(),
            refused["error"]["path"].clone()
        ),
        (json!("manifest_mismatch"), json!("signed/cal_rev01.pdf")),
        "{out}"
    );
    std::fs::write(&pdf, &files[2].1).unwrap();

    let dry: Value =
        serde_json::from_str(&cli_ok(d, &[&run[..], &["--dry-run"]].concat())).unwrap();
    assert_eq!(
        (
            dry["pages"].clone(),
            dry["revisions"].clone(),
            dry["pdfs"].clone()
        ),
        (json!(1), json!(2), json!(2)),
        "{dry}"
    );
    let hash = dry["import_hash"].as_str().unwrap().to_string();
    let applied: Value =
        serde_json::from_str(&cli_ok(d, &[&run[..], &["--import-hash", &hash]].concat())).unwrap();
    assert_eq!(applied["ok"], json!(true), "{applied}");
    // The same set again is refused rather than imported twice.
    let (ok, again, _) = cli(d, &[&run[..], &["--import-hash", &hash]].concat());
    let again: Value = serde_json::from_str(&again).unwrap();
    assert!(!ok, "{again}");
    assert_eq!(again["error"]["kind"], json!("import_overlap"), "{again}");
}
