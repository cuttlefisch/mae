//! Directory reader grants (G5.7) through the listener's real validator (real
//! RS256 tokens), the real binding table, the real routing function and a
//! real grants store fed by a real pass over a real file.
//!
//! Attacker model: someone the identity provider knows, named by no KB, who
//! tries to read through a grant made for someone else, to write through
//! one, to read an E2E KB through one, or to use a grant as an agent; and a
//! member list planted with a directory principal's text.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use mae_daemon::blob_store::access::{authorize_caller, BlobOp};
use mae_daemon::directory::{self, GrantStore};
use mae_daemon::doc_store::DocStore;
use mae_daemon::identity_binding::{resolve, BindingStore, BoundBy, Selector};
use mae_daemon::oauth_self_issue::{Credential, PrincipalKind};
use mae_mcp::identity::Identity;
use mae_sync::kb::Role;
use serde_json::{json, Value};

use super::identity_binding_listener_tests::{config, idp_key, idp_token, kb_ids, op, ISS};
use super::kb_query_tests::{fresh_doc_store, seed_e2e_kb, seed_unencrypted_kb};
use crate::oauth::{
    route_authenticated_request, validate_bearer_token, JwkOwned, ValidatedPrincipal,
};

pub(super) const NODE: &str = "concept:hello";

pub(super) struct World {
    pub(super) store: Arc<DocStore>,
    pub(super) owner: Arc<Identity>,
    pem: String,
    jwk: JwkOwned,
    pub(super) bindings: BindingStore,
    pub(super) _dir: tempfile::TempDir,
}

/// `kb-open` (plaintext) and `kb-other` (plaintext, mapped to no group),
/// with the grants of one pass over a file naming `subs` in group `readers`,
/// which reads `kb-open`.
pub(super) async fn world(subs: &[&str]) -> World {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    for kb in ["kb-open", "kb-other"] {
        seed_unencrypted_kb(&store, &owner, kb, None, NODE, "Hello", "body", &[]).await;
    }
    let dir = grants_for(&store, subs, &[("kb-open", "readers")]);
    world_over(store, owner, dir)
}

/// A world over `store`, whose grants `dir` holds.
pub(super) fn world_over(
    store: Arc<DocStore>,
    owner: Arc<Identity>,
    dir: tempfile::TempDir,
) -> World {
    let (pem, jwk) = idp_key();
    World {
        store,
        owner,
        pem,
        jwk,
        bindings: BindingStore::open_memory().unwrap(),
        _dir: dir,
    }
}

/// A grants store attached to `store`, after one good pass.
pub(super) fn grants_for(
    store: &DocStore,
    subs: &[&str],
    kbs: &[(&str, &str)],
) -> tempfile::TempDir {
    let kbs: Vec<(&str, Vec<&str>)> = kbs.iter().map(|(kb, g)| (*kb, vec![*g])).collect();
    grants_of(store, &[("readers", subs)], &kbs)
}

/// [`grants_for`] with several groups (`(group, subjects)`), each KB read
/// by the groups it names.
pub(super) fn grants_of(
    store: &DocStore,
    groups: &[(&str, &[&str])],
    kbs: &[(&str, Vec<&str>)],
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.path().join("groups.json");
    let groups: serde_json::Map<String, Value> = groups
        .iter()
        .map(|(g, subs)| {
            let members: Vec<Value> = subs.iter().map(|s| json!({"iss": ISS, "sub": s})).collect();
            (g.to_string(), Value::Array(members))
        })
        .collect();
    std::fs::write(&file, json!({"schema": 1, "groups": groups}).to_string()).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let settings = directory::DirectorySettings {
        source: Default::default(),
        file: Some(file),
        interval_secs: Some(60),
        max_source_age_secs: Some(3600),
        kbs: kbs
            .iter()
            .map(|(kb, gs)| (kb.to_string(), gs.iter().map(|g| g.to_string()).collect()))
            .collect(),
    };
    let grants = GrantStore::open(&dir.path().join(directory::GRANTS_FILE)).unwrap();
    let out = directory::run_pass(&grants, &settings, directory::unix_now()).unwrap();
    assert_eq!(out.error, None, "the temporary directory must be trusted");
    store.set_directory_grants(Arc::new(grants));
    dir
}

impl World {
    pub(super) fn token(&self, sub: &str) -> ValidatedPrincipal {
        let t = idp_token(&self.pem, sub, Value::Null);
        let vp = validate_bearer_token(&t, std::slice::from_ref(&self.jwk), &config(&[])).unwrap();
        resolve(vp, Some(&self.bindings), &[]).unwrap()
    }
}

pub(super) async fn call(
    store: &Arc<DocStore>,
    vp: &ValidatedPrincipal,
    method: &str,
    params: Value,
) -> Value {
    let rpc = mae_mcp::protocol::JsonRpcRequest {
        jsonrpc: "2.0".into(),
        id: json!(1),
        method: method.into(),
        params: Some(params),
    };
    route_authenticated_request(
        Some(rpc),
        &config(&[]),
        Some(store),
        vp,
        &mae_daemon::quota::NoQuota,
    )
    .await
}

pub(super) async fn get(w: &World, vp: &ValidatedPrincipal, kb: &str) -> Value {
    call(
        &w.store,
        vp,
        "kb/query.get",
        json!({"kb_id": kb, "node_id": NODE}),
    )
    .await
}

fn refused(v: &Value) -> bool {
    v["error"]["data"]["kind"] == "not_member"
}

/// An identity-provider subject no KB names, never signed in before and with
/// no key binding, reads the KB its group maps to on its first request, and
/// only that KB.
#[tokio::test]
async fn an_unbound_subject_reads_on_its_first_request() {
    let w = world(&["alice"]).await;
    let vp = w.token("alice");
    assert_eq!(vp.credential, Credential::IdpUnbound);
    let got = get(&w, &vp, "kb-open").await;
    assert_eq!(got["result"]["title"], "Hello", "{got}");
    let p = json!({"kb_id": "kb-open", "node_id": NODE});
    let resolved = call(&w.store, &vp, "kb/query.resolve", p).await;
    assert_eq!(resolved["result"]["node_id"], NODE, "{resolved}");
    assert!(refused(&get(&w, &vp, "kb-other").await));
    let my = call(&w.store, &vp, "kb/query.my_kbs", json!({})).await;
    assert_eq!(kb_ids(&my.to_string()), vec!["kb-open"]);
    assert_eq!(my["result"]["kbs"][0]["via"], "directory");
    assert_eq!(my["result"]["kbs"][0]["role"], "viewer");
}

#[tokio::test]
async fn a_subject_no_grant_names_reads_nothing() {
    let w = world(&["alice"]).await;
    let vp = w.token("mallory");
    assert!(refused(&get(&w, &vp, "kb-open").await));
    let my = call(&w.store, &vp, "kb/query.my_kbs", json!({})).await;
    assert_eq!(kb_ids(&my.to_string()), Vec::<String>::new());
}

/// A grant is never more than read: the upload gate, which decides the KB's
/// `Edit`, refuses the directory reader, and a member list planted with the
/// directory principal's text as an editor changes nothing.
#[tokio::test]
async fn a_grant_never_writes() {
    let w = world(&["alice"]).await;
    let reader = directory::reader::as_reader(&w.token("alice")).unwrap();
    assert!(authorize_caller(&w.store, "kb-open", &reader, BlobOp::Read)
        .await
        .is_ok());
    assert!(
        authorize_caller(&w.store, "kb-open", &reader, BlobOp::Upload)
            .await
            .is_err()
    );

    let planted = fresh_doc_store().await;
    let p = directory::principal(ISS, "alice");
    seed_unencrypted_kb(
        &planted,
        &w.owner,
        "kb-open",
        Some((&p, Role::Editor)),
        NODE,
        "H",
        "b",
        &[],
    )
    .await;
    let _dir = grants_for(&planted, &["alice"], &[("kb-open", "readers")]);
    assert!(authorize_caller(&planted, "kb-open", &reader, BlobOp::Read)
        .await
        .is_ok());
    assert!(
        authorize_caller(&planted, "kb-open", &reader, BlobOp::Upload)
            .await
            .is_err()
    );

    let unmapped = fresh_doc_store().await;
    seed_unencrypted_kb(
        &unmapped,
        &w.owner,
        "kb-open",
        Some((&p, Role::Editor)),
        NODE,
        "H",
        "b",
        &[],
    )
    .await;
    let _dir2 = grants_for(&unmapped, &["alice"], &[("kb-elsewhere", "readers")]);
    assert!(
        authorize_caller(&unmapped, "kb-open", &reader, BlobOp::Read)
            .await
            .is_err(),
        "a planted roster entry admitted a directory principal"
    );
}

/// An E2E KB is never read through a grant, though one names it.
#[tokio::test]
async fn an_e2e_kb_is_refused() {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    seed_e2e_kb(
        &store,
        &owner,
        "kb-sealed",
        &member.fingerprint(),
        &member,
        NODE,
        "T",
        "b",
    )
    .await;
    let _dir = grants_for(&store, &["alice"], &[("kb-sealed", "readers")]);
    let (pem, jwk) = idp_key();
    let t = idp_token(&pem, "alice", Value::Null);
    let vp = validate_bearer_token(&t, &[jwk], &config(&[])).unwrap();
    let caps = call(
        &store,
        &vp,
        "kb/query.capabilities",
        json!({"kb_id": "kb-sealed"}),
    )
    .await;
    assert!(refused(&caps), "{caps}");
    let my = call(&store, &vp, "kb/query.my_kbs", json!({})).await;
    assert_eq!(kb_ids(&my.to_string()), Vec::<String>::new());
}

/// Binding a key never removes a grant's reads: the sign-in reads before it
/// binds, after it binds (flagged `agent`, the default), and flagged
/// `person`; a daemon-issued token for the same key never does; a member
/// keeps its own role, never lowered to the grant's.
#[tokio::test]
async fn binding_never_removes_reads_and_a_member_keeps_its_role() {
    let mut w = world(&["alice", "bob"]).await;
    let alice_key = Identity::generate("alice").fingerprint();
    w.bindings
        .bind(ISS, "alice", &alice_key, BoundBy::Admin, &op(), 1)
        .unwrap();
    let agent = w.token("alice");
    assert_eq!(
        (agent.credential, agent.kind),
        (Credential::IdpBound, PrincipalKind::Agent)
    );
    let got = get(&w, &agent, "kb-open").await;
    assert_eq!(got["result"]["title"], "Hello", "{got}");
    let self_issued = ValidatedPrincipal {
        credential: Credential::SelfIssued,
        ..agent.clone()
    };
    assert!(refused(&get(&w, &self_issued, "kb-open").await));

    let sel = Selector::Fingerprint(alice_key.clone());
    w.bindings
        .set_kind(&sel, PrincipalKind::Person, &op(), 2)
        .unwrap();
    let person = w.token("alice");
    assert_eq!(person.kind, PrincipalKind::Person);
    let got = get(&w, &person, "kb-open").await;
    assert_eq!(got["result"]["title"], "Hello", "{got}");

    // Bob is an editor of kb-open in his own right: my_kbs lists his own
    // entry, not the grant's.
    let bob_key = Identity::generate("bob").fingerprint();
    w.store = fresh_doc_store().await;
    seed_unencrypted_kb(
        &w.store,
        &w.owner,
        "kb-open",
        Some((&bob_key, Role::Editor)),
        NODE,
        "H",
        "b",
        &[],
    )
    .await;
    w._dir = grants_for(&w.store, &["bob"], &[("kb-open", "readers")]);
    w.bindings
        .bind(ISS, "bob", &bob_key, BoundBy::Admin, &op(), 3)
        .unwrap();
    w.bindings
        .set_kind(
            &Selector::Fingerprint(bob_key),
            PrincipalKind::Person,
            &op(),
            4,
        )
        .unwrap();
    let bob = w.token("bob");
    let my = call(&w.store, &bob, "kb/query.my_kbs", json!({})).await;
    assert_eq!(my["result"]["kbs"][0]["role"], "editor", "{my}");
    assert!(my["result"]["kbs"][0].get("via").is_none(), "{my}");
}
