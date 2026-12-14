//! ADR-098 Amendment 1, Phase C's read path, over the real wire: a real
//! `mae-daemon` with a real TLS listener, a mock JWKS issuing real RS256
//! tokens, the real `mae-daemon binding` CLI run against the serving daemon,
//! and real Ed25519 member keys.
//!
//! What the in-process tests (`src/oauth_binding_tests.rs`,
//! `src/tests/identity_binding_listener_tests.rs`, `src/identity_binding_tests.rs`)
//! cannot show and this does: the routes exist on the listener and refuse a
//! self-issued token; a binding made by proof is what the next request
//! resolves to; the CLI's `set-kind` and `unbind` reach a RUNNING daemon on its
//! next request; the group gate refuses before anything is written; and no
//! network method changes a binding or its kind, nor names another principal's
//! binding in its answer.

mod daemon_harness;
mod idp_common;

use std::path::{Path, PathBuf};

use idp_common::{idp_keys, idp_token, idp_token_with, spawn_jwks, AUD, ISS};
use mae_daemon::oauth_self_issue::mint_self_token;
use mae_mcp::identity::Identity;
use serde_json::{json, Value};

const GROUP: &str = "mae-readers";
/// The second allowed group: Bob carries only this one, Alice only `GROUP`,
/// so each is admitted by ONE of the two (the gate is any-of).
const OTHER_GROUP: &str = "staff";

struct Daemon {
    _proc: daemon_harness::Process,
    tmp: tempfile::TempDir,
    base: String,
    identity: Identity,
    pem: String,
    http: reqwest::Client,
}

async fn spawn() -> Daemon {
    spawn_with("").await
}

/// [`spawn`], with `extra` lines appended to `[oauth]`.
async fn spawn_with(extra: &str) -> Daemon {
    let (pem, jwks) = idp_keys();
    let jwks_addr = spawn_jwks(&jwks).await;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let (cert, key) = (root.join("tls.crt"), root.join("tls.key"));
    let cert_der = daemon_harness::write_self_signed_cert(&cert, &key);
    let id_dir = root.join("identity");
    let identity = Identity::generate("daemon-under-test");
    identity.save(&id_dir).unwrap();
    let ak = id_dir.join("authorized_keys");
    std::fs::write(
        &ak,
        format!("{}\n", Identity::generate("c").public().to_line()),
    )
    .unwrap();
    let proc = daemon_harness::spawn_ready(|ports| {
        let config = format!(
            r#"
[collab]
enabled = true
bind = "127.0.0.1:{collab}"

[collab.auth]
mode = "key"
identity_dir = "{id_dir}"
authorized_keys = "{ak}"

[oauth]
enabled = true
bind = "127.0.0.1:{oauth}"
canonical_resource_uri = "{AUD}"
jwks_url = "http://127.0.0.1:{jwks}/jwks"
issuer = "{ISS}"
cert_path = "{cert}"
key_path = "{key}"
kb_query_enabled = true
self_issued_tokens_enabled = true
identity_binding_enabled = true
allowed_groups = ["{GROUP}", "{OTHER_GROUP}"]
{extra}
"#,
            collab = ports.collab,
            oauth = ports.oauth,
            jwks = jwks_addr.port(),
            id_dir = id_dir.display(),
            ak = ak.display(),
            cert = cert.display(),
            key = key.display(),
        );
        std::fs::write(root.join("daemon.toml"), config).unwrap();
        let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"));
        cmd.arg("--config")
            .arg(root.join("daemon.toml"))
            .arg("--data-dir")
            .arg(&root)
            .env("XDG_RUNTIME_DIR", &root);
        daemon_harness::Launch {
            cmd,
            status_socket: root.join("mae-daemon.sock"),
            log: root.join("daemon.log"),
            collab: true,
            oauth: Some(daemon_harness::OauthProbe {
                cert_der: cert_der.clone(),
                ws_ticket: false,
            }),
        }
    })
    .await;
    Daemon {
        base: format!("https://{}", proc.ports.oauth_addr()),
        _proc: proc,
        tmp,
        identity,
        pem,
        http: reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap(),
    }
}

impl Daemon {
    fn root(&self) -> &Path {
        self.tmp.path()
    }

    /// The administrator's CLI, against this serving daemon's own data dir.
    fn cli(&self, args: &[&str]) -> (bool, String) {
        idp_common::binding_cli(&self.root().join("daemon.toml"), self.root(), args)
    }

    /// Status and raw body of a POST to `path`.
    async fn post(&self, path: &str, token: &str, body: Value) -> (u16, String) {
        let r = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    /// The bare probe: who the listener resolved the token to.
    async fn whoami(&self, token: &str) -> (u16, Value) {
        let r = self
            .http
            .get(&self.base)
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = r.status().as_u16();
        (
            status,
            serde_json::from_str(&r.text().await.unwrap()).unwrap_or(Value::Null),
        )
    }

    fn self_token(&self, fp: &str) -> String {
        mint_self_token(&self.identity, fp, AUD, 3600).unwrap()
    }

    /// Rows the collab store holds: a CRDT write would change one of these.
    fn store_rows(&self) -> (i64, i64) {
        let path: PathBuf = self.root().join("collab").join("state.db");
        let conn =
            sqlite::Connection::open_with_flags(&path, sqlite::OpenFlags::new().with_read_only())
                .unwrap();
        let count = |sql: &str| {
            let mut st = conn.prepare(sql).unwrap();
            st.next().unwrap();
            st.read::<i64, _>(0).unwrap()
        };
        (
            count("SELECT COUNT(*) FROM wal"),
            count("SELECT COUNT(*) FROM snapshots"),
        )
    }
}

fn json_of(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or(Value::Null)
}

/// The IdP subject behind `token` is unbound: typed, never a fingerprint, and an agent.
async fn assert_unbound(d: &Daemon, token: &str) {
    let (status, who) = d.whoami(token).await;
    assert_eq!(status, 200, "{who}");
    assert!(
        who["principal"]
            .as_str()
            .unwrap()
            .starts_with("idp-unbound:"),
        "{who}"
    );
    assert_eq!(who["kind"], "agent");
}

/// C2 over the wire: a self-issued token is refused a challenge, the route is
/// POST-only, and the IdP subject binds `member`'s key by proof. Returns the
/// bind body, for the replay check.
async fn bind_by_proof(d: &Daemon, member: &Identity, alice: &str) -> Value {
    let fp = member.fingerprint();
    // A self-issued token's principal already is a fingerprint.
    let (status, raw) = d
        .post(
            "/identity/challenge",
            &d.self_token(&fp),
            json!({"fingerprint": fp}),
        )
        .await;
    assert_eq!(
        (status, json_of(&raw)["kind"].clone()),
        (403, json!("issuer_not_supported")),
        "{raw}"
    );
    let get = d
        .http
        .get(format!("{}/identity/challenge", d.base))
        .bearer_auth(alice)
        .send()
        .await
        .unwrap();
    assert_eq!(get.status().as_u16(), 405);

    let (status, raw) = d
        .post("/identity/challenge", alice, json!({"fingerprint": fp}))
        .await;
    assert_eq!(status, 200, "{raw}");
    // Signed by the editor's own signer (`mae --sign-identity-challenge`),
    // given the daemon's answer exactly as received.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let me = mae_mcp::identity_challenge::Claimant {
        issuer: ISS,
        subject: "alice@idp",
        audience: AUD,
    };
    let (_, bind) = mae_mcp::identity_challenge::sign_challenge(member, me, &raw, now).unwrap();
    let (status, raw) = d.post("/identity/bind", alice, bind.clone()).await;
    assert_eq!(status, 200, "{raw}");

    let (_, who) = d.whoami(alice).await;
    assert_eq!(
        (who["principal"].as_str(), who["kind"].as_str()),
        (Some(fp.as_str()), Some("agent"))
    );
    let (ok, list) = d.cli(&["list"]);
    assert!(ok, "{list}");
    let row = list.lines().find(|l| l.contains("alice@idp")).expect(&list);
    assert!(
        row.contains(&fp) && row.contains("\tagent\tproof\t"),
        "{row}"
    );

    bind
}

/// D4: a token without an allowed group is refused before anything is
/// written; any ONE allowed group admits.
async fn group_gate_refuses_without_writing(d: &Daemon, fp: &str) {
    // D4: the group removed at the IdP; refused before anything is written.
    let before = d.store_rows();
    let groupless = idp_token(&d.pem, "alice@idp", &["other"]);
    let (status, raw) = d
        .post(
            "/",
            &groupless,
            json!({"jsonrpc": "2.0", "id": 1,
        "method": "kb/query.my_kbs", "params": {}}),
        )
        .await;
    assert_eq!(
        (status, json_of(&raw)["kind"].clone()),
        (403, json!("group_required")),
        "{raw}"
    );
    let (status, _) = d
        .post(
            "/identity/challenge",
            &groupless,
            json!({"fingerprint": fp}),
        )
        .await;
    assert_eq!(status, 403);
    assert_eq!(
        d.store_rows(),
        before,
        "a refused session must write nothing"
    );
    assert!(d.cli(&["list"]).1.contains(fp), "nor touch the binding");
    // Any ONE allowed group admits: the other of the two, alone.
    let other_group_only = idp_token(&d.pem, "alice@idp", &[OTHER_GROUP]);
    let (status, who) = d.whoami(&other_group_only).await;
    assert_eq!(
        (status, who["principal"].as_str()),
        (200, Some(fp)),
        "{who}"
    );
}

#[tokio::test]
async fn binding_by_proof_kind_group_gate_and_unbind_over_the_real_wire() {
    let d = spawn().await;
    let member = Identity::generate("alice-member-key");
    let fp = member.fingerprint();
    let alice = idp_token(&d.pem, "alice@idp", &[GROUP]);
    assert_unbound(&d, &alice).await;
    let bind = bind_by_proof(&d, &member, &alice).await;

    // C3: person only with an IdP session on a flagged binding.
    assert!(
        d.cli(&["set-kind", "--fingerprint", &fp, "--kind", "person"])
            .0
    );
    assert_eq!(d.whoami(&alice).await.1["kind"], "person");
    assert_eq!(d.whoami(&d.self_token(&fp)).await.1["kind"], "agent");

    group_gate_refuses_without_writing(&d, &fp).await;

    // Replayed bind: the challenge is spent.
    let (status, raw) = d.post("/identity/bind", &alice, bind).await;
    assert_eq!(
        (status, json_of(&raw)["kind"].clone()),
        (403, json!("challenge_invalid")),
        "{raw}"
    );

    // Unbind on the running daemon holds on the next request.
    assert!(d.cli(&["unbind", "--fingerprint", &fp]).0);
    assert_unbound(&d, &alice).await;

    // ADR-117 D7: the three changes, each logged as who made it; the refused
    // replay and the group gate's refusal logged nothing.
    let (ok, log) = d.cli(&["log"]);
    assert!(ok, "{log}");
    let rows: Vec<Vec<&str>> = log
        .lines()
        .skip(1)
        .filter(|l| !l.starts_with("chain"))
        .map(|l| l.split('\t').collect())
        .collect();
    let summary: Vec<(&str, &str, &str, &str, &str)> = rows
        .iter()
        .map(|r| (r[2], r[5], r[6], r[7], r[9]))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("bind", fp.as_str(), "-", "agent", "proof"),
            ("set_kind", fp.as_str(), "agent", "person", "cli"),
            ("unbind", fp.as_str(), "person", "-", "cli"),
            ("revoke", fp.as_str(), "-", "-", "cli"),
        ],
        "{log}"
    );
    assert!(log.contains("chain ok: 4 entries"), "{log}");
}

/// Two admin bindings made with the local CLI (alice flagged a person).
fn admin_bindings(d: &Daemon, alice_fp: &str, bob_fp: &str) {
    assert!(
        d.cli(&[
            "bind",
            "--issuer",
            ISS,
            "--subject",
            "alice@idp",
            "--fingerprint",
            alice_fp
        ])
        .0
    );
    assert!(
        d.cli(&[
            "set-kind",
            "--issuer",
            ISS,
            "--subject",
            "alice@idp",
            "--kind",
            "person"
        ])
        .0
    );
    assert!(
        d.cli(&[
            "bind",
            "--issuer",
            ISS,
            "--subject",
            "bob@idp",
            "--fingerprint",
            bob_fp
        ])
        .0
    );
}

/// Every network request that might change a binding or a kind, as bob.
async fn every_mutation_attempt(d: &Daemon, bob: &str, bob_fp: &str) -> Vec<(u16, String)> {
    let mut answers = Vec::new();
    for method in [
        "kb/query.my_kbs",
        "kb/query.capabilities",
        "kb/query.self_token",
        "binding/set_kind",
        "binding/unbind",
        "binding/bind",
        "identity/set_kind",
        "kb/query.set_kind",
    ] {
        let params = json!({"kb_id": "k", "fingerprint": bob_fp, "kind": "person",
            "issuer": ISS, "subject": "bob@idp"});
        answers.push(
            d.post(
                "/",
                bob,
                json!({"jsonrpc": "2.0", "id": 1, "method": method,
            "params": params}),
            )
            .await,
        );
    }
    for (path, body) in [
        (
            "/identity/bind",
            json!({"fingerprint": bob_fp, "kind": "person"}),
        ),
        (
            "/identity/bind",
            json!({"challenge_id": "x", "public_key": "x", "signature": "x"}),
        ),
        ("/identity/unbind", json!({"fingerprint": bob_fp})),
        (
            "/identity/set_kind",
            json!({"fingerprint": bob_fp, "kind": "person"}),
        ),
        (
            "/identity/challenge",
            json!({"fingerprint": bob_fp, "kind": "person"}),
        ),
    ] {
        answers.push(d.post(path, bob, body).await);
    }
    answers
}

#[tokio::test]
async fn no_network_method_changes_a_binding_or_names_another_principals() {
    let d = spawn().await;
    let (alice_fp, bob_fp) = (
        Identity::generate("a").fingerprint(),
        Identity::generate("b").fingerprint(),
    );
    admin_bindings(&d, &alice_fp, &bob_fp);
    let (_, before) = d.cli(&["list"]);
    let (_, log_before) = d.cli(&["log"]);
    assert!(
        before.contains("\tadmin\t"),
        "admin bindings are shown as such: {before}"
    );

    let bob = idp_token(&d.pem, "bob@idp", &[OTHER_GROUP]);
    let answers = every_mutation_attempt(&d, &bob, &bob_fp).await;
    for (status, raw) in &answers {
        for other in [alice_fp.as_str(), "alice@idp"] {
            assert!(
                !raw.contains(other),
                "status {status} names another principal's binding: {raw}"
            );
        }
    }
    let (_, after) = d.cli(&["list"]);
    assert_eq!(after, before, "a network request changed the binding table");
    let (_, log_after) = d.cli(&["log"]);
    assert_eq!(
        log_after, log_before,
        "a network request wrote the binding log"
    );
    assert_eq!(d.whoami(&bob).await.1["kind"], "agent");
}

impl Daemon {
    /// Status and parsed body of a GET to `path`.
    async fn get(&self, path: &str, token: &str) -> (u16, Value) {
        let r = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), json_of(&r.text().await.unwrap()))
    }
}

fn kind_of(answer: &(u16, String)) -> (u16, Value) {
    (answer.0, json_of(&answer.1)["kind"].clone())
}

/// ADR-098 Amendment 5 over the real wire. A person with a fresh second
/// factor unbinds their own key, and that key is then refused everywhere:
/// self-issued tokens, its old binding, binding it again. Only the local CLI
/// lifts that. Everyone else is refused first: a self-issued token for the
/// key, an agent binding, no second factor, a stale one, another key.
/// Kills: unbind without revocation, revocation not enforced on HTTPS, a
/// missing check, the log not naming the holder and its sign-in.
#[tokio::test]
async fn a_person_unbinds_their_own_key_and_it_is_revoked_everywhere() {
    let d = spawn_with("second_factor_amr = [\"mfa\"]\nsecond_factor_max_age_secs = 120").await;
    let member = Identity::generate("alice-member-key");
    let fp = member.fingerprint();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let tok = |amr: &[&str], at: u64| {
        idp_token_with(
            &d.pem,
            "alice@idp",
            &[GROUP],
            json!({"amr": amr, "auth_time": at}),
        )
    };
    let (fresh, weak, stale) = (
        tok(&["pwd", "mfa"], now),
        tok(&["pwd"], now),
        tok(&["mfa"], now - 600),
    );

    // With a second factor configured, the challenge needs one too.
    let weak_challenge = d
        .post("/identity/challenge", &weak, json!({"fingerprint": fp}))
        .await;
    assert_eq!(
        kind_of(&weak_challenge),
        (403, json!("mfa_required")),
        "{weak_challenge:?}"
    );
    bind_by_proof(&d, &member, &fresh).await;
    let (status, own) = d.get("/identity/binding", &fresh).await;
    assert_eq!(
        (status, own["fingerprint"].as_str()),
        (200, Some(fp.as_str())),
        "{own}"
    );

    let unbind = |token: String, key: String| {
        let d = &d;
        async move {
            d.post("/identity/unbind", &token, json!({"fingerprint": key}))
                .await
        }
    };
    // Still an agent binding: no person, no unbind.
    let agent = unbind(fresh.clone(), fp.clone()).await;
    assert_eq!(
        kind_of(&agent),
        (403, json!("agent_forbidden")),
        "{agent:?}"
    );
    assert!(
        d.cli(&["set-kind", "--fingerprint", &fp, "--kind", "person"])
            .0
    );
    for (token, key, want) in [
        (
            d.self_token(&fp),
            fp.clone(),
            (403, json!("issuer_not_supported")),
        ),
        (weak.clone(), fp.clone(), (403, json!("mfa_required"))),
        (
            stale.clone(),
            fp.clone(),
            (403, json!("reauthentication_required")),
        ),
        (
            fresh.clone(),
            Identity::generate("x").fingerprint(),
            (409, json!("binding_conflict")),
        ),
    ] {
        let answer = unbind(token, key).await;
        assert_eq!(kind_of(&answer), want, "{answer:?}");
    }
    assert!(
        d.cli(&["list"]).1.contains(&fp),
        "every refusal left the binding"
    );
    assert_eq!(d.whoami(&d.self_token(&fp)).await.0, 200);

    let done = unbind(fresh.clone(), fp.clone()).await;
    assert_eq!(done.0, 200, "{done:?}");
    assert_eq!(
        json_of(&done.1),
        json!({"unbound": fp, "issuer": ISS, "subject": "alice@idp", "revoked": true})
    );

    // The key is refused everywhere; the subject is unbound.
    let (status, why) = d.whoami(&d.self_token(&fp)).await;
    assert_eq!(
        (status, why["kind"].clone()),
        (403, json!("key_revoked")),
        "{why}"
    );
    assert_unbound(&d, &fresh).await;
    let (status, why) = d.get("/identity/binding", &fresh).await;
    assert_eq!(
        (status, why["kind"].clone()),
        (409, json!("identity_not_bound")),
        "{why}"
    );
    let (status, raw) = d
        .post("/identity/challenge", &fresh, json!({"fingerprint": fp}))
        .await;
    assert_eq!(status, 200, "{raw}");
    let me = mae_mcp::identity_challenge::Claimant {
        issuer: ISS,
        subject: "alice@idp",
        audience: AUD,
    };
    let (_, bind) = mae_mcp::identity_challenge::sign_challenge(&member, me, &raw, now).unwrap();
    let again = d.post("/identity/bind", &fresh, bind).await;
    assert_eq!(kind_of(&again), (409, json!("key_revoked")), "{again:?}");

    // The log names the holder and the sign-in that did it, and holds.
    let (ok, log) = d.cli(&["log"]);
    assert!(ok, "{log}");
    let mine: Vec<&str> = log.lines().filter(|l| l.contains("\tself\t")).collect();
    assert_eq!(mine.len(), 2, "{log}");
    assert!(
        mine[0].contains("\tunbind\t") && mine[1].contains("\trevoke\t"),
        "{log}"
    );
    assert!(mine.iter().all(|l| l.contains("amr=pwd,mfa")), "{log}");
    assert!(d.cli(&["revoked"]).1.contains(&fp));

    // Only the local CLI lifts it.
    assert!(d.cli(&["unrevoke", "--fingerprint", &fp]).0);
    assert_eq!(d.whoami(&d.self_token(&fp)).await.0, 200);
}
