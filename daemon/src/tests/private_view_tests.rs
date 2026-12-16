//! A private note is withheld from every reader the daemon serves
//! (`crate::private_view`): every `kb/query` method and the live site answer
//! for it as for a node that does not exist, while the public notes beside
//! it, and a public note's link to it, are still served.

use std::collections::HashMap;
use std::sync::Arc;

use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query;
use mae_daemon::site::{self, SitePage};
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use super::kb_query_tests::{fresh_doc_store, generous_limits};
use super::site_tests::{BY, LIMITS, READER};

const KB: &str = "kb-private";
const PUBLIC_ID: &str = "zq-public-node";
const TAGGED_ID: &str = "zq-tagged-node";
const MARKED_ID: &str = "zq-marked-node";
const LATER_ID: &str = "zq-later-node";
const PUBLIC: &str = "zqxcanarypublictoken";
const SECRET: &str = "zqxcanaryprivatetoken";

/// The KB: one public node linking to the others; one private by its tag,
/// one by its `mae_visibility` mark, and one public until `make_later_private`.
async fn kb() -> Arc<DocStore> {
    let store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(KB, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(READER, "reader", Role::Viewer);
    let public_body = format!(
        "{PUBLIC} links to [[id:{TAGGED_ID}][one]], [[id:{MARKED_ID}][two]] and [[id:{LATER_ID}][three]].\n"
    );
    let nodes: [(&str, String, String, Vec<String>); 4] = [
        (PUBLIC_ID, "Public note".into(), public_body, vec![]),
        (
            TAGGED_ID,
            format!("{SECRET} tagged"),
            format!("{SECRET} body one\n"),
            vec!["private".into()],
        ),
        (
            MARKED_ID,
            format!("{SECRET} marked"),
            format!("{SECRET} body two\n"),
            vec![],
        ),
        (
            LATER_ID,
            format!("{SECRET} later"),
            format!("{SECRET} body three\n"),
            vec![],
        ),
    ];
    for (id, title, _, _) in &nodes {
        let _ = coll.add_node(id, title);
    }
    store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), BY)
        .await
        .unwrap();
    for (id, title, body, tags) in &nodes {
        let mut node = KbNodeDoc::new(id, title, body, tags);
        if *id == MARKED_ID {
            let _ = node.set_properties(&HashMap::from([(
                "MAE_VISIBILITY".to_string(),
                "private".to_string(),
            )]));
        }
        if *id == PUBLIC_ID {
            for t in [TAGGED_ID, MARKED_ID, LATER_ID] {
                let _ = node.add_link(t);
            }
        }
        store
            .share_doc(
                &mae_sync::kb_node_doc_name(KB, id),
                &node.encode_state(),
                BY,
            )
            .await
            .unwrap();
    }
    store
}

/// Tag `LATER_ID` private through the store's write path.
async fn make_later_private(store: &DocStore) {
    let name = mae_sync::kb_node_doc_name(KB, LATER_ID);
    let (state, _) = store.encode_state_and_sv(&name).await.unwrap();
    let mut node = KbNodeDoc::from_bytes(&state).unwrap();
    let edit = node.add_tag("private");
    store.apply_update(&name, &edit, None, BY).await.unwrap();
}

async fn ask(store: &DocStore, method: &str, params: Value) -> String {
    let got = kb_query::dispatch(
        method,
        &params,
        store,
        mae_daemon::collab_handler::Caller::keyed(Some(READER)),
        generous_limits(),
    )
    .await;
    match got {
        Ok(v) => v.to_string(),
        Err(e) => format!("ERR {e:?}"),
    }
}

/// Every reading method, as the reader asks it, with the answers joined.
async fn every_answer(store: &DocStore) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let by_id = |id: &str| json!({"kb_id": KB, "node_id": id});
    let calls: Vec<(&str, Value)> = vec![
        ("kb/query.search", json!({"kb_id": KB, "query": SECRET})),
        ("kb/query.search", json!({"kb_id": KB, "query": "body"})),
        ("kb/query.list", json!({"kb_id": KB})),
        ("kb/query.titles", json!({"kb_id": KB})),
        ("kb/query.graph", json!({"kb_id": KB})),
        ("kb/query.health", json!({"kb_id": KB})),
        ("kb/query.agenda", json!({"kb_id": KB, "filter": "orphan"})),
        ("kb/query.floor_model", json!({"kb_id": KB})),
        ("kb/query.get", by_id(PUBLIC_ID)),
        ("kb/query.links", by_id(PUBLIC_ID)),
        ("kb/query.neighborhood", by_id(PUBLIC_ID)),
    ];
    for (m, p) in calls {
        out.push((format!("{m} {p}"), ask(store, m, p).await));
    }
    for id in [TAGGED_ID, MARKED_ID, LATER_ID] {
        for m in [
            "kb/query.get",
            "kb/query.resolve",
            "kb/query.links",
            "kb/query.neighborhood",
        ] {
            out.push((format!("{m} {id}"), ask(store, m, by_id(id)).await));
        }
    }
    out
}

/// The answer for `id` with the id itself taken out, to compare with the
/// answer for an id no node has.
fn without(answer: &str, id: &str) -> String {
    answer.replace(id, "<id>")
}

#[tokio::test]
async fn a_private_note_answers_every_query_as_a_missing_one() {
    let store = kb().await;
    // Before LATER_ID turns private, it is served: the check is not vacuous.
    let before = ask(
        &store,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": LATER_ID}),
    )
    .await;
    assert!(before.contains(SECRET), "a public note is served: {before}");
    make_later_private(&store).await;

    for (call, answer) in every_answer(&store).await {
        assert!(
            !answer.contains(SECRET),
            "{call} carried a private note: {answer}"
        );
    }
    for (method, field) in [
        ("kb/query.list", "ids"),
        ("kb/query.titles", "ids"),
        ("kb/query.graph", "nodes"),
    ] {
        let a = ask(&store, method, json!({"kb_id": KB})).await;
        assert!(a.contains(PUBLIC_ID), "{method} lists the public note: {a}");
        for id in [TAGGED_ID, MARKED_ID, LATER_ID] {
            // A listing names a node as a node only when it is listed; the
            // public note's own text may still name the id it links to.
            let listed = format!("\"{id}\":");
            let as_node = format!("\"id\":\"{id}\"");
            let as_entry = format!("\"node_id\":\"{id}\"");
            assert!(
                !a.contains(&as_node) && !a.contains(&as_entry) && !a.contains(&listed),
                "{method} ({field}) lists a private note: {a}"
            );
        }
    }
    let missing = "zq-no-such-node";
    for m in [
        "kb/query.get",
        "kb/query.resolve",
        "kb/query.links",
        "kb/query.neighborhood",
    ] {
        let none = ask(&store, m, json!({"kb_id": KB, "node_id": missing})).await;
        for id in [TAGGED_ID, MARKED_ID, LATER_ID] {
            let hidden = ask(&store, m, json!({"kb_id": KB, "node_id": id})).await;
            assert_eq!(
                without(&hidden, id),
                without(&none, missing),
                "{m}: a private note must answer as a missing one"
            );
        }
    }
    let got = ask(
        &store,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": PUBLIC_ID}),
    )
    .await;
    assert!(
        got.contains(PUBLIC),
        "the public note is still served: {got}"
    );
}

#[tokio::test]
async fn the_live_site_serves_no_page_for_a_private_note() {
    let store = kb().await;
    make_later_private(&store).await;
    let SitePage::Found { html, .. } =
        site::page(&store, KB, PUBLIC_ID, Some(READER), LIMITS).await
    else {
        panic!("the public page is served");
    };
    assert!(html.contains(PUBLIC), "{html}");
    assert!(!html.contains(SECRET), "{html}");
    for id in [TAGGED_ID, MARKED_ID, LATER_ID] {
        assert!(
            !html.contains(&format!("href=\"/kb/{KB}/{id}\"")),
            "a link to a private note resolves as broken: {html}"
        );
        assert!(
            matches!(
                site::page(&store, KB, id, Some(READER), LIMITS).await,
                SitePage::NotFound
            ),
            "{id}"
        );
    }
}

/// The limit, stated as a test: the guard withholds a private note, not its
/// words wherever they are copied. A public note whose own text quotes a
/// private note's title is served as written, title included; the private
/// note itself still answers as a missing one. Keeping a title out of public
/// text is the editor's job (its link picker offers a private note only from
/// a private note), not the daemon's. If this test fails because the quote
/// is no longer served, the daemon has started filtering content: update the
/// limit this states, and the cross-KB data list.
#[tokio::test]
async fn a_public_note_quoting_a_private_title_is_served_as_written() {
    const QUOTING_ID: &str = "zq-quoting-node";
    let store = kb().await;
    let quoted = format!("{SECRET} tagged");
    let coll_name = format!("kbc:{KB}");
    let (state, _) = store.encode_state_and_sv(&coll_name).await.unwrap();
    let mut coll = KbCollectionDoc::from_bytes(&state).unwrap();
    let edit = coll.add_node(QUOTING_ID, "Quoting note");
    store
        .apply_update(&coll_name, &edit, None, BY)
        .await
        .unwrap();
    let node = KbNodeDoc::new(
        QUOTING_ID,
        "Quoting note",
        &format!("{PUBLIC} copies a title by hand: {quoted}\n"),
        &[],
    );
    store
        .share_doc(
            &mae_sync::kb_node_doc_name(KB, QUOTING_ID),
            &node.encode_state(),
            BY,
        )
        .await
        .unwrap();

    let by_id = |id: &str| json!({"kb_id": KB, "node_id": id});
    let got = ask(&store, "kb/query.get", by_id(QUOTING_ID)).await;
    assert!(
        got.contains(&quoted),
        "the quote is served as written: {got}"
    );
    let missing = ask(&store, "kb/query.get", by_id("zq-no-such-node")).await;
    assert_eq!(
        without(
            &ask(&store, "kb/query.get", by_id(TAGGED_ID)).await,
            TAGGED_ID
        ),
        without(&missing, "zq-no-such-node"),
        "the private note itself is still withheld"
    );
}
