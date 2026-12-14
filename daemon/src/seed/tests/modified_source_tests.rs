//! `modified_at_source` on `kb/query.get`: a reader shows a seeded node's
//! `modified_at` as the page's date only when it is `git`, so a receipt time
//! must never be reported as one, and an update must never re-date a page it
//! did not change. Every repository is synthetic and built here.

use std::sync::Arc;

use mae_mcp::identity::Identity;
use serde_json::{json, Value};

use super::apply_tests::{fixture_files, fixture_repo, get, memory_store, query, target, KB};
use super::git_tests::Repo;
use super::plan_opts;
use super::update_tests::{release, ALPHA, B};
use crate::doc_store::DocStore;
use crate::seed::plan::plan_received_at;
use crate::seed::*;

/// Receipt times far from every commit time, and from each other: a receipt
/// time that leaks into a git-dated node shows as a different `modified_at`.
const RECEIVED: [i64; 3] = [1_700_000_000, 1_800_000_000, 1_900_000_000];

fn plan_at(r: &Repo, rev: &str, received_at: i64) -> SeedPlan {
    plan_received_at(&plan_opts(r.path(), rev), received_at).unwrap()
}

/// `v1` of `r` seeded from a plan made at `received_at`.
async fn seeded_at(r: &Repo, received_at: i64) -> (Arc<DocStore>, Arc<Identity>) {
    let store = memory_store();
    let plan = plan_at(r, "v1", received_at);
    let hash = plan.plan_hash().expect("the fixture plans cleanly");
    let owner = Arc::new(Identity::generate("daemon"));
    apply(&store, &plan, &target(&owner, &hash)).await.unwrap();
    store.set_signer(Arc::clone(&owner));
    (store, owner)
}

async fn update_at(store: &DocStore, owner: &Identity, r: &Repo, rev: &str, received_at: i64) {
    let plan = plan_at(r, rev, received_at);
    let hash = plan.plan_hash().expect("the revision plans cleanly");
    let out = update(store, &plan, &target(owner, &hash), None).await;
    assert!(matches!(out, Ok(UpdateOutcome::Updated { .. })), "{out:?}");
}

/// The date fields a reader decides on.
fn dated(g: &Value) -> (Value, Value, Value) {
    (
        g["modified_at"].clone(),
        g["modified_at_basis"].clone(),
        g["modified_at_source"].clone(),
    )
}

fn git_dated(at: &str) -> (Value, Value, Value) {
    (json!(at), json!("seed"), json!("git"))
}

/// Two `seed --update` runs made at different receipt times, with page B
/// unchanged in both: B keeps the date of the commit that last changed it,
/// sourced `git`, while the page that did change takes each new commit's
/// date. Kills: stamping a git-dated page with the receipt time, an update
/// re-dating a page it did not change, and `modified_at_source` missing or
/// fixed at one value.
#[tokio::test]
async fn an_unchanged_page_keeps_its_git_date_across_updates() {
    let r = fixture_repo(&fixture_files());
    let (store, owner) = seeded_at(&r, RECEIVED[0]).await;
    let first = "2020-09-13T12:26:40Z"; // apply_tests::T, the fixture's commit
    assert_eq!(dated(&get(&store, &owner, B).await), git_dated(first));

    let alpha = fixture_files()[0].1.clone();
    for (n, (received_at, alpha_at)) in RECEIVED[1..]
        .iter()
        // `release` commits v{n + 1} at T + 100 n.
        .zip(["2020-09-13T12:28:20Z", "2020-09-13T12:30:00Z"])
        .enumerate()
    {
        let n = n as i64 + 1;
        let rev = release(&r, n, |r| {
            r.write(
                "notes/alpha.org",
                &alpha.replace("Text.\n", &"Text, again.\n".repeat(n as usize)),
            );
        });
        update_at(&store, &owner, &r, &rev, *received_at).await;
        let b = get(&store, &owner, B).await;
        assert_eq!(dated(&b), git_dated(first), "{rev}: {b}");
        let a = get(&store, &owner, ALPHA).await;
        assert_eq!(dated(&a), git_dated(alpha_at), "{rev}: {a}");
    }
}

/// A node whose seed time is the receipt time (git gave none) says
/// `received`, so a reader shows no date for it; a git-dated node in the same
/// KB says `git`. Kills: reporting every seed time as `git`, which would
/// show an import time as the page's date.
#[tokio::test]
async fn a_receipt_time_is_never_reported_as_a_git_date() {
    let r = fixture_repo(&fixture_files());
    let mut plan = plan_at(&r, "v1", RECEIVED[0]);
    let b = plan.nodes.iter_mut().find(|n| n.file.id == B).unwrap();
    // What `stamp` writes when the history has no time for the page.
    (b.modified_at, b.modified_source) = (RECEIVED[0], TimeSource::Received);
    let hash = plan.plan_hash().unwrap();
    let store = memory_store();
    let owner = Identity::generate("daemon");
    apply(&store, &plan, &target(&owner, &hash)).await.unwrap();

    let got = get(&store, &owner, B).await;
    assert_eq!(
        dated(&got),
        (
            json!("2023-11-14T22:13:20Z"),
            json!("seed"),
            json!("received")
        ),
        "{got}"
    );
    let alpha = get(&store, &owner, ALPHA).await;
    assert_eq!(dated(&alpha), git_dated("2020-09-13T12:26:40Z"));
    let list = query(&store, &owner, "kb/query.list", json!({"kb_id": KB})).await;
    let listed = list["nodes"].as_array().unwrap();
    let b_listed = listed.iter().find(|n| n["id"] == B).expect("B is listed");
    assert_eq!(dated(b_listed), dated(&got), "list and get agree");
}

/// An edit after the seed makes the basis `edit`, and the field is absent:
/// it describes a seed time only. Kills: reporting `git` for an edit time.
#[tokio::test]
async fn the_source_is_absent_once_an_edit_dates_the_node() {
    let r = fixture_repo(&fixture_files());
    let (store, owner) = seeded_at(&r, RECEIVED[0]).await;
    super::update_tests::edit_body(&store, B, "Edited.\n", "editor-1").await;
    let g = get(&store, &owner, B).await;
    assert_eq!(g["modified_at_basis"], json!("edit"), "{g}");
    assert!(g.get("modified_at_source").is_none(), "{g}");
}
