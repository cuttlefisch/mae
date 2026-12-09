//! `kb/query.floor_model` through the real dispatcher, over the floors test
//! estate (ADR-122 F0) put into a real `DocStore`: the member's answer is
//! the estate's editor golden, the access rules hold (no member, a reader
//! of a review-enabled map, a review-enabled tied KB, the restricted KB),
//! and the node cap refuses rather than truncates.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mae_kb::Node;
use mae_mcp::identity::Identity;
use mae_sync::kb::{KbCollectionDoc, Role, TransportPolicy};
use serde_json::{json, Value};

use crate::doc_editors::Attribution;
use crate::doc_store::DocStore;
use crate::kb_query::{self, KbQueryLimits};
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use crate::storage::SqliteBackend;

const MAP: &str = "e5a70000-0000-4000-8000-000000000001";
const RUNBOOKS: &str = "e5a70000-0000-4000-8000-000000000002";
const DESIGNS: &str = "e5a70000-0000-4000-8000-000000000003";
const RESTRICTED: &str = "e5a70000-0000-4000-8000-000000000004";

fn estate_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../shared/kb/tests/fixtures/floor-estate")
}

/// One estate KB's nodes, as the editor's ingest reads its files.
fn nodes(dir: &str) -> Vec<Node> {
    nodes_at(&estate_dir().join(dir))
}

/// Every `.org` file under `dir`, at any depth, in path order (the inventory
/// map is one file per node, in a directory per floor).
fn org_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(org_files(&p));
        } else if p.extension().is_some_and(|x| x == "org") {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// The nodes of the `.org` files under `dir`, type notes whole.
fn nodes_at(dir: &Path) -> Vec<Node> {
    org_files(dir)
        .iter()
        .flat_map(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            if text.contains(":KIND: kb-type") {
                vec![whole_type_note(&text)]
            } else {
                mae_kb::org_ingest::parse_file(&text).nodes
            }
        })
        .collect()
}

/// A type note as a seed stores it: one node, the whole subtree in its body
/// (its value headlines are anchors). The editor's ingest still splits a
/// type note's ID'd headlines into nodes of their own, losing the values'
/// membership (D4 route 1); keeping the note whole there is the next change.
fn whole_type_note(text: &str) -> Node {
    let mut node = mae_kb::org_ingest::parse_file(text).nodes.remove(0);
    let at = text.find("#+title:").expect("a type note has a title");
    let after = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    node.body = text[after..].to_string();
    node
}

/// The nodes of the KBs `me` may read whose text claims an anchor: each is
/// read once to check its claims, and counts against the cap.
fn anchor_holders() -> usize {
    ["map", "runbooks", "designs"]
        .iter()
        .flat_map(|d| nodes(d))
        .filter(|n| !mae_kb::CozoKbStore::anchors_of(n).is_empty())
        .count()
}

fn fp(label: &str) -> String {
    Identity::generate(label).fingerprint()
}

/// A KB owned by `owner`, with `members`, holding `nodes`.
async fn put_kb(store: &DocStore, kb: &str, owner: &str, members: &[(&str, Role)], nodes: &[Node]) {
    let mut coll = KbCollectionDoc::new_owned(kb, owner, "owner");
    coll.set_transport_policy(TransportPolicy::Hub);
    for (m, role) in members {
        coll.upsert_member(m, "member", *role);
    }
    for n in nodes {
        let _ = coll.add_node(&n.id, &n.title);
    }
    let by = Attribution::Principal("seed");
    store
        .share_doc(&format!("kbc:{kb}"), &coll.encode_state(), by)
        .await
        .unwrap();
    for n in nodes {
        let doc = n.to_crdt_doc().unwrap();
        store
            .share_doc(
                &mae_sync::kb_node_doc_name(kb, &n.id),
                &doc.encode_state(),
                by,
            )
            .await
            .unwrap();
    }
}

struct World {
    store: Arc<DocStore>,
    me: String,
    owner: String,
}

/// The estate: `me` owns the map and designs; runbooks are `me`'s or the
/// other owner's with `me` as `runbooks_role`; the restricted KB is the
/// other owner's, and `me` is no member of it.
async fn world(runbooks_role: Option<Role>) -> World {
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        500,
    ));
    let daemon = Arc::new(Identity::generate("daemon"));
    store.set_signer(daemon);
    let (me, owner) = (fp("me"), fp("other"));
    put_kb(&store, MAP, &me, &[], &nodes("map")).await;
    put_kb(&store, DESIGNS, &me, &[], &nodes("designs")).await;
    match runbooks_role {
        None => put_kb(&store, RUNBOOKS, &me, &[], &nodes("runbooks")).await,
        Some(r) => put_kb(&store, RUNBOOKS, &owner, &[(&me, r)], &nodes("runbooks")).await,
    }
    put_kb(&store, RESTRICTED, &owner, &[], &nodes("restricted")).await;
    World { store, me, owner }
}

fn limits(max_model_nodes: usize) -> KbQueryLimits {
    KbQueryLimits {
        max_model_nodes,
        ..KbQueryLimits::default()
    }
}

async fn model_as(
    w: &World,
    who: &str,
    kb: &str,
    max: usize,
) -> Result<Value, mae_mcp::protocol::McpError> {
    kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": kb}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(who)),
        limits(max),
    )
    .await
}

fn golden() -> Value {
    let text = std::fs::read_to_string(estate_dir().join("expected/floor_model.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn a_member_gets_the_estates_editor_model() {
    let w = world(None).await;
    let got = model_as(&w, &w.me, MAP, 20_000).await.unwrap();
    assert!(
        got == golden(),
        "the RPC's model differs from the estate's editor golden:\n{got:#}"
    );
    let s = got.to_string();
    assert!(
        !s.contains("oob:") && !s.contains(RESTRICTED),
        "nothing of the restricted KB"
    );
}

#[tokio::test]
async fn a_non_member_gets_nothing() {
    let w = world(None).await;
    let stranger = fp("stranger");
    assert!(model_as(&w, &stranger, MAP, 20_000).await.is_err());
    // The other owner may read the restricted KB, but it is no map.
    let e = model_as(&w, &w.owner, RESTRICTED, 20_000)
        .await
        .unwrap_err();
    assert!(e.message.contains(":MAP: in"), "{}", e.message);
    // a kind of its own, so a client falls back to a stored map by kind, never by text
    assert_eq!(kind_of(&e).as_deref(), Some("no_map_type"), "{e:?}");
    assert_eq!(e.code, mae_mcp::protocol::INVALID_PARAMS);
    // a stranger asking the same KB learns nothing of what it declares
    let stranger = model_as(&w, &stranger, RESTRICTED, 20_000)
        .await
        .unwrap_err();
    assert_ne!(
        kind_of(&stranger).as_deref(),
        Some("no_map_type"),
        "{stranger:?}"
    );
}

fn person(p: &str) -> ValidatedPrincipal {
    ValidatedPrincipal {
        principal: p.to_string(),
        audience: vec!["https://mae.example/mcp".into()],
        expires_at: u64::MAX,
        issuer: "https://idp.example".into(),
        subject: format!("sub-{}", &p[7..15]),
        credential: Credential::IdpBound,
        kind: PrincipalKind::Person,
        sign_in: None,
    }
}

async fn enable_review(w: &World, kb: &str, owner: &str) {
    crate::review::dispatch(
        "kb/review.set_policy",
        &json!({"kb_id": kb, "review_enabled": true, "code_prefixes": ["PRO"]}),
        &w.store,
        &person(owner),
        KbQueryLimits::default(),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn a_reader_of_a_review_enabled_map_is_refused() {
    let w = world(None).await;
    let reader = fp("reader");
    // `me` owns the map; a viewer joins it, then review is switched on.
    let mut coll = crate::collab_handler::load_collection(&w.store, MAP)
        .await
        .unwrap();
    coll.upsert_member(&reader, "reader", Role::Viewer);
    w.store
        .share_doc(
            &format!("kbc:{MAP}"),
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    enable_review(&w, MAP, &w.me).await;
    let e = model_as(&w, &reader, MAP, 20_000).await.unwrap_err();
    let kind = e
        .data
        .as_ref()
        .and_then(|d| d["kind"].as_str().map(String::from));
    assert_eq!(kind.as_deref(), Some("published_view_only"), "{e:?}");
    // The owner, an editor, still gets the model.
    assert!(model_as(&w, &w.me, MAP, 20_000).await.is_ok());
}

/// `kb/query.floor_model` over the collab listener (the browser's WebSocket):
/// a JSON-RPC response, the result or the error as one value.
async fn collab_model(w: &World, who: &str, kb: &str) -> Value {
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "kb/query.floor_model",
        "params": {"kb_id": kb}});
    let r = crate::collab_handler::tests::dispatch_as(
        &w.store,
        &crate::collab_handler::tests::test_broadcaster(),
        None,
        Some(who),
        msg,
        &mut std::collections::HashSet::new(),
    )
    .await;
    serde_json::to_value(&r).unwrap()
}

/// The collab listener serves the map as the HTTPS listener does, and refuses
/// the same callers the same way: the same dispatcher, gate and caps.
#[tokio::test]
async fn the_collab_listener_serves_the_same_model_and_the_same_refusals() {
    let w = world(None).await;
    let got = collab_model(&w, &w.me, MAP).await;
    assert!(
        got["result"] == golden(),
        "the collab model differs from the golden:\n{got:#}"
    );
    // a stranger, and a member asking for a KB that is no map: the hub's error, word for word
    let stranger = fp("stranger");
    for (who, kb) in [(stranger.as_str(), MAP), (w.owner.as_str(), RESTRICTED)] {
        let over_ws = collab_model(&w, who, kb).await;
        let hub = model_as(&w, who, kb, crate::kb_floor_model::DEFAULT_MAX_MODEL_NODES)
            .await
            .unwrap_err();
        assert!(over_ws.get("result").is_none(), "{who} on {kb}: {over_ws}");
        assert_eq!(
            over_ws["error"]["message"],
            json!(hub.message),
            "{who} on {kb}"
        );
        let kind = kind_of(&hub).unwrap_or_else(|| panic!("{who} on {kb}: no kind: {hub:?}"));
        assert_eq!(
            over_ws["error"]["data"]["kind"],
            json!(kind),
            "{who} on {kb}"
        );
    }
    // a reader of a review-enabled map has the published view only, here too
    let reader = fp("reader");
    let mut coll = crate::collab_handler::load_collection(&w.store, MAP)
        .await
        .unwrap();
    coll.upsert_member(&reader, "reader", Role::Viewer);
    w.store
        .share_doc(
            &format!("kbc:{MAP}"),
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    assert!(collab_model(&w, &reader, MAP).await.get("result").is_some());
    enable_review(&w, MAP, &w.me).await;
    let r = collab_model(&w, &reader, MAP).await;
    assert_eq!(r["error"]["data"]["kind"], "published_view_only", "{r}");
    assert!(collab_model(&w, &w.me, MAP).await["result"] == golden());
}

#[tokio::test]
async fn a_review_enabled_tied_kb_read_as_a_reader_is_absent_like_an_unreadable_one() {
    // `me` only views the runbooks, and their owner turns review on.
    let viewer = world(Some(Role::Viewer)).await;
    enable_review(&viewer, RUNBOOKS, &viewer.owner).await;
    let as_reader = model_as(&viewer, &viewer.me, MAP, 20_000).await.unwrap();
    assert!(as_reader["tied"]
        .as_array()
        .unwrap()
        .iter()
        .all(|g| g["kb"] != RUNBOOKS));
    assert!(
        !as_reader.to_string().contains("proc:failover"),
        "no runbook leaks through the tie"
    );
    // Exactly what a caller who cannot read the runbooks at all gets.
    let unreadable = world_without_runbooks().await;
    let as_outsider = model_as(&unreadable, &unreadable.me, MAP, 20_000)
        .await
        .unwrap();
    assert_eq!(as_reader, as_outsider);
    // An editor of the same review-enabled runbooks has them tied in.
    let editor = world(Some(Role::Editor)).await;
    enable_review(&editor, RUNBOOKS, &editor.owner).await;
    let as_editor = model_as(&editor, &editor.me, MAP, 20_000).await.unwrap();
    assert!(as_editor["tied"]
        .as_array()
        .unwrap()
        .iter()
        .any(|g| g["kb"] == RUNBOOKS));
}

/// The estate with the runbooks owned by someone else, `me` no member.
async fn world_without_runbooks() -> World {
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        500,
    ));
    store.set_signer(Arc::new(Identity::generate("daemon")));
    let (me, owner) = (fp("me"), fp("other"));
    put_kb(&store, MAP, &me, &[], &nodes("map")).await;
    put_kb(&store, DESIGNS, &me, &[], &nodes("designs")).await;
    put_kb(&store, RUNBOOKS, &owner, &[], &nodes("runbooks")).await;
    put_kb(&store, RESTRICTED, &owner, &[], &nodes("restricted")).await;
    World { store, me, owner }
}

#[tokio::test]
async fn above_the_node_cap_the_model_is_refused_never_partial() {
    let w = world(None).await;
    // Every node of the map and its tied KBs, plus the type note read in
    // each tied KB to find its tie (read again when it is loaded), plus each
    // node read to check the anchors it claims.
    let total = nodes("map").len()
        + nodes("runbooks").len()
        + nodes("designs").len()
        + 2
        + anchor_holders();
    assert!(anchor_holders() > 0, "the estate's type notes hold anchors");
    assert!(
        model_as(&w, &w.me, MAP, total).await.is_ok(),
        "exactly at the cap"
    );
    let e = model_as(&w, &w.me, MAP, total - 1).await.unwrap_err();
    assert!(
        e.message.contains("max_model_nodes") && e.message.contains("never"),
        "{}",
        e.message
    );
    let small = model_as(&w, &w.me, MAP, 10).await.unwrap_err();
    assert!(small.message.contains("max_model_nodes"));
}

/// The measurement behind `DEFAULT_MAX_MODEL_NODES` (`docs/DAEMON_ADMIN.md`):
/// the generated estate at `FLOOR_ESTATE` (written by mae-kb's
/// `write_sized_estate`) through the real dispatcher, as a member. Prints the
/// nodes read, the time, the response's size and the process's peak memory.
/// Run one size per process, release build. Never gates.
#[tokio::test]
#[ignore]
async fn measure_floor_model_at_size() {
    let dir = PathBuf::from(std::env::var("FLOOR_ESTATE").unwrap());
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        500,
    ));
    store.set_signer(Arc::new(Identity::generate("daemon")));
    let (me, other) = (fp("me"), fp("other"));
    let (map, runbooks) = (nodes_at(&dir.join("map")), nodes_at(&dir.join("runbooks")));
    let total = map.len() + runbooks.len() + nodes("designs").len();
    put_kb(&store, MAP, &me, &[], &map).await;
    put_kb(&store, RUNBOOKS, &me, &[], &runbooks).await;
    put_kb(&store, DESIGNS, &me, &[], &nodes("designs")).await;
    put_kb(&store, RESTRICTED, &other, &[], &nodes("restricted")).await;
    let hwm = || {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .unwrap()
            .to_string()
    };
    let before = hwm();
    let t = std::time::Instant::now();
    let w = World {
        store,
        me: me.clone(),
        owner: other,
    };
    let v = model_as(&w, &me, MAP, usize::MAX).await.unwrap();
    let elapsed = t.elapsed();
    let bytes = v.to_string().len();
    println!(
        "MEASURE nodes_read={total} model_nodes={} time_ms={} response_bytes={bytes} hwm_before=[{before}] hwm_after=[{}]",
        v["nodes"].as_array().unwrap().len(),
        elapsed.as_millis(),
        hwm()
    );
}

#[tokio::test]
async fn a_kb_with_two_map_types_needs_one_named() {
    let w = world(None).await;
    // A second map type in the map KB: the estate's, under another id.
    let text = std::fs::read_to_string(estate_dir().join("map/type-estate-map.org"))
        .unwrap()
        .replace(":ID: type:estate-map", ":ID: type:other-map");
    let other = whole_type_note(&text);
    let mut coll = crate::collab_handler::load_collection(&w.store, MAP)
        .await
        .unwrap();
    let _ = coll.add_node(&other.id, &other.title);
    let by = Attribution::Principal("seed");
    w.store
        .share_doc(&format!("kbc:{MAP}"), &coll.encode_state(), by)
        .await
        .unwrap();
    let doc = other.to_crdt_doc().unwrap();
    w.store
        .share_doc(
            &mae_sync::kb_node_doc_name(MAP, &other.id),
            &doc.encode_state(),
            by,
        )
        .await
        .unwrap();
    let call = |params: Value| {
        let store = Arc::clone(&w.store);
        let me = w.me.clone();
        async move {
            kb_query::dispatch(
                "kb/query.floor_model",
                &params,
                &store,
                crate::collab_handler::Caller::keyed(Some(&me)),
                limits(30_000),
            )
            .await
        }
    };
    let e = call(json!({"kb_id": MAP})).await.unwrap_err();
    assert!(
        e.message.contains("type:estate-map") && e.message.contains("type:other-map"),
        "{}",
        e.message
    );
    let named = call(json!({"kb_id": MAP, "type": "type:estate-map"}))
        .await
        .unwrap();
    assert_eq!(named["type"], "type:estate-map");
    assert!(
        !named["tied"].as_array().unwrap().is_empty(),
        "the tied KBs tie to this one"
    );
    let other = call(json!({"kb_id": MAP, "type": "type:other-map"}))
        .await
        .unwrap();
    assert!(
        other.get("tied").is_none(),
        "nothing ties to the other type"
    );
    let none = call(json!({"kb_id": MAP, "type": "type:nope"}))
        .await
        .unwrap_err();
    assert!(none.message.contains("type:nope"));
}

/// A KB the caller reads, holding `nodes`, owned by `me` (no members).
async fn add_readable(w: &World, kb: &str, nodes: &[Node]) {
    put_kb(&w.store, kb, &w.me, &[], nodes).await;
}

fn plain(id: &str) -> Node {
    Node::new(id, id, mae_kb::NodeKind::Note, "")
}

fn without_notes(mut v: Value) -> Value {
    v.as_object_mut().unwrap().remove("notes");
    v
}

#[tokio::test]
async fn a_readable_copy_of_the_maps_identity_cannot_deny_the_map() {
    let w = world(None).await;
    // A KB the caller reads that declares the map's identity (a copy).
    let mut decl = Node::new(format!("kb:{MAP}"), "copy", mae_kb::NodeKind::Note, "")
        .with_kind_written("kb-declaration");
    decl.properties.insert("kb_id".into(), MAP.into());
    add_readable(&w, "copy-of-map", &[decl]).await;
    let got = model_as(&w, &w.me, MAP, 30_000).await.unwrap();
    let notes = got["notes"].to_string();
    assert!(notes.contains("copy-of-map"), "{notes}");
    assert_eq!(
        without_notes(got),
        golden(),
        "the map's own identity still resolves"
    );
}

#[tokio::test]
async fn notes_read_only_to_find_tied_kbs_count_against_the_cap() {
    let w = world(None).await;
    let fits = nodes("map").len()
        + nodes("runbooks").len()
        + nodes("designs").len()
        + 2
        + anchor_holders();
    assert!(model_as(&w, &w.me, MAP, fits + 5).await.is_ok());
    // A readable KB of many `type:*` notes, none a type: each is read to
    // look for a tie, so together they pass the cap.
    let flood: Vec<Node> = (0..20)
        .map(|i| plain(&format!("type:noise-{i:02}")))
        .collect();
    add_readable(&w, "flood", &flood).await;
    let e = model_as(&w, &w.me, MAP, fits + 5).await.unwrap_err();
    assert!(e.message.contains("max_model_nodes"), "{}", e.message);
}

#[tokio::test]
async fn a_tied_type_of_another_version_does_not_tie_in() {
    let w = world_without_runbooks().await;
    let text = std::fs::read_to_string(estate_dir().join("runbooks/type-runbooks.org"))
        .unwrap()
        .replace("type:estate-map@1", "type:estate-map@2");
    let mut rb = nodes("runbooks");
    rb.retain(|n| n.kind_str() != "kb-type");
    rb.push(whole_type_note(&text));
    add_readable(&w, "runbooks-v2", &rb).await;
    let got = model_as(&w, &w.me, MAP, 30_000).await.unwrap();
    assert!(got["tied"]
        .as_array()
        .unwrap()
        .iter()
        .all(|g| g["kb"] != "runbooks-v2"));
}

#[tokio::test]
async fn a_broken_map_type_is_named_in_the_refusal() {
    let store = Arc::new(DocStore::new(
        Arc::new(SqliteBackend::open_memory().unwrap()),
        500,
    ));
    store.set_signer(Arc::new(Identity::generate("daemon")));
    let me = fp("me");
    let text = std::fs::read_to_string(estate_dir().join("map/type-estate-map.org"))
        .unwrap()
        .replace(":TYPE_VERSION: 1", ":TYPE_VERSION: one");
    let mut map = nodes("map");
    map.retain(|n| n.kind_str() != "kb-type");
    map.push(whole_type_note(&text));
    put_kb(&store, MAP, &me, &[], &map).await;
    let w = World {
        store,
        me: me.clone(),
        owner: fp("x"),
    };
    let e = model_as(&w, &me, MAP, 30_000).await.unwrap_err();
    assert!(
        e.message
            .contains("1 type note in it has declaration errors"),
        "{}",
        e.message
    );
}

/// A covering step that names a place inside a map node (a headline id in its
/// text, read from the daemon's own anchor claims; no projection exists here)
/// ties to that node; one whose target two map nodes hold is listed as
/// ambiguous and drawn nowhere.
#[tokio::test]
async fn a_tie_through_a_hub_anchor_ties_its_node_and_an_ambiguous_one_is_listed() {
    let w = world(None).await;
    let part = |id: &str| format!("\n* Part\n:PROPERTIES:\n:ID: {id}\n:END:\nText.\n");
    let mut map = nodes("map");
    for n in map.iter_mut() {
        match n.id.as_str() {
            "srv:a1-2" => n
                .body
                .push_str(&format!("{}{}", part("port:a1-2"), part("port:both"))),
            "vm:015" => n.body.push_str(&part("port:both")),
            _ => {}
        }
    }
    put_kb(&w.store, MAP, &w.me, &[], &map).await;
    let mut runbooks = nodes("runbooks");
    let step = |id: &str, to: &str| {
        let text = format!(
            ":PROPERTIES:\n:ID: {id}\n:KIND: step\n:COVERS: [[id:{to}][target]]\n:END:\n#+title: S\n"
        );
        mae_kb::org_ingest::parse_file(&text).nodes.remove(0)
    };
    runbooks.push(step("step:anchor", "port:a1-2"));
    runbooks.push(step("step:amb", "port:both"));
    let proc = ":PROPERTIES:\n:ID: proc:anchors\n:KIND: procedure\n\
                :HAS_STEP: [[id:step:anchor][s]] [[id:step:amb][s]]\n:END:\n#+title: P\n";
    runbooks.push(mae_kb::org_ingest::parse_file(proc).nodes.remove(0));
    put_kb(&w.store, RUNBOOKS, &w.me, &[], &runbooks).await;

    let got = model_as(&w, &w.me, MAP, 20_000).await.unwrap();
    let ties: Vec<(&str, &str)> = got["tie_links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["src"].as_str().unwrap(), l["dst"].as_str().unwrap()))
        .collect();
    assert!(ties.contains(&("proc:anchors", "srv:a1-2")), "{ties:?}");
    assert_eq!(
        ties.iter().filter(|(s, _)| *s == "proc:anchors").count(),
        1,
        "the ambiguous step tied somewhere: {ties:?}"
    );
    // The procedure (through its step) and the step itself are both members
    // whose covering tie names the conflicted anchor: each is listed.
    let amb = |src: &str| {
        json!({
            "src_kb": RUNBOOKS,
            "src": src,
            "target": "port:both",
            "kbs": [MAP],
            "nodes": ["srv:a1-2", "vm:015"],
        })
    };
    assert_eq!(
        got["ambiguous"],
        json!([amb("proc:anchors"), amb("step:amb")])
    );
}

fn kind_of(e: &mae_mcp::protocol::McpError) -> Option<String> {
    e.data
        .as_ref()
        .and_then(|d| d["kind"].as_str().map(String::from))
}

async fn get_as(
    w: &World,
    who: &str,
    kb: &str,
    id: &str,
) -> Result<Value, mae_mcp::protocol::McpError> {
    kb_query::dispatch(
        "kb/query.get",
        &json!({"kb_id": kb, "node_id": id}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(who)),
        limits(20_000),
    )
    .await
}

/// A node the KB lists but whose document cannot be read stops nothing else:
/// the other nodes' claims are derived. A lookup that might miss its claim is
/// a fault, never "not in the KB"; another KB's model, which only might
/// resolve into this one, is still served.
#[tokio::test]
async fn an_unreadable_node_makes_a_lookup_a_fault_not_an_absence_and_spares_other_kbs() {
    const X: &str = "e5a70000-0000-4000-8000-0000000000aa";
    let w = world(None).await;
    let text = ":PROPERTIES:\n:ID: x:a\n:END:\n#+title: A\n* P\n:PROPERTIES:\n:ID: p:1\n:END:\n";
    let a = mae_kb::org_ingest::parse_file(text).nodes.remove(0);
    let mut a = a;
    a.body = text[text.find("* P").unwrap()..].to_string();
    put_kb(&w.store, X, &w.me, &[], &[a]).await;
    // A second node in the manifest, with no document.
    let mut coll = crate::collab_handler::load_collection(&w.store, X)
        .await
        .unwrap();
    // It sorts first, so a refresh that stopped at it would derive nothing.
    let _ = coll.add_node("a:ghost", "Ghost");
    w.store
        .share_doc(
            &format!("kbc:{X}"),
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    let e = get_as(&w, &w.me, X, "p:1").await.unwrap_err();
    assert_eq!(kind_of(&e).as_deref(), Some("internal"), "{e:?}");
    let claims = w.store.node_anchor_claims(X, Some("p:1")).await.unwrap();
    assert_eq!(claims.len(), 1, "the readable node was derived");
    assert!(!w.store.anchors_current(X), "not recorded as current");
    // The map's model reads X as unavailable, and is served.
    model_as(&w, &w.me, MAP, 20_000).await.unwrap();
}

/// A reader of a review-enabled KB reads the published view: an anchor id
/// there is answered as any id the view does not hold, never resolved from
/// the live text (which could reveal a draft).
#[tokio::test]
async fn a_published_view_reader_gets_no_anchor_resolution() {
    let w = world(None).await;
    let reader = fp("reader");
    let mut map = nodes("map");
    let part = "\n* Part\n:PROPERTIES:\n:ID: port:draft\n:END:\n";
    map.iter_mut()
        .find(|n| n.id == "srv:a1-2")
        .unwrap()
        .body
        .push_str(part);
    put_kb(&w.store, MAP, &w.me, &[(&reader, Role::Viewer)], &map).await;
    assert_eq!(
        get_as(&w, &w.me, MAP, "port:draft").await.unwrap()["node_id"],
        "srv:a1-2"
    );
    enable_review(&w, MAP, &w.me).await;
    let anchor = get_as(&w, &reader, MAP, "port:draft").await.unwrap_err();
    let missing = get_as(&w, &reader, MAP, "port:none").await.unwrap_err();
    assert_eq!(kind_of(&anchor), kind_of(&missing), "{anchor:?}");
    assert!(!format!("{anchor:?}").contains("srv:a1-2"), "{anchor:?}");
}

// ---- port tables (ADR-121 Amendment 1, E3) and `max_model_ports` ----

const INVENTORY: &str = "1a7e0000-0000-4000-8000-000000000001";

fn inventory_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../shared/kb/tests/fixtures/floor-inventory")
}

async fn port_model(
    w: &World,
    max_model_ports: usize,
) -> Result<Value, mae_mcp::protocol::McpError> {
    kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": INVENTORY}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(&w.me)),
        KbQueryLimits {
            max_model_ports,
            ..limits(20_000)
        },
    )
    .await
}

/// The inventory estate through the store and the dispatcher: its port
/// fields are mae-kb's golden (a table survives the node document), and one
/// row above the cap the model is refused, saying why, never cut.
#[tokio::test]
async fn the_inventory_serves_its_ports_and_above_the_port_cap_is_refused() {
    let w = world(None).await;
    put_kb(
        &w.store,
        INVENTORY,
        &w.me,
        &[],
        &nodes_at(&inventory_dir().join("map")),
    )
    .await;
    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(inventory_dir().join("expected/floor_model.json")).unwrap(),
    )
    .unwrap();
    let rows: usize = golden["ports"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_array().unwrap().len())
        .sum();
    // 50 stated before Amendment 3; then the stack's 16 stated and 11 from
    // its members' models, the host's 7, the desk switch's 8 (all from its
    // model), the array's 5, the branch router's 3 and the odd unit's 1;
    // then E10/E12's cabling switch's 5, its four hosts' 5, a cluster node's
    // 2 and three VMs' 3; then the uplink slots' 4 in the stack (C3's is
    // stated empty) and the lone switch's 9 (1 stated, 8 from its model).
    // The cap counts rows after a model fills them.
    assert_eq!(
        rows,
        50 + 27 + 7 + 8 + 5 + 3 + 1 + 5 + 5 + 2 + 3 + 4 + 9,
        "the estate's port rows, counted from the org files"
    );
    let got = port_model(&w, rows).await.expect("exactly at the cap");
    for k in [
        "nodes",
        "ports",
        "port_links",
        "port_conflicts",
        "members",
        "modules",
        "sources",
        "panels",
        "address_conflicts",
        "inventory_errors",
    ] {
        assert!(!golden[k].is_null(), "{k}: the golden has it");
        assert_eq!(got[k], golden[k], "{k}");
    }
    let e = port_model(&w, rows - 1).await.unwrap_err();
    assert!(
        e.message.contains("max_model_ports")
            && e.message.contains("never")
            && e.message.contains(&rows.to_string()),
        "{}",
        e.message
    );
    // A map without port tables is never refused by the port cap.
    assert!(model_as(&w, &w.me, MAP, 20_000).await.is_ok());
    let no_ports = kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": MAP}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(&w.me)),
        KbQueryLimits {
            max_model_ports: 0,
            ..limits(20_000)
        },
    )
    .await;
    assert!(no_ports.is_ok(), "zero rows is within a cap of zero");
}

/// A generated inventory map of `FLOOR_PORT_SWITCHES` switches with 48
/// ports each, paired so every port is a confirmed link with a VLAN, a mode
/// and a patch position: the measurement behind `DEFAULT_MAX_MODEL_PORTS`.
/// Prints the rows, the time, the response's size and peak memory. Run one
/// size per process, release build. Never gates.
#[tokio::test]
#[ignore]
async fn measure_floor_model_ports_at_size() {
    let switches: usize = std::env::var("FLOOR_PORT_SWITCHES")
        .unwrap()
        .parse()
        .unwrap();
    let mut nodes: Vec<Node> = nodes_at(&inventory_dir().join("map"))
        .into_iter()
        .filter(|n| {
            n.kind_str() == "kb-type" || n.id.starts_with("kb:") || n.id.starts_with("vlan:")
        })
        .collect();
    let mut text = String::new();
    for s in 0..switches {
        let peer = s ^ 1;
        text += &format!(
            "* Switch G{s}\n:PROPERTIES:\n:ID: sw:g{s}\n:KIND: switch\n:END:\n#+NAME: ports\n\
             | port | peer | peer_port | mode | vlan | patch |\n|---+---+---+---+---+---|\n"
        );
        for p in 0..48 {
            text += &format!(
                "| ge-{p} | [[id:sw:g{peer}][g{peer}]] | ge-{p} | access | [[id:vlan:10][10]] | PP-{s}:{p} |\n"
            );
        }
    }
    nodes.extend(mae_kb::org_ingest::parse_file(&text).nodes);
    let w = world(None).await;
    put_kb(&w.store, INVENTORY, &w.me, &[], &nodes).await;
    let hwm = || {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|l| l.starts_with("VmHWM:"))
            .unwrap()
            .to_string()
    };
    let before = hwm();
    let t = std::time::Instant::now();
    let v = kb_query::dispatch(
        "kb/query.floor_model",
        &json!({"kb_id": INVENTORY}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(&w.me)),
        KbQueryLimits {
            max_model_nodes: usize::MAX,
            max_model_ports: usize::MAX,
            ..KbQueryLimits::default()
        },
    )
    .await
    .unwrap();
    let elapsed = t.elapsed();
    println!(
        "MEASURE switches={switches} rows={} links={} time_ms={} response_bytes={} hwm_before=[{before}] hwm_after=[{}]",
        switches * 48,
        v["port_links"].as_array().map_or(0, Vec::len),
        elapsed.as_millis(),
        v.to_string().len(),
        hwm()
    );
}

// ---- `kb/query.capabilities`' `floor_map` never disagrees with the model ----

async fn caps_as(
    w: &World,
    who: &str,
    kb: &str,
    max: usize,
) -> Result<Value, mae_mcp::protocol::McpError> {
    kb_query::dispatch(
        "kb/query.capabilities",
        &json!({"kb_id": kb}),
        &w.store,
        crate::collab_handler::Caller::keyed(Some(who)),
        limits(max),
    )
    .await
}

/// `who`'s `floor_map` for `kb`, asserted to agree with whether the model
/// is served to `who` (named `ty`, when the KB has several map types). A
/// caller refused one is refused the other. `None` when both are refused.
async fn floor_map_agrees(
    w: &World,
    who: &str,
    kb: &str,
    max: usize,
    ty: Option<&str>,
) -> Option<bool> {
    let caps = caps_as(w, who, kb, max).await;
    let params = match ty {
        Some(t) => json!({"kb_id": kb, "type": t}),
        None => json!({"kb_id": kb}),
    };
    let model = kb_query::dispatch(
        "kb/query.floor_model",
        &params,
        &w.store,
        crate::collab_handler::Caller::keyed(Some(who)),
        limits(max),
    )
    .await;
    let Ok(caps) = caps else {
        assert!(
            model.is_err(),
            "capabilities refused, the model served: {model:?}"
        );
        return None;
    };
    let floor_map = caps["floor_map"].as_bool().expect("floor_map is a boolean");
    assert_eq!(
        floor_map,
        model.is_ok(),
        "floor_map {floor_map} for {kb}, the model {model:?}"
    );
    Some(floor_map)
}

#[tokio::test]
async fn floor_map_says_exactly_when_the_model_is_served() {
    let w = world(None).await;
    assert_eq!(
        floor_map_agrees(&w, &w.me, MAP, 20_000, None).await,
        Some(true)
    );
    // A KB that declares no map.
    assert_eq!(
        floor_map_agrees(&w, &w.owner, RESTRICTED, 20_000, None).await,
        Some(false)
    );
    assert_eq!(
        floor_map_agrees(&w, &w.me, DESIGNS, 20_000, None).await,
        Some(false)
    );
    // A stranger is refused both, and learns nothing of what the KB declares.
    let stranger = fp("stranger");
    assert_eq!(
        floor_map_agrees(&w, &stranger, MAP, 20_000, None).await,
        None
    );
    // Above the node cap the model is refused, so the map is not offered.
    assert_eq!(floor_map_agrees(&w, &w.me, MAP, 3, None).await, Some(false));
}

#[tokio::test]
async fn an_empty_map_is_still_a_map() {
    let w = world(None).await;
    let ty: Vec<Node> = nodes("map")
        .into_iter()
        .filter(|n| n.kind_str() == "kb-type")
        .collect();
    assert_eq!(ty.len(), 1, "the estate's map KB holds one type note");
    const EMPTY: &str = "e5a70000-0000-4000-8000-0000000000e0";
    put_kb(&w.store, EMPTY, &w.me, &[], &ty).await;
    assert_eq!(
        floor_map_agrees(&w, &w.me, EMPTY, 20_000, None).await,
        Some(true)
    );
}

#[tokio::test]
async fn a_broken_map_type_is_no_map() {
    let w = world(None).await;
    let text = std::fs::read_to_string(estate_dir().join("map/type-estate-map.org"))
        .unwrap()
        .replace(":TYPE_VERSION: 1", ":TYPE_VERSION: one");
    let mut map = nodes("map");
    map.retain(|n| n.kind_str() != "kb-type");
    map.push(whole_type_note(&text));
    const BROKEN: &str = "e5a70000-0000-4000-8000-0000000000b0";
    put_kb(&w.store, BROKEN, &w.me, &[], &map).await;
    assert_eq!(
        floor_map_agrees(&w, &w.me, BROKEN, 30_000, None).await,
        Some(false)
    );
}

#[tokio::test]
async fn a_reader_of_a_review_enabled_map_is_offered_no_map() {
    let w = world(None).await;
    let reader = fp("reader");
    let mut coll = crate::collab_handler::load_collection(&w.store, MAP)
        .await
        .unwrap();
    coll.upsert_member(&reader, "reader", Role::Viewer);
    w.store
        .share_doc(
            &format!("kbc:{MAP}"),
            &coll.encode_state(),
            Attribution::Principal("seed"),
        )
        .await
        .unwrap();
    enable_review(&w, MAP, &w.me).await;
    assert_eq!(
        floor_map_agrees(&w, &reader, MAP, 20_000, None).await,
        Some(false)
    );
    assert_eq!(
        floor_map_agrees(&w, &w.me, MAP, 20_000, None).await,
        Some(true)
    );
}

#[tokio::test]
async fn two_map_types_are_a_map_whose_model_names_one() {
    let w = world(None).await;
    let text = std::fs::read_to_string(estate_dir().join("map/type-estate-map.org"))
        .unwrap()
        .replace(":ID: type:estate-map", ":ID: type:other-map");
    let other = whole_type_note(&text);
    let mut map = nodes("map");
    map.push(other);
    const TWO: &str = "e5a70000-0000-4000-8000-0000000000c0";
    put_kb(&w.store, TWO, &w.me, &[], &map).await;
    // The model needs one named; named, it is served, and the map is offered.
    let model = model_as(&w, &w.me, TWO, 30_000).await.unwrap_err();
    assert!(model.message.contains("name one"), "{}", model.message);
    let named = Some("type:estate-map");
    assert_eq!(
        floor_map_agrees(&w, &w.me, TWO, 30_000, named).await,
        Some(true)
    );
}
