//! A seeded KB's headline ids are anchors (ADR-121 D10): `kb/query.get` on one
//! serves the node whose text holds it, from the daemon's own claims. Nothing
//! here has a Cozo projection or a registry row, which is the point: seeding
//! writes neither, so the claims must come from the node documents.
//!
//! The attacker's cases: a claim a write left stale is a miss, never the
//! wrong node; two claimants name none; and an anchor tells a caller nothing
//! a missing id would not.

use mae_mcp::identity::Identity;
use mae_mcp::protocol::McpError;
use mae_sync::kb::KbNodeDoc;
use serde_json::{json, Value};

use super::apply_tests::{fixture_repo, seeded, target, KB};
use crate::doc_editors::Attribution;
use crate::doc_store::DocStore;
use crate::kb_query::{self, KbQueryLimits};
use crate::node_anchors;
use crate::seed::*;

pub(super) const A: &str = "0c000000-0000-4000-8000-000000000001";
const B: &str = "0c000000-0000-4000-8000-000000000002";
pub(super) const C: &str = "0c000000-0000-4000-8000-000000000003";

/// A seeded note: its own id, a title, and one headline per anchor.
pub(super) fn note(id: &str, title: &str, anchors: &[&str]) -> String {
    let mut text = format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {title}\nIntro.\n");
    for a in anchors {
        text.push_str(&format!(
            "* Part {a}\n:PROPERTIES:\n:ID: {a}\n:END:\nText.\n"
        ));
    }
    text
}

async fn ask(store: &DocStore, who: &Identity, kb: &str, id: &str) -> Result<Value, McpError> {
    let fp = who.fingerprint();
    kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": kb, "node_id": id}),
        store,
        crate::collab_handler::Caller::keyed(Some(&fp)),
        KbQueryLimits::default(),
    )
    .await
}

fn kind(e: &McpError) -> String {
    serde_json::to_value(e).unwrap()["data"]["kind"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

/// Replace a node's body the way any writer does, an older daemon included:
/// through the document, touching no anchor table.
async fn rewrite(store: &DocStore, kb: &str, node: &str, body: &str) {
    let name = mae_sync::kb_node_doc_name(kb, node);
    let mut doc = KbNodeDoc::from_bytes(&store.encode_state(&name).await.unwrap()).unwrap();
    let update = doc.set_body(body);
    store
        .apply_update(&name, &update, None, Attribution::Principal("editor-1"))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_seeded_kb_resolves_a_headline_id_through_kb_query_get() {
    let files = vec![
        ("notes/a.org", note(A, "Alpha", &["step:1", "step:2"])),
        ("notes/b.org", note(B, "Beta", &[])),
    ];
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    for step in ["step:1", "step:2"] {
        let g = ask(&store, &owner, KB, step).await.unwrap();
        assert_eq!(
            (g["node_id"].as_str(), g["anchor"].as_str()),
            (Some(A), Some(step))
        );
        assert_eq!(g["title"], "Alpha");
    }
    let g = ask(&store, &owner, KB, A).await.unwrap();
    assert!(g.get("anchor").is_none(), "a node is itself: {g}");
    let e = ask(&store, &owner, KB, "step:none").await.unwrap_err();
    assert_eq!(kind(&e), "node_not_in_kb");
}

/// The startup pass derives every node's claims once, then nothing until a
/// node is written; a write is re-derived at the next pass.
#[tokio::test]
async fn the_startup_pass_derives_each_node_once_and_then_only_what_was_written() {
    let files = vec![
        ("notes/a.org", note(A, "Alpha", &["step:1"])),
        ("notes/b.org", note(B, "Beta", &[])),
    ];
    let (store, _owner, _) = seeded(&fixture_repo(&files)).await;
    let (kbs, e2e, failed, r) = node_anchors::refresh_all(&store).await;
    assert_eq!((kbs, e2e, failed, r.nodes, r.derived), (1, 0, 0, 2, 2));
    let (_, _, _, r) = node_anchors::refresh_all(&store).await;
    assert_eq!(r.derived, 0, "nothing was written");
    rewrite(
        &store,
        KB,
        B,
        "Now with\n* Part\n:PROPERTIES:\n:ID: step:9\n:END:\n",
    )
    .await;
    let (_, _, _, r) = node_anchors::refresh_all(&store).await;
    assert_eq!(r.derived, 1);
    let claims = store.node_anchor_claims(KB, Some("step:9")).await.unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].1, B);
}

/// A lookup in a KB nothing was written to since its last full refresh reads
/// no document; a write anywhere makes the next lookup refresh.
#[tokio::test]
async fn a_lookup_refreshes_only_after_a_write() {
    let files = vec![("notes/a.org", note(A, "Alpha", &["step:1"]))];
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    assert!(!store.anchors_current(KB), "never refreshed");
    ask(&store, &owner, KB, "step:1").await.unwrap();
    assert!(store.anchors_current(KB));
    rewrite(&store, KB, A, &note(A, "Alpha", &["step:2"])).await;
    assert!(!store.anchors_current(KB), "a write makes it stale");
    assert_eq!(
        ask(&store, &owner, KB, "step:2").await.unwrap()["node_id"],
        A
    );
    assert!(store.anchors_current(KB));
}

/// Two refreshes of one node race: the one that read the older document
/// must not overwrite the newer one's claims and mark.
#[tokio::test]
async fn an_older_derivation_never_overwrites_a_newer_one() {
    let files = vec![("notes/a.org", note(A, "Alpha", &[]))];
    let (store, _owner, _) = seeded(&fixture_repo(&files)).await;
    let rule = node_anchors::RULE;
    store
        .node_anchors_replace(KB, A, &["new:1".to_string()], "sha-new", 9, rule)
        .await
        .unwrap();
    store
        .node_anchors_replace(KB, A, &["old:1".to_string()], "sha-old", 5, rule)
        .await
        .unwrap();
    let claims = store.node_anchor_claims(KB, None).await.unwrap();
    assert_eq!(
        claims,
        vec![("new:1".to_string(), A.to_string(), "sha-new".to_string())]
    );
    let marks = store.node_anchors_derived(KB).await.unwrap();
    assert_eq!(marks, vec![(A.to_string(), 9, rule)]);
}

/// Decision (a): an anchor two nodes hold names neither, and says so; a
/// rewrite that drops a headline drops its claim.
#[tokio::test]
async fn an_anchor_two_nodes_hold_is_refused_naming_both_and_a_dropped_one_is_gone() {
    let files = vec![
        ("notes/a.org", note(A, "Alpha", &["part:x"])),
        ("notes/b.org", note(B, "Beta", &["part:y"])),
    ];
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    assert_eq!(
        ask(&store, &owner, KB, "part:y").await.unwrap()["node_id"],
        B
    );
    rewrite(&store, KB, B, &note(B, "Beta", &["part:x"])).await;
    let e = ask(&store, &owner, KB, "part:x").await.unwrap_err();
    assert_eq!(kind(&e), "ambiguous_anchor");
    let v = serde_json::to_value(&e).unwrap();
    assert_eq!(v["data"]["nodes"], json!([A, B]));
    let e = ask(&store, &owner, KB, "part:y").await.unwrap_err();
    assert_eq!(
        kind(&e),
        "node_not_in_kb",
        "a dropped headline is no anchor"
    );
}

/// An older daemon writes a node and never touches the claims. When its
/// write moves the document's high-water (every write does), the claims are
/// re-derived. When a claim is stale but its mark looks current (forced here,
/// the case the mark cannot see), the body check makes it a miss: never the
/// node that no longer holds it.
#[tokio::test]
async fn a_claim_left_stale_by_another_writer_is_a_miss_never_the_wrong_node() {
    let files = vec![("notes/a.org", note(A, "Alpha", &["part:x"]))];
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    assert_eq!(
        ask(&store, &owner, KB, "part:x").await.unwrap()["node_id"],
        A
    );
    let old = store.node_anchor_claims(KB, Some("part:x")).await.unwrap();
    // The older daemon's write: the headline moves from part:x to part:z.
    rewrite(&store, KB, A, &note(A, "Alpha", &["part:z"])).await;
    assert_eq!(
        ask(&store, &owner, KB, "part:z").await.unwrap()["node_id"],
        A
    );
    assert_eq!(
        kind(&ask(&store, &owner, KB, "part:x").await.unwrap_err()),
        "node_not_in_kb"
    );
    // Now the claim it left, under a mark that reads as current.
    let wal = store
        .wal_high_water(&mae_sync::kb_node_doc_name(KB, A))
        .await
        .unwrap();
    store
        .node_anchors_replace(
            KB,
            A,
            &["part:x".to_string()],
            &old[0].2,
            wal,
            node_anchors::RULE,
        )
        .await
        .unwrap();
    let e = ask(&store, &owner, KB, "part:x").await.unwrap_err();
    assert_eq!(kind(&e), "node_not_in_kb", "a stale claim was believed");
}

/// Condition 3: an anchor tells a caller nothing a missing id would not. In
/// the caller's own KB, an id that is an anchor only in a KB it may not read
/// is answered exactly as a missing id; in that other KB, as any id is.
/// Neither answer carries the other KB's node or title.
#[tokio::test]
async fn an_anchor_reveals_nothing_outside_the_callers_kb() {
    const OTHER: &str = "other";
    let mine = vec![("notes/a.org", note(A, "Alpha", &["part:x"]))];
    let (store, owner, _) = seeded(&fixture_repo(&mine)).await;
    // Another KB on the same daemon, owned by someone else.
    let theirs = fixture_repo(&[("notes/c.org", note(C, "Secret Title", &["secret:1"]))]);
    let plan = theirs.plan("v1");
    let hash = plan.plan_hash().unwrap();
    let stranger = Identity::generate("stranger");
    let t = ApplyTarget {
        kb_id: OTHER,
        ..target(&stranger, &hash)
    };
    apply(&store, &plan, &t).await.unwrap();
    let shape = |e: &McpError| {
        let mut v = serde_json::to_value(e).unwrap();
        v.as_object_mut().unwrap().remove("message");
        v
    };
    for (kb, want) in [(KB, "node_not_in_kb"), (OTHER, "not_member")] {
        let anchor = ask(&store, &owner, kb, "secret:1").await.unwrap_err();
        let missing = ask(&store, &owner, kb, "nothing:here").await.unwrap_err();
        assert_eq!(kind(&anchor), want, "{kb}");
        assert_eq!(
            shape(&anchor),
            shape(&missing),
            "{kb}: told apart from a missing id"
        );
        let text = serde_json::to_string(&serde_json::to_value(&anchor).unwrap()).unwrap();
        assert!(
            !text.contains(C) && !text.contains("Secret Title"),
            "{kb}: {text}"
        );
    }
    // The owner of the other KB does resolve it.
    let fp = stranger.fingerprint();
    let g = kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": OTHER, "node_id": "secret:1"}),
        &store,
        crate::collab_handler::Caller::keyed(Some(&fp)),
        KbQueryLimits::default(),
    )
    .await
    .unwrap();
    assert_eq!(g["node_id"], C);
}

/// ADR-122's generated estate, seeded: one note per generated file, so every
/// entity's id is a headline id inside a note. Each resolves through
/// `kb/query.get` to the note that holds it, with nothing but the seed and
/// the claims (no projection, no registry row).
#[tokio::test]
async fn the_generated_estate_seeded_resolves_every_entity_id_to_its_note() {
    let (files, ids) = seeded_estate(estate_gen::Params::BASE);
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    assert!(ids.len() > 50, "the estate has entities: {}", ids.len());
    for (id, note_id) in &ids {
        let g = ask(&store, &owner, KB, id).await.unwrap();
        assert_eq!(
            (g["node_id"].as_str(), g["anchor"].as_str()),
            (Some(note_id.as_str()), Some(id.as_str()))
        );
    }
}

#[path = "../../../../shared/kb/tests/estate_gen/mod.rs"]
#[allow(dead_code)]
mod estate_gen;

/// The generated estate as seed files (each file given an id and a title),
/// and every headline id with the note that holds it.
/// Seed files as `(path, text)`.
type Files = Vec<(&'static str, String)>;
/// Entity ids with the note that holds each, as `(anchor, note)`.
type Held = Vec<(String, String)>;

fn seeded_estate(p: estate_gen::Params) -> (Files, Held) {
    let mut files = Vec::new();
    let mut ids = Vec::new();
    for (dir, named) in estate_gen::estate(p) {
        for (name, text) in named {
            let note_id = format!("f0:{dir}/{name}");
            for a in mae_kb::org_ingest::anchors_of_text(&text) {
                ids.push((a, note_id.clone()));
            }
            let path: &'static str = Box::leak(format!("{dir}/{name}").into_boxed_str());
            files.push((
                path,
                format!(":PROPERTIES:\n:ID: {note_id}\n:END:\n#+title: {name}\n{text}"),
            ));
        }
    }
    (files, ids)
}

/// Counts and times for the PR, at `ESTATE_NODES` (never gates): the seed,
/// the startup pass on a cold table, a second pass, one lookup, and the
/// table's rows.
#[tokio::test]
#[ignore]
async fn measure_the_estate_at_size() {
    let n: usize = std::env::var("ESTATE_NODES").unwrap().parse().unwrap();
    let (files, ids) = seeded_estate(estate_gen::Params::sized(n));
    let t = std::time::Instant::now();
    let (store, owner, _) = seeded(&fixture_repo(&files)).await;
    let seed_ms = t.elapsed().as_millis();
    let t = std::time::Instant::now();
    let (_, _, _, cold) = node_anchors::refresh_all(&store).await;
    let cold_ms = t.elapsed().as_millis();
    let t = std::time::Instant::now();
    let (_, _, _, warm) = node_anchors::refresh_all(&store).await;
    let warm_ms = t.elapsed().as_millis();
    let t = std::time::Instant::now();
    let g = ask(&store, &owner, KB, &ids[ids.len() / 2].0)
        .await
        .unwrap();
    let get_ms = t.elapsed().as_millis();
    assert!(g.get("anchor").is_some());
    // The same node asked by its own id: what a get of a note that size costs.
    let t = std::time::Instant::now();
    ask(&store, &owner, KB, g["node_id"].as_str().unwrap())
        .await
        .unwrap();
    let direct_ms = t.elapsed().as_millis();
    let claims = store.node_anchor_claims(KB, None).await.unwrap();
    let bytes: usize = claims
        .iter()
        .map(|(a, n, s)| KB.len() + a.len() + n.len() + s.len())
        .sum();
    println!(
        "MEASURE files={} entity_ids={} seed_ms={seed_ms} cold_pass_ms={cold_ms} derived={} \
         warm_pass_ms={warm_ms} warm_derived={} get_ms={get_ms} direct_get_ms={direct_ms} \
         holder_body_bytes={} claim_rows={} claim_text_bytes={bytes}",
        files.len(),
        ids.len(),
        cold.derived,
        warm.derived,
        g["body"].as_str().map_or(0, str::len),
        claims.len()
    );
}
