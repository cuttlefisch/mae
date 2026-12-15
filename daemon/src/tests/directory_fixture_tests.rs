//! G5.7's wire contract for mae-web, written from the real listener routing
//! with `MAE_BLESS_FIXTURES` set and compared whole after: `kb/query.my_kbs`
//! listing a directory grant next to the caller's own membership, and what a
//! directory reader gets once its grants lapse (here: the groups file went
//! stale, so the next pass refused it and ended every grant at once).
//!
//! Fingerprints differ per run and are replaced by named placeholders. What a
//! client may rely on is also pinned here, not only read off the file.

use mae_daemon::directory;
use mae_daemon::identity_binding::{BoundBy, Selector};
use mae_daemon::oauth_self_issue::PrincipalKind;
use mae_mcp::identity::Identity;
use mae_sync::kb::Role;
use serde_json::{json, Value};

use super::directory_listener_tests::{call, get, grants_for, world, NODE};
use super::identity_binding_listener_tests::{op, ISS};
use super::kb_query_tests::{fresh_doc_store, seed_unencrypted_kb};

const FIXTURES: &str = "../docs/verification/fixtures/directory-readers";

/// `v` as text with each fingerprint replaced by its placeholder.
fn stable(v: &Value, names: &[(&str, &str)]) -> Value {
    let mut s = v.to_string();
    for (fp, ph) in names {
        s = s.replace(fp, ph);
    }
    serde_json::from_str(&s).unwrap()
}

fn pin(name: &str, fixture: &Value) {
    let path = format!("{}/{FIXTURES}/{name}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(fixture).unwrap() + "\n").unwrap();
    }
    let pinned: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        &pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

/// The entry for `kb` in a `my_kbs` answer.
fn entry<'a>(my: &'a Value, kb: &str) -> &'a Value {
    my["result"]["kbs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kb_id"] == kb)
        .unwrap_or_else(|| panic!("{kb} not listed: {my}"))
}

/// A person bound to a key is an editor of `kb-mine` in their own right and
/// reads `kb-open` through a directory group: `my_kbs` lists both, the grant
/// with `"via": "directory"` and role viewer, the membership with no `via`.
#[tokio::test]
async fn my_kbs_lists_a_directory_grant_next_to_a_membership() {
    let mut w = world(&["bob"]).await;
    let bob_key = Identity::generate("bob").fingerprint();
    w.store = fresh_doc_store().await;
    seed_unencrypted_kb(&w.store, &w.owner, "kb-open", None, NODE, "Open", "b", &[]).await;
    let member = Some((bob_key.as_str(), Role::Editor));
    seed_unencrypted_kb(
        &w.store,
        &w.owner,
        "kb-mine",
        member,
        NODE,
        "Mine",
        "b",
        &[],
    )
    .await;
    w._dir = grants_for(&w.store, &["bob"], &[("kb-open", "readers")]);
    w.bindings
        .bind(ISS, "bob", &bob_key, BoundBy::Admin, &op(), 1)
        .unwrap();
    let sel = Selector::Fingerprint(bob_key.clone());
    w.bindings
        .set_kind(&sel, PrincipalKind::Person, &op(), 2)
        .unwrap();

    let my = call(&w.store, &w.token("bob"), "kb/query.my_kbs", json!({})).await;
    let (open, mine) = (entry(&my, "kb-open"), entry(&my, "kb-mine"));
    assert_eq!(
        (&open["via"], &open["role"]),
        (&json!("directory"), &json!("viewer"))
    );
    assert!(mine.get("via").is_none(), "{mine}");
    assert_eq!(mine["role"], "editor", "{mine}");

    let owner = w.owner.fingerprint();
    let names = [
        (owner.as_str(), "<owner-fingerprint>"),
        (bob_key.as_str(), "<caller-fingerprint>"),
    ];
    pin(
        "my_kbs.json",
        &json!({
            "description": "kb/query.my_kbs for a person whose identity-provider login is bound \
                to a key: kb-mine lists the key's own membership (no `via`); kb-open is read \
                through a directory group, with \"via\": \"directory\" and role viewer. A grant \
                never writes and never reaches an E2E KB. An unbound login lists only its grants.",
            "response": stable(&my, &names),
        }),
    );
}

/// After a good pass an unbound reader reads `kb-open`. The groups file then
/// goes stale (no pass has rewritten it within `max_source_age_secs`); the next
/// pass refuses it and every grant ends: the read is `not_member`, exactly as
/// for a KB the caller was never granted, and `my_kbs` no longer lists it.
#[tokio::test]
async fn a_lapsed_grant_reads_nothing_and_is_not_listed() {
    let w = world(&["alice"]).await;
    let vp = w.token("alice");
    let before = call(&w.store, &vp, "kb/query.my_kbs", json!({})).await;
    assert_eq!(entry(&before, "kb-open")["via"], "directory");
    assert_eq!(get(&w, &vp, "kb-open").await["result"]["title"], "Hello");

    let settings = directory::DirectorySettings {
        source: Default::default(),
        file: Some(w._dir.path().join("groups.json")),
        interval_secs: Some(60),
        max_source_age_secs: Some(3600),
        kbs: [("kb-open".to_string(), vec!["readers".to_string()])].into(),
    };
    let grants = w.store.directory_grants().unwrap();
    let later = directory::unix_now() + 2 * 3600;
    let out = directory::run_pass(grants, &settings, later).unwrap();
    assert!(out.error.is_some(), "the file is stale two hours on");

    let read = get(&w, &vp, "kb-open").await;
    let never = get(&w, &vp, "kb-other").await;
    assert_eq!(
        read["error"], never["error"],
        "a lapse reads as never granted"
    );
    assert_eq!(read["error"]["data"]["kind"], "not_member", "{read}");
    let after = call(&w.store, &vp, "kb/query.my_kbs", json!({})).await;
    assert!(
        after["result"]["kbs"].as_array().unwrap().is_empty(),
        "{after}"
    );

    let owner = w.owner.fingerprint();
    let names = [(owner.as_str(), "<owner-fingerprint>")];
    pin(
        "lapsed.json",
        &json!({
            "description": "An unbound identity-provider login reading kb-open through a \
                directory group, before and after its grant lapses. The lapse here is a stale \
                groups file (older than max_source_age_secs, so the next pass refused it); a \
                failed or unrecorded pass, a missing file, or a restart before the first pass \
                ends every grant the same way. After: kb/query.get answers not_member, byte for \
                byte what a KB never granted answers, and kb/query.my_kbs no longer lists the KB.",
            "my_kbs_before": stable(&before, &names),
            "get_after": stable(&read, &names),
            "my_kbs_after": stable(&after, &names),
        }),
    );
}
