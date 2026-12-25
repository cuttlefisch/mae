//! ADR-022 Amendment 1, client side: a paged join folds into one `KbJoined`, a
//! batched share reports once with the whole share's count, and the request
//! cap comes from the daemon's `initialize` answer.

use super::*;

fn node(id: &str) -> serde_json::Value {
    let state = mae_sync::kb::KbNodeDoc::new(id, id, "body", &[]).encode_state();
    serde_json::json!({"id": id, "state": mae_sync::encoding::update_to_base64(&state)})
}

fn page(id: u64, nodes: &[&str], next_after: Option<&str>) -> serde_json::Value {
    let coll = mae_sync::kb::KbCollectionDoc::new_owned("kp", "", "");
    let mut v = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": {
        "kb_id": "kp",
        "collection_state": mae_sync::encoding::update_to_base64(&coll.encode_state()),
        "nodes": nodes.iter().map(|n| node(n)).collect::<Vec<_>>(),
    }});
    if let Some(n) = next_after {
        v["result"]["next_after"] = serde_json::json!(n);
    }
    v
}

/// Run one response through `handle_response` with a fresh context; the
/// follow-ups it queued.
fn respond(
    val: &serde_json::Value,
    kind: PendingResponseKind,
    tx: &mpsc::Sender<CollabEvent>,
) -> Vec<JoinFollowUp> {
    let mut pages = Vec::new();
    let mut shared = Vec::new();
    handle_response(
        val,
        kind,
        tx,
        &mut shared,
        &mut std::collections::HashMap::new(),
        &mut KbCryptoCtx {
            content_keys: &mut std::collections::HashMap::new(),
            op_sets: &mut std::collections::HashMap::new(),
            node_to_kb: &mut std::collections::HashMap::new(),
            seen_ops: &mut std::collections::HashMap::new(),
            kb_collections: &mut std::collections::HashMap::new(),
            signing_identity: None,
            pending_collection_ops: &mut Vec::new(),
            pending_join_pages: &mut pages,
        },
    );
    pages
}

#[tokio::test]
async fn a_paged_join_emits_one_kb_joined_with_every_page_in_order() {
    let (tx, mut rx) = mpsc::channel(8);
    let kb_id = "kp".to_string();
    let first = respond(
        &page(1, &["a", "b"], Some("b")),
        PendingResponseKind::KbJoin {
            kb_id: kb_id.clone(),
        },
        &tx,
    );
    assert!(
        rx.try_recv().is_err(),
        "nothing is reported before the last page"
    );
    let [next] = <[JoinFollowUp; 1]>::try_from(first).expect("one follow-up");
    assert_eq!(next.progress.after.as_deref(), Some("b"));

    let second = respond(
        &page(2, &["c"], Some("c")),
        PendingResponseKind::KbJoinPage {
            kb_id: kb_id.clone(),
            progress: next.progress,
        },
        &tx,
    );
    let [next] = <[JoinFollowUp; 1]>::try_from(second).expect("one follow-up");
    assert!(rx.try_recv().is_err());

    let last = respond(
        &page(3, &["d"], None),
        PendingResponseKind::KbJoinPage {
            kb_id,
            progress: next.progress,
        },
        &tx,
    );
    assert!(last.is_empty(), "the last page queues nothing");
    match rx.try_recv().unwrap() {
        CollabEvent::KbJoined { nodes, .. } => {
            let ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(ids, ["a", "b", "c", "d"]);
        }
        other => panic!("expected KbJoined, got {other:?}"),
    }
}

#[tokio::test]
async fn a_refusal_on_a_later_page_reports_the_join_as_denied() {
    let (tx, mut rx) = mpsc::channel(8);
    let denied = serde_json::json!({"jsonrpc": "2.0", "id": 2,
        "error": {"code": -32603, "message": "not a member of KB 'kp'"}});
    let progress = JoinProgress {
        acc: vec![node("a")],
        ..JoinProgress::default()
    };
    let q = respond(
        &denied,
        PendingResponseKind::KbJoinPage {
            kb_id: "kp".into(),
            progress,
        },
        &tx,
    );
    assert!(q.is_empty());
    match rx.try_recv().unwrap() {
        CollabEvent::Error { message } => assert!(message.contains("join denied"), "{message}"),
        other => panic!("expected the join's denial, got {other:?}"),
    }
}

#[tokio::test]
async fn a_batched_share_reports_once_with_the_whole_count() {
    let (tx, mut rx) = mpsc::channel(8);
    let ok = |id: u64, n: u64| {
        serde_json::json!({"jsonrpc": "2.0", "id": id,
        "result": {"kb_id": "kp", "shared": true, "node_count": n, "collection_state": ""}})
    };
    respond(
        &ok(1, 3),
        PendingResponseKind::KbShareBatch {
            kb_id: "kp".into(),
            last: None,
        },
        &tx,
    );
    assert!(rx.try_recv().is_err(), "an earlier batch reports nothing");
    respond(
        &ok(2, 2),
        PendingResponseKind::KbShareBatch {
            kb_id: "kp".into(),
            last: Some(5),
        },
        &tx,
    );
    match rx.try_recv().unwrap() {
        CollabEvent::KbShared { node_count, .. } => assert_eq!(node_count, 5),
        other => panic!("expected KbShared, got {other:?}"),
    }
}

#[tokio::test]
async fn a_failed_earlier_share_batch_is_reported() {
    let (tx, mut rx) = mpsc::channel(8);
    let err = serde_json::json!({"jsonrpc": "2.0", "id": 1,
        "error": {"code": -32600, "message": "too large", "data": {"kind": "request_too_large"}}});
    respond(
        &err,
        PendingResponseKind::KbShareBatch {
            kb_id: "kp".into(),
            last: None,
        },
        &tx,
    );
    match rx.try_recv().unwrap() {
        CollabEvent::Error { message } => {
            assert!(message.contains("Failed to share KB"), "{message}")
        }
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn the_request_cap_comes_from_initialize_or_defaults_to_ten_mib() {
    let with = serde_json::json!({"result": {"limits": {"max_frame_bytes": 15_029_592}}});
    assert_eq!(daemon_request_cap_of(Some(&with)), 15_029_592);
    let without = serde_json::json!({"result": {"serverInfo": {}}});
    assert_eq!(
        daemon_request_cap_of(Some(&without)),
        mae_mcp::MAX_MESSAGE_SIZE
    );
    assert_eq!(daemon_request_cap_of(None), mae_mcp::MAX_MESSAGE_SIZE);
}

// ADR-022 Amendment 2 (#1010): the collection state once, in parts.

use mae_sync::collection_paging::{collection_part, CollectionCursor};
use mae_sync::kb::{KbCollectionDoc, Role};

/// A model of the daemon's paged join, to drive the editor's real fold and
/// its real next-page request: nodes in id order within `room`, then the
/// collection through the same `collection_part` the daemon cuts it with. It
/// reads the collection afresh on every page, as the daemon does.
struct ModelHub {
    coll: KbCollectionDoc,
    room: usize,
}

impl ModelHub {
    fn answer(&self, req: &serde_json::Value) -> serde_json::Value {
        let p = &req["params"];
        assert_eq!(p["paged"], true);
        assert_eq!(p["collection_paged"], true, "the editor asks for parts");
        let after = p["after"].as_str();
        let from = CollectionCursor::from_json(&p["collection_from"]);
        let (mut nodes, mut used, mut next_after) = (Vec::new(), 0, None);
        for (id, _) in self.coll.list_nodes() {
            if after.is_some_and(|a| id.as_str() <= a) {
                continue;
            }
            let entry = node(&id);
            let cost = entry.to_string().len();
            if !nodes.is_empty() && used + cost > self.room {
                next_after = nodes.last().map(|n: &serde_json::Value| n["id"].clone());
                break;
            }
            used += cost;
            nodes.push(entry);
        }
        let mut r = serde_json::json!({"kb_id": "kp", "collection_paged": true});
        if next_after.is_none() {
            let state = self.coll.encode_state();
            let part = collection_part(
                &state,
                from.as_ref(),
                self.room - used.min(self.room),
                nodes.is_empty(),
            );
            let complete = part.as_ref().is_some_and(|p| p.completes());
            if let Some(part) = part {
                r["collection_part"] = part.to_json();
            }
            if !complete {
                r["collection_more"] = serde_json::json!(true);
                next_after = nodes
                    .last()
                    .map(|n| n["id"].clone())
                    .or_else(|| after.map(|a| serde_json::json!(a)));
            }
        }
        if let Some(n) = next_after {
            r["next_after"] = n;
        }
        r["nodes"] = serde_json::Value::Array(nodes);
        serde_json::json!({"jsonrpc": "2.0", "id": req["id"], "result": r})
    }
}

fn large_collection(nodes: usize) -> KbCollectionDoc {
    let mut coll = KbCollectionDoc::new_owned("kp", "SHA256:owner", "owner");
    for i in 0..nodes {
        let _ = coll.add_node(
            &format!("n{i:03}"),
            &format!("{i} {}", "title ".repeat(30 + i % 17)),
        );
    }
    coll
}

/// One editor joining the model hub: the request it sends next, or the
/// join it ended with.
enum Member {
    Next(serde_json::Value, PendingResponseKind),
    Joined(Vec<u8>, Vec<String>),
}

fn first_request(id: u64) -> Member {
    let req = mae_sync::wire::kb_join_page_request(id, "kp", &[], None, None);
    Member::Next(req, PendingResponseKind::KbJoin { kb_id: "kp".into() })
}

/// Answer one member's pending request and advance it.
fn step(
    hub: &ModelHub,
    m: Member,
    id: u64,
    tx: &mpsc::Sender<CollabEvent>,
    rx: &mut mpsc::Receiver<CollabEvent>,
    restarts: &mut usize,
) -> Member {
    let Member::Next(req, kind) = m else { return m };
    let reply = hub.answer(&req);
    let held = req["params"]["collection_from"]["offset"]
        .as_u64()
        .unwrap_or(0);
    if held > 0 && reply["result"]["collection_part"]["offset"] == 0 {
        *restarts += 1;
    }
    let mut follow = respond(&reply, kind, tx);
    match follow.pop() {
        Some(next) => {
            assert!(follow.is_empty());
            assert!(
                rx.try_recv().is_err(),
                "nothing reported before the last page"
            );
            let req = next_page_request(id, &next, &[]);
            let kind = PendingResponseKind::KbJoinPage {
                kb_id: next.kb_id,
                progress: next.progress,
            };
            Member::Next(req, kind)
        }
        None => match rx.try_recv().unwrap() {
            CollabEvent::KbJoined {
                collection_state,
                nodes,
                ..
            } => Member::Joined(collection_state, nodes.into_iter().map(|n| n.id).collect()),
            other => panic!("expected KbJoined, got {other:?}"),
        },
    }
}

#[tokio::test]
async fn a_collection_in_parts_is_reassembled_into_the_join() {
    let hub = ModelHub {
        coll: large_collection(60),
        room: 2048,
    };
    let state = hub.coll.encode_state();
    assert!(state.len() > 4 * hub.room, "precondition: {}", state.len());
    let (tx, mut rx) = mpsc::channel(8);
    let mut m = first_request(1);
    for id in 2..500 {
        m = step(&hub, m, id, &tx, &mut rx, &mut 0);
        if let Member::Joined(coll, ids) = &m {
            assert_eq!(coll, &state, "exactly the hub's collection state");
            let want: Vec<String> = hub.coll.list_nodes().into_iter().map(|(i, _)| i).collect();
            assert_eq!(ids, &want, "every node once, in order");
            return;
        }
    }
    panic!("the join did not end");
}

/// Three editors join while the collection changes between their pages: a
/// member added, a node listed, a node unlisted. Each ends with exactly the
/// collection as it stands after the last change, and no node twice.
#[tokio::test]
async fn three_editors_joining_while_the_collection_changes_converge() {
    let mut hub = ModelHub {
        coll: large_collection(50),
        room: 1800,
    };
    let (tx, mut rx) = mpsc::channel(8);
    let mut members: Vec<Member> = (0..3).map(|k| first_request(10 * k + 1)).collect();
    let (mut edits, mut restarts) = (0, 0);
    for round in 0..2000u64 {
        for (k, slot) in members.iter_mut().enumerate() {
            if round < 4 * k as u64 {
                continue; // staggered: each is mid-join at a different stage
            }
            let m = std::mem::replace(slot, Member::Joined(Vec::new(), Vec::new()));
            *slot = step(
                &hub,
                m,
                1000 + round * 3 + k as u64,
                &tx,
                &mut rx,
                &mut restarts,
            );
        }
        if members.iter().all(|m| matches!(m, Member::Joined(..))) {
            break;
        }
        if round < 60 && round % 4 != 3 {
            edits += 1;
            let _ = match edits % 3 {
                0 => hub
                    .coll
                    .upsert_member(&format!("SHA256:m{edits}"), "m", Role::Viewer),
                1 => hub
                    .coll
                    .add_node(&format!("z{edits:03}"), &"late ".repeat(20)),
                _ => hub.coll.remove_node(&format!("n{:03}", edits)),
            };
        }
    }
    let now = hub.coll.encode_state();
    for (k, m) in members.iter().enumerate() {
        let Member::Joined(coll, ids) = m else {
            panic!("member {k} did not finish")
        };
        assert_eq!(coll, &now, "member {k} holds the final collection");
        let unique: std::collections::HashSet<&String> = ids.iter().collect();
        assert_eq!(
            unique.len(),
            ids.len(),
            "member {k} got a node twice: {ids:?}"
        );
    }
    assert!(restarts > 0, "a change must have landed mid-collection");
}

/// An old daemon ignores `collection_paged` and sends the whole collection on
/// every page: the editor adopts the last page's, as before.
#[tokio::test]
async fn against_an_old_daemon_the_last_pages_collection_is_adopted() {
    let (tx, mut rx) = mpsc::channel(8);
    let older = large_collection(3).encode_state();
    let newer = large_collection(5).encode_state();
    let with = |id: u64, nodes: &[&str], next: Option<&str>, coll: &[u8]| {
        let mut v = page(id, nodes, next);
        v["result"]["collection_state"] =
            serde_json::json!(mae_sync::encoding::update_to_base64(coll));
        v
    };
    let [next] = <[JoinFollowUp; 1]>::try_from(respond(
        &with(1, &["a"], Some("a"), &older),
        PendingResponseKind::KbJoin { kb_id: "kp".into() },
        &tx,
    ))
    .unwrap();
    let req = next_page_request(2, &next, &[]);
    assert!(
        req["params"].get("collection_from").is_none(),
        "no part held: {req}"
    );
    let kind = PendingResponseKind::KbJoinPage {
        kb_id: "kp".into(),
        progress: next.progress,
    };
    assert!(respond(&with(2, &["b"], None, &newer), kind, &tx).is_empty());
    match rx.try_recv().unwrap() {
        CollabEvent::KbJoined {
            collection_state, ..
        } => assert_eq!(collection_state, newer),
        other => panic!("expected KbJoined, got {other:?}"),
    }
}

/// A join that ends before its collection arrived whole, or whose parts do
/// not follow on, fails: it is never adopted with no collection.
#[tokio::test]
async fn a_collection_that_does_not_arrive_whole_fails_the_join() {
    let state = large_collection(40).encode_state();
    let first = collection_part(&state, None, 1500, true).unwrap();
    for (name, parts) in [
        ("ends early", vec![first.clone()]),
        (
            "a gap",
            vec![first.clone(), {
                let mut p = collection_part(
                    &state,
                    Some(&CollectionCursor {
                        digest: first.digest.clone(),
                        offset: first.data.len(),
                    }),
                    1500,
                    true,
                )
                .unwrap();
                p.offset += 1;
                p
            }],
        ),
        (
            "altered bytes",
            vec![{
                let mut p = collection_part(&state, None, state.len() * 2, true).unwrap();
                p.data[3] ^= 0x40;
                p
            }],
        ),
    ] {
        let (tx, mut rx) = mpsc::channel(8);
        let mut kind = PendingResponseKind::KbJoin { kb_id: "kp".into() };
        let n = parts.len();
        let mut outcome = None;
        for (k, part) in parts.into_iter().enumerate() {
            let mut r = serde_json::json!({"kb_id": "kp", "nodes": [], "collection_paged": true,
                "collection_part": part.to_json()});
            if k + 1 < n {
                r["collection_more"] = serde_json::json!(true);
            }
            let reply = serde_json::json!({"jsonrpc": "2.0", "id": k, "result": r});
            match respond(&reply, kind, &tx).pop() {
                Some(next) => {
                    kind = PendingResponseKind::KbJoinPage {
                        kb_id: next.kb_id,
                        progress: next.progress,
                    }
                }
                None => {
                    outcome = Some(rx.try_recv().unwrap());
                    break;
                }
            }
        }
        match outcome.unwrap_or_else(|| panic!("{name}: the join must end")) {
            CollabEvent::Error { message } => {
                assert!(
                    message.contains("did not arrive whole"),
                    "{name}: {message}"
                )
            }
            other => panic!("{name}: expected the join to fail, got {other:?}"),
        }
    }
}

/// A reply that owes no parts (a reader's join, ADR-113 Amendment 5, which
/// carries no collection at all) is handled exactly as before the opt-in: it
/// is reported, not failed for a collection that never arrived.
#[tokio::test]
async fn a_reply_that_owes_no_parts_is_handled_as_before() {
    let (tx, mut rx) = mpsc::channel(8);
    let reader = serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
        "kb_id": "kp", "nodes": [], "review_enabled": true, "published_view_only": true}});
    let q = respond(
        &reader,
        PendingResponseKind::KbJoin { kb_id: "kp".into() },
        &tx,
    );
    assert!(q.is_empty());
    match rx.try_recv().unwrap() {
        CollabEvent::KbJoined {
            collection_state,
            nodes,
            ..
        } => assert!(collection_state.is_empty() && nodes.is_empty()),
        other => panic!("expected the reader's join, got {other:?}"),
    }
}
