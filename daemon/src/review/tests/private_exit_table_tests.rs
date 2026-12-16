//! Every method the daemon serves, on both listeners, attacked from its
//! private-note class (`private_view::Exit`). The names come from the
//! dispatchers' own tables (`collab_handler::routed_method_names`, read from
//! `Method::parse`'s arms, and `private_view::HTTP_METHOD_LISTS`, the
//! listener's), never from a list here: a method added later is attacked
//! here, and fails until it has a class and parameters that reach a note.
//!
//! The estate: `n2`, carrying [`CANARY`] in its body, title, history and a
//! review request, made private by its editor; `n1` open; `n3` in the bin.
//! The attacker is the KB's owner, who did not write `n2` last. For every
//! method:
//! - no answer and no relayed event carries the canary (in any string, or in
//!   the bytes any base64 string decodes to), and no session follows `n2`;
//! - `n2`'s stored state is unchanged;
//! - `Refused`: the answer for `n2` is the answer for a note the KB does not
//!   list; `RefusedWrite`: it is the out-of-scope refusal; `WholeKb`: it is
//!   `collection_unavailable`, and with `n2` open it is not;
//! - for those three, the answer for an open note differs, so the parameters
//!   reach a note and the check is not vacuous; for `RefusedWrite`, the
//!   same write to an open note succeeds ([`ATTACKED_IN`] names the few
//!   whose answer needs a fixture this file does not build);
//! - `Filtered`: the answer is not an error.

use std::collections::{HashMap, HashSet};

use mae_mcp::broadcast::EditorEvent;
use mae_sync::encoding::update_to_base64;
use mae_sync::kb::KbCollectionDoc;
use serde_json::{json, Value};

use super::act_tests::policy;
use super::*;
use crate::collab_handler::tests::{dispatch_as, test_broadcaster};
use crate::private_view::Exit;

const CANARY: &str = "zq7private8canary";
const PRIVATE: &str = "n2";
const OPEN: &str = "n1";
const BINNED: &str = "n3";
const MISSING: &str = "n-never";

/// Methods whose attack needs a fixture this file does not build (a
/// member-signed restore; a KB declaring a map type): each still gets the
/// leak and unchanged-state checks here, and the named test attacks its
/// answer. The sweep checks the named test exists.
const ATTACKED_IN: &[(&str, &str, &str)] = &[
    (
        "kb/history.rollback",
        "collab_handler_history_rollback_tests.rs",
        "a_signed_restore_of_a_private_note_is_refused_and_writes_nothing",
    ),
    (
        "kb/query.floor_model",
        "private_view_tests.rs",
        "a_private_note_answers_every_query_as_a_missing_one",
    ),
];

/// Methods whose answer repeats the `node_id` it was sent, and nothing else
/// of the note: that one field is the caller's input, not the note's.
const ECHOES: &[&str] = &["kb/collection_node_add", "kb/collection_node_remove"];

fn source(file: &str) -> &'static str {
    match file {
        "collab_handler_private_note_tests.rs" => {
            include_str!("../../collab_handler/tests/collab_handler_private_note_tests.rs")
        }
        "private_view_tests.rs" => include_str!("../../tests/private_view_tests.rs"),
        "collab_handler_history_rollback_tests.rs" => {
            include_str!("../../collab_handler/tests/collab_handler_history_rollback_tests.rs")
        }
        _ => panic!("{file}: not a known test file"),
    }
}

fn doc(node: &str) -> String {
    mae_sync::kb_node_doc_name(KB, node)
}

/// The estate, with `n2` private or not, and each node's review request.
struct Estate {
    env: Env,
    requests: HashMap<String, (String, String)>,
}

async fn collab_as(env: &Env, who: &str, method: &str, params: Value) -> Value {
    let msg = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let bc = test_broadcaster();
    let r = dispatch_as(&env.store, &bc, None, Some(who), msg, &mut HashSet::new()).await;
    serde_json::to_value(&r).unwrap()
}

async fn estate(private: bool) -> Estate {
    let env = env().await;
    policy(&env, json!({})).await;
    let editor = env.editor.clone();
    for n in [OPEN, PRIVATE] {
        let text = if n == PRIVATE { CANARY } else { "open" };
        edit_with(&env.store, KB, n, &editor, |d| {
            d.set_body(&format!("{text} body\n"))
        })
        .await;
        edit_with(&env.store, KB, n, &editor, |d| {
            d.set_title(&format!("{text} title"))
        })
        .await;
        for name in ["v1", "v2"] {
            let p = json!({"kb_id": KB, "node_id": n, "name": name});
            let r = collab_as(&env, &editor, "kb/history.checkpoint", p).await;
            assert!(r.get("error").is_none(), "checkpoint {n}: {r}");
            edit_with(&env.store, KB, n, &editor, |d| {
                d.set_body(&format!("{text} {name}\n"))
            })
            .await;
        }
    }
    let mut requests = HashMap::new();
    for n in [OPEN, PRIVATE] {
        let r = request(&env, &editor, &[n]).await.unwrap();
        let rq = r["request_id"].as_str().unwrap().to_string();
        let rev = r["revisions"][0]["revision_id"]
            .as_str()
            .unwrap()
            .to_string();
        requests.insert(n.to_string(), (rq, rev));
    }
    for (n, code) in [(OPEN, "PRO-1"), (PRIVATE, "PRO-2")] {
        let p = json!({"kb_id": KB, "node_id": n, "doc_code": code});
        call(&env, &env.owner, "kb/review.set_code", p)
            .await
            .unwrap();
    }
    let owner = env.owner.clone();
    let p = json!({"kb_id": KB, "node_id": BINNED});
    let r = collab_as(&env, &owner, "kb/collection_node_remove", p).await;
    assert!(r.get("error").is_none(), "bin {BINNED}: {r}");
    if private {
        edit_with(&env.store, KB, PRIVATE, &editor, |d| d.add_tag("private")).await;
    }
    Estate { env, requests }
}

/// Whether `v` carries the canary: in any string, or in the bytes any
/// base64 string decodes to (an update or a state).
fn carries(v: &Value) -> bool {
    names(v, &[])
}

/// Whether `v` holds the canary, or a string equal to one of `ids` (the
/// private note's id, document, code, request and revision): a method that
/// answers about no note, or filters, must not name it.
fn names(v: &Value, ids: &[String]) -> bool {
    use base64::Engine as _;
    match v {
        Value::String(s) => {
            s.contains(CANARY)
                || ids.iter().any(|id| id == s)
                || base64::engine::general_purpose::STANDARD
                    .decode(s)
                    .is_ok_and(|b| b.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()))
        }
        Value::Array(a) => a.iter().any(|x| names(x, ids)),
        Value::Object(o) => o.iter().any(|(k, x)| ids.contains(k) || names(x, ids)),
        _ => false,
    }
}

/// The strings that name the private note itself.
fn private_ids(e: &Estate) -> Vec<String> {
    let mut ids = vec![PRIVATE.to_string(), doc(PRIVATE), "PRO-2".to_string()];
    if let Some((rq, rev)) = e.requests.get(PRIVATE) {
        ids.extend([rq.clone(), rev.clone()]);
    }
    ids
}

/// A node's state as `who` would hold it after one edit of their own: built
/// on the stored state, or on a new node for one the store does not hold.
async fn edited(env: &Env, node: &str, who: &str) -> (Vec<u8>, Vec<u8>) {
    let cid = mae_sync::kb::derive_kb_client_id(who, 0);
    let mut d = match env.store.encode_state(&doc(node)).await {
        Ok(state) => KbNodeDoc::from_bytes_with_client_id(&state, cid).unwrap(),
        Err(_) => KbNodeDoc::new(node, node, "", &[]),
    };
    let update = d.set_body("the attacker's line\n");
    let _ = d.set_tags(&[]);
    (update, d.encode_state())
}

/// The parameters that make `method` reach `node`, an edit made as `who`.
async fn params(e: &Estate, method: &str, node: &str, who: &str) -> Value {
    let env = &e.env;
    let (rq, rev) = e
        .requests
        .get(node)
        .cloned()
        .unwrap_or_else(|| ("rq-never".into(), "rev-never".into()));
    let mut p = json!({
        "kb_id": KB, "node_id": node, "node_ids": [node], "buffer_name": doc(node),
        "doc": doc(node), "query": "body", "seq": 1, "from": 1, "to": 2,
        "request_id": rq, "revision_id": rev, "revision": rev, "confirm": node,
        "name": "attack", "reason": "attack", "doc_code": "PRO-9",
        "effective_at": "2026-12-16T00:00:00.000Z",
        "code": match node { OPEN => "PRO-1", PRIVATE => "PRO-2", _ => "PRO-9" },
    });
    let (update, state) = edited(env, node, who).await;
    let extra = match method {
        "sync/update" | "kb/node_update" => json!({"update": update_to_base64(&update)}),
        "sync/diff" => json!({"state_vector": update_to_base64(&[0])}),
        "sync/awareness" => json!({"state": {"cursor": 1}}),
        "kb/share" => {
            let (coll, _) = env
                .store
                .encode_state_and_sv(&format!("kbc:{KB}"))
                .await
                .unwrap();
            json!({"name": KB, "creator": "owner", "collection_state": update_to_base64(&coll),
                "nodes": [{"id": node, "state": update_to_base64(&state)}]})
        }
        "kb/collection_op" => {
            let (coll, _) = env
                .store
                .encode_state_and_sv(&format!("kbc:{KB}"))
                .await
                .unwrap();
            let mut c = KbCollectionDoc::from_bytes(&coll).unwrap();
            let sv = c.state_vector();
            let _ = c.add_node("n-added", "added");
            json!({"update": update_to_base64(&c.encode_diff(&sv).unwrap())})
        }
        "kb/review.request" => json!({"nodes": [{"node_id": node, "version":
            if node == MISSING { "v-never".to_string() } else { version(env, node).await }}],
            "reason": "attack"}),
        _ => json!({}),
    };
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// Who attacks: the KB's owner, and over HTTPS a listed approver too (a
/// review act refuses a non-approver before it reads anything).
#[derive(Debug, Clone, Copy)]
enum Who {
    Owner,
    Approver,
    /// The private note's latest writer, whose own writes succeed: what it
    /// writes must reach no other session.
    Writer,
}

/// What `method` answers `who` for `node`, the node's id taken out, and
/// whether anything it answered or relayed let `n2` out.
async fn ask(
    e: &Estate,
    http: bool,
    who: Who,
    method: &str,
    node: &str,
    ids: &[String],
) -> (Value, bool) {
    let (v, answered, relayed) = ask_split(e, http, who, method, node, ids).await;
    (v, answered || relayed)
}

/// [`ask`], with what the answer let out apart from what was relayed to
/// another session.
async fn ask_split(
    e: &Estate,
    http: bool,
    who: Who,
    method: &str,
    node: &str,
    ids: &[String],
) -> (Value, bool, bool) {
    let env = &e.env;
    let principal = match who {
        Who::Writer => env.editor.clone(),
        _ => env.owner.clone(),
    };
    let p = params(e, method, node, &principal).await;
    let bc = test_broadcaster();
    // Every event type: a sniffer subscribed to none receives nothing.
    let mut sniff = bc.lock().unwrap().subscribe(4242, vec!["*".to_string()]);
    let mut docs = HashSet::new();
    let answer = if http {
        let principal = match who {
            Who::Approver => super::act_tests::approver(env),
            _ => person(&principal),
        };
        match crate::https_rpc::answer(method, &p, &env.store, &principal, limits()).await {
            Ok(v) => json!({"result": v}),
            Err(e) => json!({"error": {"code": e.code, "message": e.message, "data": e.data}}),
        }
    } else {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": p});
        let r = dispatch_as(&env.store, &bc, None, Some(&principal), msg, &mut docs).await;
        serde_json::to_value(&r).unwrap()
    };
    // A method that echoes the id it was sent: the caller's own input.
    let mut checked = answer.clone();
    if ECHOES.contains(&method) {
        if let Some(r) = checked["result"].as_object_mut() {
            r.remove("node_id");
        }
    }
    let answered = names(&checked, ids) || docs.contains(&doc(PRIVATE));
    let mut relayed = false;
    while let Ok(ev) = sniff.try_recv() {
        relayed |= names(&serde_json::to_value(&ev).unwrap(), &private_ids(e));
        if let EditorEvent::SyncUpdate { buffer_name, .. } = &ev {
            relayed |= *buffer_name == doc(PRIVATE);
        }
    }
    let mut text = answer.to_string().replace(&doc(node), "<doc>");
    if let Some((rq, rev)) = e.requests.get(node) {
        text = text.replace(rq, "<rq>").replace(rev, "<rev>");
    }
    let text = text
        .replace("rq-never", "<rq>")
        .replace("rev-never", "<rev>")
        .replace(&format!("'{node}'"), "'<id>'")
        .replace(&format!("\"{node}\""), "\"<id>\"");
    (serde_json::from_str(&text).unwrap(), answered, relayed)
}

fn kind(v: &Value) -> &str {
    v["error"]["data"]["kind"].as_str().unwrap_or("")
}

fn is_error(v: &Value) -> bool {
    v.get("error").is_some_and(|e| !e.is_null())
}

/// One method attacked by `who`: `Err` names what failed, `Ok(reached)`
/// whether its parameters reached a note (the open-note control).
async fn attack_as(http: bool, who: Who, method: &str, class: Exit) -> Result<bool, String> {
    let e = estate(true).await;
    if let Who::Writer = who {
        let (answer, _, relayed) = ask_split(&e, http, who, method, PRIVATE, &[]).await;
        return match relayed {
            true => Err(format!(
                "{method} as its writer: relayed to another session: {answer}"
            )),
            false => Ok(false),
        };
    }
    let before = e.env.store.encode_state(&doc(PRIVATE)).await.unwrap();
    // A method that answers about no note, or filters, must not even name it;
    // one that refuses may echo the id it was asked about.
    let ids = match class {
        Exit::NoNote | Exit::Filtered => private_ids(&e),
        _ => Vec::new(),
    };
    let (private, out) = ask(&e, http, who, method, PRIVATE, &ids).await;
    let tag = format!("{method} as {who:?}");
    if out {
        return Err(format!("{tag}: the private note left: {private}"));
    }
    if e.env.store.encode_state(&doc(PRIVATE)).await.unwrap() != before {
        return Err(format!("{tag}: the private note was changed: {private}"));
    }
    if ATTACKED_IN.iter().any(|(m, _, _)| *m == method) {
        return Ok(true);
    }
    let fresh = |node: &'static str| async move {
        ask(&estate(true).await, http, who, method, node, &[])
            .await
            .0
    };
    match class {
        Exit::NoNote => Ok(true),
        // A viewer-role approver is refused many listings by role: that
        // answers nothing of the note, and the owner's answer is checked.
        Exit::Filtered if is_error(&private) && matches!(who, Who::Owner) => {
            Err(format!("{tag}: a filtered method refused: {private}"))
        }
        Exit::Filtered => Ok(true),
        Exit::Refused => {
            let missing = fresh(MISSING).await;
            if private != missing {
                return Err(format!("{tag}: private {private} != missing {missing}"));
            }
            Ok(fresh(OPEN).await != missing)
        }
        Exit::RefusedWrite if kind(&private) != "node_not_in_kb" => {
            Err(format!("{tag}: not the out-of-scope refusal: {private}"))
        }
        Exit::RefusedWrite => Ok(!is_error(&fresh(OPEN).await)),
        Exit::WholeKb => {
            let (open, _) = ask(&estate(false).await, http, who, method, PRIVATE, &[]).await;
            if kind(&private) != "collection_unavailable" {
                Err(format!("{tag}: not refused for the KB: {private}"))
            } else if is_error(&open) {
                Err(format!("{tag}: refused with the note open too: {open}"))
            } else {
                Ok(true)
            }
        }
    }
}

/// One method, attacked from its class by every attacker: each check holds
/// for each, and the parameters reach a note for at least one.
async fn attack(http: bool, method: &str, class: Exit) -> Result<(), String> {
    let whos: &[Who] = if http {
        &[Who::Owner, Who::Approver]
    } else {
        &[Who::Owner, Who::Writer]
    };
    let mut reached = false;
    for who in whos {
        reached |= attack_as(http, *who, method, class).await?;
    }
    if reached {
        Ok(())
    } else {
        Err(format!(
            "{method}: the parameters reach no note for any attacker"
        ))
    }
}

/// The oracle finds the canary where it is: in the private note's state.
#[tokio::test]
async fn the_oracle_sees_the_canary_in_a_state() {
    let e = estate(true).await;
    let state = e.env.store.encode_state(&doc(PRIVATE)).await.unwrap();
    assert!(carries(&json!({"state": update_to_base64(&state)})));
    assert!(carries(&json!([format!("x {CANARY} y")])));
    assert!(!carries(
        &json!({"state": update_to_base64(b"nothing here")})
    ));
}

/// Each named test exists where [`ATTACKED_IN`] says.
#[test]
fn every_named_attack_exists() {
    for (m, file, test) in ATTACKED_IN {
        assert!(
            source(file).contains(&format!("async fn {test}(")),
            "{m}: {test} is not in {file}"
        );
    }
}

/// Every collab method the dispatcher routes, from its class.
#[tokio::test]
async fn every_collab_method_keeps_a_private_note_in() {
    let names = crate::collab_handler::routed_method_names();
    assert!(names.len() > 40, "the routed names were read: {names:?}");
    let mut failed = Vec::new();
    for m in &names {
        let class = crate::collab_handler::private_exit_of(m)
            .unwrap_or_else(|| panic!("{m} is routed but has no class"));
        if let Err(e) = attack(false, m, class).await {
            failed.push(e);
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Every HTTP JSON-RPC method the listener knows, from its class.
#[tokio::test]
async fn every_https_method_keeps_a_private_note_in() {
    let mut failed = Vec::new();
    for m in crate::private_view::HTTP_METHOD_LISTS
        .iter()
        .copied()
        .flatten()
    {
        let class = crate::private_view::http_exit(m)
            .unwrap_or_else(|| panic!("{m} is served but has no class"));
        if let Err(e) = attack(true, m, class).await {
            failed.push(e);
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// No class is kept for a method nobody serves.
#[test]
fn every_class_names_a_served_method() {
    let src = include_str!("../../private_view.rs");
    let start = src.find("pub fn http_exit(").unwrap();
    let end = start + src[start..].find("_ => return None").unwrap();
    let served: Vec<&str> = crate::private_view::HTTP_METHOD_LISTS
        .iter()
        .copied()
        .flatten()
        .copied()
        .collect();
    for part in src[start..end].split('"').skip(1).step_by(2) {
        assert!(served.contains(&part), "{part} is classed but not served");
    }
}
