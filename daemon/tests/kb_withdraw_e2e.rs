//! G3.3: `mae-daemon kb withdraw|restore` against a running daemon, over the
//! real listener: HTTPS JSON-RPC, the sync WebSocket and the blob route.
//!
//! Each property is checked from the side that would break it:
//! - a member, and the owner, are refused `kb_withdrawn` on every transport,
//!   including on a socket opened before the withdrawal; a check made in one
//!   transport's handler only fails here (`mutants/kb-withdraw.toml`);
//! - a caller who could not read the KB gets, byte for byte, the answer it got
//!   before, so the setting is no oracle;
//! - `/ws/ticket` names no KB and is not refused;
//! - the setting survives a restart, and a restore serves the KB at once;
//! - each act is in the activity record, before and after it runs.

mod daemon_harness;
mod ws_common;

use std::path::Path;

use serde_json::{json, Value};
use ws_common::*;

const KB: &str = "kwd";
const NODE: &str = "concept:held";
const BLOB: &str = "/kb/kwd/blobs/0000000000000000000000000000000000000000000000000000000000000000";

/// The first file named `name` under `dir`.
fn find(dir: &Path, name: &str) -> Option<std::path::PathBuf> {
    for entry in std::fs::read_dir(dir).ok()? {
        let p = entry.ok()?.path();
        if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find(&p, name) {
                return Some(found);
            }
        }
    }
    None
}

/// `mae-daemon kb <args>` against `d`, as the operator runs it.
fn kb_cli(d: &Daemon, args: &[&str]) -> (bool, String) {
    let root = d.root();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .arg("--config")
        .arg(d.config())
        .arg("--data-dir")
        .arg(root)
        .arg("kb")
        .args(args)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_RUNTIME_DIR", root)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned()
        + String::from_utf8_lossy(&out.stderr).as_ref();
    (out.status.success(), text)
}

fn act(d: &Daemon, verb: &str) {
    let (ok, out) = kb_cli(
        d,
        &[verb, "--kb-id", KB, "--reason", "test: takedown request"],
    );
    assert!(ok, "kb {verb}: {out}");
}

/// The admin events the activity record holds, as exported.
fn admin_events(d: &Daemon) -> Vec<Value> {
    let file = d.root().join("export.jsonl");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .args(["--config", d.config().to_str().unwrap()])
        .args(["--data-dir", d.root().to_str().unwrap()])
        .args(["activity", "export", "--out", file.to_str().unwrap()])
        .env("XDG_RUNTIME_DIR", d.root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|line| {
            use base64::Engine;
            let body = base64::engine::general_purpose::STANDARD
                .decode(line["body"].as_str()?)
                .ok()?;
            serde_json::from_slice::<Value>(&body).ok()
        })
        .filter(|v| {
            let s = v.to_string();
            s.contains("kb.withdraw") || s.contains("kb.restore") || s.contains("kb.export")
        })
        .collect()
}

/// What a caller gets from each transport for KB `KB`: the HTTPS read, the
/// WebSocket join and node fetch, and the blob download.
async fn answers(d: &Daemon, token: &str, ws: &mut Ws) -> Value {
    let get = rpc_http(
        d,
        token,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": NODE}),
    )
    .await;
    let join = ws.call(901, "kb/join", json!({"kb_id": KB})).await;
    let fetch = ws
        .call(902, "kb/node_fetch", json!({"kb_id": KB, "node_id": NODE}))
        .await;
    let blob = get_http(d, token, BLOB).await;
    let page = get_http(d, token, &format!("/kb/{KB}/{NODE}")).await;
    json!({
        "site_page_status": page.status,
        "http_get": get.json(),
        "ws_join": join,
        "ws_node_fetch": fetch,
        "blob_get": {"status": blob.status, "body": blob.json()},
    })
}

fn kinds(a: &Value) -> [String; 4] {
    [
        a["http_get"]["error"]["data"]["kind"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        kind(&a["ws_join"]),
        kind(&a["ws_node_fetch"]),
        a["blob_get"]["body"]["kind"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    ]
}

#[tokio::test]
async fn a_withdrawn_kb_answers_no_one_and_a_restore_serves_it_again() {
    let mut d = spawn(Opts {
        oauth_extra:
            "attachments_enabled = true\nsite_enabled = true\n[activity]\nenabled = true\n".into(),
        ..Opts::default()
    })
    .await;
    let (alice, carol, bob) = (
        d.token("SHA256:alice", 3600),
        d.token("SHA256:carol", 3600),
        d.token("SHA256:bob", 3600),
    );
    let mut owner = connect_bearer(&d, &alice).await;
    let share = kb_share(KB, &[(NODE, "Held Title", "held body")]);
    assert!(owner.call(1, "kb/share", share).await["error"].is_null());
    let restrictive = json!({"kb_id": KB, "policy": "restrictive"});
    assert!(owner.call(2, "kb/set_policy", restrictive).await["error"].is_null());
    let add = json!({"kb_id": KB, "member": "SHA256:carol", "role": "viewer", "label": "carol"});
    assert!(owner.call(3, "kb/add_member", add).await["error"].is_null());
    let mut member = connect_bearer(&d, &carol).await;
    let mut stranger = connect_bearer(&d, &bob).await;

    // No RPC reaches the control: the owner tries every name it could have,
    // on the socket and over HTTPS, and the KB is still served.
    for (i, m) in [
        "kb.withdraw",
        "kb/withdraw",
        "kb/restore",
        "kb/query.withdraw",
        "kb/set_withdrawn",
    ]
    .into_iter()
    .enumerate()
    {
        let p = json!({"kb_id": KB, "withdrawn": true, "reason": "agent"});
        let ws = owner.call(50 + i as u64, m, p.clone()).await;
        assert!(!ws["error"].is_null(), "{m} over the socket: {ws}");
        let http = rpc_http(&d, &alice, m, p).await.json();
        assert!(!http["error"].is_null(), "{m} over HTTPS: {http}");
    }
    let member_before = answers(&d, &carol, &mut member).await;
    assert_eq!(
        member_before["http_get"]["result"]["title"], "Held Title",
        "{member_before}"
    );
    assert!(
        member_before["ws_join"]["error"].is_null(),
        "{member_before}"
    );
    assert_eq!(member_before["site_page_status"], 200, "{member_before}");
    let stranger_before = answers(&d, &bob, &mut stranger).await;
    assert_eq!(
        kinds(&stranger_before)[0],
        "not_member",
        "{stranger_before}"
    );

    // An act the activity record cannot hold does not run.
    let db = find(d.root(), "activity.db").expect("the daemon's activity record");
    let mode = |m| std::fs::set_permissions(&db, std::os::unix::fs::PermissionsExt::from_mode(m));
    mode(0o400).unwrap();
    let (ok, out) = kb_cli(&d, &["withdraw", "--kb-id", KB, "--reason", "unrecorded"]);
    mode(0o600).unwrap();
    assert!(!ok && out.contains("does not run"), "{out}");
    assert_eq!(
        answers(&d, &carol, &mut member).await,
        member_before,
        "nothing changed"
    );

    act(&d, "withdraw");
    // The sockets opened before the withdrawal are refused too.
    let member_after = answers(&d, &carol, &mut member).await;
    assert_eq!(
        kinds(&member_after),
        ["kb_withdrawn"; 4].map(String::from),
        "{member_after}"
    );
    assert_eq!(member_after["blob_get"]["status"], 403);
    assert_eq!(
        member_after["site_page_status"], 404,
        "the site's one not-found"
    );
    let owner_after = answers(&d, &alice, &mut owner).await;
    assert_eq!(
        kinds(&owner_after),
        ["kb_withdrawn"; 4].map(String::from),
        "{owner_after}"
    );
    for a in [&member_after, &owner_after] {
        assert!(!a.to_string().contains("held body"), "{a}");
    }
    assert_eq!(
        answers(&d, &bob, &mut stranger).await,
        stranger_before,
        "a caller refused before gets the same bytes"
    );
    let ticket = mint_ticket(&d, &carol, None).await;
    assert!(
        ticket.json()["ticket"].is_string(),
        "/ws/ticket names no KB: {}",
        ticket.body
    );
    let mine = rpc_http(&d, &carol, "kb/query.my_kbs", json!({}))
        .await
        .json();
    assert!(
        !mine.to_string().contains(KB),
        "my_kbs lists what the gate admits: {mine}"
    );

    // Durable: a restart keeps it withdrawn.
    d.restart().await;
    let mut member = connect_bearer(&d, &carol).await;
    let after_restart = answers(&d, &carol, &mut member).await;
    assert_eq!(
        kinds(&after_restart),
        ["kb_withdrawn"; 4].map(String::from),
        "{after_restart}"
    );

    pin_fixtures(&member_after, &stranger_before);

    // The operator's export still reads it, says so, and is recorded.
    d.stop().await;
    let out_dir = d.root().join("export-out");
    let (ok, out) = kb_cli(
        &d,
        &["export", "--kb-id", KB, "--out", out_dir.to_str().unwrap()],
    );
    // Said and recorded before the export reads anything. (This KB was
    // shared, not seeded, so the export itself then refuses: it has no org
    // source to write back; a seeded KB's would be written.)
    assert!(out.contains("is withdrawn from this server"), "{out}");
    assert!(!ok && out.contains("not org-literal-v1"), "{out}");
    d.start().await;
    let mut member = connect_bearer(&d, &carol).await;

    act(&d, "restore");
    let restored = answers(&d, &carol, &mut member).await;
    assert_eq!(
        restored["http_get"]["result"]["title"], "Held Title",
        "{restored}"
    );
    assert!(restored["ws_join"]["error"].is_null(), "{restored}");
    // Idempotent: a second restore changes nothing and still succeeds.
    let (ok, out) = kb_cli(&d, &["restore", "--kb-id", KB, "--reason", "again"]);
    assert!(ok && out.contains("\"changed\":false"), "{out}");

    let events = admin_events(&d);
    let phases: Vec<(String, String)> = events
        .iter()
        .map(|e| {
            let s = e.to_string();
            let action = ["withdraw", "restore", "export"]
                .into_iter()
                .find(|a| s.contains(&format!("kb.{a}")))
                .unwrap();
            let phase = ["requested", "done", "failed"]
                .into_iter()
                .find(|p| s.contains(&format!("\"{p}\"")))
                .unwrap_or("-");
            (action.to_string(), phase.to_string())
        })
        .collect();
    let want: Vec<(String, String)> = [
        ("withdraw", "requested"),
        ("withdraw", "done"),
        ("export", "-"),
        ("restore", "requested"),
        ("restore", "done"),
        ("restore", "requested"),
        ("restore", "done"),
    ]
    .iter()
    .map(|(a, p)| (a.to_string(), p.to_string()))
    .collect();
    assert_eq!(phases, want, "{events:#?}");
}

/// A withdrawn KB's refusals as a client gets them, written with
/// `MAE_BLESS_FIXTURES` set and compared whole after: the HTTPS JSON-RPC
/// answer, the WebSocket answers and the blob download, plus what a caller
/// refused before gets (unchanged by the withdrawal).
fn pin_fixtures(member: &Value, stranger: &Value) {
    let dir = format!(
        "{}/../docs/verification/fixtures/kb-withdraw",
        env!("CARGO_MANIFEST_DIR")
    );
    let files = [
        (
            "member_refused.json",
            json!({
                "description": "A member, or the owner, of a KB the operator withdrew \
                    (`mae-daemon kb withdraw`): kb/query.get over HTTPS, kb/join and \
                    kb/node_fetch on the sync WebSocket (also on a socket opened before), and \
                    GET of an attachment. Every request naming the KB is refused with \
                    data.kind kb_withdrawn; /ws/ticket names no KB and is not; \
                    kb/query.my_kbs no longer lists it. `mae-daemon kb restore` serves it again \
                    at once.",
                "answers": member,
            }),
        ),
        (
            "stranger_unchanged.json",
            json!({
                "description": "A caller who is not a member of a withdrawn KB gets exactly \
                    the answers it got before the withdrawal: whether a KB is withdrawn is \
                    told only to a caller its role admits.",
                "answers": stranger,
            }),
        ),
    ];
    for (name, fixture) in files {
        let path = format!("{dir}/{name}");
        if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                &path,
                serde_json::to_string_pretty(&fixture).unwrap() + "\n",
            )
            .unwrap();
        }
        let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            pinned, fixture,
            "regenerate {path} with MAE_BLESS_FIXTURES=1"
        );
    }
}
