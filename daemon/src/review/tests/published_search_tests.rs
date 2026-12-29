//! ADR-113 D5 for `kb/query.search`: a reader searches the published view,
//! each node's in-force revision, and nothing in an answer shows a draft or
//! whether one exists. Each test names the guard it kills.

use std::collections::HashSet;

use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, NOW};
use super::fixture_shape_tests::{assert_shape, example_result, fixture, refusal};
use super::published_view_tests::{approved, into_force};
use super::*;
use crate::collab_handler::tests::{dispatch_as, test_broadcaster};
use crate::review::published_search::{search, Bounds};

/// What only working copies say.
const DRAFT: &str = "Draft words no reader finds";

/// `n1` in force as "Approved n1", then edited to `DRAFT` and that draft
/// frozen in a request; `n2` never approved, carrying `DRAFT`; `n3` approved
/// as "Approved n3" but not in force.
async fn estate() -> Env {
    let env = env().await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &["n1"]).await;
    into_force(&env, &rq).await;
    retitle(&env, "n1", DRAFT).await;
    retitle(&env, "n2", DRAFT).await;
    request(&env, &env.editor, &["n1"]).await.unwrap();
    approved(&env, &["n3"]).await;
    env
}

async fn find(env: &Env, who: &str, query: &str, view: Option<&str>) -> Result<Value, McpError> {
    let mut p = json!({"kb_id": KB, "query": query});
    if let Some(v) = view {
        p["view"] = json!(v);
    }
    call(env, who, "kb/query.search", p).await
}

fn hits(answer: &Value) -> Vec<String> {
    answer["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["id"].as_str().unwrap().to_string())
        .collect()
}

/// A reader finds the in-force text and never the draft, and its counts
/// cover the published view only; an editor asking for the published view
/// gets the same answer, and its working search is unchanged. Kills: serving
/// the working copy, matching an approved revision not yet in force, counting
/// drafts in `total`, and a reader's working view.
#[tokio::test]
async fn a_reader_searches_the_in_force_revisions_and_nothing_else() {
    let env = estate().await;
    let reader = find(&env, &env.viewer, "draft words", None).await.unwrap();
    assert!(hits(&reader).is_empty(), "{reader}");
    assert_eq!(
        (reader["total"].clone(), reader["scanned"].clone()),
        (json!(1), json!(1))
    );
    assert!(!reader.to_string().contains(DRAFT), "{reader}");

    let found = find(&env, &env.viewer, "APPROVED", Some("published"))
        .await
        .unwrap();
    assert_eq!(
        hits(&found),
        ["n1"],
        "n3 is approved, not in force: {found}"
    );
    let hit = &found["results"][0];
    assert_eq!(hit["title"], "Approved n1");
    assert_eq!(hit["revision"]["state"], "in_force");
    assert_eq!(found["view"], "published");
    let published = call(
        &env,
        &env.viewer,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    );
    assert_eq!(hit["version"], published.await.unwrap()["version"]);
    let body = find(&env, &env.viewer, "body of n1", None).await.unwrap();
    assert_eq!(hits(&body), ["n1"], "the frozen body is searched: {body}");

    let editor = find(&env, &env.editor, "APPROVED", Some("published"))
        .await
        .unwrap();
    assert_eq!(editor, found);
    let working = find(&env, &env.editor, "draft words", None).await.unwrap();
    assert_eq!(hits(&working), ["n1", "n2"], "{working}");
    assert!(working.get("view").is_none(), "{working}");

    let r = find(&env, &env.viewer, "approved", Some("working")).await;
    assert_eq!(err_kind(r), "published_view_only");
    let r = find(&env, &env.editor, "approved", Some("draft")).await;
    assert_eq!(err_kind(r), "invalid_params");
}

/// The collab path declares search a published read, so a reader's search
/// there is the same answer. Kills leaving it `Refused` on that surface.
#[tokio::test]
async fn a_readers_search_over_the_collab_path_is_the_published_one() {
    let env = estate().await;
    let params = json!({"kb_id": KB, "query": "approved"});
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "kb/query.search", "params": params});
    let b = test_broadcaster();
    let r = dispatch_as(
        &env.store,
        &b,
        None,
        Some(&env.viewer),
        msg,
        &mut HashSet::new(),
    )
    .await;
    let r = serde_json::to_value(&r).unwrap();
    let direct = find(&env, &env.viewer, "approved", None).await.unwrap();
    assert_eq!(r["result"], direct, "{r}");
}

/// With review off the published view is the working view: the same answer,
/// with no `view`. Kills answering in the published shape there.
#[tokio::test]
async fn with_review_off_the_published_view_is_the_working_one() {
    let env = env().await;
    let published = find(&env, &env.editor, "title", Some("published"))
        .await
        .unwrap();
    let working = find(&env, &env.editor, "title", None).await.unwrap();
    assert_eq!(published, working);
    assert_eq!(hits(&working), NODES);
}

async fn all_in_force() -> Env {
    let env = env().await;
    policy(&env, json!({})).await;
    let rq = approved(&env, &NODES).await;
    into_force(&env, &rq).await;
    env
}

async fn bounded(env: &Env, query: &str, limit: usize, max_scan_nodes: usize) -> Value {
    let b = Bounds {
        limit,
        offset: 0,
        max_scan_nodes,
    };
    search(&env.store, KB, query, b, (Some(&env.viewer), false))
        .await
        .unwrap()
        .unwrap()
}

/// Three nodes cross a chunk boundary (two under test) once each, in
/// node-id order; `limit` is one page of a ranking over every revision
/// examined, never the end of the scan, and the scan cap stops early and says
/// so. Kills: a chunk that re-reads or skips its boundary node, an off-by-one
/// on either bound, a limit that ends the scan, and `truncated` set by the
/// limit.
#[tokio::test]
async fn the_limit_and_the_scan_cap_bound_a_search() {
    let env = all_in_force().await;
    let all = bounded(&env, "approved", 10, 10).await;
    assert_eq!(hits(&all), NODES);
    assert_eq!(
        (all["scanned"].clone(), all["total"].clone()),
        (json!(3), json!(3))
    );
    assert_eq!(all["truncated"], false);

    let one = bounded(&env, "approved", 1, 10).await;
    assert_eq!(
        (hits(&one), one["truncated"].clone()),
        (vec!["n1".to_string()], json!(false))
    );
    assert_eq!(
        (&one["scanned"], &one["matched"], &one["next_offset"]),
        (&json!(3), &json!(3), &json!(1)),
        "the limit is a page, not the end of the scan: {one}"
    );
    let capped = bounded(&env, "approved", 10, 2).await;
    assert_eq!(hits(&capped), ["n1", "n2"]);
    assert_eq!(
        (capped["scanned"].clone(), capped["truncated"].clone()),
        (json!(2), json!(true))
    );
    let only_last = bounded(&env, "approved n3", 10, 10).await;
    assert_eq!(
        hits(&only_last),
        ["n3"],
        "the node after the boundary: {only_last}"
    );
}

/// A frozen source that no longer matches its record is counted, never
/// matched. Kills matching unverified bytes and dropping it from the count.
#[tokio::test]
async fn a_source_that_fails_verification_is_unavailable() {
    let env = all_in_force().await;
    let sql = "UPDATE kb_review_sources SET content = x'00' WHERE source_sha256 IN \
               (SELECT source_sha256 FROM kb_review_revisions WHERE node_id = 'n2')";
    env.store
        .review_write(move |c| {
            c.execute("DROP TRIGGER kb_review_sources_no_update")?;
            Ok(c.execute(sql)?)
        })
        .await
        .unwrap();
    let r = bounded(&env, "approved", 10, 10).await;
    assert_eq!(hits(&r), ["n1", "n3"]);
    assert_eq!(
        (r["unavailable"].clone(), r["scanned"].clone()),
        (json!(1), json!(3))
    );
}

/// The wire contract mae-web builds against: `query_search_published.json`'s
/// field names, JSON types and refusal kinds. Kills a drift between the two.
#[tokio::test]
async fn published_search_answers_in_its_fixtures_shape() {
    let f = fixture("query_search_published");
    let env = all_in_force().await;
    let r = find(&env, &env.viewer, "approved", None).await.unwrap();
    assert_shape("search", &example_result(&f, 0), &r);
    let truncated = bounded(&env, "approved", 10, 1).await;
    assert_shape("truncated", &example_result(&f, 2), &truncated);
    let caps = call(
        &env,
        &env.viewer,
        "kb/query.capabilities",
        json!({"kb_id": KB}),
    );
    let caps = caps.await.unwrap();
    assert_eq!(
        caps,
        json!({"kb_id": KB, "encryption": "none", "searchable": true, "floor_map": false,
            "read_only": false, "seed": null,
            "highlight_languages": crate::site_highlight::highlight_languages()})
    );
    assert_shape("capabilities", &example_result(&f, 3), &caps);
    // A seeded KB: the seed tracks the working copy, so its editor is told
    // what it was seeded from and its reader, who sees only published
    // revisions, is not.
    let record = crate::storage::SeedRecord {
        kb_id: KB.into(),
        plan_hash: "p".repeat(64),
        contract: "c".into(),
        repo: "/r".into(),
        rev: "v9".into(),
        commit: "9".repeat(40),
        tree: "t".repeat(40),
        excluded: Vec::new(),
        started_at: 1,
        applied_at: None,
    };
    env.store.seed_insert(&record, &[]).await.unwrap();
    env.store.seed_complete(KB, 2).await.unwrap();
    let caps_of = |who| call(&env, who, "kb/query.capabilities", json!({"kb_id": KB}));
    assert_eq!(caps_of(&env.viewer).await.unwrap()["seed"], json!(null));
    assert_eq!(caps_of(&env.editor).await.unwrap()["seed"]["rev"], "v9");
    let off = super::env().await;
    let working = find(&off, &off.editor, "title", Some("published"))
        .await
        .unwrap();
    assert_shape("review off", &example_result(&f, 1), &working);
    for (case, who, view) in [
        ("a reader asks for the working view", &env.viewer, "working"),
        (
            "a view other than working or published",
            &env.editor,
            "draft",
        ),
    ] {
        let e = find(&env, who, "approved", Some(view)).await.unwrap_err();
        assert_eq!(*e.data.unwrap(), refusal(&f, case), "{case}");
    }
}

/// A scan cap of 0 examines nothing and says so, as the working search does.
/// Kills a scan that never reads `total` and answers "nothing published".
#[tokio::test]
async fn a_scan_cap_of_zero_reads_as_truncated() {
    let env = all_in_force().await;
    let r = bounded(&env, "approved", 10, 0).await;
    assert!(hits(&r).is_empty(), "{r}");
    let counts = (
        r["scanned"].clone(),
        r["total"].clone(),
        r["truncated"].clone(),
    );
    assert_eq!(counts, (json!(0), json!(3), json!(true)), "{r}");
}

/// A superseded revision and a derogated one are out of the view: the old
/// text never matches and neither is counted. Kills counting or scanning a
/// revision that is no longer in force.
#[tokio::test]
async fn superseded_and_derogated_revisions_are_not_published() {
    let env = all_in_force().await;
    retitle(&env, "n1", "Revised n1").await;
    let r = request(&env, &env.editor, &["n1"]).await.unwrap();
    for rev in r["revisions"].as_array().unwrap() {
        let p = json!({"kb_id": KB, "revision_id": rev["revision_id"]});
        as_(&env, &approver(&env), "kb/review.approve", p)
            .await
            .unwrap();
    }
    into_force(&env, r["request_id"].as_str().unwrap()).await;
    let d = json!({"kb_id": KB, "node_id": "n3", "effective_at": NOW, "reason": "Retired."});
    as_(&env, &approver(&env), "kb/review.derogate", d)
        .await
        .unwrap();

    let old = bounded(&env, "approved", 10, 10).await;
    assert_eq!(hits(&old), ["n2"], "{old}");
    assert_eq!(
        (old["total"].clone(), old["scanned"].clone()),
        (json!(2), json!(2))
    );
    let new = bounded(&env, "revised", 10, 10).await;
    assert_eq!(hits(&new), ["n1"], "{new}");
}

/// A stranger asking for the published view is refused as a non-member, the
/// same refusal as without `view`, never told the KB has review on.
#[tokio::test]
async fn a_stranger_asking_for_the_published_view_is_refused_as_a_non_member() {
    let env = estate().await;
    let with = err_kind(find(&env, &env.stranger, "approved", Some("published")).await);
    let without = err_kind(find(&env, &env.stranger, "approved", None).await);
    assert_eq!(with, without);
    assert_ne!(with, "published_view_only");
}

/// A member on the draft-read list searches the published view and the
/// working copies of unserved nodes (Amendment 9): the never-approved `n2` by
/// its draft, the published `n1` by its revision in force only. Kills
/// dropping the unserved nodes, and searching a served node's working copy.
#[tokio::test]
async fn a_draft_reader_searches_the_unserved_working_copies() {
    // That estate binds the viewer as a person, whom alone the list may name.
    let env = super::draft_reader_tests::estate().await;
    let named = find(&env, &env.viewer, "draft text", None).await.unwrap();
    assert!(
        hits(&named).is_empty(),
        "a reader before it is named: {named}"
    );
    let list = json!({"kb_id": KB, "draft_readers": [{"member": env.viewer}]});
    call(&env, &env.owner, "kb/review.set_policy", list)
        .await
        .unwrap();
    let r = find(&env, &env.viewer, "draft text", None).await.unwrap();
    assert_eq!(hits(&r), ["n2"], "{r}");
    assert_eq!(r["view"], "drafts", "{r}");
    assert_eq!(r["results"][0]["served"], "working");
}
