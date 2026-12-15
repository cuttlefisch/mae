//! `targets` on `kb/query.get` (B1): where each linked node is, for this
//! caller, across the daemon's KBs, and nothing about a KB the caller cannot
//! read (invariant 4). Readers by membership, then by directory grants over
//! the HTTPS route, with several KBs each mapped to its own groups (B2).

use std::sync::Arc;

use mae_daemon::collab_handler::Caller;
use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query::{self, KbQueryLimits};
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use super::directory_listener_tests::{call, grants_of, world_over};
use super::kb_query_tests::fresh_doc_store;
use super::site_tests::BY;

const ONLY_A: &str = "oauth:only-a@example.com";
const A_AND_C: &str = "oauth:a-and-c@example.com";
const ALL: &str = "oauth:all@example.com";

/// A plaintext KB with `members` as viewers and `(id, title, body)` nodes.
async fn kb(store: &DocStore, kb_id: &str, members: &[&str], nodes: &[(&str, &str, &str)]) {
    // Every KB is the daemon's own, as a seeded KB is: a directory grant
    // reads only a KB this daemon owns (ADR-117 Amendment 2).
    let owner = match store.signer() {
        Some(daemon) => Arc::clone(daemon),
        None => Arc::new(Identity::generate("daemon")),
    };
    store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(kb_id, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    for m in members {
        coll.upsert_member(m, m, Role::Viewer);
    }
    for (id, title, _) in nodes {
        let _ = coll.add_node(id, title);
    }
    store
        .share_doc(&format!("kbc:{kb_id}"), &coll.encode_state(), BY)
        .await
        .unwrap();
    for (id, title, body) in nodes {
        let node = KbNodeDoc::new(id, title, body, &[]);
        let name = mae_sync::kb_node_doc_name(kb_id, id);
        store
            .share_doc(&name, &node.encode_state(), BY)
            .await
            .unwrap();
    }
}

/// kb-a's page `pa` links `pb` (kb-b only), `pa2` (kb-a), `ghost` (no KB),
/// `dup` (kb-b and kb-c), and `pb` again; `links`, so `targets`, are in id
/// order.
async fn estate() -> Arc<DocStore> {
    let store = fresh_doc_store().await;
    let body = "See [[id:pb][a page]], [[id:pa2]], [[id:ghost]], [[id:dup]] and [[id:pb]].\n";
    let a = [("pa", "Page A", body), ("pa2", "Page A two", "Body.\n")];
    kb(&store, "kb-a", &[ONLY_A, A_AND_C, ALL], &a).await;
    let b = [
        ("pb", "Restricted B title", "Restricted B body.\n"),
        ("dup", "Dup held by B", "B.\n"),
    ];
    kb(&store, "kb-b", &[ALL], &b).await;
    kb(
        &store,
        "kb-c",
        &[A_AND_C, ALL],
        &[("dup", "Dup held by C", "C.\n")],
    )
    .await;
    store
}

async fn get_as(store: &DocStore, who: &str, limits: KbQueryLimits) -> Value {
    let p = json!({"kb_id": "kb-a", "node_id": "pa"});
    kb_query::dispatch("kb/query.get", &p, store, Caller::keyed(Some(who)), limits)
        .await
        .unwrap()
}

fn hidden() -> Value {
    json!({"id": "pb", "readable": false})
}

/// A target no KB the caller can read holds is `{id, readable: false}` and
/// nothing else, whether another KB holds it (`pb`, `dup`) or none does
/// (`ghost`); and nothing of kb-b or kb-c is anywhere in the answer. Kills:
/// sending a restricted target's KB or title, a separate access check that
/// lets a non-member through, and telling a restricted target from a missing
/// one.
#[tokio::test]
async fn a_target_the_caller_cannot_read_is_its_id_alone() {
    let store = estate().await;
    let got = get_as(&store, ONLY_A, KbQueryLimits::default()).await;
    let page_a_two = json!({"id": "pa2", "kb_id": "kb-a", "readable": true, "title": "Page A two"});
    assert_eq!(
        got["targets"],
        json!([
            {"id": "dup", "readable": false},
            {"id": "ghost", "readable": false},
            page_a_two,
            hidden(),
        ]),
        "{got}"
    );
    assert_eq!(got["targets_truncated"], json!(false));
    let wire = serde_json::to_string(&got).unwrap();
    for secret in ["Restricted B", "Dup held", "kb-b", "kb-c"] {
        assert!(!wire.contains(secret), "{secret:?} left the daemon: {wire}");
    }
}

/// A member of every KB gets each target's KB and title, its own KB's
/// included; an id two readable KBs hold is ambiguous, naming both. Kills:
/// dropping the title, and picking one of two holders.
#[tokio::test]
async fn a_readable_target_names_its_kb_and_title() {
    let store = estate().await;
    let got = get_as(&store, ALL, KbQueryLimits::default()).await;
    assert_eq!(
        got["targets"],
        json!([
            {"id": "dup", "readable": true, "ambiguous": ["kb-b", "kb-c"]},
            {"id": "ghost", "readable": false},
            {"id": "pa2", "kb_id": "kb-a", "readable": true, "title": "Page A two"},
            {"id": "pb", "kb_id": "kb-b", "readable": true, "title": "Restricted B title"},
        ]),
        "{got}"
    );
}

/// Only KBs the caller can read count: `dup` is in kb-b and kb-c, and a
/// reader of kb-c alone gets kb-c's, with no word of kb-b. Kills: counting
/// an unreadable holder towards ambiguity.
#[tokio::test]
async fn an_unreadable_holder_neither_counts_nor_shows() {
    let store = estate().await;
    let got = get_as(&store, A_AND_C, KbQueryLimits::default()).await;
    let dup = json!({"id": "dup", "kb_id": "kb-c", "readable": true, "title": "Dup held by C"});
    assert_eq!(got["targets"][0], dup, "{got}");
    assert_eq!(got["targets"][3], hidden());
    assert!(!serde_json::to_string(&got).unwrap().contains("kb-b"));
}

/// Past the scan cap the rest are not resolved, and the answer says so; a
/// page with no link reads no other KB and has no targets. Kills: a silent
/// cut.
#[tokio::test]
async fn targets_past_the_cap_are_cut_and_flagged() {
    let store = estate().await;
    let two = KbQueryLimits {
        max_scan_nodes: 2,
        ..KbQueryLimits::default()
    };
    let got = get_as(&store, ALL, two).await;
    assert_eq!(got["targets"].as_array().unwrap().len(), 2, "{got}");
    assert_eq!(got["targets_truncated"], json!(true));

    let p = json!({"kb_id": "kb-a", "node_id": "pa2"});
    let caller = Caller::keyed(Some(ALL));
    let plain = kb_query::dispatch("kb/query.get", &p, &store, caller, KbQueryLimits::default());
    let plain = plain.await.unwrap();
    assert_eq!(plain["targets"], json!([]));
    assert_eq!(plain["targets_truncated"], json!(false));
    let list = json!({"kb_id": "kb-a"});
    let listed = kb_query::dispatch(
        "kb/query.list",
        &list,
        &store,
        caller,
        KbQueryLimits::default(),
    );
    assert!(listed.await.unwrap().get("targets").is_none(), "get only");
}

// ------------------------------------------------- directory readers (B2)

const KBS: [&str; 4] = [
    "docs-general",
    "docs-developers",
    "docs-platform",
    "docs-programme",
];

/// Four KBs, each read by its own group; `dev` is in general and developers,
/// `plat` in general, developers and platform, `prog` in programme only.
async fn directory_estate() -> super::directory_listener_tests::World {
    let store = fresh_doc_store().await;
    for kb_id in KBS {
        let node = format!("{kb_id}-page");
        let title = format!("Title of {kb_id}");
        let body = "Links [[id:docs-platform-page]] and [[id:docs-general-page]].\n";
        kb(&store, kb_id, &[], &[(&node, &title, body)]).await;
    }
    let groups: [(&str, &[&str]); 4] = [
        ("g-general", &["dev", "plat"]),
        ("g-developers", &["dev", "plat"]),
        ("g-platform", &["plat"]),
        ("g-programme", &["prog"]),
    ];
    let kbs: Vec<(&str, Vec<&str>)> = KBS
        .iter()
        .zip(["g-general", "g-developers", "g-platform", "g-programme"])
        .map(|(kb, g)| (*kb, vec![g]))
        .collect();
    let dir = grants_of(&store, &groups, &kbs);
    world_over(store, Arc::new(Identity::generate("owner")), dir)
}

/// Each subject reads exactly the KBs its groups map to, page by page and in
/// `my_kbs`: several KBs in one daemon, each with its own grants. Kills: a
/// grant reaching a KB its group is not mapped to.
#[tokio::test]
async fn each_kb_takes_its_own_directory_grants() {
    let w = directory_estate().await;
    let reads: [(&str, [bool; 4]); 3] = [
        ("dev", [true, true, false, false]),
        ("plat", [true, true, true, false]),
        ("prog", [false, false, false, true]),
    ];
    for (sub, expected) in reads {
        let vp = w.token(sub);
        for (kb_id, want) in KBS.iter().zip(expected) {
            let p = json!({"kb_id": kb_id, "node_id": format!("{kb_id}-page")});
            let got = call(&w.store, &vp, "kb/query.get", p).await;
            assert_eq!(got.get("result").is_some(), want, "{sub} {kb_id}: {got}");
        }
        let my = call(&w.store, &vp, "kb/query.my_kbs", json!({})).await;
        let mut listed: Vec<&str> = my["result"]["kbs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["kb_id"].as_str().unwrap())
            .collect();
        listed.sort_unstable();
        let mut want: Vec<&str> = KBS
            .iter()
            .zip(expected)
            .filter(|(_, r)| *r)
            .map(|(k, _)| *k)
            .collect();
        want.sort_unstable();
        assert_eq!(listed, want, "{sub}");
    }
}

/// A directory reader of docs-developers gets docs-general's target with its
/// title and docs-platform's as `{id, readable: false}`, with nothing of
/// docs-platform on the wire; a reader of docs-platform gets its title.
#[tokio::test]
async fn a_directory_reader_sees_only_the_targets_its_groups_read() {
    let w = directory_estate().await;
    let p = json!({"kb_id": "docs-developers", "node_id": "docs-developers-page"});
    let dev = call(&w.store, &w.token("dev"), "kb/query.get", p.clone()).await;
    let general = json!({
        "id": "docs-general-page", "kb_id": "docs-general",
        "readable": true, "title": "Title of docs-general",
    });
    assert_eq!(
        dev["result"]["targets"],
        json!([general, {"id": "docs-platform-page", "readable": false}]),
        "{dev}"
    );
    let wire = serde_json::to_string(&dev).unwrap();
    assert!(!wire.contains("Title of docs-platform"), "{wire}");
    assert!(!wire.contains("\"docs-platform\""), "{wire}");

    let plat = call(&w.store, &w.token("plat"), "kb/query.get", p).await;
    assert_eq!(
        plat["result"]["targets"][1]["title"],
        json!("Title of docs-platform"),
        "{plat}"
    );
}

/// kb-x's page `px` links `hb`, a headline id inside kb-y's node `py`, and
/// `py` itself; `ALL` reads both KBs, `ONLY_A` only kb-x.
async fn anchored() -> Arc<DocStore> {
    let store = fresh_doc_store().await;
    let px = [("px", "Page X", "See [[id:hb]] and [[id:py]].\n")];
    kb(&store, "kb-x", &[ONLY_A, ALL], &px).await;
    let body = "Intro.\n* Heading\n:PROPERTIES:\n:ID: hb\n:END:\nText.\n";
    kb(&store, "kb-y", &[ALL], &[("py", "Holder Y", body)]).await;
    store
}

async fn targets_of_px(store: &DocStore, who: &str) -> Value {
    let p = json!({"kb_id": "kb-x", "node_id": "px"});
    let caller = Caller::keyed(Some(who));
    let got = kb_query::dispatch("kb/query.get", &p, store, caller, KbQueryLimits::default());
    let got = got.await.unwrap();
    let wire = serde_json::to_string(&got).unwrap();
    if who == ONLY_A {
        assert!(
            !wire.contains("Holder Y") && !wire.contains("kb-y"),
            "{wire}"
        );
    }
    got["targets"].clone()
}

/// A link to a headline inside another KB's node is that node's, with its
/// title, for a reader of that KB; and as hidden as the node for anyone
/// else. Kills: resolving node ids only.
#[tokio::test]
async fn a_link_to_a_headline_is_its_nodes() {
    let store = anchored().await;
    let holder =
        |id: &str| json!({"id": id, "kb_id": "kb-y", "readable": true, "title": "Holder Y"});
    assert_eq!(
        targets_of_px(&store, ALL).await,
        json!([holder("hb"), holder("py")])
    );
    assert_eq!(
        targets_of_px(&store, ONLY_A).await,
        json!([{"id": "hb", "readable": false}, {"id": "py", "readable": false}])
    );
}

/// A withdrawn KB's nodes are unreadable targets, to its own members too:
/// `get` refuses them, so the targets say nothing of them. Kills: a holder
/// check that skips `get`'s gates.
#[tokio::test]
async fn a_withdrawn_kbs_nodes_are_unreadable_targets() {
    let store = anchored().await;
    store
        .set_kb_withdrawn("kb-y", true, "tester", "test")
        .await
        .unwrap();
    let got = targets_of_px(&store, ALL).await;
    assert_eq!(
        got,
        json!([{"id": "hb", "readable": false}, {"id": "py", "readable": false}])
    );
}

/// `docs/verification/fixtures/kb-targets/query_get_targets.json`: a
/// `kb/query.get` answer this daemon gave (written with `MAE_BLESS_FIXTURES`
/// set), with every kind of target: another KB's node, the page's own, a
/// headline inside the page's own KB and one inside another KB's node, an id two readable KBs hold, one only
/// an unreadable KB holds, and one no KB holds. Compared by its keys and its
/// `targets`, which carry no time.
#[tokio::test]
async fn the_targets_fixture_is_the_daemons_answer() {
    let store = fresh_doc_store().await;
    let reader = "oauth:reader@example.com";
    let body = "[[id:b1]] [[id:a2]] [[id:ha]] [[id:hb]] [[id:dup]] [[id:r1]] [[id:nowhere]]\n";
    let own_heading = "x\n* Section\n:PROPERTIES:\n:ID: ha\n:END:\nText.\n";
    let a = [("a1", "Page", body), ("a2", "Same KB page", own_heading)];
    kb(&store, "docs-a", &[reader], &a).await;
    let heading = "Intro.\n* Heading\n:PROPERTIES:\n:ID: hb\n:END:\nText.\n";
    let b = [("b1", "Other KB page", heading), ("dup", "Dup in B", "x\n")];
    kb(&store, "docs-b", &[reader], &b).await;
    kb(&store, "docs-c", &[reader], &[("dup", "Dup in C", "x\n")]).await;
    kb(&store, "docs-r", &[], &[("r1", "Restricted page", "x\n")]).await;
    let p = json!({"kb_id": "docs-a", "node_id": "a1"});
    let caller = Caller::keyed(Some(reader));
    let got = kb_query::dispatch("kb/query.get", &p, &store, caller, KbQueryLimits::default());
    let got = got.await.unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../docs/verification/fixtures/kb-targets/query_get_targets.json");
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
    }
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(keys(&fixture), keys(&got), "regenerate {}", path.display());
    assert_eq!(
        fixture["targets"],
        got["targets"],
        "regenerate {}",
        path.display()
    );
    let other =
        |id: &str| json!({"id": id, "kb_id": "docs-b", "readable": true, "title": "Other KB page"});
    let same =
        |id: &str| json!({"id": id, "kb_id": "docs-a", "readable": true, "title": "Same KB page"});
    assert_eq!(
        got["targets"],
        json!([
            same("a2"),
            other("b1"),
            {"id": "dup", "readable": true, "ambiguous": ["docs-b", "docs-c"]},
            same("ha"),
            other("hb"),
            {"id": "nowhere", "readable": false},
            {"id": "r1", "readable": false},
        ])
    );
    assert_eq!(got["targets_truncated"], json!(false));
    assert!(!serde_json::to_string(&got).unwrap().contains("docs-r"));
}
