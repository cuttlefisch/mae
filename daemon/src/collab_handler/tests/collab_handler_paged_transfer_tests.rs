//! ADR-022 Amendment 1: a whole-KB transfer is paged, both ways, and a message
//! over the session's cap is answered rather than dropped.
//!
//! Driven through a real session loop (`handle_client_governed`, the loop every
//! transport runs) with a small `max_message_bytes`, so a KB of a few dozen KB
//! needs several pages, the way a KB of hundreds of MB does at the stock bound.

use super::*;
use governor::governor;
use mae_sync::kb::KbNodeDoc;

const CAP: usize = 32 * 1024;
const ALICE: &str = "SHA256:alice-paged";
const BOB: &str = "SHA256:bob-paged";
const KB: &str = "kpaged";
const NODES: usize = 12;

type Pipe = (
    tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    tokio::io::WriteHalf<tokio::io::DuplexStream>,
);

fn store(cap: Option<usize>) -> Arc<DocStore> {
    let backend = Arc::new(SqliteBackend::open_memory().unwrap());
    Arc::new(DocStore::new(backend, 500).with_max_message_bytes(cap))
}

fn session(store: &Arc<DocStore>, bc: &SharedBroadcaster, principal: &str) -> Pipe {
    session_bounded(store, bc, principal, None)
}

/// A session whose transport caps its replies at `reply_bound` (as the
/// WebSocket does with `max_outbound_bytes`); `None` is a transport that does
/// not, like raw TCP.
fn session_bounded(
    store: &Arc<DocStore>,
    bc: &SharedBroadcaster,
    principal: &str,
    reply_bound: Option<usize>,
) -> Pipe {
    let deps = SessionDeps {
        doc_store: Arc::clone(store),
        broadcaster: Arc::clone(bc),
        start_time: std::time::Instant::now(),
        artifact_store: Arc::new(crate::artifact_store::NoArtifactStore),
        quota: Arc::new(crate::quota::NoQuota),
        kb_query_limits: crate::kb_query::KbQueryLimits::default(),
    };
    let (client, server) = tokio::io::duplex(1 << 16);
    let (sr, sw) = tokio::io::split(server);
    let (gov, _h) = governor(0, u64::MAX, Vec::new());
    let gov = match reply_bound {
        Some(max) => gov.with_reply_bound(max),
        None => gov,
    };
    let peer = mae_mcp::identity::PeerIdentity::bearer(principal);
    tokio::spawn(handle_client_governed(
        tokio::io::BufReader::new(sr),
        sw,
        peer,
        deps,
        gov,
    ));
    let (cr, cw) = tokio::io::split(client);
    (tokio::io::BufReader::new(cr), cw)
}

async fn send(pipe: &mut Pipe, body: &[u8]) {
    let t = std::time::Duration::from_secs(5);
    mae_mcp::write_framed(&mut pipe.1, body, t).await.unwrap();
}

/// The next message, raw; `None` once the session has ended.
async fn recv(pipe: &mut Pipe) -> Option<String> {
    let t = std::time::Duration::from_secs(5);
    let read = mae_mcp::read_message_limited(&mut pipe.0, mae_mcp::MAX_DAEMON_RESPONSE_SIZE);
    tokio::time::timeout(t, read).await.ok()?.ok()?
}

/// One request, and the raw reply to it (notifications skipped).
async fn call_raw(pipe: &mut Pipe, msg: serde_json::Value) -> String {
    let id = msg["id"].clone();
    send(pipe, msg.to_string().as_bytes()).await;
    loop {
        let raw = recv(pipe).await.expect("a reply");
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        if v["id"] == id {
            return raw;
        }
    }
}

async fn call(pipe: &mut Pipe, msg: serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&call_raw(pipe, msg).await).unwrap()
}

fn node_id(i: usize) -> String {
    format!("n{i:02}")
}

/// About 6 KB of content per node, distinct per node.
fn node_state(i: usize) -> Vec<u8> {
    let body = format!("{i}:").repeat(2000);
    KbNodeDoc::new(&node_id(i), &format!("Node {i}"), &body, &[]).encode_state()
}

/// Alice shares `NODES` nodes the way a paging client does (E1): the manifest
/// of every node with the first batch, then the rest in batches, each request
/// under the cap.
async fn share_in_batches(alice: &mut Pipe) {
    let mut coll = KbCollectionDoc::new_owned(KB, "", "");
    for i in 0..NODES {
        let _ = coll.add_node(&node_id(i), &format!("Node {i}"));
    }
    let collection = update_to_base64(&coll.encode_state());
    for (batch, ids) in (0..NODES).collect::<Vec<_>>().chunks(3).enumerate() {
        let nodes: Vec<_> = ids
            .iter()
            .map(|&i| serde_json::json!({"id": node_id(i), "state": update_to_base64(&node_state(i))}))
            .collect();
        let msg = serde_json::json!({"jsonrpc": "2.0", "id": 100 + batch, "method": "kb/share",
            "params": {"kb_id": KB, "name": KB, "collection_state": collection, "nodes": nodes}});
        assert!(msg.to_string().len() < CAP, "a batch must fit the cap");
        let r = call(alice, msg).await;
        assert!(r["error"].is_null(), "batch {batch}: {r}");
    }
    let add = kb_member_msg("kb/add_member", KB, BOB, Some("viewer"));
    let r = call(alice, add).await;
    assert!(r["error"].is_null(), "{r}");
}

/// Every page of a paged join: `(raw length, node entries, next_after)`.
async fn paged_join(
    bob: &mut Pipe,
    node_svs: &[serde_json::Value],
) -> Vec<(usize, Vec<serde_json::Value>, Option<String>)> {
    let mut pages = Vec::new();
    let mut after: Option<String> = None;
    for id in 1.. {
        let mut params = serde_json::json!({"kb_id": KB, "paged": true, "node_svs": node_svs});
        if let Some(a) = &after {
            params["after"] = serde_json::json!(a);
        }
        let raw = call_raw(
            bob,
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "kb/join", "params": params}),
        )
        .await;
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(v["error"].is_null(), "page {id}: {v}");
        let nodes = v["result"]["nodes"].as_array().unwrap().clone();
        let next = v["result"]["next_after"].as_str().map(str::to_string);
        pages.push((raw.len(), nodes, next.clone()));
        match next {
            Some(n) => after = Some(n),
            None => break,
        }
        assert!(id < 50, "paging does not terminate");
    }
    pages
}

#[tokio::test]
async fn a_kb_larger_than_the_cap_is_shared_in_batches_and_joined_in_pages() {
    let s = store(Some(CAP));
    let bc = test_broadcaster();
    let mut alice = session(&s, &bc, ALICE);
    share_in_batches(&mut alice).await;

    let mut bob = session(&s, &bc, BOB);
    let pages = paged_join(&mut bob, &[]).await;
    assert!(pages.len() >= 3, "{} pages", pages.len());

    let mut served = Vec::new();
    for (k, (len, nodes, next)) in pages.iter().enumerate() {
        assert!(*len <= CAP, "page {k} is {len} bytes, over the cap {CAP}");
        assert!(!nodes.is_empty(), "page {k} is empty");
        let last = nodes.last().unwrap()["id"].as_str().unwrap();
        // `next_after` names the page's last node, and only the last page has none.
        assert_eq!(next.is_none(), k + 1 == pages.len());
        if let Some(n) = next {
            assert_eq!(n, last);
        }
        for n in nodes {
            let id = n["id"].as_str().unwrap().to_string();
            let state = base64_to_update(n["state"].as_str().unwrap()).unwrap();
            let doc = KbNodeDoc::from_bytes(&state).unwrap();
            let i: usize = id[1..].parse().unwrap();
            assert_eq!(doc.body(), format!("{i}:").repeat(2000), "{id}");
            served.push(id);
        }
    }
    let want: Vec<String> = (0..NODES).map(node_id).collect();
    assert_eq!(served, want, "every node exactly once, in id order");

    // An older client (no `paged`) still gets today's single reply.
    let whole = call(&mut bob, kb_join_msg(KB)).await;
    assert_eq!(whole["result"]["nodes"].as_array().unwrap().len(), NODES);
    assert!(whole["result"]["next_after"].is_null());
}

/// The node ids of each page.
fn page_ids(pages: &[(usize, Vec<serde_json::Value>, Option<String>)]) -> Vec<Vec<String>> {
    pages
        .iter()
        .map(|(_, nodes, _)| {
            nodes
                .iter()
                .map(|n| n["id"].as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

/// #1003: a session's reply bound lowers a page and never raises one. With
/// none (raw TCP), or one at or above the store's bound (a WebSocket left at
/// its default), the pages are exactly the ones the store's bound gives; with
/// a lower one, every page fits it and the KB is still served whole, in order.
#[tokio::test]
async fn a_sessions_reply_bound_lowers_pages_and_never_raises_them() {
    let s = store(Some(CAP));
    let bc = test_broadcaster();
    let mut alice = session(&s, &bc, ALICE);
    share_in_batches(&mut alice).await;
    let mut bob = session(&s, &bc, BOB);
    let baseline = page_ids(&paged_join(&mut bob, &[]).await);
    assert!(baseline.len() >= 3, "{baseline:?}");
    for bound in [CAP, CAP * 4, usize::MAX] {
        let mut bob = session_bounded(&s, &bc, BOB, Some(bound));
        let pages = paged_join(&mut bob, &[]).await;
        assert_eq!(page_ids(&pages), baseline, "reply bound {bound}");
    }

    let lower = CAP / 2;
    let mut bob = session_bounded(&s, &bc, BOB, Some(lower));
    let pages = paged_join(&mut bob, &[]).await;
    for (k, (len, _, _)) in pages.iter().enumerate() {
        assert!(
            *len <= lower,
            "page {k} is {len} bytes, over the bound {lower}"
        );
    }
    let lowered = page_ids(&pages);
    assert!(lowered.len() > baseline.len(), "{lowered:?}");
    assert_eq!(
        lowered.concat(),
        baseline.concat(),
        "the same nodes, once each"
    );
}

/// A reply bound too small for any node leaves a page budget of 0. The join
/// still ends, one node per page (a page always carries one), every node
/// served once and in order: no loop, no skip, no duplicate at `next_after`.
#[tokio::test]
async fn a_reply_bound_with_no_room_pages_one_node_at_a_time_and_ends() {
    let s = store(Some(CAP));
    let bc = test_broadcaster();
    let mut alice = session(&s, &bc, ALICE);
    share_in_batches(&mut alice).await;
    let mut bob = session(&s, &bc, BOB);
    let baseline = page_ids(&paged_join(&mut bob, &[]).await);
    let mut bob = session_bounded(&s, &bc, BOB, Some(1));
    let pages = page_ids(&paged_join(&mut bob, &[]).await);
    assert_eq!(pages.len(), NODES, "{pages:?}");
    assert!(pages.iter().all(|p| p.len() == 1), "{pages:?}");
    assert_eq!(pages.concat(), baseline.concat());
}

#[tokio::test]
async fn a_page_after_the_first_still_reconciles_from_the_members_state_vector() {
    // ADR-022's crash case on a later page: the member sends its state vector
    // for the last node only, so every other node goes out whole and the last
    // one, on the last page, comes back as a diff.
    let s = store(Some(CAP));
    let bc = test_broadcaster();
    let mut alice = session(&s, &bc, ALICE);
    share_in_batches(&mut alice).await;
    let mut bob = session(&s, &bc, BOB);

    let last = node_id(NODES - 1);
    let doc = KbNodeDoc::from_bytes(&node_state(NODES - 1)).unwrap();
    let svs = [serde_json::json!({"id": last, "sv": update_to_base64(&doc.state_vector())})];
    let pages = paged_join(&mut bob, &svs).await;
    assert!(pages.len() >= 2, "{} pages", pages.len());
    let (_, final_page, _) = pages.last().unwrap();
    let entry = final_page
        .iter()
        .find(|n| n["id"] == last.as_str())
        .unwrap();
    assert!(
        entry["diff"].is_string() && entry["state"].is_null(),
        "{entry}"
    );
    for (_, nodes, _) in &pages {
        for n in nodes.iter().filter(|n| n["id"] != last.as_str()) {
            assert!(n["state"].is_string(), "{n}");
        }
    }
}

#[tokio::test]
async fn a_request_over_the_cap_is_answered_then_the_session_ends() {
    let s = store(Some(1024));
    let bc = test_broadcaster();
    let mut pipe = session(&s, &bc, ALICE);
    let body =
        serde_json::json!({"jsonrpc": "2.0", "id": 7, "method": "$/ping", "pad": "p".repeat(2000)})
            .to_string();
    send(&mut pipe, body.as_bytes()).await;
    let raw = recv(&mut pipe).await.expect("an answer, not a silent drop");
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(v["id"].is_null(), "{v}");
    assert_eq!(v["error"]["data"]["kind"], "request_too_large", "{v}");
    assert_eq!(v["error"]["data"]["size"], body.len());
    assert_eq!(v["error"]["data"]["limit"], 1024);
    assert!(recv(&mut pipe).await.is_none(), "the session ends after it");
}

#[tokio::test]
async fn a_request_at_the_cap_is_read() {
    // The cap is inclusive: the bound is what one document fits, not one less.
    let s = store(Some(1024));
    let bc = test_broadcaster();
    let mut pipe = session(&s, &bc, ALICE);
    let mut msg = serde_json::json!({"jsonrpc": "2.0", "id": 8, "method": "$/ping", "pad": ""});
    let fill = 1024 - msg.to_string().len();
    msg["pad"] = serde_json::json!("p".repeat(fill));
    assert_eq!(msg.to_string().len(), 1024);
    let r = call(&mut pipe, msg).await;
    assert!(r["error"].is_null(), "{r}");
}

#[tokio::test]
async fn initialize_reports_the_session_limits() {
    for (cap, want) in [
        (Some(CAP), CAP),
        (None, crate::message_limits::message_bound(0)),
    ] {
        let s = store(cap);
        let bc = test_broadcaster();
        let mut pipe = session(&s, &bc, ALICE);
        let init = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"clientInfo": {"name": "t", "version": "0"}}});
        let r = call(&mut pipe, init).await;
        assert_eq!(r["result"]["limits"]["max_frame_bytes"], want, "{r}");
        assert_eq!(r["result"]["limits"]["max_outbound_bytes"], want, "{r}");
    }
}

#[tokio::test]
async fn a_node_larger_than_a_page_still_goes_out_alone() {
    // A node stored above the bound (before the limit existed, or written
    // directly) must still be served, one per page, never skipped and never
    // an endless run of empty pages.
    let s = store(Some(4096));
    let by = crate::doc_editors::Attribution::Principal("test-editor");
    let mut coll = KbCollectionDoc::new_owned(KB, ALICE, "alice");
    let _ = coll.upsert_member(BOB, "bob", mae_sync::kb::Role::Viewer);
    for i in 0..3 {
        let _ = coll.add_node(&node_id(i), &format!("Node {i}"));
        s.share_doc(
            &mae_sync::kb_node_doc_name(KB, &node_id(i)),
            &node_state(i),
            by,
        )
        .await
        .unwrap();
    }
    s.share_doc(&format!("kbc:{KB}"), &coll.encode_state(), by)
        .await
        .unwrap();
    let bc = test_broadcaster();
    let mut bob = session(&s, &bc, BOB);
    let pages = paged_join(&mut bob, &[]).await;
    let per_page: Vec<usize> = pages.iter().map(|(_, n, _)| n.len()).collect();
    assert_eq!(per_page, [1, 1, 1], "one oversized node per page");
}

// #1010: a collection state larger than the session's reply bound. Every page
// used to carry the whole collection, so no page could fit and the KB could
// not be joined over that session at any page size. A client that sends
// `collection_paged` gets the collection once, in parts, after the nodes.

/// The reply bound of a member's session in the #1010 tests: well below the
/// collection state those KBs carry.
const SMALL_BOUND: usize = 8 * 1024;
const CAROL: &str = "SHA256:carol-paged";
const DAVE: &str = "SHA256:dave-paged";

/// A KB whose collection state alone is several times `SMALL_BOUND`: 40 small
/// nodes with long, distinct titles, and three viewers. Seeded through the
/// store, so no reply to the owner has to carry it.
async fn seed_large_collection(s: &Arc<DocStore>) -> Vec<String> {
    let by = crate::doc_editors::Attribution::Principal("test-editor");
    let mut coll = KbCollectionDoc::new_owned(KB, ALICE, "alice");
    for m in [BOB, CAROL, DAVE] {
        let _ = coll.upsert_member(m, m, mae_sync::kb::Role::Viewer);
    }
    let mut ids = Vec::new();
    for i in 0..40 {
        let id = node_id(i);
        let title = format!("{i}-{}", "title ".repeat(80 + 7 * i));
        let _ = coll.add_node(&id, &title);
        let body = format!("body {i}");
        let state = KbNodeDoc::new(&id, &title, &body, &[]).encode_state();
        s.share_doc(&mae_sync::kb_node_doc_name(KB, &id), &state, by)
            .await
            .unwrap();
        ids.push(id);
    }
    let state = coll.encode_state();
    assert!(
        state.len() > 3 * SMALL_BOUND,
        "the collection must be well over the bound: {}",
        state.len()
    );
    s.share_doc(&format!("kbc:{KB}"), &state, by).await.unwrap();
    ids
}

/// The collection state the store holds now.
async fn collection_now(s: &Arc<DocStore>) -> Vec<u8> {
    s.encode_state_and_sv(&format!("kbc:{KB}")).await.unwrap().0
}

/// One member's paged join with `collection_paged`, written from the wire
/// contract alone (ADR-022 Amendment 2), the way a browser client implements
/// it: not from the editor's code, so the two can be compared.
#[derive(Default)]
struct Joiner {
    after: Option<String>,
    digest: Option<String>,
    total: usize,
    held: Vec<u8>,
    served: Vec<String>,
    /// The raw length of each reply.
    pages: Vec<usize>,
    /// Parts that started the collection over after some of it was held.
    restarts: usize,
    /// Whether a part arrived while nodes remained (it must not).
    early_part: bool,
    done: bool,
}

impl Joiner {
    fn request(&self, id: usize) -> serde_json::Value {
        let mut params = serde_json::json!({"kb_id": KB, "paged": true, "collection_paged": true});
        if let Some(a) = &self.after {
            params["after"] = serde_json::json!(a);
        }
        if let Some(d) = &self.digest {
            params["collection_from"] = serde_json::json!({"digest": d, "offset": self.held.len()});
        }
        serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "kb/join", "params": params})
    }

    fn absorb(&mut self, raw: &str) {
        let page = self.pages.len();
        assert!(
            raw.len() <= SMALL_BOUND,
            "page {page} is {} bytes, over the reply bound {SMALL_BOUND}",
            raw.len()
        );
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert!(v["error"].is_null(), "{v}");
        let r = &v["result"];
        assert_eq!(r["collection_paged"], true, "the opt-in is answered: {r}");
        assert!(r.get("collection_state").is_none(), "not on any page: {r}");
        self.pages.push(raw.len());
        for n in r["nodes"].as_array().unwrap() {
            self.served.push(n["id"].as_str().unwrap().to_string());
        }
        let next = r["next_after"].as_str().map(str::to_string);
        if let Some(p) = r.get("collection_part") {
            let offset = p["offset"].as_u64().unwrap() as usize;
            let data = base64_to_update(p["data"].as_str().unwrap()).unwrap();
            if offset == 0 {
                if !self.held.is_empty() {
                    self.restarts += 1;
                }
                self.held = data;
                self.digest = Some(p["digest"].as_str().unwrap().to_string());
                self.total = p["total"].as_u64().unwrap() as usize;
            } else {
                assert_eq!(p["digest"].as_str(), self.digest.as_deref(), "{p}");
                assert_eq!(offset, self.held.len(), "parts follow on: {p}");
                self.held.extend_from_slice(&data);
            }
            assert!(self.held.len() <= self.total, "{p}");
            // While nodes remain a page carries `next_after` and no
            // `collection_more`: a part there came before the nodes ended.
            self.early_part |= next.is_some() && r["collection_more"].is_null();
        }
        if let Some(n) = next.clone() {
            self.after = Some(n);
        }
        let more = next.is_some() || r["collection_more"] == true;
        if !more {
            assert_eq!(self.held.len(), self.total, "complete on the last page");
            let digest = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&self.held));
            assert_eq!(Some(digest), self.digest, "the digest names the bytes");
            self.done = true;
        }
    }
}

#[tokio::test]
async fn a_collection_over_the_reply_bound_is_sent_once_in_parts_that_fit() {
    let s = store(None);
    let bc = test_broadcaster();
    let ids = seed_large_collection(&s).await;
    let mut bob = session_bounded(&s, &bc, BOB, Some(SMALL_BOUND));
    let mut j = Joiner::default();
    for id in 1..200 {
        let raw = call_raw(&mut bob, j.request(id)).await;
        j.absorb(&raw);
        if j.done {
            break;
        }
    }
    assert!(j.done, "the join ends");
    for (k, len) in j.pages.iter().enumerate() {
        assert!(
            *len <= SMALL_BOUND,
            "page {k} is {len} bytes, over {SMALL_BOUND}"
        );
    }
    assert_eq!(j.served, ids, "every node once, in order");
    assert_eq!(j.restarts, 0, "an unchanged collection is sent once");
    assert!(!j.early_part, "the collection follows the nodes");
    assert_eq!(j.held, collection_now(&s).await, "exactly the stored state");
    let coll = KbCollectionDoc::from_bytes(&j.held).unwrap();
    assert_eq!(coll.list_nodes().len(), ids.len());
}

/// Three members join over the same small bound while the owner keeps
/// changing the collection (members added, nodes listed and unlisted) between
/// their pages. A change restarts a member's collection; once the changes
/// stop, every member ends with exactly the collection the store holds, and
/// so with each other's, and no node is served twice.
#[tokio::test]
async fn members_joining_while_the_collection_changes_converge_on_its_final_state() {
    let s = store(None);
    let bc = test_broadcaster();
    let ids = seed_large_collection(&s).await;
    let mut alice = session(&s, &bc, ALICE);
    let mut members: Vec<(Pipe, Joiner)> = [BOB, CAROL, DAVE]
        .iter()
        .map(|m| {
            (
                session_bounded(&s, &bc, m, Some(SMALL_BOUND)),
                Joiner::default(),
            )
        })
        .collect();
    let mut edit = 0usize;
    for round in 0..400 {
        for (k, (pipe, j)) in members.iter_mut().enumerate() {
            // Staggered starts: a member is at a different stage of its join
            // from the others when each change lands.
            if j.done || round < 3 * k {
                continue;
            }
            let raw = call_raw(pipe, j.request(10 + round)).await;
            j.absorb(&raw);
        }
        if members.iter().all(|(_, j)| j.done) {
            break;
        }
        // The owner changes the collection on most rounds, through every
        // member's node pages and well into its collection pages, then stops.
        if round < 80 && round % 3 != 2 {
            edit += 1;
            let msg = match edit % 3 {
                0 => kb_member_msg(
                    "kb/add_member",
                    KB,
                    &format!("SHA256:extra-{edit}"),
                    Some("viewer"),
                ),
                1 => {
                    serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "kb/collection_node_add",
                    "params": {"kb_id": KB, "node_id": format!("y{edit:03}"), "title": "late ".repeat(40)}})
                }
                _ => {
                    serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "kb/collection_node_remove",
                    "params": {"kb_id": KB, "node_id": format!("y{:03}", edit - 1)}})
                }
            };
            let r = call(&mut alice, msg).await;
            assert!(r["error"].is_null(), "edit {edit}: {r}");
        }
    }
    let now = collection_now(&s).await;
    for (k, (_, j)) in members.iter().enumerate() {
        assert!(j.done, "member {k} finished");
        for (p, len) in j.pages.iter().enumerate() {
            assert!(*len <= SMALL_BOUND, "member {k} page {p}: {len} bytes");
        }
        assert_eq!(j.held, now, "member {k} holds the stored collection");
        let mut seen = std::collections::HashSet::new();
        for id in &j.served {
            assert!(seen.insert(id), "member {k}: {id} served twice");
        }
        for id in &ids {
            assert!(seen.contains(id), "member {k}: {id} never served");
        }
        assert!(
            j.restarts > 0,
            "member {k}: no change landed mid-collection"
        );
    }
}

/// A client's cursor is only a hint: a digest that names no state, or an
/// offset past the end, starts the collection over rather than slicing out of
/// range or serving bytes of a different state as if they followed on.
#[tokio::test]
async fn a_cursor_that_does_not_match_the_state_starts_the_collection_over() {
    let s = store(None);
    let bc = test_broadcaster();
    let ids = seed_large_collection(&s).await;
    let state = collection_now(&s).await;
    let real = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&state));
    let last = ids.last().unwrap().clone();
    let mut bob = session_bounded(&s, &bc, BOB, Some(SMALL_BOUND));
    for from in [
        serde_json::json!({"digest": "00".repeat(32), "offset": 100}),
        serde_json::json!({"digest": real, "offset": state.len() + 5}),
        serde_json::json!({"digest": real, "offset": u64::MAX}),
        serde_json::json!({"digest": 7, "offset": "x"}),
    ] {
        let msg = serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "kb/join",
            "params": {"kb_id": KB, "paged": true, "collection_paged": true,
                       "after": last, "collection_from": from}});
        let r = call(&mut bob, msg).await;
        let part = &r["result"]["collection_part"];
        assert_eq!(part["offset"], 0, "{from}: {r}");
        assert_eq!(part["digest"], real.as_str(), "{from}");
        assert_eq!(part["total"], state.len(), "{from}");
    }
    // The right digest and an offset inside the state follow on from it.
    let msg = serde_json::json!({"jsonrpc": "2.0", "id": 4, "method": "kb/join",
        "params": {"kb_id": KB, "paged": true, "collection_paged": true, "after": last,
                   "collection_from": {"digest": real, "offset": 1000}}});
    let r = call(&mut bob, msg).await;
    let part = &r["result"]["collection_part"];
    assert_eq!(part["offset"], 1000, "{r}");
    let data = base64_to_update(part["data"].as_str().unwrap()).unwrap();
    assert_eq!(data, state[1000..1000 + data.len()]);
}

/// Compatibility, both ways round. A client that does not send
/// `collection_paged` gets today's pages: the whole collection on each one and
/// none of the new fields. A join without `paged` is one reply carrying the
/// whole collection, whatever else it asks.
#[tokio::test]
async fn a_join_without_the_opt_in_answers_exactly_as_before() {
    let s = store(Some(CAP));
    let bc = test_broadcaster();
    let mut alice = session(&s, &bc, ALICE);
    share_in_batches(&mut alice).await;
    let state = update_to_base64(&collection_now(&s).await);
    let mut bob = session(&s, &bc, BOB);
    let mut after: Option<String> = None;
    for id in 1..50 {
        let mut params = serde_json::json!({"kb_id": KB, "paged": true});
        if let Some(a) = &after {
            params["after"] = serde_json::json!(a);
        }
        let msg =
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "kb/join", "params": params});
        let r = call(&mut bob, msg).await;
        let res = &r["result"];
        assert_eq!(res["collection_state"], state.as_str(), "on every page");
        for key in ["collection_paged", "collection_part", "collection_more"] {
            assert!(
                res.get(key).is_none(),
                "{key} on an old client's page: {res}"
            );
        }
        match res["next_after"].as_str() {
            Some(n) => after = Some(n.to_string()),
            None => break,
        }
    }
    let msg = serde_json::json!({"jsonrpc": "2.0", "id": 60, "method": "kb/join",
        "params": {"kb_id": KB, "collection_paged": true}});
    let r = call(&mut bob, msg).await;
    assert_eq!(r["result"]["collection_state"], state.as_str(), "{r}");
    assert_eq!(r["result"]["nodes"].as_array().unwrap().len(), NODES);
    assert!(r["result"].get("collection_part").is_none());
}
