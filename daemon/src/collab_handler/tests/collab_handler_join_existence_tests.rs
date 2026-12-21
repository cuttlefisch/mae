//! `kb/join` tells a signed-in stranger nothing about whether a KB exists: a
//! missing KB, a restrictive one, and one not shared over the stranger's
//! transport all answer the same `not_member` (kind, code, message and data),
//! as `kb/query` already does (#1291). A member still learns its own refusals,
//! and a caller with no identity (the operator) keeps `kb_not_found`.

use super::collab_handler_error_kind_tests::expect_kind;
use super::*;

/// Dispatch over an explicit transport (`dispatch_as` fixes the hub).
async fn join_over(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    principal: Option<&str>,
    kb: &str,
    docs: &mut HashSet<String>,
    transport: Transport,
) -> JsonRpcResponse {
    handle_doc_request_inner(
        &kb_join_msg(kb).to_string(),
        store,
        &crate::quota::NoQuota,
        bc,
        std::time::Instant::now(),
        0,
        principal,
        principal,
        &[],
        None,
        docs,
        transport,
        store.message_bound(),
        &crate::artifact_store::NoArtifactStore,
        crate::kb_query::KbQueryLimits::default(),
        None,
    )
    .await
}

/// The refusal with the KB id taken out, so answers about different ids compare.
fn shape(resp: &JsonRpcResponse, kb: &str) -> serde_json::Value {
    let e = resp.error.as_ref().expect("a refusal");
    serde_json::json!({
        "code": e.code,
        "message": e.message.replace(kb, "<kb>"),
        "data": e.data.as_ref().map(|d| d.to_string().replace(kb, "<kb>")),
    })
}

async fn owned_kb(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    docs: &mut HashSet<String>,
    kb: &str,
    policy: &str,
) {
    kb_share_as(
        store,
        bc,
        Some("alice"),
        Some(&fp("alice")),
        kb,
        "alice",
        docs,
    )
    .await;
    let r = dispatch_as(
        store,
        bc,
        Some("alice"),
        Some(&fp("alice")),
        kb_policy_msg(kb, policy),
        docs,
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
}

#[tokio::test]
async fn a_missing_kb_answers_a_stranger_as_a_restrictive_one_does() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    owned_kb(&store, &bc, &mut docs, "kb-there", "restrictive").await;
    let bob = fp("bob");
    let there = join_over(
        &store,
        &bc,
        Some(&bob),
        "kb-there",
        &mut docs,
        Transport::Hub,
    )
    .await;
    let missing = join_over(
        &store,
        &bc,
        Some(&bob),
        "kb-missing",
        &mut docs,
        Transport::Hub,
    )
    .await;
    assert_eq!(shape(&there, "kb-there"), shape(&missing, "kb-missing"));
    expect_not_member(&missing);
    // Nothing was created for the missing id: it is still missing.
    assert!(!store.has_durable_doc("kbc:kb-missing").await);
}

#[tokio::test]
async fn a_kb_not_shared_over_the_strangers_transport_answers_not_member_and_records_nothing() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    // Invite policy: over a transport it IS shared on, a stranger's join is
    // recorded as pending. Over one it is not shared on (the mesh, for a
    // hub-only KB), nothing is recorded and the answer is a non-member's.
    owned_kb(&store, &bc, &mut docs, "kb-hub", "invite").await;
    let bob = fp("bob");
    let mesh = join_over(&store, &bc, Some(&bob), "kb-hub", &mut docs, Transport::P2p).await;
    let missing = join_over(
        &store,
        &bc,
        Some(&bob),
        "kb-none",
        &mut docs,
        Transport::P2p,
    )
    .await;
    assert_eq!(shape(&mesh, "kb-hub"), shape(&missing, "kb-none"));
    expect_not_member(&mesh);
    let coll = load_collection(&store, "kb-hub").await.unwrap();
    assert!(
        !coll.pending().iter().any(|p| p.fingerprint == bob),
        "no request is recorded over a transport the KB is not shared on"
    );
    // Over the hub the same stranger is pending, as before.
    let hub = join_over(&store, &bc, Some(&bob), "kb-hub", &mut docs, Transport::Hub).await;
    assert_eq!(hub.result.as_ref().unwrap()["status"], "pending");
}

#[tokio::test]
async fn a_member_still_learns_the_transport_refusal() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    owned_kb(&store, &bc, &mut docs, "kb-m", "restrictive").await;
    let editor = fp("editor");
    let add = kb_member_msg("kb/add_member", "kb-m", &editor, Some("editor"));
    assert!(dispatch_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        add,
        &mut docs
    )
    .await
    .error
    .is_none());
    let mesh = join_over(
        &store,
        &bc,
        Some(&editor),
        "kb-m",
        &mut docs,
        Transport::P2p,
    )
    .await;
    expect_kind(&mesh, "transport_forbidden", "a member over the mesh");
}

#[tokio::test]
async fn a_caller_with_no_identity_still_gets_kb_not_found() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    let none = join_over(&store, &bc, None, "kb-missing", &mut docs, Transport::Hub).await;
    expect_kind(&none, "kb_not_found", "a caller with no identity");
}

fn expect_not_member(resp: &JsonRpcResponse) {
    expect_kind(resp, "not_member", "a stranger");
}

/// An invite or permissive KB that is withdrawn or read-only answers a
/// stranger's join as a non-member, never `kb_withdrawn` or `kb_read_only`:
/// those kinds exist only for a KB that exists, and a withdrawn KB should look
/// gone. Its members still learn the setting.
#[tokio::test]
async fn a_withdrawn_or_read_only_kb_answers_a_stranger_as_a_missing_one() {
    for (policy, setting) in [
        ("invite", "withdrawn"),
        ("permissive", "withdrawn"),
        ("invite", "read_only"),
        ("permissive", "read_only"),
    ] {
        let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
        let kb = format!("kb-{policy}-{setting}");
        owned_kb(&store, &bc, &mut docs, &kb, policy).await;
        match setting {
            "withdrawn" => assert!(store.set_kb_withdrawn(&kb, true, "op", "r").await.unwrap()),
            _ => {
                store.set_kb_read_only(&kb, true, "op").await.unwrap();
            }
        }
        let bob = fp("bob");
        let there = join_over(&store, &bc, Some(&bob), &kb, &mut docs, Transport::Hub).await;
        let missing = join_over(
            &store,
            &bc,
            Some(&bob),
            "kb-gone",
            &mut docs,
            Transport::Hub,
        )
        .await;
        assert_eq!(
            shape(&there, &kb),
            shape(&missing, "kb-gone"),
            "{policy} {setting}"
        );
        let coll = load_collection(&store, &kb).await.unwrap();
        assert!(
            !coll.pending().iter().any(|p| p.fingerprint == bob),
            "{policy} {setting}"
        );
        assert!(
            !coll.member_roles().iter().any(|m| m.fingerprint == bob),
            "{policy} {setting}"
        );
        // The owner still learns it.
        let owner = join_over(
            &store,
            &bc,
            Some(&fp("alice")),
            &kb,
            &mut docs,
            Transport::Hub,
        )
        .await;
        if setting == "withdrawn" {
            expect_kind(&owner, "kb_withdrawn", "the owner of a withdrawn KB");
        }
    }
}

/// A forwarded join request (#255) is recorded only from a member relaying
/// over the mesh; anyone else's `pending_members` writes nothing.
#[tokio::test]
async fn only_a_member_relaying_over_the_mesh_records_forwarded_requests() {
    let wrap = hex::encode([9u8; 32]);
    let relayed = |kb: &str| {
        let mut msg = kb_join_msg(kb);
        msg["params"]["pending_members"] =
            serde_json::json!([{"fp": fp("someone"), "label": "Someone", "wrap_pubkey": wrap}]);
        msg
    };
    let send =
        |store: &Arc<DocStore>, bc: &SharedBroadcaster, who: String, kb: String, t: Transport| {
            let (store, bc) = (store.clone(), bc.clone());
            let msg = relayed(&kb);
            async move {
                let mut docs = HashSet::new();
                handle_doc_request_inner(
                    &msg.to_string(),
                    &store,
                    &crate::quota::NoQuota,
                    &bc,
                    std::time::Instant::now(),
                    0,
                    Some(&who),
                    Some(&who),
                    &[],
                    None,
                    &mut docs,
                    t,
                    store.message_bound(),
                    &crate::artifact_store::NoArtifactStore,
                    crate::kb_query::KbQueryLimits::default(),
                    None,
                )
                .await
            }
        };
    let recorded = |coll: &mae_sync::kb::KbCollectionDoc| {
        coll.pending()
            .iter()
            .any(|p| p.fingerprint == fp("someone"))
    };
    for policy in ["restrictive", "invite", "permissive"] {
        let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
        let kb = format!("kb-fwd-{policy}");
        owned_kb(&store, &bc, &mut docs, &kb, policy).await;
        // A stranger records nothing over the hub; over the mesh, only a
        // permissive KB's auto-join makes it a member, checked below.
        let transports: &[Transport] = match policy {
            "permissive" => &[Transport::Hub],
            _ => &[Transport::Hub, Transport::P2p],
        };
        for &t in transports {
            send(&store, &bc, fp("stranger"), kb.clone(), t).await;
            assert!(
                !recorded(&load_collection(&store, &kb).await.unwrap()),
                "{policy} stranger {t:?}"
            );
        }
        // A member over the hub records nothing either: only a relay forwards.
        send(&store, &bc, fp("alice"), kb.clone(), Transport::Hub).await;
        assert!(
            !recorded(&load_collection(&store, &kb).await.unwrap()),
            "{policy} member over the hub"
        );
        // A member relaying over the mesh does, as #255 needs.
        send(&store, &bc, fp("alice"), kb.clone(), Transport::P2p).await;
        assert!(
            recorded(&load_collection(&store, &kb).await.unwrap()),
            "{policy} member over the mesh"
        );
    }
}

/// A relay joining a permissive KB over the mesh is a member once this call's
/// auto-join is recorded, and the dialer sends its forwarded requests once per
/// connection: they are recorded on that same call (#255), not dropped until
/// a reconnect.
#[tokio::test]
async fn a_relay_auto_joining_over_the_mesh_records_its_forwarded_requests() {
    let (store, bc, mut docs) = (test_doc_store(), test_broadcaster(), HashSet::new());
    owned_kb(&store, &bc, &mut docs, "kb-perm", "permissive").await;
    // Shared over the mesh too, as a KB a relay pulls is.
    let mut coll = load_collection(&store, "kb-perm").await.unwrap();
    let both = coll.set_transport_policy(mae_sync::kb::TransportPolicy::Both);
    let alice = fp("alice");
    store
        .apply_update(
            "kbc:kb-perm",
            &both,
            None,
            crate::doc_editors::Attribution::Principal(&alice),
        )
        .await
        .unwrap();
    let relay = fp("relay");
    let mut msg = kb_join_msg("kb-perm");
    msg["params"]["pending_members"] = serde_json::json!([
        {"fp": fp("waiting"), "label": "Waiting", "wrap_pubkey": hex::encode([5u8; 32])}
    ]);
    let r = handle_doc_request_inner(
        &msg.to_string(),
        &store,
        &crate::quota::NoQuota,
        &bc,
        std::time::Instant::now(),
        0,
        Some(&relay),
        Some(&relay),
        &[],
        None,
        &mut docs,
        Transport::P2p,
        store.message_bound(),
        &crate::artifact_store::NoArtifactStore,
        crate::kb_query::KbQueryLimits::default(),
        None,
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let coll = load_collection(&store, "kb-perm").await.unwrap();
    assert!(
        coll.member_roles().iter().any(|m| m.fingerprint == relay),
        "auto-joined"
    );
    assert!(
        coll.pending()
            .iter()
            .any(|p| p.fingerprint == fp("waiting")),
        "forwarded on the same call"
    );
}
