//! A node's title comes from its own document, never from the collection
//! manifest. The manifest's title is written once, when a node is added, and no
//! update path refreshes it, so after a rename the two disagree; each
//! `kb/query.*` method must give the document's title.

use std::sync::Arc;

use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query;

use super::kb_query_tests::{fresh_doc_store, generous_limits, LIST_VIEWER};

/// Every test write is attributed; the editor-record tests use their own.
const TEST_BY: mae_daemon::doc_editors::Attribution<'static> =
    mae_daemon::doc_editors::Attribution::Principal("test-editor");

const KB: &str = "titles-kb";

/// `n1` is listed in the manifest as "Manifiesto" but its document says
/// "Nodo", as after a rename; `n2` is listed and has no document.
async fn seed_renamed(doc_store: &DocStore) {
    let owner = Arc::new(Identity::generate("owner"));
    doc_store.set_signer(Arc::clone(&owner));
    let mut coll = KbCollectionDoc::new_owned(KB, &owner.fingerprint(), "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    coll.upsert_member(LIST_VIEWER, "member", Role::Viewer);
    let _ = coll.add_node("n1", "Manifiesto");
    let _ = coll.add_node("n2", "Fantasma");
    doc_store
        .share_doc(&format!("kbc:{KB}"), &coll.encode_state(), TEST_BY)
        .await
        .unwrap();
    let node = KbNodeDoc::new("n1", "Nodo", "body", &[]);
    doc_store
        .share_doc(
            &mae_sync::kb_node_doc_name(KB, "n1"),
            &node.encode_state(),
            TEST_BY,
        )
        .await
        .unwrap();
}

async fn call(doc_store: &DocStore, method: &str, params: Value) -> Value {
    kb_query::dispatch(
        method,
        &params,
        doc_store,
        crate::collab_handler::Caller::keyed(Some(LIST_VIEWER)),
        generous_limits(),
    )
    .await
    .unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

#[tokio::test]
async fn titles_and_list_give_the_documents_title_not_the_manifests() {
    let doc_store = fresh_doc_store().await;
    seed_renamed(&doc_store).await;

    let titles = call(&doc_store, "kb/query.titles", json!({"kb_id": KB})).await;
    let pairs = titles["pairs"].as_array().unwrap();
    assert!(pairs.contains(&json!(["n1", "Nodo"])), "{titles}");

    let list = call(&doc_store, "kb/query.list", json!({"kb_id": KB})).await;
    let n1 = &list["nodes"].as_array().unwrap()[0];
    assert_eq!(n1["title"], "Nodo");

    let get = call(
        &doc_store,
        "kb/query.get",
        json!({"kb_id": KB, "node_id": "n1"}),
    )
    .await;
    assert_eq!(get["title"], "Nodo");

    for text in [&titles, &list, &get] {
        assert!(
            !text.to_string().contains("Manifiesto"),
            "stale title served: {text}"
        );
    }
}

/// A listed node with no readable document: `titles` gives it an empty title
/// and names it in `unavailable`; `list` reports exactly `{id, unavailable}`.
/// Neither falls back to the manifest's title.
#[tokio::test]
async fn an_unreadable_node_never_gets_the_manifests_title() {
    let doc_store = fresh_doc_store().await;
    seed_renamed(&doc_store).await;

    let titles = call(&doc_store, "kb/query.titles", json!({"kb_id": KB})).await;
    assert!(
        titles["pairs"]
            .as_array()
            .unwrap()
            .contains(&json!(["n2", ""])),
        "{titles}"
    );
    assert_eq!(titles["unavailable"], json!(["n2"]));

    let list = call(&doc_store, "kb/query.list", json!({"kb_id": KB})).await;
    let n2 = list["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "n2")
        .expect("n2 left out");
    assert_eq!(*n2, json!({"id": "n2", "unavailable": true}));
    assert!(!list.to_string().contains("Fantasma"), "{list}");
}

/// Unlist `ids` from KB `kb`'s collection as a raw sync would: the bin hook
/// in the apply path writes their rows (ADR-125 D1).
async fn bin(doc_store: &DocStore, kb: &str, ids: &[&str]) {
    let kbc = format!("kbc:{kb}");
    let state = doc_store.encode_state(&kbc).await.unwrap();
    let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
    for id in ids {
        let _ = c.remove_node(id);
    }
    doc_store
        .apply_update(&kbc, &c.encode_state(), None, TEST_BY)
        .await
        .unwrap();
    let wanted: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    let rows = doc_store.bin_rows(kb, &wanted).await.unwrap();
    assert_eq!(rows.len(), ids.len(), "every id binned");
}

/// Add a listed node `id` with a document titled `title`.
async fn add(doc_store: &DocStore, kb: &str, id: &str, title: &str) {
    let kbc = format!("kbc:{kb}");
    let state = doc_store.encode_state(&kbc).await.unwrap();
    let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
    let _ = c.add_node(id, title);
    doc_store
        .apply_update(&kbc, &c.encode_state(), None, TEST_BY)
        .await
        .unwrap();
    let node = KbNodeDoc::new(id, title, "body", &[]);
    doc_store
        .share_doc(
            &mae_sync::kb_node_doc_name(kb, id),
            &node.encode_state(),
            TEST_BY,
        )
        .await
        .unwrap();
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| p[0].as_str().unwrap().to_string())
        .collect()
}

/// ADR-125 D6: a binned node is in `deleted`, never in `pairs`, with the
/// title its DOCUMENT held at deletion: `n1` was renamed after it was added,
/// so its listing still says "Manifiesto", which no answer may give.
#[tokio::test]
async fn a_binned_node_is_deleted_with_the_title_its_document_held() {
    let doc_store = fresh_doc_store().await;
    seed_renamed(&doc_store).await;
    add(&doc_store, KB, "n3", "Tercero").await;
    bin(&doc_store, KB, &["n1"]).await;

    let titles = call(&doc_store, "kb/query.titles", json!({"kb_id": KB})).await;
    assert_eq!(titles["deleted"], json!([["n1", "Nodo"]]), "{titles}");
    assert_eq!(ids(&titles["pairs"]), ["n2", "n3"], "{titles}");
    assert_eq!(titles["truncated"], false);
    assert!(!titles.to_string().contains("Manifiesto"), "{titles}");
    let rows = doc_store.bin_rows(KB, &["n1".into()]).await.unwrap();
    assert_eq!(rows[0].title, "Nodo", "the bin row itself");

    // The prefix filters both lists alike.
    let one = call(
        &doc_store,
        "kb/query.titles",
        json!({"kb_id": KB, "prefix": "n1"}),
    )
    .await;
    assert_eq!(
        (one["pairs"].clone(), one["deleted"].clone()),
        (json!([]), json!([["n1", "Nodo"]]))
    );
    let three = call(
        &doc_store,
        "kb/query.titles",
        json!({"kb_id": KB, "prefix": "n3"}),
    )
    .await;
    assert_eq!(
        (ids(&three["pairs"]), three["deleted"].clone()),
        (vec!["n3".to_string()], json!([]))
    );

    // Restored (the deleter, inside its undo window), it is live again and
    // leaves `deleted`.
    let kbc = format!("kbc:{KB}");
    let state = doc_store.encode_state(&kbc).await.unwrap();
    let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
    let _ = c.add_node("n1", "Nodo");
    doc_store
        .apply_update(&kbc, &c.encode_state(), None, TEST_BY)
        .await
        .unwrap();
    let after = call(&doc_store, "kb/query.titles", json!({"kb_id": KB})).await;
    assert_eq!(ids(&after["pairs"]), ["n1", "n2", "n3"], "{after}");
    assert_eq!(after["deleted"], json!([]), "{after}");
}

/// A node with no readable document keeps its listing title in the bin:
/// the fallback, never the first choice.
#[tokio::test]
async fn a_binned_node_without_a_document_keeps_its_listing_title() {
    let doc_store = fresh_doc_store().await;
    seed_renamed(&doc_store).await;
    bin(&doc_store, KB, &["n2"]).await;
    let titles = call(&doc_store, "kb/query.titles", json!({"kb_id": KB})).await;
    assert_eq!(titles["deleted"], json!([["n2", "Fantasma"]]), "{titles}");
}

/// The bin is read up to `max_scan_nodes` rows; one more says `truncated`.
/// At the cap exactly, it is complete.
#[tokio::test]
async fn the_deleted_list_is_capped_and_says_so() {
    let doc_store = fresh_doc_store().await;
    seed_renamed(&doc_store).await;
    for id in ["b1", "b2", "b3"] {
        add(&doc_store, KB, id, &format!("T-{id}")).await;
    }
    bin(&doc_store, KB, &["b1", "b2", "b3"]).await;
    // Listed: n1, n2. Binned: b1, b2, b3.
    for (cap, n, truncated) in [(3, 3, false), (2, 2, true), (4, 3, false), (1, 1, true)] {
        let mut limits = generous_limits();
        limits.max_scan_nodes = cap;
        let titles = kb_query::dispatch(
            "kb/query.titles",
            &json!({"kb_id": KB}),
            &doc_store,
            crate::collab_handler::Caller::keyed(Some(LIST_VIEWER)),
            limits,
        )
        .await
        .unwrap();
        let d = titles["deleted"].as_array().unwrap();
        assert_eq!(d.len(), n, "cap {cap}: {titles}");
        // `pairs` alone is truncated only below 2.
        assert_eq!(
            titles["truncated"],
            truncated || cap < 2,
            "cap {cap}: {titles}"
        );
    }
}

/// An E2E KB's bin holds no title, and the answer gives none, even for a
/// node whose listing carried one (a legacy listing, written before titles
/// were blanked) and whose sealed document holds a real title.
#[tokio::test]
async fn an_e2e_kb_lists_its_binned_nodes_without_titles() {
    let doc_store = fresh_doc_store().await;
    let owner = Arc::new(Identity::generate("owner"));
    let member = Identity::generate("member");
    let e2e = "titles-e2e";
    super::kb_query_tests::seed_e2e_kb(
        &doc_store,
        &owner,
        e2e,
        LIST_VIEWER,
        &member,
        "s1",
        "Secreto",
        "cuerpo",
    )
    .await;
    let kbc = format!("kbc:{e2e}");
    let state = doc_store.encode_state(&kbc).await.unwrap();
    let mut c = KbCollectionDoc::from_bytes(&state).unwrap();
    let _ = c.add_node("s2", "Fuga");
    doc_store
        .apply_update(&kbc, &c.encode_state(), None, TEST_BY)
        .await
        .unwrap();
    bin(&doc_store, e2e, &["s1", "s2"]).await;

    let titles = call(&doc_store, "kb/query.titles", json!({"kb_id": e2e})).await;
    assert_eq!(titles["encryption"], "e2e");
    let mut d = titles["deleted"].as_array().unwrap().clone();
    d.sort_by_key(|p| p[0].as_str().unwrap().to_string());
    assert_eq!(d, [json!(["s1", ""]), json!(["s2", ""])], "{titles}");
    for leaked in ["Secreto", "Fuga"] {
        assert!(!titles.to_string().contains(leaked), "{titles}");
    }
    // The rows themselves, which kb/bin.list and any later reader serve:
    // the answer above blanks titles again, so it alone would hide a row
    // that stored one.
    let rows = doc_store
        .bin_rows(e2e, &["s1".into(), "s2".into()])
        .await
        .unwrap();
    assert_eq!(rows.len(), 2);
    for r in &rows {
        assert_eq!(r.title, "", "row {} stored a title", r.node_id);
    }
}
