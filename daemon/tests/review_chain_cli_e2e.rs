//! `mae-daemon kb review export|verify` through the real binary (ADR-113
//! E10): a chain written by the review methods into a real `state.db` is
//! exported by one process and verified by another that is given no daemon
//! configuration at all, only the file and a key. A changed byte, the wrong
//! key, and a cut tail against a kept head each fail with exit 1; a chain made
//! by someone else's producer (the committed fixture) verifies.
//!
//! `mae-daemon kb review set-policy` with the daemon stopped: the offline
//! store judges a policy as the serving daemon would (its `[oauth]` second
//! factors, its binding table) and records the operator on the chain.

#[cfg(unix)]
mod daemon_harness;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query::KbQueryLimits;
use mae_daemon::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use mae_daemon::storage::SqliteBackend;
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

const KB: &str = "kb-chain";

fn config(dir: &Path) -> PathBuf {
    config_with(dir, "")
}

/// [`config`] with `extra` appended (an `[oauth]` section, say).
fn config_with(dir: &Path, extra: &str) -> PathBuf {
    let d = dir.display();
    let path = dir.join("daemon.toml");
    std::fs::write(
        &path,
        format!(
            "socket = '{d}/kb.sock'\ndata_dir = '{d}/data'\n\n[collab]\nenabled = false\n\n\
             [collab.storage]\ndata_dir = '{d}/collab'\n\n[collab.auth]\n\
             identity_dir = '{d}/identity'\nauthorized_keys = '{d}/identity/authorized_keys'\n\
             keystore = '{d}/identity/trusted_keys'\n{extra}"
        ),
    )
    .unwrap();
    path
}

/// Run `mae-daemon <args>` with `home` as every XDG root, killing it if it
/// has not exited in time (which means it fell through to serving).
fn daemon(home: &Path, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .args(args)
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("xdg-data"))
        // The operator as `sudo -u <daemon account>` reports them (and never
        // the ambient SUDO_USER of whoever runs the tests).
        .env("SUDO_USER", "ops-e2e")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("`mae-daemon {}` did not exit", args.join(" "));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

fn person(p: &str) -> ValidatedPrincipal {
    ValidatedPrincipal {
        principal: p.to_string(),
        audience: vec!["https://mae.example/mcp".into()],
        expires_at: u64::MAX,
        issuer: "https://idp.example".into(),
        subject: "s".into(),
        credential: Credential::IdpBound,
        kind: PrincipalKind::Person,
        sign_in: None,
    }
}

/// Write a review chain into `collab/state.db`, signed by the identity the
/// daemon will load, through the review methods. Returns the daemon's key.
async fn write_chain(dir: &Path) -> String {
    let identity = Arc::new(Identity::load_or_generate(&dir.join("identity"), "daemon").unwrap());
    std::fs::create_dir_all(dir.join("collab")).unwrap();
    let backend = SqliteBackend::open(&dir.join("collab/state.db")).unwrap();
    let store = DocStore::new(Arc::new(backend), 500);
    store.set_signer(Arc::clone(&identity));
    let (owner, editor) = (
        Identity::generate("o").fingerprint(),
        Identity::generate("e").fingerprint(),
    );
    let mut coll = KbCollectionDoc::new_owned(KB, &owner, "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(&editor, "editor", Role::Editor);
    let _ = coll.add_node("n1", "n1");
    let by = mae_daemon::doc_editors::Attribution::Principal("seed");
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), by)
        .await
        .unwrap();
    let node = KbNodeDoc::new("n1", "Purchasing", "Buy carefully.", &[]);
    let version = node.version();
    store
        .share_doc(
            &mae_sync::kb_node_doc_name(KB, "n1"),
            &node.encode_state(),
            by,
        )
        .await
        .unwrap();
    let limits = KbQueryLimits {
        max_body_bytes: 65_536,
        max_scan_nodes: 50,
        search_max_nodes: 50,
        max_search_results: 20,
        max_model_nodes: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_NODES,
        max_model_ports: mae_daemon::kb_floor_model::DEFAULT_MAX_MODEL_PORTS,
    };
    let calls = [
        (
            &owner,
            "kb/review.set_policy",
            json!({"kb_id": KB, "review_enabled": true, "code_prefixes": ["PRO"]}),
        ),
        (
            &owner,
            "kb/review.set_code",
            json!({"kb_id": KB, "node_id": "n1", "doc_code": "PRO-1"}),
        ),
        (
            &editor,
            "kb/review.request",
            json!({"kb_id": KB, "nodes": [{"node_id": "n1", "version": version}], "reason": "first issue"}),
        ),
    ];
    for (who, m, p) in calls {
        mae_daemon::review::dispatch(m, &p, &store, &person(who), limits)
            .await
            .unwrap_or_else(|e| panic!("{m}: {e:?}"));
    }
    identity.public().encoded()
}

fn ok(o: &Output, what: &str) -> String {
    assert!(
        o.status.success(),
        "{what}: exit {:?}\n{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn refused(o: &Output, what: &str) {
    assert_eq!(
        o.status.code(),
        Some(1),
        "{what}: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("NOT VERIFIED"),
        "{what}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exported_chain_verifies_in_another_process_with_no_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path());
    let key = write_chain(tmp.path()).await;
    let export = tmp.path().join("chain.jsonl");
    let cfg_s = cfg.display().to_string();
    let out = ok(
        &daemon(
            tmp.path(),
            &[
                "kb",
                "review",
                "export",
                "--kb-id",
                KB,
                "--out",
                &export.display().to_string(),
                "--config",
                &cfg_s,
            ],
        ),
        "export",
    );
    let head = out.lines().last().unwrap().to_string();
    let head_file = tmp.path().join("kept-head.json");
    std::fs::write(&head_file, &head).unwrap();

    // The verifier runs where no daemon configuration exists at all.
    let bare = tempfile::tempdir().unwrap();
    let verify = |file: &Path, key: &str, against: Option<&Path>| {
        let mut args = vec![
            "kb".to_string(),
            "review".into(),
            "verify".into(),
            "--in".into(),
            file.display().to_string(),
            "--key".into(),
            key.to_string(),
            "--config".into(),
            bare.path().join("absent.toml").display().to_string(),
        ];
        if let Some(a) = against {
            args.extend(["--against".into(), a.display().to_string()]);
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        daemon(bare.path(), &refs)
    };
    let text = ok(&verify(&export, &key, Some(&head_file)), "verify");
    assert!(
        text.contains("3 events") && text.ends_with("verified\n"),
        "{text}"
    );

    let original = std::fs::read(&export).unwrap();
    let mid = original.len() / 2;
    let mut changed = original.clone();
    changed[mid] = if changed[mid] == b'A' { b'B' } else { b'A' };
    let tampered = tmp.path().join("tampered.jsonl");
    std::fs::write(&tampered, &changed).unwrap();
    refused(&verify(&tampered, &key, None), "a changed byte");

    let other = Identity::generate("other").public().encoded();
    refused(&verify(&export, &other, None), "another key");

    // Cut the last event and re-use the old head line: the head no longer
    // names the last event.
    let lines: Vec<&str> = std::str::from_utf8(&original).unwrap().lines().collect();
    let cut = [&lines[..lines.len() - 2], &lines[lines.len() - 1..]]
        .concat()
        .join("\n");
    let cut_file = tmp.path().join("cut.jsonl");
    std::fs::write(&cut_file, cut).unwrap();
    refused(&verify(&cut_file, &key, Some(&head_file)), "a cut tail");
}

/// A chain from another producer, the committed fixture, verifies under its
/// test key through the binary: the format is E10's, not this daemon's.
#[test]
fn the_fixture_chain_verifies_through_the_binary() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../docs/verification/fixtures/review-api/events.json"
    ))
    .unwrap();
    let lines = fixture["export_jsonl"].as_array().unwrap();
    // The fixture's documented TEST key (seed bytes 0x01..0x20), never the
    // key its header claims.
    let seed: [u8; 32] = std::array::from_fn(|i| i as u8 + 1);
    let key = Identity::from_seed(&seed, "fixture").public().encoded();
    assert_eq!(lines[0]["daemon_key"], json!(key));
    let text: String = lines.iter().map(|l| l.to_string() + "\n").collect();
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("fixture.jsonl");
    std::fs::write(&file, text).unwrap();
    let out = daemon(
        tmp.path(),
        &[
            "kb",
            "review",
            "verify",
            "--in",
            &file.display().to_string(),
            "--key",
            &key,
        ],
    );
    let text = ok(&out, "fixture");
    assert!(text.contains("4 events"), "{text}");
}

/// A KB the daemon's own identity owns, in a stopped daemon's store, and a
/// member fingerprint bound to an identity-provider subject as a person.
/// Returns that person's fingerprint.
async fn daemon_owned_kb(dir: &Path, cfg: &Path) -> String {
    let identity = Identity::load_or_generate(&dir.join("identity"), "daemon").unwrap();
    std::fs::create_dir_all(dir.join("collab")).unwrap();
    {
        let backend = SqliteBackend::open(&dir.join("collab/state.db")).unwrap();
        let store = DocStore::new(Arc::new(backend), 500);
        let mut coll = KbCollectionDoc::new_owned(KB, &identity.fingerprint(), "daemon");
        coll.set_transport_policy(TransportPolicy::Hub);
        let by = mae_daemon::doc_editors::Attribution::Principal("seed");
        store
            .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), by)
            .await
            .unwrap();
    }
    let person = Identity::generate("approver").fingerprint();
    let cfg_s = cfg.display().to_string();
    let bind = [
        "binding",
        "bind",
        "--issuer",
        "https://idp.example",
        "--subject",
        "ana",
        "--fingerprint",
        &person,
        "--config",
        &cfg_s,
    ];
    ok(&daemon(dir, &bind), "bind");
    let kind = [
        "binding",
        "set-kind",
        "--fingerprint",
        &person,
        "--kind",
        "person",
        "--config",
        &cfg_s,
    ];
    ok(&daemon(dir, &kind), "set-kind");
    person
}

fn set_policy(dir: &Path, cfg: &Path, policy: &Value) -> Output {
    let (cfg_s, json) = (cfg.display().to_string(), policy.to_string());
    let args = [
        "kb",
        "review",
        "set-policy",
        "--kb-id",
        KB,
        "--json",
        &json,
        "--config",
        &cfg_s,
    ];
    daemon(dir, &args)
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// The stopped daemon's store judges as the running one would: on this KB,
/// which the daemon owns, a named member is refused whether or not it is a
/// bound person (an organisation's lists name groups only), and the
/// second-factor requirement its `[oauth]` can meet is accepted, recorded as
/// the operator `sudo` reported. Kills the offline path judging with no
/// configuration (a second factor never accepted) or without knowing the
/// daemon owns the KB.
#[tokio::test(flavor = "multi_thread")]
async fn set_policy_on_a_stopped_daemon_judges_as_the_running_one() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config_with(tmp.path(), "\n[oauth]\nsecond_factor_amr = [\"mfa\"]\n");
    let person = daemon_owned_kb(tmp.path(), &cfg).await;

    let stranger = Identity::generate("stranger").fingerprint();
    let out = set_policy(
        tmp.path(),
        &cfg,
        &json!({"review_enabled": true, "approvers": [{"member": stranger}]}),
    );
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("names directory groups only"),
        "{}",
        stderr(&out)
    );
    let named = set_policy(
        tmp.path(),
        &cfg,
        &json!({"approvers": [{"member": person}]}),
    );
    assert_eq!(
        named.status.code(),
        Some(1),
        "a bound person too: {}",
        stderr(&named)
    );
    assert!(
        stderr(&named).contains("names directory groups only"),
        "{}",
        stderr(&named)
    );

    let policy = json!({"review_enabled": true, "approval_requires_mfa": true,
        "in_force_on_approval": true, "approvers": [{"group": "approvers"}],
        "reviewers": [{"group": "reviewers"}]});
    let text = ok(&set_policy(tmp.path(), &cfg, &policy), "set-policy");
    let shown: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        shown["policy"]["approval_requires_mfa"],
        json!(true),
        "{text}"
    );
    assert_eq!(
        shown["policy"]["approvers"],
        json!([{"group": "approvers"}])
    );

    // On the chain, as the operator, under the account the command reported.
    let export = tmp.path().join("chain.jsonl");
    let cfg_s = cfg.display().to_string();
    let args = [
        "kb",
        "review",
        "export",
        "--kb-id",
        KB,
        "--out",
        &export.display().to_string(),
        "--config",
        &cfg_s,
    ];
    ok(&daemon(tmp.path(), &args), "export");
    let events: Vec<Value> = std::fs::read_to_string(&export)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l["type"] == "event")
        .map(|l| {
            let b = mae_sync::encoding::base64_to_update(l["canonical"].as_str().unwrap()).unwrap();
            serde_json::from_slice(&b).unwrap()
        })
        .collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["kind"], json!("policy_changed"));
    assert_eq!(events[0]["actor"]["kind"], json!("operator"));
    assert_eq!(events[0]["actor"]["os_user"], json!("ops-e2e"));
}

/// A daemon whose `[oauth]` accepts no second factor never binds a KB to one,
/// stopped or not.
#[tokio::test(flavor = "multi_thread")]
async fn set_policy_never_binds_a_kb_to_a_second_factor_the_daemon_accepts_none_of() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = config(tmp.path());
    daemon_owned_kb(tmp.path(), &cfg).await;
    let out = set_policy(tmp.path(), &cfg, &json!({"approval_requires_mfa": true}));
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("accepts none"), "{}", stderr(&out));
}

/// [`config`] for a daemon that will run: the collab service on the reserved
/// port, key mode, so it signs as the identity that wrote the chain.
#[cfg(unix)]
fn serving_config(dir: &Path, collab_port: u16) -> PathBuf {
    let d = dir.display();
    let path = dir.join("daemon.toml");
    std::fs::write(
        &path,
        format!(
            "socket = '{d}/kb.sock'\ndata_dir = '{d}/data'\n\n[collab]\nenabled = true\n\
             bind = '127.0.0.1:{collab_port}'\n\n[collab.storage]\ndata_dir = '{d}/collab'\n\n\
             [collab.auth]\nmode = 'key'\nidentity_dir = '{d}/identity'\n\
             authorized_keys = '{d}/identity/authorized_keys'\n\
             keystore = '{d}/identity/trusted_keys'\n"
        ),
    )
    .unwrap();
    path
}

/// The export of a RUNNING daemon, through the real binary: taken while the
/// daemon holds the store, it is the stopped daemon's export (header and every
/// event byte for byte; the head differs only in when it was signed), it
/// verifies, it is never written over a kept one, and with a byte changed or an
/// event dropped it does not verify. Without `--out` it goes to stdout.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_running_daemon_exports_the_chain_the_stopped_one_does() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let key = write_chain(&dir).await;
    // Key mode wants at least one client authorized.
    let client = Identity::generate("client").public().to_line();
    std::fs::write(dir.join("identity/authorized_keys"), format!("{client}\n")).unwrap();
    let cfg = serving_config(&dir, 1);
    let cfg_s = cfg.display().to_string();
    let export = |out: Option<&Path>| {
        let mut args = vec!["kb", "review", "export", "--kb-id", KB, "--config", &cfg_s];
        let out = out.map(|o| o.display().to_string());
        if let Some(o) = &out {
            args.extend(["--out", o]);
        }
        daemon(&dir, &args)
    };
    let stopped = dir.join("stopped.jsonl");
    ok(&export(Some(&stopped)), "export, stopped");

    let log = dir.join("daemon.log");
    let _running = daemon_harness::spawn_ready(|ports| {
        serving_config(&dir, ports.collab);
        let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"));
        cmd.arg("--config")
            .arg(&cfg)
            .env("HOME", &dir)
            .env("XDG_RUNTIME_DIR", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_DATA_HOME", dir.join("xdg-data"));
        daemon_harness::Launch {
            cmd,
            status_socket: dir.join("kb.sock"),
            log: log.clone(),
            collab: true,
            oauth: None,
        }
    })
    .await;

    let live = dir.join("live.jsonl");
    let printed = ok(&export(Some(&live)), "export, running");
    let (a, b) = (
        std::fs::read_to_string(&stopped).unwrap(),
        std::fs::read_to_string(&live).unwrap(),
    );
    let (a_lines, b_lines): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    assert_eq!(a_lines.len(), 5, "header, three events, head: {a}");
    assert_eq!(a_lines[..4], b_lines[..4]);
    let head = |line: &str| -> Value {
        let line: Value = serde_json::from_str(line).unwrap();
        let bytes =
            mae_sync::encoding::base64_to_update(line["canonical"].as_str().unwrap()).unwrap();
        let mut head: Value = serde_json::from_slice(&bytes).unwrap();
        head.as_object_mut().unwrap().remove("signed_at").unwrap();
        head
    };
    assert_eq!(head(a_lines[4]), head(b_lines[4]));
    assert!(a.ends_with('\n') && b.ends_with('\n'));
    // The head line printed to keep is the file's.
    assert_eq!(printed.lines().last(), b_lines.last().copied());

    let verify = |text: &str| {
        let file = dir.join("check.jsonl");
        std::fs::write(&file, text).unwrap();
        daemon(
            &dir,
            &[
                "kb",
                "review",
                "verify",
                "--in",
                &file.display().to_string(),
                "--key",
                &key,
            ],
        )
    };
    assert!(ok(&verify(&b), "verify").contains("3 events"));
    let mut changed = b.clone().into_bytes();
    let at = b.find("\"canonical\":\"").unwrap() + 20;
    changed[at] = if changed[at] == b'A' { b'B' } else { b'A' };
    refused(
        &verify(std::str::from_utf8(&changed).unwrap()),
        "a changed byte",
    );
    let dropped: String = b_lines
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 2)
        .map(|(_, l)| format!("{l}\n"))
        .collect();
    refused(&verify(&dropped), "a dropped event");

    let again = export(Some(&live));
    assert_eq!(again.status.code(), Some(1), "{}", stderr(&again));
    assert_eq!(
        std::fs::read_to_string(&live).unwrap(),
        b,
        "not overwritten"
    );

    let piped = ok(&export(None), "export to stdout");
    assert_eq!(piped.lines().count(), 5, "{piped}");
    assert!(piped.lines().take(4).eq(b_lines[..4].iter().copied()));
    assert!(ok(&verify(&piped), "verify stdout").contains("3 events"));
}
