//! Readers from the sign-in's group claim (ADR-117 Amendment 2), through the
//! listener's real validator (real RS256 tokens) and routing function.
//!
//! Attacker model: a signed-in person whose token lists no mapped group, or
//! a group differing in case; the same person after the group was taken
//! away, on a token issued later than one that had it (nothing may carry
//! over); someone reading outside the listener, where no token's claims are
//! in scope; a daemon-issued token claiming the group; a write, a blob upload
//! or an E2E KB through the claim.

use std::collections::BTreeMap;
use std::sync::Arc;

use mae_daemon::blob_store::access::{authorize_caller, BlobOp};
use mae_daemon::collab_handler::Caller;
use mae_daemon::directory;
use mae_daemon::doc_store::DocStore;
use mae_daemon::oauth_self_issue::Credential;
use mae_mcp::identity::Identity;
use serde_json::{json, Value};

use super::directory_listener_tests::{call, grants_of, NODE};
use super::identity_binding_listener_tests::{config, idp_key, idp_token, kb_ids};
use super::kb_query_tests::{fresh_doc_store, seed_e2e_kb, seed_unencrypted_kb};
use crate::oauth::{validate_bearer_token, JwkOwned, ValidatedPrincipal};

struct World {
    store: Arc<DocStore>,
    pem: String,
    jwk: JwkOwned,
}

/// `kb-open` and `kb-other`, plaintext; group `readers` reads `kb-open`,
/// group `staff` reads both.
async fn world() -> World {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    for kb in ["kb-open", "kb-other"] {
        seed_unencrypted_kb(&store, &owner, kb, None, NODE, "Hello", "body", &[]).await;
    }
    store.set_directory_claims(BTreeMap::from([
        ("kb-open".into(), vec!["readers".into(), "staff".into()]),
        ("kb-other".into(), vec!["staff".into()]),
    ]));
    let (pem, jwk) = idp_key();
    World { store, pem, jwk }
}

impl World {
    /// A validated sign-in as `sub`, its `groups` claim `groups`.
    fn token(&self, sub: &str, groups: Value) -> ValidatedPrincipal {
        let t = idp_token(&self.pem, sub, groups);
        validate_bearer_token(&t, std::slice::from_ref(&self.jwk), &config(&[])).unwrap()
    }
}

async fn get(w: &World, vp: &ValidatedPrincipal, kb: &str) -> Value {
    let p = json!({"kb_id": kb, "node_id": NODE});
    call(&w.store, vp, "kb/query.get", p).await
}

fn read(v: &Value) -> bool {
    v["result"]["title"] == "Hello"
}

fn refused(v: &Value) -> bool {
    v["error"]["data"]["kind"] == "not_member"
}

async fn my_kbs(w: &World, vp: &ValidatedPrincipal) -> (Vec<String>, Value) {
    let my = call(&w.store, vp, "kb/query.my_kbs", json!({})).await;
    (kb_ids(&my.to_string()), my)
}

/// A sign-in reads exactly the KBs its token's groups map to, listed in
/// `my_kbs` as `"via": "directory"`; no group, an unmapped group, or a group
/// differing in case reads nothing. Kills: admitting without a mapped group,
/// ignoring which KB a group maps to, and a `my_kbs` without the claim's KBs.
#[tokio::test]
async fn a_sign_in_reads_the_kbs_its_groups_map_to() {
    let w = world().await;
    let alice = w.token("alice", json!(["readers"]));
    assert_eq!(alice.credential, Credential::IdpUnbound);
    assert!(read(&get(&w, &alice, "kb-open").await));
    assert!(refused(&get(&w, &alice, "kb-other").await));
    let (kbs, my) = my_kbs(&w, &alice).await;
    assert_eq!(kbs, vec!["kb-open"], "{my}");
    assert_eq!(my["result"]["kbs"][0]["via"], "directory", "{my}");
    assert_eq!(my["result"]["kbs"][0]["role"], "viewer", "{my}");

    let staff = w.token("sam", json!("staff"));
    assert!(
        read(&get(&w, &staff, "kb-other").await),
        "a single-string claim"
    );
    assert_eq!(my_kbs(&w, &staff).await.0, vec!["kb-open", "kb-other"]);

    for (who, groups) in [
        ("bob", Value::Null),
        ("carol", json!(["Readers"])),
        ("dan", json!(["elsewhere"])),
        ("erin", json!([])),
    ] {
        let vp = w.token(who, groups);
        assert!(refused(&get(&w, &vp, "kb-open").await), "{who}");
        assert_eq!(my_kbs(&w, &vp).await.0, Vec::<String>::new(), "{who}");
    }
}

/// Each request is decided from its own token alone. The same person, on a
/// token without the group, reads nothing just after a token with it read;
/// and another person's request in between borrows nothing. Kills: any
/// cache of a claim beyond its request.
#[tokio::test]
async fn a_token_without_the_group_reads_nothing_after_one_with_it() {
    let w = world().await;
    let with = w.token("alice", json!(["readers"]));
    let without = w.token("alice", json!(["other"]));
    let bob = w.token("bob", Value::Null);
    for _ in 0..2 {
        assert!(read(&get(&w, &with, "kb-open").await));
        assert!(refused(&get(&w, &without, "kb-open").await));
        assert!(refused(&get(&w, &bob, "kb-open").await));
    }
}

/// Outside the listener's scope, a directory principal reads nothing: a
/// dispatch that skips the listener (any other transport) cannot use a claim.
/// Kills: deciding from anything but the request's own scope.
#[tokio::test]
async fn outside_the_listener_a_claim_reads_nothing() {
    let w = world().await;
    let alice = w.token("alice", json!(["readers"]));
    // The control: through the listener, the same token reads.
    assert!(read(&get(&w, &alice, "kb-open").await));
    let reader = directory::reader::as_reader(&alice).unwrap();
    let p = json!({"kb_id": "kb-open", "node_id": NODE});
    let caller = Caller::signed_in(&reader);
    let limits = mae_daemon::kb_query::KbQueryLimits::default();
    let got = mae_daemon::kb_query::dispatch("kb/query.get", &p, &w.store, caller, limits).await;
    let e = got.expect_err("read with no claims in scope");
    assert_eq!(e.data.as_ref().unwrap()["kind"], "not_member", "{e:?}");
}

/// A claim reads and never writes; a daemon-issued token listing the group
/// reads nothing; an E2E KB is never read through a claim. Kills: a claim
/// reaching an upload, a self-issued token's claims being trusted, and the
/// E2E check being skipped for claims.
#[tokio::test]
async fn a_claim_never_writes_nor_admits_a_daemon_token_nor_an_e2e_kb() {
    let w = world().await;
    let alice = w.token("alice", json!(["readers"]));
    let reader = directory::reader::as_reader(&alice).unwrap();
    let scoped = |op| {
        let r = authorize_caller(&w.store, "kb-open", &reader, op);
        directory::claims::scope(&alice, r)
    };
    assert!(scoped(BlobOp::Read).await.is_ok());
    assert!(scoped(BlobOp::Upload).await.is_err());

    let self_issued = ValidatedPrincipal {
        credential: Credential::SelfIssued,
        ..alice.clone()
    };
    assert!(refused(&get(&w, &self_issued, "kb-open").await));

    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let fp = member.fingerprint();
    seed_e2e_kb(&store, &owner, "kb-sealed", &fp, &member, NODE, "T", "b").await;
    // The control: a plaintext KB of the same owner, mapped the same way.
    seed_unencrypted_kb(&store, &owner, "kb-plain", None, NODE, "Hello", "b", &[]).await;
    store.set_directory_claims(BTreeMap::from([
        ("kb-sealed".into(), vec!["readers".into()]),
        ("kb-plain".into(), vec!["readers".into()]),
    ]));
    let plain = call(
        &store,
        &alice,
        "kb/query.get",
        json!({"kb_id": "kb-plain", "node_id": NODE}),
    );
    assert!(read(&plain.await), "the control");
    let p = json!({"kb_id": "kb-sealed"});
    let caps = call(&store, &alice, "kb/query.capabilities", p).await;
    assert!(refused(&caps), "{caps}");
}

/// A mapping grants only into a KB this daemon owns: an id someone else
/// shared first grants nothing, whatever the mapping says, through a claim
/// and through a file grant alike; the daemon's own KB, mapped the same way,
/// is read (the control). Kills: the ownership check, on either source.
#[tokio::test]
async fn a_mapping_grants_nothing_in_a_kb_the_daemon_does_not_own() {
    for source in ["claims", "file"] {
        let store = fresh_doc_store().await;
        let daemon = Arc::new(Identity::generate("daemon"));
        seed_unencrypted_kb(&store, &daemon, "kb-open", None, NODE, "Hello", "b", &[]).await;
        // The signer is set once: this KB's owner is not the daemon.
        let squatter = Arc::new(Identity::generate("squatter"));
        seed_unencrypted_kb(&store, &squatter, "kb-squat", None, NODE, "Hello", "b", &[]).await;
        let signer = store.signer().map(|s| s.fingerprint());
        assert_eq!(signer, Some(daemon.fingerprint()), "the daemon signs");
        let mapped = [("kb-open", vec!["readers"]), ("kb-squat", vec!["readers"])];
        let _dir = match source {
            "claims" => {
                let kbs = mapped
                    .iter()
                    .map(|(k, g)| (k.to_string(), vec![g[0].to_string()]));
                store.set_directory_claims(kbs.collect());
                None
            }
            _ => Some(grants_of(&store, &[("readers", &["alice"])], &mapped)),
        };
        let (pem, jwk) = idp_key();
        let w = World { store, pem, jwk };
        let alice = w.token("alice", json!(["readers"]));
        assert!(
            read(&get(&w, &alice, "kb-open").await),
            "{source}: the control"
        );
        let squat = get(&w, &alice, "kb-squat").await;
        assert!(refused(&squat), "{source}: {squat}");
        assert_eq!(my_kbs(&w, &alice).await.0, vec!["kb-open"], "{source}");
    }
}

/// A browser gateway lets a claim-only reader (no binding, no key) read a
/// read-only KB's working copy only once `kb/query.capabilities` answers
/// `read_only: true` to that reader's own token. The control: before the KB
/// is made read-only the same call answers `false`. `list` and `get` read the
/// working copy with no view, and a KB the reader's groups do not map is
/// refused, not described.
#[tokio::test]
async fn a_claim_reader_is_told_a_read_only_kb_is_read_only() {
    let w = world().await;
    let alice = w.token("alice", json!(["readers"]));
    let caps = |kb: &str| json!({"kb_id": kb});
    let before = call(&w.store, &alice, "kb/query.capabilities", caps("kb-open")).await;
    assert_eq!(before["result"]["read_only"], false, "{before}");
    w.store
        .set_kb_read_only("kb-open", true, "operator")
        .await
        .unwrap();
    let after = call(&w.store, &alice, "kb/query.capabilities", caps("kb-open")).await;
    assert_eq!(after["result"]["read_only"], true, "{after}");
    assert!(read(&get(&w, &alice, "kb-open").await));
    let list = call(&w.store, &alice, "kb/query.list", caps("kb-open")).await;
    assert!(list["result"].to_string().contains(NODE), "{list}");
    let other = call(&w.store, &alice, "kb/query.capabilities", caps("kb-other")).await;
    assert!(refused(&other), "{other}");
}
