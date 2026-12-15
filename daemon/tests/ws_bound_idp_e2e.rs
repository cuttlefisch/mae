//! A bound identity-provider login on the sync WebSocket (ADR-099 Amendment 2,
//! E1/E2/E5), over the real listener: a real daemon, a mock JWKS issuing real
//! RS256 tokens, bindings made and removed with the real `mae-daemon binding`
//! CLI while the daemon serves, real member fingerprints.
//!
//! Each property is checked from the side that would break it: the switch off
//! must refuse a token that IS bound and valid elsewhere; an unbound token must
//! never open a socket; the group gate must answer before the binding is read;
//! a renewal must notice an unbind or a rebind made after the socket opened.

mod daemon_harness;
mod idp_common;
mod ws_common;

use idp_common::{binding_cli, idp_keys, idp_token, spawn_jwks, ISS};
use mae_mcp::identity::Identity;
use mae_sync::encoding::update_to_base64;
use serde_json::{json, Value};
use ws_common::*;

const GROUP: &str = "mae-pilot";

/// A daemon with an external issuer, `ws_accept_bound_idp = accept`, and the
/// issuer's signing key.
struct Pilot {
    d: Daemon,
    pem: String,
}

async fn pilot(accept: bool) -> Pilot {
    pilot_capped(accept, None, Opts::default().renew_lead_secs).await
}

/// [`pilot`], with `ws_max_idp_session_secs = cap` and `ws_renew_lead_secs = lead`.
async fn pilot_capped(accept: bool, cap: Option<u64>, lead: u64) -> Pilot {
    pilot_with(accept, cap, lead, None).await
}

/// [`pilot_capped`], with `ws_ping_secs = ping` (`None`: the default, 30 s).
async fn pilot_with(accept: bool, cap: Option<u64>, lead: u64, ping: Option<u64>) -> Pilot {
    let (pem, jwks) = idp_keys();
    let jwks_port = spawn_jwks(&jwks).await.port();
    let d = spawn(Opts {
        idp: Some(IdpOpts {
            jwks_port,
            issuer: ISS.to_string(),
            allowed_groups: vec![GROUP.to_string()],
            accept_bound_idp: accept,
            max_session_secs: cap,
        }),
        renew_lead_secs: lead,
        ping_secs: ping,
        ..Opts::default()
    })
    .await;
    Pilot { d, pem }
}

impl Pilot {
    /// An IdP token for `sub`, in the allowed group.
    fn token(&self, sub: &str) -> String {
        idp_token(&self.pem, sub, &[GROUP])
    }

    /// An IdP token for `sub` with no allowed group.
    fn groupless(&self, sub: &str) -> String {
        idp_token(&self.pem, sub, &["elsewhere"])
    }

    fn cli(&self, args: &[&str]) {
        let (ok, out) = binding_cli(self.d.config(), self.d.root(), args);
        assert!(ok, "binding {args:?}: {out}");
    }

    fn bind(&self, sub: &str, fp: &str) {
        self.cli(&[
            "bind",
            "--issuer",
            ISS,
            "--subject",
            sub,
            "--fingerprint",
            fp,
        ]);
    }

    fn unbind(&self, sub: &str) {
        self.cli(&["unbind", "--issuer", ISS, "--subject", sub]);
    }

    /// The principal the plain bearer probe (`GET /`) resolves `token` to.
    async fn probe(&self, token: &str) -> Value {
        let auth = format!("Bearer {token}");
        let r = request(&self.d, "GET", "/", &[("Authorization", &auth)], false).await;
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["principal"].clone()
    }
}

/// The key `token`'s subject is bound to now.
async fn ws_principal(p: &Pilot, token: &str) -> String {
    p.probe(token).await.as_str().unwrap().to_string()
}

/// A fresh member key's fingerprint.
fn member() -> String {
    Identity::generate("member").fingerprint()
}

fn ok(resp: &Value) -> bool {
    resp["error"].is_null()
}

/// `GET /ws` with a bearer header and `mae.v1`.
async fn bearer_upgrade(d: &Daemon, token: &str) -> Reply {
    let auth = format!("Bearer {token}");
    upgrade(d, "mae.v1", &[("Authorization", &auth)]).await
}

/// Open a socket with a ticket minted by `token`; its `session/hello`.
async fn ticket_session(d: &Daemon, token: &str) -> (Ws, Value) {
    let minted = mint_ticket(d, token, Some(ORIGIN_A)).await;
    assert_eq!(minted.status, 200, "{}", minted.body);
    let t = minted.json()["ticket"].as_str().unwrap().to_string();
    let r = upgrade(
        d,
        &format!("mae.v1, mae.ticket.{t}"),
        &[("Origin", ORIGIN_A)],
    )
    .await;
    assert_eq!(r.status, 101, "{}", r.body);
    let mut ws = r.ws.unwrap();
    let hello = ws.until(|v| v["method"] == "session/hello").await;
    (ws, hello)
}

/// `(status, error, kind)` on both routes, which must agree.
async fn refusal_on_both_routes(d: &Daemon, token: &str) -> (u16, String, String) {
    let up = bearer_upgrade(d, token).await;
    assert!(up.ws.is_none(), "a refused upgrade leaves no socket");
    let mint = mint_ticket(d, token, None).await;
    assert_eq!(refusal(&up), refusal(&mint), "/ws and /ws/ticket disagree");
    refusal(&up)
}

/// E5: with the switch off, a token that is bound and valid on the rest of the
/// listener is refused on both routes exactly as before, byte for byte the
/// refusal any foreign token gets, and even without its group: the switch is
/// read before anything else.
#[tokio::test]
async fn with_the_switch_off_a_bound_token_is_refused_as_before() {
    let p = pilot(false).await;
    let fp = member();
    p.bind("alice@idp", &fp);
    let alice = p.token("alice@idp");
    assert_eq!(
        p.probe(&alice).await,
        json!(fp),
        "bound, and valid elsewhere"
    );

    let want = (
        401,
        "invalid_token".to_string(),
        "issuer_not_supported".to_string(),
    );
    assert_eq!(refusal_on_both_routes(&p.d, &alice).await, want);
    assert_eq!(
        refusal_on_both_routes(&p.d, &p.groupless("alice@idp")).await,
        want
    );
    let (other_pem, _) = idp_keys();
    let forged = idp_token(&other_pem, "alice@idp", &[GROUP]);
    let a = bearer_upgrade(&p.d, &alice).await;
    let f = bearer_upgrade(&p.d, &forged).await;
    assert_eq!(
        a.fingerprint(),
        f.fingerprint(),
        "the binding is not consulted"
    );
}

/// E1: a bound token opens a session whose principal is the bound fingerprint,
/// which edits a KB that fingerprint is a member of, and only that one.
#[tokio::test]
async fn a_bound_token_opens_a_session_as_the_bound_fingerprint_and_edits() {
    let p = pilot(true).await;
    let (owner, alice_fp) = (member(), member());
    p.bind("alice@idp", &alice_fp);
    let mut o = connect_bearer(&p.d, &p.d.token(&owner, 3600)).await;
    share_with(&mut o, "kp", Some(&alice_fp)).await;
    share_with(&mut o, "kq", None).await;

    let mut ws = connect_bearer(&p.d, &p.token("alice@idp")).await;
    let hello = ws.until(|v| v["method"] == "session/hello").await;
    assert_eq!(hello["params"]["principal"], json!(alice_fp));

    let joined = ws.call(1, "kb/join", json!({"kb_id": "kp"})).await;
    assert!(ok(&joined), "{joined}");
    assert_eq!(joined["result"]["principal"], json!(alice_fp));
    let mut doc = node_writer(&joined, "n1", &alice_fp, epoch_of(&joined));
    let update = update_to_base64(&doc.set_title("edited by the pilot"));
    let params = json!({"kb_id": "kp", "node_id": "n1", "update": update});
    let edited = ws.call(2, "kb/node_update", params).await;
    assert!(ok(&edited), "{edited}");

    let other = json!({"kb_id": "kq", "node_id": "n1"});
    let other = ws.call(3, "kb/node_fetch", other).await;
    assert_eq!(kind(&other), "not_member", "{other}");
}

/// Share `kb_id` with one node `n1`, adding `editor` as an editor if given.
async fn share_with(owner: &mut Ws, kb_id: &str, editor: Option<&str>) {
    let shared = owner
        .call(10, "kb/share", kb_share(kb_id, &[("n1", "one", "body")]))
        .await;
    assert!(ok(&shared), "{shared}");
    if let Some(fp) = editor {
        let add = json!({"kb_id": kb_id, "member": fp, "role": "editor", "label": "pilot"});
        let added = owner.call(11, "kb/add_member", add).await;
        assert!(ok(&added), "{added}");
    }
}

/// E1: an unbound token is refused `identity_not_bound` on both routes and no
/// socket exists, though the same login authenticates on the listener.
#[tokio::test]
async fn an_unbound_token_is_refused_and_opens_no_socket() {
    let p = pilot(true).await;
    let carol = p.token("carol@idp");
    let typed = p.probe(&carol).await;
    assert_ne!(typed, json!("carol@idp"), "never the raw subject");
    assert_eq!(
        refusal_on_both_routes(&p.d, &carol).await,
        (
            403,
            "access_denied".to_string(),
            "identity_not_bound".to_string()
        )
    );
    pin_ticket_refusal(&mint_ticket(&p.d, &carol, None).await);
}

/// The ticket refusal mae-web shows a directory reader, as the client gets it:
/// status, content type and body. A directory grant reads over HTTPS only; a
/// login with no key binding never opens a socket, grants or not.
fn pin_ticket_refusal(r: &Reply) {
    let fixture = json!({
        "description": "POST /ws/ticket with a valid identity-provider token, in an allowed \
            group, whose login is bound to no key: a directory reader (G5.7) reads over HTTPS \
            only. The upgrade (GET /ws with the same bearer) answers the same. Bind the login \
            to a key (mae-daemon binding bind) to open a socket.",
        "status": r.status,
        "content_type": r.header("content-type"),
        "body": r.json(),
    });
    let path = format!(
        "{}/../docs/verification/fixtures/directory-readers/ws_ticket_refused.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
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

/// E1: the group gate answers first. A token without an allowed group gets
/// `group_required` whether its subject is bound or not, so the answer says
/// nothing about the binding.
#[tokio::test]
async fn a_token_without_an_allowed_group_is_refused_before_the_binding_is_read() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let want = (
        403,
        "insufficient_scope".to_string(),
        "group_required".to_string(),
    );
    for sub in ["alice@idp", "carol@idp"] {
        assert_eq!(
            refusal_on_both_routes(&p.d, &p.groupless(sub)).await,
            want,
            "{sub}"
        );
    }
}

/// E1: a ticket minted by a bound token opens a socket as that token's bound
/// fingerprint, and two bound logins never open as each other.
#[tokio::test]
async fn a_ticket_minted_by_a_bound_token_opens_as_the_bound_fingerprint() {
    let p = pilot(true).await;
    let (alice_fp, bob_fp) = (member(), member());
    p.bind("alice@idp", &alice_fp);
    p.bind("bob@idp", &bob_fp);
    let (_a, hello_a) = ticket_session(&p.d, &p.token("alice@idp")).await;
    let (_b, hello_b) = ticket_session(&p.d, &p.token("bob@idp")).await;
    assert_eq!(hello_a["params"]["principal"], json!(alice_fp));
    assert_eq!(hello_b["params"]["principal"], json!(bob_fp));
}

/// Open a socket as bound `alice@idp` and renew once with the binding intact,
/// so a later close is the change and not the renewal itself.
async fn renewed_session(p: &Pilot) -> (Ws, String) {
    let token = p.token("alice@idp");
    let mut ws = connect_bearer(&p.d, &token).await;
    let renewed = ws
        .call(1, "session/renew", json!({"token": token.clone()}))
        .await;
    assert!(ok(&renewed), "an unchanged binding renews: {renewed}");
    (ws, token)
}

/// E2 with ADR-098 Amendment 5: unbinding the subject revokes the session's
/// key, so renewing with the same token closes `4410 key_revoked`, before the
/// binding is even compared.
#[tokio::test]
async fn unbinding_then_renewing_closes_4410() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let (mut ws, token) = renewed_session(&p).await;
    p.unbind("alice@idp");
    ws.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/renew", "params": {"token": token}}),
    )
    .await;
    assert_eq!(ws.closed().await, (4410, "key_revoked".to_string()));
}

/// ADR-098 Amendment 5: any frame after the session's key is revoked closes
/// `4410`, not only a renewal, and does nothing: a write sent after the unbind
/// never lands, as bob reads the document back. Kills: the driver's check on
/// received frames dropped (the check on what is sent would still close the
/// socket, but only after the write had applied).
#[tokio::test]
async fn any_frame_after_the_key_is_revoked_closes_4410() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let (mut ws, _token) = renewed_session(&p).await;
    let doc = "revoked-write.txt";
    let mut text = mae_sync::text::TextSync::with_client_id("", 11);
    let write = |n: u64, upd: Vec<u8>| {
        json!({"jsonrpc": "2.0", "id": n, "method": "sync/update",
            "params": {"doc": doc, "update": update_to_base64(&upd)}})
    };
    let r = ws
        .call(
            2,
            "sync/update",
            write(2, text.insert(0, "kept "))["params"].clone(),
        )
        .await;
    assert!(ok(&r), "{r}");
    p.unbind("alice@idp");
    ws.send(write(3, text.insert(0, "LATE "))).await;
    assert_eq!(ws.closed().await, (4410, "key_revoked".to_string()));

    let mut bob = connect_bearer(&p.d, &p.d.token("SHA256:bob", 3600)).await;
    let r = bob.call(1, "sync/full_state", json!({"doc": doc})).await;
    let state = r["result"]["state"].as_str().expect("state");
    let mut read = mae_sync::text::TextSync::with_client_id("", 12);
    read.apply_update(&mae_sync::encoding::base64_to_update(state).unwrap())
        .unwrap();
    assert_eq!(read.content(), "kept ", "a revoked key's write landed");
}

/// E2: rebinding the subject to another key, then renewing, closes 4403. The
/// old key is unrevoked first, so the change of key is what the renewal sees.
#[tokio::test]
async fn rebinding_to_another_key_then_renewing_closes_4403() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let (mut ws, token) = renewed_session(&p).await;
    let old = ws_principal(&p, &token).await;
    p.unbind("alice@idp");
    p.cli(&["unrevoke", "--fingerprint", &old]);
    p.bind("alice@idp", &member());
    ws.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/renew", "params": {"token": token}}),
    )
    .await;
    assert_eq!(ws.closed().await, (4403, "principal_changed".to_string()));
}

/// E2: a renewal token that lost its group is answered `group_required`, and
/// the old deadline stands: the socket stays open until it.
#[tokio::test]
async fn a_renewal_without_the_group_is_refused_and_the_socket_stays() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let (mut ws, _) = renewed_session(&p).await;
    let lost = json!({"token": p.groupless("alice@idp")});
    let refused = ws.call(2, "session/renew", lost).await;
    assert_eq!(kind(&refused), "group_required", "{refused}");
    let still = ws.call(3, "kb/share", kb_share("ks", &[])).await;
    assert!(ok(&still), "the session continues: {still}");
}

/// A token past its expiry but inside the JWT library's clock leeway neither
/// opens a socket nor renews one: `credential` holds that check for the
/// upgrade, the ticket mint and the renewal alike.
#[tokio::test]
async fn a_token_inside_the_clock_leeway_neither_opens_nor_renews() {
    let d = spawn(Opts::default()).await;
    let stale = d.token("SHA256:alice", 0);
    let r = bearer_upgrade(&d, &stale).await;
    assert_eq!(r.status, 401, "{}", r.body);
    assert!(r.ws.is_none());
    let mut ws = connect_bearer(&d, &d.token("SHA256:alice", 3600)).await;
    let renewed = ws.call(1, "session/renew", json!({"token": stale})).await;
    assert_eq!(kind(&renewed), "invalid_token", "{renewed}");
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// The cap and the renewal lead the capped tests run with: renew_needed about
/// 3 s after each (re)open, the deadline at 6 s, an hour short of the token.
const CAP: u64 = 6;
const LEAD: u64 = 3;

/// Renew with `token` and return the new deadline, which must be capped.
async fn renew_capped(ws: &mut Ws, id: u64, token: &str) -> u64 {
    let asked = now_unix();
    let renewed = ws.call(id, "session/renew", json!({"token": token})).await;
    assert!(ok(&renewed), "{renewed}");
    let deadline = deadline_unix(&renewed["result"]["auth_deadline"]);
    assert!(
        deadline <= now_unix() + CAP && deadline >= asked + CAP - 1,
        "a renewal is capped too, not moved to the token's exp: {renewed}"
    );
    deadline
}

/// E2: an IdP token living an hour still gets `session/renew_needed` by the
/// cap, and an unbind made meanwhile is enforced at that renewal (`4410`: the
/// unbind revoked the key, ADR-098 Amendment 5).
#[tokio::test]
async fn the_cap_brings_the_renewal_forward_and_an_unbind_is_enforced_there() {
    let p = pilot_capped(true, Some(CAP), LEAD).await;
    p.bind("alice@idp", &member());
    let token = p.token("alice@idp");
    let opened = now_unix();
    let mut ws = connect_bearer(&p.d, &token).await;
    let hello = ws.until(|v| v["method"] == "session/hello").await;
    let deadline = deadline_unix(&hello["params"]["auth_deadline"]);
    assert!(
        deadline <= now_unix() + CAP && deadline >= opened + CAP - 1,
        "the session deadline is the cap, not the token's hour: {hello}"
    );
    ws.until(|v| v["method"] == "session/renew_needed").await;
    renew_capped(&mut ws, 1, &token).await;
    p.unbind("alice@idp");
    ws.until(|v| v["method"] == "session/renew_needed").await;
    ws.send(
        json!({"jsonrpc": "2.0", "id": 2, "method": "session/renew", "params": {"token": token}}),
    )
    .await;
    assert_eq!(ws.closed().await, (4410, "key_revoked".to_string()));
}

/// E2: the cap is for bound IdP sessions only. A self-issued session on the
/// same daemon keeps its token's expiry.
#[tokio::test]
async fn the_cap_leaves_a_self_issued_session_at_its_token_expiry() {
    let p = pilot_capped(true, Some(CAP), LEAD).await;
    let fp = member();
    let mut ws = connect_bearer(&p.d, &p.d.token(&fp, 3600)).await;
    let hello = ws.until(|v| v["method"] == "session/hello").await;
    let deadline = deadline_unix(&hello["params"]["auth_deadline"]);
    assert!(deadline >= now_unix() + 3500, "{hello}");
}

/// Mint a ticket with `token`, from `ORIGIN_A`.
async fn ticket(d: &Daemon, token: &str) -> String {
    let minted = mint_ticket(d, token, Some(ORIGIN_A)).await;
    assert_eq!(minted.status, 200, "{}", minted.body);
    minted.json()["ticket"].as_str().unwrap().to_string()
}

/// Present ticket `t` at the upgrade.
async fn redeem(d: &Daemon, t: &str) -> Reply {
    let protocols = format!("mae.v1, mae.ticket.{t}");
    upgrade(d, &protocols, &[("Origin", ORIGIN_A)]).await
}

/// E1: a ticket minted by a bound token is re-resolved when it is presented.
/// After an unbind, or a rebind to another key, inside its 30 s it opens
/// nothing, with the ticket's own refusal (identical to an unknown ticket's);
/// a ticket minted after the rebind opens as the new key.
#[tokio::test]
async fn a_ticket_presented_after_an_unbind_or_a_rebind_opens_nothing() {
    let p = pilot(true).await;
    let (old, new) = (member(), member());
    p.bind("alice@idp", &old);
    let token = p.token("alice@idp");
    let (after_unbind, after_rebind) = (ticket(&p.d, &token).await, ticket(&p.d, &token).await);
    let unknown = redeem(&p.d, "x".repeat(43).as_str()).await;
    assert_eq!(unknown.status, 401);

    p.unbind("alice@idp");
    let r = redeem(&p.d, &after_unbind).await;
    assert!(r.ws.is_none(), "unbound: no socket");
    assert_eq!(r.fingerprint(), unknown.fingerprint(), "B1: one refusal");

    p.bind("alice@idp", &new);
    let r = redeem(&p.d, &after_rebind).await;
    assert!(r.ws.is_none(), "rebound: no socket as the old key");
    assert_eq!(r.fingerprint(), unknown.fingerprint(), "B1: one refusal");

    let (_ws, hello) = ticket_session(&p.d, &token).await;
    assert_eq!(hello["params"]["principal"], json!(new));
}

/// ADR-098 Amendment 5: a session that never sends again is sent nothing once
/// its key is revoked. Alice subscribes to a document and goes silent; after
/// the unbind, bob's write to it closes her socket `4410` instead of reaching
/// her. Pings are at their 30 s default, so only the check on what is sent can
/// close it in time. Kills: revocation checked on received frames only.
#[tokio::test]
async fn a_silent_session_is_sent_nothing_once_its_key_is_revoked() {
    let p = pilot(true).await;
    p.bind("alice@idp", &member());
    let (mut alice, _) = renewed_session(&p).await;
    let doc = "silent.txt";
    alice
        .call(
            2,
            "notifications/subscribe",
            json!({"types": ["sync_update"]}),
        )
        .await;
    let r = alice.call(3, "sync/resync", json!({"doc": doc})).await;
    assert!(ok(&r), "{r}");
    let mut bob = connect_bearer(&p.d, &p.d.token("SHA256:bob", 3600)).await;
    let mut text = mae_sync::text::TextSync::with_client_id("", 7);
    let write = |n: u64, upd: Vec<u8>| {
        json!({"jsonrpc": "2.0", "id": n, "method": "sync/update",
            "params": {"doc": doc, "update": update_to_base64(&upd)}})
    };
    // Before: bob's write reaches alice.
    let upd = text.insert(0, "before ");
    bob.send(write(1, upd)).await;
    let got = alice
        .until(|v| v["method"] == "notifications/sync_update")
        .await;
    assert_eq!(got["params"]["event"]["data"]["buffer_name"], doc, "{got}");

    p.unbind("alice@idp");
    let upd = text.insert(0, "after ");
    bob.send(write(2, upd)).await;
    assert_eq!(alice.closed().await, (4410, "key_revoked".to_string()));
}

/// The same with nothing to send: the next ping closes the silent session.
/// Kills: the ping sent without the check.
#[tokio::test]
async fn a_silent_session_is_closed_at_the_next_ping_once_its_key_is_revoked() {
    let p = pilot_with(true, None, Opts::default().renew_lead_secs, Some(1)).await;
    p.bind("alice@idp", &member());
    let (mut alice, _) = renewed_session(&p).await;
    p.unbind("alice@idp");
    assert_eq!(alice.closed().await, (4410, "key_revoked".to_string()));
}
