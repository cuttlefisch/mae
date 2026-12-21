use super::*;

#[tokio::test]
async fn share_ignores_claimed_creator_and_binds_owner_to_principal() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    // Authenticated principal = alice's key; claims creator "mallory" → SUCCEEDS,
    // owner bound to the principal (the I-7 reject is gone; the claim is ignored).
    let resp = kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        "kb1",
        "mallory",
        &mut docs,
    )
    .await;
    assert!(
        resp.error.is_none(),
        "claimed creator must be ignored, not rejected: {:?}",
        resp.error
    );
    let coll = load_coll(&store, "kb1").await;
    assert_eq!(coll.owner(), fp("alice"), "owner = verified principal");
    assert_eq!(coll.role_of(&fp("alice")), Some(SyncRole::Owner));
    assert_eq!(
        coll.role_of(&fp("mallory")),
        None,
        "spoofed name is not a member"
    );
}

#[tokio::test]
async fn anonymous_share_succeeds() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let resp = kb_share_as(&store, &bc, None, None, "kb3", "whoever", &mut docs).await;
    assert!(
        resp.error.is_none(),
        "anonymous (none) share must succeed: {:?}",
        resp.error
    );
}

#[tokio::test]
async fn restrictive_nonmember_join_denied() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        "kbr",
        "alice",
        &mut docs,
    )
    .await;
    dispatch_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        kb_policy_msg("kbr", "restrictive"),
        &mut docs,
    )
    .await;
    let denied = dispatch_as(
        &store,
        &bc,
        Some("bob"),
        Some(&fp("bob")),
        kb_join_msg("kbr"),
        &mut docs,
    )
    .await;
    assert!(
        denied.error.is_some(),
        "restrictive: non-member join denied"
    );
    assert!(denied.error.unwrap().message.contains("not a member"));
}

#[tokio::test]
async fn invite_nonmember_join_pending() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    // default policy = invite
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        "kbi",
        "alice",
        &mut docs,
    )
    .await;
    let resp = dispatch_as(
        &store,
        &bc,
        Some("bob"),
        Some(&fp("bob")),
        kb_join_msg("kbi"),
        &mut docs,
    )
    .await;
    assert!(
        resp.error.is_none(),
        "invite join returns success+pending, not error"
    );
    assert_eq!(
        resp.result.as_ref().and_then(|r| r["status"].as_str()),
        Some("pending")
    );
    let coll = load_coll(&store, "kbi").await;
    assert_eq!(coll.pending().len(), 1, "join recorded as pending");
    assert_eq!(
        coll.role_of(&fp("bob")),
        None,
        "pending peer is not yet a member"
    );
}

#[tokio::test]
async fn permissive_nonmember_join_autoadds_viewer() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        "kbp",
        "alice",
        &mut docs,
    )
    .await;
    dispatch_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        kb_policy_msg("kbp", "permissive"),
        &mut docs,
    )
    .await;
    let resp = dispatch_as(
        &store,
        &bc,
        Some("bob"),
        Some(&fp("bob")),
        kb_join_msg("kbp"),
        &mut docs,
    )
    .await;
    assert!(resp.error.is_none(), "permissive join succeeds");
    let coll = load_coll(&store, "kbp").await;
    assert_eq!(
        coll.role_of(&fp("bob")),
        Some(SyncRole::Viewer),
        "auto-granted least privilege"
    );
}

#[tokio::test]
async fn owner_add_member_then_join_and_edit() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        "kbm2",
        "alice",
        &mut docs,
    )
    .await;
    // bob denied edit before being added.
    assert!(dispatch_as(
        &store,
        &bc,
        Some("bob"),
        Some(&fp("bob")),
        kb_node_update_msg("kbm2"),
        &mut docs
    )
    .await
    .error
    .is_some());
    // owner adds bob (default editor).
    assert!(dispatch_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        kb_member_msg("kb/add_member", "kbm2", &fp("bob"), None),
        &mut docs
    )
    .await
    .error
    .is_none());
    // bob now joins (member) + edits.
    assert!(
        dispatch_as(
            &store,
            &bc,
            Some("bob"),
            Some(&fp("bob")),
            kb_join_msg("kbm2"),
            &mut docs
        )
        .await
        .error
        .is_none(),
        "member joins directly"
    );
    assert!(
        dispatch_as(
            &store,
            &bc,
            Some("bob"),
            Some(&fp("bob")),
            // bob is a freshly-added editor ⇒ epoch 0; he authors under his
            // current-epoch client_id, which the ADR-023 fence accepts.
            kb_node_update_msg_as("kbm2", &fp("bob"), 0, "x"),
            &mut docs
        )
        .await
        .error
        .is_none(),
        "editor may edit"
    );
    // owner removes bob → next edit denied.
    assert!(dispatch_as(
        &store,
        &bc,
        Some("alice"),
        Some(&fp("alice")),
        kb_member_msg("kb/remove_member", "kbm2", &fp("bob"), None),
        &mut docs
    )
    .await
    .error
    .is_none());
    assert!(
        dispatch_as(
            &store,
            &bc,
            Some("bob"),
            Some(&fp("bob")),
            kb_node_update_msg("kbm2"),
            &mut docs
        )
        .await
        .error
        .is_some(),
        "removed member denied"
    );
}

/// A session with no label of its own carries its fingerprint (mTLS, mesh)
/// or its token's subject (bearer) as the label. Neither an auto-join on a
/// permissive KB nor a pending request on an invite KB stores it; a real
/// label is kept. Kills: a join that stores the principal as the label.
#[tokio::test]
async fn a_join_never_stores_the_joiners_key_as_its_label() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let alice = fp("alice");
    for kb in ["kbl-open", "kbl-invite"] {
        kb_share_as(
            &store,
            &bc,
            Some("alice"),
            Some(&alice),
            kb,
            "alice",
            &mut docs,
        )
        .await;
    }
    let policy = kb_policy_msg("kbl-open", "permissive");
    dispatch_as(&store, &bc, Some("alice"), Some(&alice), policy, &mut docs).await;
    let joiners = [("bob", fp("bob")), ("Dora Díaz", fp("dora"))];
    let session_label = |name: &str, key: &str| match name {
        "bob" => key.to_string(),
        other => other.to_string(),
    };
    for kb in ["kbl-open", "kbl-invite"] {
        for (name, key) in &joiners {
            let label = session_label(name, key);
            let r = dispatch_as(
                &store,
                &bc,
                Some(&label),
                Some(key),
                kb_join_msg(kb),
                &mut docs,
            )
            .await;
            assert!(r.error.is_none(), "{kb} {name}: {:?}", r.error);
        }
    }
    let open = load_coll(&store, "kbl-open").await;
    let members: std::collections::HashMap<_, _> = open
        .member_roles()
        .into_iter()
        .map(|m| (m.fingerprint, m.label))
        .collect();
    assert_eq!(
        members[&fp("bob")],
        "",
        "auto-join stored a key as the label"
    );
    assert_eq!(members[&fp("dora")], "Dora Díaz");
    let invite = load_coll(&store, "kbl-invite").await;
    let pending: std::collections::HashMap<_, _> = invite
        .pending()
        .into_iter()
        .map(|p| (p.fingerprint, p.label))
        .collect();
    assert_eq!(
        pending[&fp("bob")],
        "",
        "a pending request stored a key as the label"
    );
    assert_eq!(pending[&fp("dora")], "Dora Díaz");
}

/// An owner whose session has no label of its own: the owner entry and the
/// legacy creator are stored empty, never the key, and the client's claimed
/// `creator` does not stand in for it (it is self-asserted, and review reads
/// show the publisher's label). Kills: the owner label defaulted to the key.
#[tokio::test]
async fn a_share_never_stores_the_owners_key_as_its_label() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let alice = fp("alice");
    let r = kb_share_as(
        &store,
        &bc,
        Some(&alice),
        Some(&alice),
        "kbl-own",
        "Mallory",
        &mut docs,
    )
    .await;
    assert!(r.error.is_none(), "{:?}", r.error);
    let coll = load_coll(&store, "kbl-own").await;
    assert_eq!(coll.owner(), alice);
    assert_eq!(coll.owner_label(), "");
    let own: Vec<_> = coll
        .member_roles()
        .into_iter()
        .filter(|m| m.fingerprint == alice)
        .map(|m| m.label)
        .collect();
    assert_eq!(own, vec![String::new()]);
    assert_eq!(meta_owner_label(&store, "kbl-own").await, "");
}

/// A join request forwarded by another daemon (#255) brings each pending
/// member's label with it; one that is the member's key, or another key, is
/// not stored. Kills: the forwarded label defaulted or kept as a key.
#[tokio::test]
async fn a_forwarded_request_never_stores_a_key_as_its_label() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let alice = fp("alice");
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&alice),
        "kbl-fwd",
        "alice",
        &mut docs,
    )
    .await;
    let wrap = hex::encode([7u8; 32]);
    let mut msg = kb_join_msg("kbl-fwd");
    msg["params"]["pending_members"] = serde_json::json!([
        {"fp": fp("carol"), "label": fp("carol"), "wrap_pubkey": wrap},
        {"fp": fp("dan"), "wrap_pubkey": wrap},
        {"fp": fp("eve"), "label": fp("someone-else"), "wrap_pubkey": wrap},
        {"fp": fp("fay"), "label": "Fay", "wrap_pubkey": wrap},
    ]);
    // A forwarded request is recorded only from a member relaying over the
    // mesh (collab_handler_join_existence_tests).
    handle_doc_request_inner(
        &msg.to_string(),
        &store,
        &crate::quota::NoQuota,
        &bc,
        std::time::Instant::now(),
        0,
        Some("alice"),
        Some(&alice),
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
    let coll = load_coll(&store, "kbl-fwd").await;
    let pending: std::collections::HashMap<_, _> = coll
        .pending()
        .into_iter()
        .map(|p| (p.fingerprint, p.label))
        .collect();
    for who in ["carol", "dan", "eve"] {
        assert_eq!(pending[&fp(who)], "", "{who}'s forwarded label kept a key");
    }
    assert_eq!(pending[&fp("fay")], "Fay");
}

/// `kb/add_member` (and the operator CLI, which shares its write path) is
/// handed the label: one that is the member's key, any key in another case
/// or shape, is stored empty; a real one is stored trimmed. Kills: the
/// owner's label stored as given.
#[tokio::test]
async fn an_added_members_label_never_holds_a_key() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let alice = fp("alice");
    kb_share_as(
        &store,
        &bc,
        Some("alice"),
        Some(&alice),
        "kbl-add",
        "alice",
        &mut docs,
    )
    .await;
    let cases = [
        ("bob", fp("bob"), ""),
        ("carl", "sha256:SOMEONEELSE".to_string(), ""),
        (
            "dina",
            "idp-unbound:https://idp.example.com#dina".to_string(),
            "",
        ),
        ("ema", "  Ema Ruiz ".to_string(), "Ema Ruiz"),
    ];
    for (who, label, _) in &cases {
        let mut add = kb_member_msg("kb/add_member", "kbl-add", &fp(who), Some("viewer"));
        add["params"]["label"] = serde_json::json!(label);
        let r = dispatch_as(&store, &bc, Some("alice"), Some(&alice), add, &mut docs).await;
        assert!(r.error.is_none(), "{who}: {:?}", r.error);
    }
    let coll = load_coll(&store, "kbl-add").await;
    let labels: std::collections::HashMap<_, _> = coll
        .member_roles()
        .into_iter()
        .map(|m| (m.fingerprint, m.label))
        .collect();
    for (who, _, want) in &cases {
        assert_eq!(labels[&fp(who)], *want, "{who}");
    }
}

/// The owner label in a KB's metadata (what `kb/list` returns): an
/// anonymous session's `creator` hint, as before, and never a key.
async fn meta_owner_label(store: &DocStore, kb: &str) -> String {
    let metas = store.list_kb_metas().await;
    let meta = metas.iter().find(|m| m["kb_id"] == kb).expect("kb meta");
    meta["owner_label"].as_str().unwrap_or_default().to_string()
}

/// A session with no principal has no label of its own: the client's
/// `creator` hint is still the owner label in the KB's metadata, as before.
/// Kills: the hint dropped for everyone.
#[tokio::test]
async fn an_anonymous_share_keeps_the_claimed_creator_as_its_label() {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let mut docs = HashSet::new();
    let r = kb_share_as(&store, &bc, None, None, "kbl-anon", "Whoever", &mut docs).await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(meta_owner_label(&store, "kbl-anon").await, "Whoever");
}

/// A rebind successor keeps its own label when it has one, else takes the
/// predecessor's; neither key is ever its label. Kills: the successor's own
/// label overwritten by the predecessor's.
#[test]
fn a_rebind_successor_keeps_its_own_label_first() {
    use super::super::kb_content::successor_label;
    let (old, new) = (fp("old"), fp("new"));
    let mut coll = KbCollectionDoc::new_owned("k", &fp("owner"), "Owner");
    let _ = coll.upsert_member(&old, "Ana", SyncRole::Editor);
    assert_eq!(
        successor_label(&coll, &new, &old),
        "Ana",
        "absent successor takes the person's label"
    );
    let _ = coll.upsert_member(&new, "Ana Pérez", SyncRole::Editor);
    let _ = coll.upsert_member(&old, "", SyncRole::Editor);
    assert_eq!(
        successor_label(&coll, &new, &old),
        "Ana Pérez",
        "its own label is kept"
    );
    let _ = coll.upsert_member(&new, &new, SyncRole::Editor);
    let _ = coll.upsert_member(&old, &new, SyncRole::Editor);
    assert_eq!(successor_label(&coll, &new, &old), "", "never a key");
}
