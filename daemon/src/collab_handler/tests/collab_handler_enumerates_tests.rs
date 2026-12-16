//! Every method `method_authz` marks `Enumerates` lists the store, so each
//! must name no KB document: a KB's node and collection ids are reachable
//! only through the membership-checked `kb/*` surface. The methods are read
//! from the marks, not listed here, so a new enumerating method is held to
//! the same answer.

use super::*;
use crate::collab_handler::method_authz::{DocScope, Method};
use mae_sync::kb::{KbCollectionDoc, KbNodeDoc};

/// Every method name `Method::parse` routes, from its own source.
fn routed() -> Vec<&'static str> {
    let src = include_str!("../method_authz.rs");
    let start = src.find("fn parse(").expect("Method::parse");
    let end = start + src[start..].find("_ => return None").expect("its last arm");
    src[start..end]
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|n| Method::parse(n).is_some())
        .collect()
}

#[tokio::test]
async fn every_enumerating_method_names_no_kb_document() {
    let (store, bc) = (test_doc_store(), test_broadcaster());
    let by = crate::doc_editors::Attribution::Principal("owner");
    let node = KbNodeDoc::new("n:secret", "Secret", "body\n", &[]);
    let mut coll = KbCollectionDoc::new("kb-enum", "owner");
    coll.add_node("n:secret", "Secret");
    let plain = KbNodeDoc::new("x", "x", "plain\n", &[]);
    for (name, state) in [
        (
            mae_sync::kb_node_doc_name("kb-enum", "n:secret"),
            node.encode_state(),
        ),
        ("kbc:kb-enum".to_string(), coll.encode_state()),
        ("file:proj/notes.txt".to_string(), plain.encode_state()),
        // A KB-prefixed name that does not parse is a KB name too.
        ("kbn:kb-enum-unparsed".to_string(), plain.encode_state()),
    ] {
        store.apply_update(&name, &state, None, by).await.unwrap();
    }

    let enumerating: Vec<&str> = routed()
        .into_iter()
        .filter(|n| DocScope::of(Method::parse(n).unwrap()) == DocScope::Enumerates)
        .collect();
    assert!(
        enumerating.contains(&"docs/list") && enumerating.contains(&"$/debug"),
        "the marks were read: {enumerating:?}"
    );
    for m in enumerating {
        let msg = serde_json::json!({"jsonrpc":"2.0","id":1,"method":m,"params":{}});
        let mut docs = HashSet::new();
        let r = dispatch_as(&store, &bc, Some("owner"), Some("owner"), msg, &mut docs).await;
        let text = serde_json::to_string(&r.result.expect("an answer")).unwrap();
        assert!(
            text.contains("file:proj/notes.txt"),
            "{m}: the control is listed: {text}"
        );
        for kb in ["n:secret", "kb-enum", "kbn:"] {
            assert!(!text.contains(kb), "{m} names {kb}: {text}");
        }
    }
}
