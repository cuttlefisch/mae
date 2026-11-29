//! #1082: `kb/register` and `kb/unregister` change a KB's metadata entry (its
//! name and node count in `kb/list`) only for someone who may edit that KB,
//! and only for a KB that exists. Each refusal leaves the entries unchanged.

use super::*;

struct Kb {
    store: Arc<DocStore>,
    bc: SharedBroadcaster,
    owner: String,
}

/// KB `kbr` owned by `owner`, with `editor` and `viewer` members, and its
/// metadata registered by the owner as "Original".
async fn kb() -> Kb {
    let store = test_doc_store();
    let bc = test_broadcaster();
    let owner = fp("owner");
    let mut docs = HashSet::new();
    kb_share_as(
        &store,
        &bc,
        Some("owner"),
        Some(&owner),
        "kbr",
        "owner",
        &mut docs,
    )
    .await;
    for (who, role) in [("editor", "editor"), ("viewer", "viewer")] {
        let add = kb_member_msg("kb/add_member", "kbr", &fp(who), Some(role));
        let r = dispatch_as(&store, &bc, Some("owner"), Some(&owner), add, &mut docs).await;
        assert!(r.error.is_none(), "{:?}", r.error);
    }
    let k = Kb { store, bc, owner };
    let r = register(&k, &k.owner.clone(), "kbr", "Original").await;
    assert!(r.error.is_none(), "{:?}", r.error);
    k
}

async fn register(k: &Kb, who: &str, kb_id: &str, name: &str) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/register",
        "params":{"kb_id":kb_id,"name":name,"node_count":9}});
    dispatch_as(&k.store, &k.bc, None, Some(who), msg, &mut HashSet::new()).await
}

async fn unregister(k: &Kb, who: &str, kb_id: &str) -> JsonRpcResponse {
    let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"kb/unregister",
        "params":{"kb_id":kb_id}});
    dispatch_as(&k.store, &k.bc, None, Some(who), msg, &mut HashSet::new()).await
}

/// Every entry's id and name.
async fn entries(k: &Kb) -> Vec<(String, String)> {
    let mut v: Vec<_> = k
        .store
        .list_kb_metas()
        .await
        .into_iter()
        .map(|m| {
            (
                m["kb_id"].as_str().unwrap().to_string(),
                m["name"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    v.sort();
    v
}

fn kind(r: &JsonRpcResponse) -> String {
    let e = r.error.as_ref().expect("a refusal");
    e.data.as_deref().map_or(String::new(), |d| {
        d["kind"].as_str().unwrap_or("").to_string()
    })
}

/// A viewer (`role_forbidden`) and a stranger (`not_member`) may neither
/// relabel nor unlist the KB; nobody may register or unregister an id that
/// names no KB (`kb_not_found`); each refusal changes no entry. An editor may
/// relabel and unlist it.
#[tokio::test]
async fn only_an_editor_of_an_existing_kb_changes_its_registration() {
    let k = kb().await;
    let original = vec![("kbr".to_string(), "Original".to_string())];
    for (who, want) in [
        (fp("viewer"), "role_forbidden"),
        (fp("stranger"), "not_member"),
    ] {
        assert_eq!(
            kind(&register(&k, &who, "kbr", "Hijacked").await),
            want,
            "relabel"
        );
        assert_eq!(kind(&unregister(&k, &who, "kbr").await), want, "unlist");
        assert_eq!(entries(&k).await, original, "{want}: nothing changed");
    }
    for who in [fp("editor"), fp("stranger")] {
        let r = register(&k, &who, "kb-that-does-not-exist", "Ghost").await;
        assert_eq!(kind(&r), "kb_not_found", "register an id naming no KB");
        let r = unregister(&k, &who, "kb-that-does-not-exist").await;
        assert_eq!(kind(&r), "kb_not_found", "unregister an id naming no KB");
    }
    assert_eq!(
        entries(&k).await,
        original,
        "no entry for an id naming no KB"
    );
    let r = register(&k, &fp("editor"), "kbr", "Renamed").await;
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(
        entries(&k).await,
        vec![("kbr".to_string(), "Renamed".to_string())]
    );
    assert!(unregister(&k, &fp("editor"), "kbr").await.error.is_none());
    assert!(entries(&k).await.is_empty());
}
