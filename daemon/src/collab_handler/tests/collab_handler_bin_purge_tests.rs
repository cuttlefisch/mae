//! ADR-125 B2 through real traffic: `kb/bin.purge` on the OAuth listener's
//! dispatcher, `kb/bin.purges` on /ws, and what a purge leaves behind. The KB
//! of `collab_handler_bin_tests` (alice owns it, bob and carol edit, erin
//! views, dave is no member), with a second factor configured as an operator
//! would.

use super::collab_handler_bin_tests::{as_, bin_kb, node_op, ok, raw, retitle, Clock, T0};
use super::collab_handler_history_tests::{error_kind, Env, KB};
use super::*;
use crate::doc_editors::{Attribution, InternalWriter};
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use crate::sign_in::{SecondFactorRule, SignIn, StepUpRule};
use crate::storage::{StorageBackend, StorageError};
use mae_mcp::protocol::McpError;
use mae_sync::kb::{AttachmentRef, KbNodeDoc};
use sha2::{Digest, Sha256};

const DAY: u64 = 86_400;
/// When bob deletes; the policy's 30 days run from here.
const DELETED: u64 = T0 + 7;
const PURGEABLE: u64 = DELETED + 30 * DAY;
const IMAGE: u8 = 0xab;

fn image_hash() -> String {
    hex::encode([IMAGE; 32])
}

/// alice, signed in with a second factor `age` seconds before `now`, as `kind`.
fn signed_in(who: &str, kind: PrincipalKind, amr: &[&str], at: Option<u64>) -> ValidatedPrincipal {
    ValidatedPrincipal {
        principal: fp(who),
        audience: vec![],
        expires_at: u64::MAX,
        issuer: "https://idp.example".into(),
        subject: format!("sub-{who}"),
        credential: Credential::IdpBound,
        kind,
        sign_in: Some(SignIn {
            amr: amr.iter().map(|s| s.to_string()).collect(),
            auth_time: at,
            ..Default::default()
        }),
    }
}

fn fresh(who: &str, now: u64) -> ValidatedPrincipal {
    signed_in(who, PrincipalKind::Person, &["pwd", "mfa"], Some(now - 5))
}

fn step_up(env: &Env) {
    env.store.set_step_up_rule(StepUpRule {
        rule: SecondFactorRule {
            amr: vec!["mfa".into()],
            acr: vec![],
        },
        max_age_secs: 300,
        every_person_act: false,
    });
}

async fn purge(
    env: &Env,
    who: &ValidatedPrincipal,
    node: &str,
    confirm: Option<&str>,
) -> Result<serde_json::Value, McpError> {
    let mut params = serde_json::json!({"kb_id": KB, "node_id": node});
    if let Some(c) = confirm {
        params["confirm"] = c.into();
    }
    crate::node_bin_purge::dispatch("kb/bin.purge", &params, &env.store, who).await
}

fn kind_of(r: &Result<serde_json::Value, McpError>) -> String {
    match r {
        Ok(v) => format!("ok {v}"),
        Err(e) => e.data.as_deref().map_or(String::new(), |d| {
            d["kind"].as_str().unwrap_or("").to_string()
        }),
    }
}

/// Node `b` with a body, an attachment, and versions in its history: alice
/// writes it, bob and carol each take it over (a handoff cuts a version).
async fn content_for_b(env: &mut Env) {
    let mut doc = KbNodeDoc::new_created_at("b", "Backup procedure", "Run it nightly.\n", &[], 1);
    let image = AttachmentRef::new(image_hash(), 1, "image/png").unwrap();
    let _ = doc.set_attachment("rack.png", &image).unwrap();
    let name = mae_sync::kb_node_doc_name(KB, "b");
    env.store
        .share_doc(&name, &doc.encode_state(), Attribution::Principal("alice"))
        .await
        .unwrap();
    for who in ["bob", "carol"] {
        let r = retitle(env, who, "b", "sync/update").await;
        assert!(r.error.is_none(), "{who}: {:?}", r.error);
    }
}

/// The KB, `b` with content and history, binned by bob at [`DELETED`].
async fn binned_b() -> (Env, Clock) {
    let (mut env, clock) = bin_kb().await;
    step_up(&env);
    content_for_b(&mut env).await;
    clock.set(DELETED);
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "b").await;
    assert_eq!(ok(&r)["binned"], true);
    (env, clock)
}

/// `kb/bin.list`'s `you.may_purge` for each entry `who` sees.
async fn may_purge(env: &mut Env, who: &str) -> Vec<bool> {
    let msg =
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/bin.list","params":{"kb_id":KB}});
    let r = as_(env, who, msg).await;
    ok(&r)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["you"]["may_purge"] == true)
        .collect()
}

/// `kb/bin.purges` as `who`.
async fn purges(env: &mut Env, who: &str, params: serde_json::Value) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/bin.purges","params":params});
    as_(env, who, msg).await
}

fn b_doc() -> String {
    mae_sync::kb_node_doc_name(KB, "b")
}

/// Whether storage still holds `b`'s document (snapshot or WAL).
async fn stored(env: &Env) -> bool {
    env.backend.load_document(&b_doc()).await.unwrap().is_some()
}

/// The owner purges after the period: the result is the fixture's, and the
/// record's `content_sha256` is what a revision frozen from the node's last
/// state carries as `source_sha256` (the oracle is `review_freeze`, the
/// revision path, not the purge's own hashing). Afterwards storage holds no
/// document, no WAL, no history content and no bin row; the history rows keep
/// their chain, which still verifies; the attachment is no longer referenced.
/// Kills: no delete of the snapshot or the WAL, history content kept, the
/// summary cleared (breaks the chain), a hash of the raw state, a record not
/// written, the bin row kept.
#[tokio::test]
async fn the_owner_purges_after_the_period_and_nothing_of_the_node_is_left() {
    let (env, clock) = binned_b().await;
    let state = env.store.encode_state(&b_doc()).await.unwrap();
    let node = KbNodeDoc::from_bytes(&state).unwrap().materialize();
    let version = hex::encode(&node.digest()[..16]);
    let frozen = env.store.review_freeze(KB, "b", &version).await.unwrap();
    let before = env.store.history_list(KB, "b").await.unwrap();
    assert!(before.len() >= 3, "handoffs and the freeze cut versions");
    assert!(
        before.iter().all(|e| e.node().is_some()),
        "all hold content"
    );
    assert!(env
        .store
        .referenced_blobs(KB)
        .await
        .unwrap()
        .hashes
        .contains(&image_hash()));

    clock.set(PURGEABLE);
    let v = purge(&env, &fresh("alice", PURGEABLE), "b", Some("b"))
        .await
        .unwrap();
    assert_eq!(
        v,
        serde_json::json!({"kb_id": KB, "node_id": "b", "purged": true, "record": {
            "purged_at": PURGEABLE,
            "content_sha256": frozen.source_sha256,
            "content_hash_of": "canonical",
        }})
    );

    assert!(!stored(&env).await, "snapshot and WAL are gone");
    let wal = env.backend.count_for_test(&format!(
        "SELECT COUNT(*) FROM wal WHERE doc_name = '{}'",
        b_doc()
    ));
    assert_eq!(wal, 0);
    for table in ["doc_editors", "doc_editor_origin"] {
        let n = env.backend.count_for_test(&format!(
            "SELECT COUNT(*) FROM {table} WHERE doc_name = '{}'",
            b_doc()
        ));
        assert_eq!(n, 0, "{table}");
    }
    assert!(env
        .store
        .bin_rows(KB, &["b".into()])
        .await
        .unwrap()
        .is_empty());
    let after = env.store.history_list(KB, "b").await.unwrap();
    assert_eq!(after.len(), before.len(), "the rows stay");
    assert!(after.iter().all(|e| e.node().is_none()), "no content left");
    let last = after.last().unwrap();
    let key = env
        .store
        .history_key(KB)
        .await
        .unwrap()
        .expect("a history key");
    assert!(
        mae_sync::kb::history::verify_chain(
            KB,
            "b",
            &after,
            Some((last.seq, last.entry_hash)),
            Some(&key)
        )
        .is_ok(),
        "the chain still verifies"
    );
    let refs = env.store.referenced_blobs(KB).await.unwrap();
    assert!(refs.complete());
    assert!(
        !refs.hashes.contains(&image_hash()),
        "the attachment is released"
    );
}

/// Each refusal, in the module's order, and nothing purged by any of them;
/// the boundary is exact (one second before `purgeable_after` refused, at it
/// purged). Kills: a missing confirm check, confirm compared to the wrong
/// field, an editor or an agent let through, the second factor skipped, a
/// stale sign-in accepted, the retention checked with `>` or from the wrong
/// end, a purge of a listed node.
#[tokio::test]
async fn every_refusal_comes_first_and_purges_nothing() {
    let (env, clock) = binned_b().await;
    clock.set(PURGEABLE);
    let alice = fresh("alice", PURGEABLE);
    let cases = [
        (purge(&env, &alice, "b", None).await, "invalid_params"),
        (purge(&env, &alice, "b", Some("a")).await, "invalid_params"),
        (
            purge(&env, &fresh("dave", PURGEABLE), "b", Some("b")).await,
            "not_member",
        ),
        (
            purge(&env, &fresh("bob", PURGEABLE), "b", Some("b")).await,
            "role_forbidden",
        ),
        (
            purge(&env, &fresh("erin", PURGEABLE), "b", Some("b")).await,
            "role_forbidden",
        ),
        (
            purge(
                &env,
                &signed_in("alice", PrincipalKind::Agent, &["mfa"], Some(PURGEABLE)),
                "b",
                Some("b"),
            )
            .await,
            "role_forbidden",
        ),
        (
            purge(
                &env,
                &signed_in("alice", PrincipalKind::Person, &["pwd"], Some(PURGEABLE)),
                "b",
                Some("b"),
            )
            .await,
            "mfa_required",
        ),
        (
            purge(
                &env,
                &signed_in(
                    "alice",
                    PrincipalKind::Person,
                    &["mfa"],
                    Some(PURGEABLE - 301),
                ),
                "b",
                Some("b"),
            )
            .await,
            "reauthentication_required",
        ),
        (purge(&env, &alice, "a", Some("a")).await, "not_in_bin"),
    ];
    for (i, (r, want)) in cases.iter().enumerate() {
        assert_eq!(kind_of(r), *want, "case {i}");
    }
    let field = purge(&env, &alice, "b", Some("a")).await.unwrap_err();
    assert_eq!(field.data.as_deref().unwrap()["param"], "confirm");

    clock.set(PURGEABLE - 1);
    let early = purge(&env, &fresh("alice", PURGEABLE - 1), "b", Some("b")).await;
    assert_eq!(kind_of(&early), "retention_not_elapsed");
    let data = early.unwrap_err().data.unwrap();
    assert_eq!(data["purgeable_after"], PURGEABLE);

    assert!(stored(&env).await, "no refusal purged anything");
    assert_eq!(
        env.store.bin_rows(KB, &["b".into()]).await.unwrap().len(),
        1
    );
    assert_eq!(
        env.backend
            .count_for_test("SELECT COUNT(*) FROM kb_bin_purges"),
        0
    );

    clock.set(PURGEABLE);
    assert!(
        purge(&env, &alice, "b", Some("b")).await.is_ok(),
        "at the boundary"
    );
}

/// A daemon with no accepted second factor purges nothing: the check is E8's
/// whole check, not a fresh sign-in alone. Kills: the check run only when a
/// review policy asks for it.
#[tokio::test]
async fn without_a_configured_second_factor_nobody_purges() {
    let (mut env, clock) = bin_kb().await;
    content_for_b(&mut env).await;
    clock.set(DELETED);
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "b").await;
    assert_eq!(ok(&r)["binned"], true);
    clock.set(PURGEABLE);
    let r = purge(&env, &fresh("alice", PURGEABLE), "b", Some("b")).await;
    assert_eq!(kind_of(&r), "second_factor_unconfigured");
    assert!(stored(&env).await);
}

/// After a purge the id is closed on every path a member has: an edit of the
/// document (raw sync and the hub's update), a re-add by the owner, a raw
/// sync of the collection re-listing it. A refused write leaves an empty
/// document in memory; compacting it must not reopen the id. The daemon's
/// own maintainer (a seed update) is not refused. Kills: a tombstone decided
/// by whether the document exists, any path left unchecked, maintainers
/// refused too.
#[tokio::test]
async fn a_purged_node_is_never_edited_or_listed_again_by_a_member() {
    let (mut env, clock) = binned_b().await;
    let old = env.store.encode_state(&b_doc()).await.unwrap();
    clock.set(PURGEABLE);
    purge(&env, &fresh("alice", PURGEABLE), "b", Some("b"))
        .await
        .unwrap();

    // a client still holding the old document sends it back
    let push = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"sync/update",
        "params":{"doc": b_doc(), "kb_id": KB, "update": update_to_base64(&old)}});
    let r = as_(&mut env, "carol", push).await;
    assert_eq!(error_kind(&r), "purged");
    assert_eq!(
        r.error.as_ref().unwrap().data.as_deref().unwrap()["purged_at"],
        PURGEABLE
    );
    env.store.compact_all().await.unwrap();
    let push = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"sync/update",
        "params":{"doc": b_doc(), "kb_id": KB, "update": update_to_base64(&old)}});
    assert_eq!(error_kind(&as_(&mut env, "alice", push).await), "purged");
    assert!(!stored(&env).await, "nothing written back");

    let r = node_op(&mut env, "alice", "kb/collection_node_add", "b").await;
    assert_eq!(error_kind(&r), "purged", "the owner's re-add");
    let relist = raw(&env, |c| {
        let _ = c.add_node("b", "Backup procedure");
    })
    .await;
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"sync/update",
        "params":{"doc": format!("kbc:{KB}"), "kb_id": KB, "update": update_to_base64(&relist)}});
    assert_eq!(
        error_kind(&as_(&mut env, "alice", msg).await),
        "purged",
        "raw re-list"
    );

    let seed = env
        .store
        .apply_update(
            &b_doc(),
            &old,
            None,
            Attribution::Internal(InternalWriter::Seed),
        )
        .await;
    assert!(seed.is_ok(), "{seed:?}");
}

/// The storage step alone: a bin row that changed since it was read (a
/// restore and a new delete) purges nothing and says `Changed`; a row gone
/// says `NotInBin`. Kills: the in-transaction re-read dropped, a comparison
/// on the node id alone.
#[tokio::test]
async fn a_purge_whose_row_changed_purges_nothing() {
    let (env, _clock) = binned_b().await;
    let row = env
        .store
        .bin_rows(KB, &["b".into()])
        .await
        .unwrap()
        .remove(0);
    let stale = crate::node_bin::BinRow {
        deleted_at: row.deleted_at - 1,
        ..row.clone()
    };
    let (outcome, _) = env
        .store
        .purge_binned(&stale, false, &fp("alice"), PURGEABLE)
        .await
        .unwrap();
    assert_eq!(outcome, crate::node_bin::PurgeOutcome::Changed);
    assert!(stored(&env).await);
    assert_eq!(
        env.backend
            .count_for_test("SELECT COUNT(*) FROM kb_bin_purges"),
        0
    );
    let other = crate::node_bin::BinRow {
        node_id: "nobody".into(),
        ..row
    };
    let (outcome, _) = env
        .store
        .purge_binned(&other, false, &fp("alice"), PURGEABLE)
        .await
        .unwrap();
    assert_eq!(outcome, crate::node_bin::PurgeOutcome::NotInBin);
}

/// The record cannot be edited or deleted, even by someone with write access
/// to the file through SQL. Kills: either trigger dropped.
#[tokio::test]
async fn the_purge_record_is_append_only() {
    let (env, clock) = binned_b().await;
    clock.set(PURGEABLE);
    purge(&env, &fresh("alice", PURGEABLE), "b", Some("b"))
        .await
        .unwrap();
    for sql in [
        "UPDATE kb_bin_purges SET purged_by = 'x'",
        "DELETE FROM kb_bin_purges",
    ] {
        let e = env.backend.try_execute_for_test(sql).unwrap_err();
        assert!(e.contains("append-only"), "{sql}: {e}");
    }
    assert_eq!(
        env.backend
            .count_for_test("SELECT COUNT(*) FROM kb_bin_purges"),
        1
    );
}

/// `kb/bin.purges`: the owner reads the records with the fixture's fields,
/// paged newest first; an editor is refused `role_forbidden`, a non-member
/// `not_member`; `kb/bin.list`'s `may_purge` turns true for the owner at the
/// boundary and never for an editor. Kills: the read open to editors, a page
/// in the wrong order or without `next`, `may_purge` still hard-coded.
#[tokio::test]
async fn the_owner_reads_the_purge_record_and_may_purge_follows_the_rule() {
    let (mut env, clock) = bin_kb().await;
    step_up(&env);
    clock.set(DELETED);
    for n in ["a", "b", "c"] {
        let r = node_op(&mut env, "bob", "kb/collection_node_remove", n).await;
        assert_eq!(ok(&r)["binned"], true, "{n}");
    }
    clock.set(PURGEABLE - 1);
    assert_eq!(may_purge(&mut env, "alice").await, [false; 3]);
    clock.set(PURGEABLE);
    assert_eq!(may_purge(&mut env, "alice").await, [true; 3]);
    assert_eq!(may_purge(&mut env, "bob").await, [false; 3]);

    let mut hashes = std::collections::BTreeMap::new();
    for (i, n) in ["a", "b", "c"].iter().enumerate() {
        clock.set(PURGEABLE + i as u64);
        let v = purge(&env, &fresh("alice", PURGEABLE + i as u64), n, Some(n))
            .await
            .unwrap();
        hashes.insert(n.to_string(), v["record"].clone());
    }
    let p1 = purges(
        &mut env,
        "alice",
        serde_json::json!({"kb_id": KB, "limit": 2}),
    )
    .await;
    let v = ok(&p1);
    let ids: Vec<&str> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["node_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["c", "b"], "newest first");
    let e = &v["entries"][1];
    assert_eq!(e["deleted_by"]["principal"], fp("bob"));
    assert_eq!(e["purged_by"]["principal"], fp("alice"));
    assert_eq!(
        (e["deleted_at"].as_u64(), e["purged_at"].as_u64()),
        (Some(DELETED), Some(PURGEABLE + 1))
    );
    for e in v["entries"].as_array().unwrap() {
        let r = &hashes[e["node_id"].as_str().unwrap()];
        assert_eq!(
            (&e["content_sha256"], &e["content_hash_of"]),
            (&r["content_sha256"], &r["content_hash_of"]),
            "the record holds what the purge answered"
        );
    }
    let next = v["next"].as_str().expect("another page").to_string();
    let p2 = purges(
        &mut env,
        "alice",
        serde_json::json!({"kb_id": KB, "after": next}),
    )
    .await;
    let v = ok(&p2);
    assert_eq!(v["entries"].as_array().unwrap().len(), 1);
    assert_eq!(v["entries"][0]["node_id"], "a");
    assert!(v["next"].is_null());

    let r = purges(&mut env, "bob", serde_json::json!({"kb_id": KB})).await;
    assert_eq!(error_kind(&r), "role_forbidden");
    let r = purges(&mut env, "dave", serde_json::json!({"kb_id": KB})).await;
    assert_eq!(error_kind(&r), "not_member");
}

/// The record's hash on a node the daemon cannot read as itself (here, a
/// node never written: no content) is of the stored state, and says so.
/// Kills: `ciphertext` claimed with a canonical hash, or the reverse.
#[tokio::test]
async fn a_node_without_readable_content_is_hashed_as_stored() {
    let (mut env, clock) = bin_kb().await;
    step_up(&env);
    clock.set(DELETED);
    let r = node_op(&mut env, "bob", "kb/collection_node_remove", "c").await;
    assert_eq!(ok(&r)["binned"], true);
    let state = match env
        .store
        .has_durable_doc(&mae_sync::kb_node_doc_name(KB, "c"))
        .await
    {
        true => env
            .store
            .encode_state(&mae_sync::kb_node_doc_name(KB, "c"))
            .await
            .unwrap(),
        false => Vec::new(),
    };
    clock.set(PURGEABLE);
    let v = purge(&env, &fresh("alice", PURGEABLE), "c", Some("c"))
        .await
        .unwrap();
    let readable = KbNodeDoc::from_bytes(&state)
        .map(|d| d.materialize().id == "c")
        .unwrap_or(false);
    let want = match readable {
        true => "canonical",
        false => "ciphertext",
    };
    assert_eq!(v["record"]["content_hash_of"], want);
    if !readable {
        assert_eq!(
            v["record"]["content_sha256"],
            hex::encode(Sha256::digest(&state))
        );
    }
}

/// `StorageError::Purged` is refused, not logged: nothing of a refused write
/// reaches the WAL. Kills: the purged check placed after the append.
#[tokio::test]
async fn a_refused_write_to_a_purged_node_logs_nothing() {
    let (env, clock) = binned_b().await;
    let old = env.store.encode_state(&b_doc()).await.unwrap();
    clock.set(PURGEABLE);
    purge(&env, &fresh("alice", PURGEABLE), "b", Some("b"))
        .await
        .unwrap();
    let r = env
        .store
        .apply_update(&b_doc(), &old, None, Attribution::Principal("SHA256:carol"))
        .await;
    assert!(matches!(r, Err(StorageError::Purged { .. })), "{r:?}");
    let wal = env.backend.count_for_test(&format!(
        "SELECT COUNT(*) FROM wal WHERE doc_name = '{}'",
        b_doc()
    ));
    assert_eq!(wal, 0);
}

/// A reader that loads the node between the purge dropping it from memory and
/// the purge's commit (the replace gate does not hold readers) leaves no copy
/// behind: after the purge the node is in neither memory nor storage, and a
/// compaction stores nothing. Kills: the second removal from memory dropped.
#[tokio::test]
async fn a_reader_during_a_purge_keeps_no_copy() {
    let (env, clock) = binned_b().await;
    clock.set(PURGEABLE);
    let pause = env.store.pause_next(|p| &p.purge);
    let row = env
        .store
        .bin_rows(KB, &["b".into()])
        .await
        .unwrap()
        .remove(0);
    let store = Arc::clone(&env.store);
    let purging = tokio::spawn(async move {
        store
            .purge_binned(&row, false, &fp("alice"), PURGEABLE)
            .await
    });
    pause.reached.notified().await;
    let read = env.store.encode_state(&b_doc()).await.unwrap();
    assert!(!read.is_empty(), "the reader loaded the old state");
    pause.proceed.notify_one();
    let (outcome, _) = purging.await.unwrap().unwrap();
    assert_eq!(outcome, crate::node_bin::PurgeOutcome::Purged);
    assert!(!env.store.has_doc(&b_doc()).await, "no copy in memory");
    env.store.compact_all().await.unwrap();
    assert!(!stored(&env).await, "nothing stored back");
}

/// Compaction never stores a KB document storage no longer holds, whatever
/// the entry in memory says: here storage loses the document under a loaded
/// entry with content. Kills: the guard narrowed to entries nothing was
/// logged to.
#[tokio::test]
async fn compaction_never_stores_a_document_storage_no_longer_holds() {
    let (env, _clock) = binned_b().await;
    assert!(!env.store.encode_state(&b_doc()).await.unwrap().is_empty());
    for table in ["snapshots", "wal"] {
        env.backend.execute_for_test(&format!(
            "DELETE FROM {table} WHERE doc_name = '{}'",
            b_doc()
        ));
    }
    env.store.compact_all().await.unwrap();
    assert!(!stored(&env).await);
}
