//! A browser editor's page lifecycle (ADR-036 Amendment 2, G1/G4), through the
//! real dispatcher on a KB with `require_signed_content_ops` on, as the
//! browser client's `/ws` relay sends it: create (the node's first
//! `kb/node_update`, then `kb/collection_node_add`), rename (the node's title,
//! then an add of the same node with the new title), delete
//! (`kb/collection_node_remove`), and what another session subscribed to the
//! KB's collection receives. `docs/verification/fixtures/kb-pages/` is pinned
//! against these exchanges.

use super::collab_handler_error_kind_tests::expect_kind;
use super::collab_handler_hub_verify_tests::{hv, Hv, Key, KB};
use super::*;
use mae_sync::content_ops::ContentOp;
use mae_sync::kb::KbNodeDoc;
use mae_sync::manifest_op::{ManifestAction, ManifestOp};

const PAGE: &str = "5f0c2a9e-8d1b-4c3e-9a7f-2b6d4e8c1a03";

/// The fixture this test pins.
fn fixture() -> serde_json::Value {
    let path = format!(
        "{}/../docs/verification/fixtures/kb-pages/page_lifecycle.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The fixture step named `name`'s result.
fn step_result(name: &str) -> serde_json::Value {
    fixture()["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no step {name}"))["response"]["result"]
        .clone()
}

/// The same keys at every level, and the same JSON type at each.
fn same_shape(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value::*;
    match (a, b) {
        (Object(x), Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_shape(v, w)))
        }
        (Array(_), Array(_)) | (String(_), String(_)) | (Number(_), Number(_)) => true,
        (Bool(_), Bool(_)) | (Null, Null) => true,
        _ => false,
    }
}
const WATCHER: u64 = 77;

/// The signed header fields of a content op over `update` on `node`.
fn content_header(author: &Key, node: &str, epoch: u64, update: &[u8]) -> serde_json::Value {
    let op = ContentOp {
        kb_id: KB.to_string(),
        node_id: node.to_string(),
        base_sv: vec![],
        author: author.fp.clone(),
        epoch,
        issued_at: 1_790_000_000,
    };
    serde_json::json!({
        "author": op.author, "epoch": op.epoch.to_string(), "issued_at": op.issued_at,
        "base_sv": update_to_base64(&op.base_sv),
        "author_pubkey": update_to_base64(&author.pk),
        "sig": update_to_base64(&op.sign(&author.id.secret_bytes(), update)),
    })
}

pub(super) fn node_update(
    author: &Key,
    node: &str,
    epoch: u64,
    update: &[u8],
) -> serde_json::Value {
    let mut params = serde_json::json!({"kb_id": KB, "node_id": node,
        "update": update_to_base64(update)});
    for (k, v) in content_header(author, node, epoch, update)
        .as_object()
        .unwrap()
    {
        params[k] = v.clone();
    }
    serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "kb/node_update", "params": params})
}

/// `kb/collection_node_add` (with `title`) or `_remove` (`title` None), signed
/// by `author` at `epoch`, as `signManifestOp`'s result is sent.
pub(super) fn manifest(
    author: &Key,
    node: &str,
    title: Option<&str>,
    epoch: u64,
) -> serde_json::Value {
    let op = ManifestOp {
        kb_id: KB.to_string(),
        node_id: node.to_string(),
        action: if title.is_some() {
            ManifestAction::Add
        } else {
            ManifestAction::Remove
        },
        title: title.unwrap_or_default().to_string(),
        author: author.fp.clone(),
        epoch,
        issued_at: 1_790_000_000,
    };
    let method = if title.is_some() {
        "kb/collection_node_add"
    } else {
        "kb/collection_node_remove"
    };
    let mut params = serde_json::json!({
        "kb_id": KB, "node_id": node,
        "author": op.author, "epoch": op.epoch.to_string(), "issued_at": op.issued_at,
        "author_pubkey": update_to_base64(&author.pk),
        "sig": update_to_base64(&op.sign(&author.id.secret_bytes())),
    });
    if let Some(t) = title {
        params["title"] = serde_json::json!(t);
    }
    serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
}

async fn listed(h: &Hv) -> Vec<(String, String)> {
    let state = h.store.encode_state(&format!("kbc:{KB}")).await.unwrap();
    KbCollectionDoc::from_bytes(&state).unwrap().list_nodes()
}

fn title_of(l: &[(String, String)], node: &str) -> Option<String> {
    l.iter().find(|(id, _)| id == node).map(|(_, t)| t.clone())
}

/// The events a watcher of the KB's collection received since the last call.
fn drain(rx: &mut tokio::sync::mpsc::Receiver<EditorEvent>) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(serde_json::to_value(&e).unwrap());
    }
    out
}

/// Create a page as the browser does, asserting each step against the
/// fixture: the content first (unlisted, unseen by the watcher), then the
/// listing (one notification). Answers the page's document.
async fn created(
    h: &mut Hv,
    bob: &Key,
    epoch: u64,
    rx: &mut tokio::sync::mpsc::Receiver<EditorEvent>,
) -> KbNodeDoc {
    let cid = mae_sync::kb::derive_kb_client_id(&bob.fp, epoch);
    // Create: the content first, then the listing.
    let page = KbNodeDoc::new_with_client_id(PAGE, "Release checklist", "Steps.\n", &[], cid);
    let first = page.encode_state();
    let r = h
        .call(bob.bearer(), node_update(bob, PAGE, epoch, &first))
        .await;
    assert!(
        r.error.is_none(),
        "node_update of an unlisted node: {:?}",
        r.error
    );
    assert_eq!(
        r.result.clone().unwrap(),
        step_result("create, 1: the node's content")
    );
    assert_eq!(
        title_of(&listed(h).await, PAGE),
        None,
        "content alone lists nothing"
    );
    assert!(
        drain(rx).is_empty(),
        "a node's own write is not a collection change"
    );
    let add = manifest(bob, PAGE, Some("Release checklist"), epoch);
    let r = h.call(bob.bearer(), add).await;
    assert!(r.error.is_none(), "add: {:?}", r.error);
    assert_eq!(r.result.clone().unwrap(), step_result("create, 2: list it"));
    assert_eq!(
        title_of(&listed(h).await, PAGE).as_deref(),
        Some("Release checklist")
    );
    let seen = drain(rx);
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(
        same_shape(&seen[0], &fixture()["notification"]),
        "{}",
        seen[0]
    );
    assert_eq!(
        seen[0]["data"]["buffer_name"],
        serde_json::json!(format!("kbc:{KB}"))
    );

    page
}

/// Create, rename and delete, each as the browser sends it, each seen by
/// another session as one sync update of `kbc:<kb>`. Kills: a node_update that
/// lists the node, an add that refuses an existing id instead of retitling it,
/// a remove that leaves the node listed.
#[tokio::test]
async fn a_browser_creates_renames_and_deletes_a_page() {
    let (mut h, k) = hv(true, false, true).await;
    let mut rx = {
        let mut b = h.bc.lock().unwrap();
        let rx = b.subscribe(WATCHER, vec!["sync_update".into()]);
        b.subscribe_doc(WATCHER, &format!("kbc:{KB}"));
        rx
    };
    let epoch = h.epoch(&k.bob).await;
    let mut page = created(&mut h, &k.bob, epoch, &mut rx).await;

    // Rename: the node's title, then an add of the same id (an upsert).
    let retitle = page.set_title("Release checklist (2027)");
    let r = h
        .call(k.bob.bearer(), node_update(&k.bob, PAGE, epoch, &retitle))
        .await;
    assert!(r.error.is_none(), "retitle content: {:?}", r.error);
    assert_eq!(
        title_of(&listed(&h).await, PAGE).as_deref(),
        Some("Release checklist"),
        "the listed title does not follow the content"
    );
    let r = h
        .call(
            k.bob.bearer(),
            manifest(&k.bob, PAGE, Some("Release checklist (2027)"), epoch),
        )
        .await;
    assert!(
        r.error.is_none(),
        "an add of an existing id retitles it: {:?}",
        r.error
    );
    assert_eq!(
        title_of(&listed(&h).await, PAGE).as_deref(),
        Some("Release checklist (2027)")
    );
    assert_eq!(
        listed(&h).await.iter().filter(|(id, _)| id == PAGE).count(),
        1
    );
    assert_eq!(drain(&mut rx).len(), 1);

    // Delete.
    let rm = manifest(&k.bob, PAGE, None, epoch);
    let r = h.call(k.bob.bearer(), rm).await;
    assert!(r.error.is_none(), "remove: {:?}", r.error);
    // the node goes to the bin (ADR-125 D2); its undo window is the daemon
    // clock's, so only its type is pinned
    let mut got = r.result.clone().unwrap();
    let want = step_result("delete");
    assert!(got["undo_until"].is_u64(), "{got}");
    got["undo_until"] = want["undo_until"].clone();
    assert_eq!(got, want);
    assert_eq!(title_of(&listed(&h).await, PAGE), None);
    assert_eq!(drain(&mut rx).len(), 1);
}

/// Each refusal a browser editor can meet on the node list, by kind, and none
/// changes the list. Kills each check of the path: the switch, the
/// signature, the author, the epoch, the role.
#[tokio::test]
async fn the_page_list_refusals_by_kind() {
    let (mut h, k) = hv(true, false, true).await;
    let viewer = super::collab_handler_hub_verify_tests::key("viewer");
    let add_viewer = kb_member_msg("kb/add_member", KB, &viewer.fp, Some("viewer"));
    assert!(h.call(k.owner.bearer(), add_viewer).await.error.is_none());
    let epoch = h.epoch(&k.bob).await;
    let before = listed(&h).await;

    let mut unsigned = manifest(&k.bob, PAGE, Some("T"), epoch);
    for f in ["author", "epoch", "issued_at", "author_pubkey", "sig"] {
        unsigned["params"].as_object_mut().unwrap().remove(f);
    }
    let mut bad = manifest(&k.bob, PAGE, Some("T"), epoch);
    bad["params"]["title"] = serde_json::json!("Not what was signed");
    let cases: Vec<(&str, Session<'_>, serde_json::Value, &str)> = vec![
        (
            "unsigned, the switch on",
            k.bob.bearer(),
            unsigned,
            "signature_required",
        ),
        (
            "a field changed after signing",
            k.bob.bearer(),
            bad,
            "signature_invalid",
        ),
        (
            "another person's op",
            k.carol.bearer(),
            manifest(&k.bob, PAGE, Some("T"), epoch),
            "not_author",
        ),
        (
            "a stale epoch",
            k.bob.bearer(),
            manifest(&k.bob, PAGE, Some("T"), epoch.wrapping_add(1)),
            "epoch_fenced",
        ),
        (
            "a viewer",
            viewer.bearer(),
            manifest(&viewer, PAGE, Some("T"), 0),
            "role_forbidden",
        ),
    ];
    for (case, session, msg, kind) in cases {
        let r = h.call(session, msg).await;
        let pinned = fixture()["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["case"] == case)
            .unwrap_or_else(|| panic!("no refusal {case} in the fixture"))["response"]["error"]
            .clone();
        let got = serde_json::to_value(r.error.as_ref().unwrap()).unwrap();
        assert_eq!(got["data"]["kind"], pinned["data"]["kind"], "{case}");
        assert!(same_shape(&got["data"], &pinned["data"]), "{case}: {got}");
        expect_kind(&r, kind, case);
        assert_eq!(listed(&h).await, before, "{case}");
    }
}

/// The root map of a node document, key by key: each key's yrs type and its
/// value, sorted by key.
fn root_map_json(doc: &KbNodeDoc) -> serde_json::Value {
    use mae_sync::yrs::types::ToJson;
    use mae_sync::yrs::{GetString, Map, Out, ReadTxn, Transact};
    let txn = doc.doc().transact();
    let root = txn
        .get_map("node")
        .expect("a node document has its root map");
    let mut out = serde_json::Map::new();
    let mut keys: Vec<String> = root.keys(&txn).map(str::to_string).collect();
    keys.sort();
    for k in keys {
        let v = root.get(&txn, &k).expect("listed");
        let (ty, val) = match v {
            Out::YText(t) => ("Y.Text", serde_json::json!(t.get_string(&txn))),
            Out::YArray(a) => (
                "Y.Array",
                serde_json::to_value(a.to_json(&txn)).unwrap_or_default(),
            ),
            Out::YMap(m) => (
                "Y.Map",
                serde_json::to_value(m.to_json(&txn)).unwrap_or_default(),
            ),
            Out::Any(any) => ("string", serde_json::to_value(&any).unwrap_or_default()),
            other => ("other", serde_json::json!(format!("{other:?}"))),
        };
        out.insert(k, serde_json::json!({"type": ty, "value": val}));
    }
    serde_json::Value::Object(out)
}

/// The fixture for `doc`: its root map, bytes and derived fields, and the
/// rules a first write follows.
fn new_node_fixture(doc: &KbNodeDoc, created: i64, cid: u64) -> serde_json::Value {
    let mat = doc.materialize();
    let example_author = "example-author-fingerprint";
    serde_json::json!({
        "about": "A brand-new page's node document, as MAE's KbNodeDoc constructor builds it. Generated by daemon/src/collab_handler/tests/collab_handler_page_lifecycle_tests.rs.",
        "rules": [
            "The document's root is a Y.Map named \"node\". Build every key below, with its type, even when empty: the containers (Y.Array, Y.Map) are created eagerly, because two peers each creating one lazily at the same key would lose one's entries.",
            "title and body are Y.Text. id and created are strings (created: Unix seconds, stamped once at creation and never changed).",
            "body is the page's text only. The :PROPERTIES: drawer, :ID:, #+title and #+filetags are NOT written into the body: id, title and tags are their own keys, and org_header (absent on a new page) records only the shape of a file the page was seeded from.",
            "A page created this way is not exportable to a seeded KB's git tree: the seed export refuses a node with no source file.",
            "schema_v is absent on a new document: it is written the first time a v2 field (kind, todo, priority, aliases, props, src_v, source) is set.",
            "The yrs client id of the first write must be derive_kb_client_id(author fingerprint, author epoch), so the daemon's epoch fence attributes the ops to the author. The fixture's document uses a fixed client id so its bytes are stable; derive yours.",
            "A first write sends the whole document as the update, with an empty base_sv, signed as a content op (maecontent/v1) at the author's current epoch in the KB (0 for a member never fenced). Then list the page with a signed manifest op (page_lifecycle.json).",
        ],
        "example": {
            "node_id": PAGE,
            "title": "Release checklist",
            "body": "Steps.\n",
            "tags": ["ops"],
            "created": created,
            "client_id": cid,
        },
        "root_map": root_map_json(doc),
        "update_base64": update_to_base64(&doc.encode_state()),
        "materialized": {
            "id": mat.id, "title": mat.title, "body": mat.body, "tags": mat.tags,
            "kind": mat.kind, "created_at": mat.created_at,
        },
        "client_id_example": {
            "author": example_author,
            "epoch": 0,
            "client_id": mae_sync::kb::derive_kb_client_id(example_author, 0),
        },
    })
}

/// `docs/verification/fixtures/kb-pages/new_node_document.json`: a new
/// page's document exactly as MAE's own constructor builds it, what the
/// daemon derives from it, and the rules for a first write. Written with
/// `MAE_BLESS_FIXTURES` set; compared whole. The same document, built for a
/// real author's client id, is accepted as a first write.
#[tokio::test]
async fn the_new_node_document_fixture_is_what_mae_builds_and_accepts() {
    const CREATED: i64 = 1_795_878_000;
    const CID: u64 = 4_242_424_242;
    let doc = KbNodeDoc::new_with_client_id_created_at(
        PAGE,
        "Release checklist",
        "Steps.\n",
        &["ops".to_string()],
        CID,
        CREATED,
    );
    let mat = doc.materialize();
    // The git export refuses a page created after the seed: it has no source
    // path (DAEMON_ADMIN.md, "Nodes created after the seed ... are refused").
    // Pinned so the fixture's rule is checked, not assumed.
    let export = crate::seed::render(PAGE, &doc)
        .map(|_| ())
        .map_err(|(kind, _)| kind);
    assert!(
        export.is_err(),
        "a new page is not exportable to the seed's git tree"
    );
    let fixture = new_node_fixture(&doc, CREATED, CID);
    let path = format!(
        "{}/../docs/verification/fixtures/kb-pages/new_node_document.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let pinned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );

    // The rules hold: the body carries no drawer, and the document decodes
    // back to the same map.
    assert!(!mat.body.contains(":PROPERTIES:") && !mat.body.contains("#+title"));
    let back = KbNodeDoc::from_bytes(&doc.encode_state()).unwrap();
    assert_eq!(root_map_json(&back), fixture["root_map"]);

    new_node_is_accepted_as_a_first_write(CREATED).await;
}

/// `docs/verification/fixtures/kb-pages/new_node_exportable.json`: the same
/// new page, born complete for an org-literal-v1 KB (its `ID` property and its
/// header shape), and the file `kb export --new-pages new` writes for it. The
/// export's own render builds the file, and refuses one that would not seed
/// back to the page, so the pinned file is one that does. Written with
/// `MAE_BLESS_FIXTURES` set; compared whole.
#[test]
fn the_exportable_new_page_fixture_is_what_export_writes() {
    const CREATED: i64 = 1_795_878_000;
    const CID: u64 = 4_242_424_242;
    let mut doc = KbNodeDoc::new_with_client_id_created_at(
        PAGE,
        "Release checklist",
        "Steps.\n",
        &["ops".to_string()],
        CID,
        CREATED,
    );
    let _ = doc.set_properties(&std::collections::HashMap::from([(
        "ID".to_string(),
        PAGE.to_string(),
    )]));
    let _ = doc.set_org_header(&mae_sync::kb::OrgHeader {
        property_order: vec!["ID".into()],
        has_title_line: true,
        has_filetags_line: true,
    });
    let rendered = crate::seed::render(PAGE, &doc)
        .unwrap_or_else(|(kind, d)| panic!("the complete page exports: {kind:?} {d}"));
    let fixture = serde_json::json!({
        "about": "A new page born complete for an org-literal-v1 KB, and the file `kb export --new-pages new` writes for it. Generated by daemon/src/collab_handler/tests/collab_handler_page_lifecycle_tests.rs.",
        "example": {
            "node_id": PAGE,
            "title": "Release checklist",
            "body": "Steps.\n",
            "tags": ["ops"],
            "created": CREATED,
            "client_id": CID,
        },
        "root_map": root_map_json(&doc),
        "update_base64": update_to_base64(&doc.encode_state()),
        "exported_file": {
            "path": format!("new/{PAGE}.org"),
            "text": rendered.text,
        },
        "rules": [
            "Everything new_node_document.json states holds; this page adds two things to it.",
            "props holds ID, equal to the node id. Without it `kb export` refuses the page (not_reproducible): the file would not split back to the same fields.",
            "org_header records the file shape: property_order lists the drawer keys in file order, and has_title_line / has_filetags_line say whether the #+title: and #+filetags: lines are written. It is optional: without it the export writes those lines when the page has a title or tags, and the drawer keys sorted.",
            "`kb export --new-pages <folder>` writes the page as <folder>/<id>.org. Only a lowercase UUID id names its file; any other is refused (id_not_uuid).",
            "Seeding the exported file gives back the page's title, body, tags and properties.",
        ],
    });
    let path = format!(
        "{}/../docs/verification/fixtures/kb-pages/new_node_exportable.json",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("MAE_BLESS_FIXTURES").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let pinned: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        pinned, fixture,
        "regenerate {path} with MAE_BLESS_FIXTURES=1"
    );
}

/// The daemon takes the same document, built for a real author's derived
/// client id, as a signed first write.
async fn new_node_is_accepted_as_a_first_write(created: i64) {
    // And the daemon takes the same document, built for a real author's
    // derived client id, as a signed first write.
    let (mut h, k) = hv(false, false, true).await;
    let cid = mae_sync::kb::derive_kb_client_id(&k.bob.fp, 0);
    let real = KbNodeDoc::new_with_client_id_created_at(
        PAGE,
        "Release checklist",
        "Steps.\n",
        &["ops".to_string()],
        cid,
        created,
    );
    let r = h
        .call(
            k.bob.bearer(),
            node_update(&k.bob, PAGE, 0, &real.encode_state()),
        )
        .await;
    assert!(
        r.error.is_none(),
        "a first write of the document: {:?}",
        r.error
    );
}
