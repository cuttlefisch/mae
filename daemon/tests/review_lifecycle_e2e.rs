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
        // The operator as `sudo -u <daemon account>` reports them (and never
        // the ambient SUDO_USER of whoever runs the tests).
        .env("SUDO_USER", "ops-e2e")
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

    /// `kb/review.status` of document `i` of [`DOCS`].
    async fn status(&mut self, who: (&str, &str), i: usize) -> Value {
        let params = json!({"kb_id": KB, "node_id": DOCS[i].0});
        self.ok(who, "kb/review.status", params).await
    }

    /// Request review of documents `docs` at their working versions (a set
    /// when `set_name` is given): the request's id and its revisions' ids.
    async fn request(
        &mut self,
        who: (&str, &str),
        docs: &[usize],
        set_name: Option<&str>,
    ) -> (String, Vec<String>) {
        let mut nodes = Vec::new();
        for &i in docs {
            let s = self.status(who, i).await;
            nodes.push(json!({"node_id": DOCS[i].0, "version": s["working_version"]}));
        }
        let mut params = json!({"kb_id": KB, "reason": "first issue", "nodes": nodes});
        if let Some(name) = set_name {
            params["set_name"] = json!(name);
        }
        let req = self.ok(who, "kb/review.request", params).await;
        assert_eq!(req["state"], json!("in_review"), "{req}");
        let revs = req["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["revision_id"].as_str().unwrap().to_string())
            .collect();
        (req["request_id"].as_str().unwrap().to_string(), revs)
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

type Who<'a> = (&'a str, &'a str);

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
    d.stop().await;
    configure(&d);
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
    into_force_by_signed_pdf(&mut c, ana, luis).await;
    reject_and_withdraw(&mut c, ana, luis).await;
    one_rejection_ends_a_set(&mut c, ana, luis).await;
    // The imported document's history: its last revision is in force.
    let s = c.status(ana, 5).await;
    assert_eq!(s["in_force"]["rev"], json!(1), "{s}");
    assert_eq!(s["in_force"]["approval_record"], json!("signed_pdf"), "{s}");
    // Every request above has ended (in force, rejected or withdrawn), and
    // the master list carries the documents in force, the imported one too.
    let p = c.ok(luis, "kb/review.pending", json!({"kb_id": KB})).await;
    assert_eq!(p["requests"], json!([]), "{p}");
    let l = c.ok(ana, "kb/review.in_force", json!({"kb_id": KB})).await;
    let rows = l["rows"].as_array().unwrap();
    assert!(rows.iter().all(|r| r["state"] == json!("in_force")), "{l}");
    let imported = rows.iter().find(|r| r["node_id"] == json!(DOCS[5].0));
    assert_eq!(
        imported.map(|r| r["imported"].clone()),
        Some(json!(true)),
        "{l}"
    );
    assert!(rows.len() >= 2, "{l}");
    // The chain names principals: on a KB the daemon owns, no person reads
    // it over the network.
    for who in [ana, luis] {
        let r = c.rpc(who, "kb/review.events", json!({"kb_id": KB})).await;
        assert_eq!(kind(&r), "role_forbidden", "{r}");
    }
    write_transcript(&c.log);
    d.stop().await;
    the_operators_export_verifies(&d);
}

const DRAFTS: &str = "procedure-draft-readers";

/// ADR-113 Amendment 6 by group, as Amendment 9 decides it, on the real
/// binary: the operator names a directory group as the KB's draft readers. A
/// viewer whose IdP token holds it reads a never-approved document over
/// HTTPS; the same person with a token that lacks it reads the published
/// view. Either way a sync session is a reader's: its join sends no document
/// (a draft reader is sent no CRDT, Amendment 9 D5), and a renewal changes
/// nothing of that.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_reader_group_reaches_https_and_the_sync_session() {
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
        ..Opts::default()
    })
    .await;
    d.stop().await;
    configure(&d);
    let drafts = json!({"draft_readers": [{"group": DRAFTS}]}).to_string();
    cli_ok(
        &d,
        &[
            "kb",
            "review",
            "set-policy",
            "--kb-id",
            KB,
            "--json",
            &drafts,
        ],
    );
    d.start().await;

    // luis is a viewer: a reader, unless his sign-in holds DRAFTS.
    let with = idp_token(&pem, "luis", &[GROUP, DRAFTS]);
    let without = idp_token(&pem, "luis", &[GROUP]);
    let mut c = Calls {
        client: reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
        base: format!("https://{}/", d.addr),
        log: Vec::new(),
    };
    let never_approved = json!({"kb_id": KB, "node_id": DOCS[0].0});
    let got = c
        .rpc(("with", &with), "kb/query.get", never_approved.clone())
        .await;
    assert_eq!(got["result"]["title"], json!(DOCS[0].1), "{got}");
    let got = c
        .rpc(("without", &without), "kb/query.get", never_approved)
        .await;
    assert_eq!(kind(&got), "node_not_in_kb", "{got}");

    let join = json!({"kb_id": KB});
    let mut reader = ticket_socket(&d, &without).await;
    let r = reader.call(1, "kb/join", join.clone()).await;
    assert_eq!(r["result"]["published_view_only"], json!(true), "{r}");

    let mut ws = ticket_socket(&d, &with).await;
    let r = ws.call(1, "kb/join", join).await;
    assert!(r["error"].is_null(), "{r}");
    assert_eq!(r["result"]["published_view_only"], json!(true), "{r}");
    assert_eq!(r["result"]["nodes"], json!([]), "{r}");
    let fetched = ws
        .call(
            2,
            "kb/node_fetch",
            json!({"kb_id": KB, "node_id": DOCS[0].0}),
        )
        .await;
    assert_eq!(fetched["result"]["title"], json!(DOCS[0].1), "{fetched}");
    assert_eq!(fetched["result"]["served"], json!("working"), "{fetched}");
    assert!(fetched["result"].get("state").is_none(), "{fetched}");
    let t = ticket_for(&d, &without).await;
    let renewed = ws.call(3, "session/renew", json!({"ticket": t})).await;
    assert!(renewed["error"].is_null(), "{renewed}");
}

/// A connect ticket minted by `token` for [`ORIGIN_A`].
async fn ticket_for(d: &Daemon, token: &str) -> String {
    let minted = mint_ticket(d, token, Some(ORIGIN_A)).await;
    assert_eq!(minted.status, 200, "{}", minted.body);
    minted.json()["ticket"].as_str().unwrap().to_string()
}

/// A sync socket opened with a ticket minted by `token`, past its hello.
async fn ticket_socket(d: &Daemon, token: &str) -> Ws {
    let t = ticket_for(d, token).await;
    let r = upgrade(
        d,
        &format!("mae.v1, mae.ticket.{t}"),
        &[("Origin", ORIGIN_A)],
    )
    .await;
    assert_eq!(r.status, 101, "{}", r.body);
    let mut ws = r.ws.unwrap();
    ws.until(|v| v["method"] == "session/hello").await;
    ws
}

/// The operator's side, on the stopped daemon: seed from a git tag under its
/// author, add the two people and bind them as persons, set the policy.
fn configure(d: &Daemon) {
    let repo = tempfile::tempdir().unwrap();
    docs_repo(repo.path());
    let git_dir = repo.path().display().to_string();
    let seed = ["kb", "seed", "--git", &git_dir, "--rev", "v1"];
    let plan: Value =
        serde_json::from_str(&cli_ok(d, &[&seed[..], &["--dry-run", "--json"]].concat())).unwrap();
    let hash = plan["plan_hash"].as_str().unwrap().to_string();
    let (author, approver) = (
        Identity::generate("author").fingerprint(),
        Identity::generate("approver").fingerprint(),
    );
    // Seeded under its author: without `--author`, a seeded document's
    // authors are unknown and every approval must acknowledge that.
    let apply = ["--kb-id", KB, "--plan-hash", &hash, "--author", &author];
    cli_ok(d, &[&seed[..], &apply].concat());
    for (sub, fp, role) in [("ana", &author, "editor"), ("luis", &approver, "viewer")] {
        cli_ok(
            d,
            &[
                "kb", "member", "add", "--kb-id", KB, "--member", fp, "--role", role,
            ],
        );
        cli_ok(
            d,
            &[
                "binding",
                "bind",
                "--issuer",
                ISS,
                "--subject",
                sub,
                "--fingerprint",
                fp,
            ],
        );
        cli_ok(
            d,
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
    let json = policy.to_string();
    let set = cli_ok(
        d,
        &["kb", "review", "set-policy", "--kb-id", KB, "--json", &json],
    );
    let set: Value = serde_json::from_str(&set).unwrap();
    assert_eq!(
        set["policy"]["approval_record"],
        json!("signed_pdf"),
        "{set}"
    );
}

/// Request, approve, attach the signed PDF: the document is in force.
async fn into_force_by_signed_pdf(c: &mut Calls, ana: Who<'_>, luis: Who<'_>) {
    let pdf = b"%PDF-1.7\n% signed original, e2e\n%%EOF\n";
    // ADR-115 Amendment 2: an approver who is a viewer uploads only while a
    // revision is open. Nothing is open yet.
    let (status, refused) = c.upload_pdf(luis, pdf).await;
    assert_eq!(
        (status, refused["kind"].clone()),
        (403, json!("role_forbidden")),
        "{refused}"
    );
    let (_, revs) = c.request(ana, &[0], None).await;
    let rev = &revs[0];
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
    // ADR-113 D6: the approver, a viewer, uploads the signed PDF while the
    // revision is approved and waiting for it (ADR-115 Amendment 2).
    let (status, up) = c.upload_pdf(luis, pdf).await;
    assert_eq!(status, 200, "{up}");
    let attach = json!({"kb_id": KB, "revision_id": rev, "blob_sha256": up["sha256"]});
    let attached = c.ok(luis, "kb/review.attach_signed_pdf", attach).await;
    assert!(attached["in_force_since"].is_string(), "{attached}");
    let s = c.status(ana, 0).await;
    assert_eq!(s["in_force"]["revision_id"], json!(rev), "{s}");
    assert_eq!(s["in_review"], Value::Null, "{s}");
}

/// A rejected request, and a withdrawn one, each as status reports it.
async fn reject_and_withdraw(c: &mut Calls, ana: Who<'_>, luis: Who<'_>) {
    let (rq, revs) = c.request(ana, &[1], None).await;
    let reject = json!({"kb_id": KB, "request_id": rq, "revision_id": revs[0],
        "reason": "Section 2 is missing."});
    c.ok(luis, "kb/review.reject", reject).await;
    let s = c.status(ana, 1).await;
    assert_eq!(revision_in(&s, &revs[0])["state"], json!("rejected"), "{s}");

    let (rq, revs) = c.request(ana, &[2], None).await;
    let withdraw = json!({"kb_id": KB, "request_id": rq, "reason": "Superseded."});
    c.ok(ana, "kb/review.withdraw", withdraw).await;
    let s = c.status(ana, 2).await;
    assert_eq!(
        revision_in(&s, &revs[0])["state"],
        json!("withdrawn"),
        "{s}"
    );
}

/// A two-document set: rejecting one member ends the set, and the other can
/// no longer be approved.
async fn one_rejection_ends_a_set(c: &mut Calls, ana: Who<'_>, luis: Who<'_>) {
    let (rq, revs) = c.request(ana, &[3, 4], Some("Supplier procedures")).await;
    assert_eq!(revs.len(), 2);
    let reject = json!({"kb_id": KB, "request_id": rq, "revision_id": revs[0],
        "reason": "Wrong template."});
    c.ok(luis, "kb/review.reject", reject).await;
    let s = c.status(ana, 4).await;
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
}

/// The operator exports the chain (daemon stopped); it verifies under the
/// daemon's key and holds exactly the lifecycle's events, in order.
fn the_operators_export_verifies(d: &Daemon) {
    let export = d.root().join("chain.jsonl").display().to_string();
    cli_ok(
        d,
        &["kb", "review", "export", "--kb-id", KB, "--out", &export],
    );
    let lines: Vec<Value> = std::fs::read_to_string(&export)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let key = d.identity.public().encoded();
    assert_eq!(lines[0]["daemon_key"], json!(key));
    let verified = cli_ok(
        d,
        &["kb", "review", "verify", "--in", &export, "--key", &key],
    );
    assert!(verified.trim_end().ends_with("verified"), "{verified}");
    let kinds: Vec<String> = lines
        .iter()
        .filter(|l| l["type"] == "event")
        .map(|l| {
            let b = mae_sync::encoding::base64_to_update(l["canonical"].as_str().unwrap()).unwrap();
            let e: Value = serde_json::from_slice(&b).unwrap();
            e["kind"].as_str().unwrap().to_string()
        })
        .collect();
    // The seed's attested authorship, the operator's policy and import, then
    // each call above; the set's one rejection is one event ending both.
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
