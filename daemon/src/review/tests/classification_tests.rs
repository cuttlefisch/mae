//! ADR-113 Amendment 7 (K6): the classification value, through the methods a
//! client calls. Values reach the nodes as CRDT updates, the way any peer
//! writes them, never through a method that could validate them first. Each
//! test names the declared mutant it kills (`mutants/review-classification.toml`).

use std::collections::HashMap;

use mae_sync::kb::KbNodeDoc;
use serde_json::{json, Value};

use super::act_tests::{approver, as_, policy, signed_in};
use super::*;
use crate::oauth_self_issue::PrincipalKind;

/// The vocabulary node (C11): a node of the KB like any other.
pub(super) const VOCAB: &str = "n3";
pub(super) const KEY: &str = "classification";

/// Review on with group lists, every approval putting its set in force, and
/// classification on under `KEY`, its list in `VOCAB`; `extra` on top.
pub(super) async fn classified(env: &Env, extra: Value) {
    let mut p = json!({"in_force_on_approval": true, "classification_key": KEY,
        "vocabulary_node": VOCAB});
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    policy(env, p).await;
}

/// The node's properties with `key` set to `value`, or removed for `None`.
pub(super) fn with_prop(doc: &mut KbNodeDoc, key: &str, value: Option<&str>) -> Vec<u8> {
    let mut props: HashMap<String, String> = doc.properties();
    match value {
        Some(v) => props.insert(key.to_string(), v.to_string()),
        None => props.remove(key),
    };
    doc.set_properties(&props)
}

/// `who` writes `key` on `node` as a CRDT update (a peer's write).
pub(super) async fn write(env: &Env, node: &str, who: &str, key: &str, value: Option<&str>) {
    let (k, v) = (key.to_string(), value.map(str::to_string));
    edit_with(&env.store, KB, node, who, move |d| {
        with_prop(d, &k, v.as_deref())
    })
    .await;
}

/// Request `node` at its current version as the editor.
pub(super) async fn submit(env: &Env, node: &str) -> Result<Value, McpError> {
    request(env, &env.editor, &[node]).await
}

pub(super) fn revision_id(r: &Value) -> String {
    r["revisions"][0]["revision_id"]
        .as_str()
        .unwrap()
        .to_string()
}

pub(super) async fn approve(env: &Env, revision: &str) -> Result<Value, McpError> {
    as_(
        env,
        &approver(env),
        "kb/review.approve",
        json!({"kb_id": KB, "revision_id": revision}),
    )
    .await
}

/// The KB's owner as a person on the approver list: who approves the
/// vocabulary node (K5).
pub(super) fn owner_approver(env: &Env) -> ValidatedPrincipal {
    signed_in(&env.owner, &["approvers"], PrincipalKind::Person)
}

/// `revision` approved by `who`.
pub(super) async fn approve_as(
    env: &Env,
    who: &ValidatedPrincipal,
    revision: &str,
) -> Result<Value, McpError> {
    let p = json!({"kb_id": KB, "revision_id": revision});
    as_(env, who, "kb/review.approve", p).await
}

/// Request and approve `node`, which then enters into force; the vocabulary
/// node by its owner (K5), any other by a listed approver.
pub(super) async fn publish(env: &Env, node: &str) -> String {
    let id = revision_id(&submit(env, node).await.unwrap());
    let a = if node == VOCAB {
        approve_as(env, &owner_approver(env), &id).await
    } else {
        approve(env, &id).await
    }
    .unwrap();
    assert_eq!(a["revision_state"], "in_force", "{a}");
    id
}

/// Draft `list` in the vocabulary node and approve it.
pub(super) async fn approve_list(env: &Env, list: &str) {
    write(
        env,
        VOCAB,
        &env.editor.clone(),
        &format!("{KEY}_all"),
        Some(list),
    )
    .await;
    publish(env, VOCAB).await;
}

/// `kb/review.in_force`'s `marking` for `node`.
pub(super) async fn marking(env: &Env, node: &str) -> Value {
    let r = call(env, &env.viewer, "kb/review.in_force", json!({"kb_id": KB}))
        .await
        .unwrap();
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["node_id"] == node)
        .map_or(Value::Null, |row| row["marking"].clone())
}

/// The versions the node's history holds.
pub(super) async fn history_len(env: &Env, node: &str) -> usize {
    env.store.history_list(KB, node).await.unwrap().len()
}

pub(super) fn refusal(r: Result<Value, McpError>) -> Value {
    match r {
        Ok(v) => panic!("expected a refusal, got {v}"),
        Err(e) => e.data.as_deref().cloned().unwrap(),
    }
}

/// K6.1: an undeclared value is refused at request, with node, field and value,
/// and before anything is frozen; a value approved at request and dropped from
/// the list since is refused at approve; a missing value is refused only with
/// `classification_required` on, at request and at approve. Kills
/// `request-unchecked`, `request-precheck-skipped`, `approve-unchecked` and
/// `required-ignored`.
#[tokio::test]
async fn an_undeclared_value_is_refused_at_request_and_again_at_approve() {
    let env = env().await;
    classified(&env, json!({})).await;
    approve_list(&env, "public internal restricted").await;
    let editor = env.editor.clone();

    write(&env, "n1", &editor, KEY, Some("secret")).await;
    let frozen_before = history_len(&env, "n1").await;
    let d = refusal(submit(&env, "n1").await);
    assert_eq!(d["kind"], "vocabulary_violation", "{d}");
    assert_eq!(
        (
            d["node_id"].as_str(),
            d["field"].as_str(),
            d["value"].as_str()
        ),
        (Some("n1"), Some(KEY), Some("secret"))
    );
    assert_eq!(
        history_len(&env, "n1").await,
        frozen_before,
        "nothing frozen"
    );

    // Declared at request, dropped from the list before approval.
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    let rev = revision_id(&submit(&env, "n1").await.unwrap());
    approve_list(&env, "public restricted").await;
    let d = refusal(approve(&env, &rev).await);
    assert_eq!(
        (d["kind"].as_str(), d["value"].as_str()),
        (Some("vocabulary_violation"), Some("internal")),
        "{d}"
    );
    assert_eq!(marking(&env, "n1").await, Value::Null, "nothing in force");

    // No value: passes while not required, refused once required.
    let open = submit(&env, "n2").await.unwrap();
    policy(&env, json!({"classification_required": true})).await;
    let d = refusal(approve(&env, &revision_id(&open)).await);
    assert_eq!(
        (d["kind"].as_str(), d["node_id"].as_str()),
        (Some("classification_missing"), Some("n2")),
        "{d}"
    );
    let w = json!({"kb_id": KB, "request_id": open["request_id"], "reason": "relabel"});
    call(&env, &editor, "kb/review.withdraw", w).await.unwrap();
    assert_eq!(
        refusal(submit(&env, "n2").await)["kind"],
        "classification_missing"
    );
}

/// K6.2: a list drafted in the vocabulary node's working copy, or requested
/// and not yet approved, grants nothing; of two editors' concurrent additions,
/// each is unusable until a revision carrying it is approved. Kills
/// `unapproved-list-counts`.
#[tokio::test]
async fn a_drafted_list_grants_nothing_until_its_revision_is_approved() {
    let env = env().await;
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    // Two editors, from the same state, each add a value (distinct clients).
    let name = mae_sync::kb_node_doc_name(KB, VOCAB);
    let base = env.store.encode_state(&name).await.unwrap();
    let all = format!("{KEY}_all");
    for (who, client, list) in [
        (env.editor.clone(), 801, "public internal secret"),
        (fp("second-editor"), 802, "public internal confidential"),
    ] {
        let mut d = KbNodeDoc::from_bytes_with_client_id(&base, client).unwrap();
        let u = with_prop(&mut d, &all, Some(list));
        env.store
            .apply_update(
                &name,
                &u,
                None,
                crate::doc_editors::Attribution::Principal(&who),
            )
            .await
            .unwrap();
    }
    let editor = env.editor.clone();
    for v in ["secret", "confidential"] {
        write(&env, "n1", &editor, KEY, Some(v)).await;
        assert_eq!(
            refusal(submit(&env, "n1").await)["kind"],
            "vocabulary_violation",
            "{v}"
        );
    }
    // Requested, not approved: still nothing.
    let vocab_rev = revision_id(&submit(&env, VOCAB).await.unwrap());
    for v in ["secret", "confidential"] {
        write(&env, "n1", &editor, KEY, Some(v)).await;
        assert_eq!(
            refusal(submit(&env, "n1").await)["kind"],
            "vocabulary_violation",
            "{v}"
        );
    }
    approve_as(&env, &owner_approver(&env), &vocab_rev)
        .await
        .unwrap();
    let merged = KbNodeDoc::from_bytes(&env.store.encode_state(&name).await.unwrap())
        .unwrap()
        .properties()[&all]
        .clone();
    let declared: Vec<&str> = ["secret", "confidential"]
        .into_iter()
        .filter(|v| merged.split_whitespace().any(|x| x == *v))
        .collect();
    assert_eq!(
        declared.len(),
        1,
        "one concurrent write wins the key: {merged:?}"
    );
    for v in ["secret", "confidential"] {
        write(&env, "n1", &editor, KEY, Some(v)).await;
        let declared = merged.split_whitespace().any(|x| x == v);
        let r = submit(&env, "n1").await;
        assert_eq!(r.is_ok(), declared, "{v} under {merged:?}: {r:?}");
        if let Ok(ok) = r {
            approve(&env, &revision_id(&ok)).await.unwrap();
        }
    }
}

/// K6.3: an editor, a reviewer who is not the owner, and an agent (the owner's
/// own, and another member's) each try every classification field: all
/// refused, the policy unchanged; the owner as a person sets them and reads
/// them back. Kills `agent-sets-classification`.
#[tokio::test]
async fn only_the_owner_as_a_person_sets_the_classification_fields() {
    let env = env().await;
    policy(&env, json!({})).await;
    let fields = [
        json!({"classification_key": "Marking"}),
        json!({"classification_required": true}),
        json!({"classification_lowering_acts": ["reviewed"]}),
        json!({"vocabulary_node": VOCAB}),
    ];
    let callers = [
        (
            signed_in(&env.editor, &["editors"], PrincipalKind::Person),
            "role_forbidden",
        ),
        (
            signed_in(&env.viewer, &["reviewers"], PrincipalKind::Person),
            "role_forbidden",
        ),
        (
            signed_in(&env.owner, &[], PrincipalKind::Agent),
            "agent_forbidden",
        ),
        (
            signed_in(&env.editor, &[], PrincipalKind::Agent),
            "role_forbidden",
        ),
    ];
    for f in &fields {
        for (who, want) in &callers {
            let mut p = f.clone();
            p["kb_id"] = json!(KB);
            let r = as_(&env, who, "kb/review.set_policy", p).await;
            assert_eq!(err_kind(r), *want, "{f} by {}", who.principal);
        }
    }
    let before = policy_read(&env).await;
    assert_eq!(
        (
            &before["classification_key"],
            &before["classification_required"],
            &before["classification_lowering_acts"],
            &before["vocabulary_node"]
        ),
        (&Value::Null, &json!(false), &json!([]), &Value::Null),
        "the defaults, unchanged: {before}"
    );
    let bad = json!({"kb_id": KB, "vocabulary_node": "not-a-node"});
    assert_eq!(
        err_kind(call(&env, &env.owner, "kb/review.set_policy", bad).await),
        "invalid_params"
    );
    let mut all = json!({"kb_id": KB});
    for f in &fields {
        all.as_object_mut()
            .unwrap()
            .extend(f.as_object().unwrap().clone());
    }
    // Required with no approved list would refuse every node: refused.
    assert_eq!(
        err_kind(call(&env, &env.owner, "kb/review.set_policy", all.clone()).await),
        "invalid_params"
    );
    all["classification_required"] = json!(false);
    let set = call(&env, &env.owner, "kb/review.set_policy", all)
        .await
        .unwrap();
    assert!(set["event_id"].is_string(), "a policy_changed event: {set}");
    let after = policy_read(&env).await;
    assert_eq!(
        (
            &after["classification_key"],
            &after["classification_required"],
            &after["classification_lowering_acts"],
            &after["vocabulary_node"]
        ),
        (
            &json!("marking"),
            &json!(false),
            &json!(["reviewed"]),
            &json!(VOCAB)
        ),
        "{after}"
    );
}

async fn policy_read(env: &Env) -> Value {
    call(env, &env.owner, "kb/review.policy", json!({"kb_id": KB}))
        .await
        .unwrap()["policy"]
        .clone()
}

/// K6.4: lowering a value in force needs the stricter policy's extra act;
/// raising needs none; each change is a new revision, and the superseded one
/// keeps its recorded value. Kills `lowering-ignored`.
#[tokio::test]
async fn lowering_a_value_is_judged_under_the_stricter_policy() {
    let env = env().await;
    classified(&env, json!({"classification_lowering_acts": ["reviewed"]})).await;
    approve_list(&env, "public internal restricted").await;
    let editor = env.editor.clone();
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    let first = publish(&env, "n1").await;
    // Raised: no review needed.
    write(&env, "n1", &editor, KEY, Some("restricted")).await;
    let raised = publish(&env, "n1").await;
    assert_eq!(marking(&env, "n1").await, json!("restricted"));
    // Lowered: approve waits for the review.
    write(&env, "n1", &editor, KEY, Some("public")).await;
    let lowered = revision_id(&submit(&env, "n1").await.unwrap());
    assert_eq!(
        err_kind(approve(&env, &lowered).await),
        "invalid_transition"
    );
    assert_eq!(
        marking(&env, "n1").await,
        json!("restricted"),
        "still in force"
    );
    let reviewer = signed_in(&env.owner, &["reviewers"], PrincipalKind::Person);
    as_(
        &env,
        &reviewer,
        "kb/review.act",
        json!({"kb_id": KB, "revision_id": lowered, "act": "reviewed"}),
    )
    .await
    .unwrap();
    approve(&env, &lowered).await.unwrap();
    assert_eq!(marking(&env, "n1").await, json!("public"));
    let recorded = env
        .store
        .review_read(move |c| {
            Ok((
                crate::review::store::marking(c, &first)?,
                crate::review::store::marking(c, &raised)?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(
        recorded,
        (Some("internal".into()), Some("restricted".into()))
    );
}

/// K6.6: the value in force is the one frozen and recorded, whatever the
/// working copy says since; a restore from history brings that version's
/// value back; the frozen source round-trips byte for byte with it. Kills
/// `marking-not-reported`.
#[tokio::test]
async fn the_frozen_value_survives_edits_and_a_restore_returns_it() {
    let env = env().await;
    classified(&env, json!({})).await;
    approve_list(&env, "public internal").await;
    let editor = env.editor.clone();
    write(&env, "n1", &editor, KEY, Some("internal")).await;
    let rev = publish(&env, "n1").await;
    write(&env, "n1", &editor, KEY, Some("public")).await;
    assert_eq!(marking(&env, "n1").await, json!("internal"));

    let id = rev.clone();
    let src = env
        .store
        .review_read(move |c| {
            let r = crate::review::store::revision(c, KB, &id)?.unwrap();
            Ok((
                crate::review::store::source(c, KB, &r.source_sha256)?.unwrap(),
                r.history_seq,
            ))
        })
        .await
        .unwrap();
    let (bytes, seq) = src;
    let node = mae_sync::kb::history::decode_content(&bytes).unwrap();
    assert_eq!(node.properties[KEY], "internal");
    assert_eq!(
        mae_sync::kb::history::encode_content(&node),
        bytes,
        "byte for byte"
    );

    // Restore the frozen version over the working copy, as seen from a later
    // named version (a restore names a version before the latest).
    env.store
        .history_name(KB, "n1", "relabelled".into(), None, false)
        .await
        .unwrap()
        .unwrap();
    let versions = env.store.history_list(KB, "n1").await.unwrap();
    let target = versions
        .iter()
        .find(|v| v.seq == seq)
        .unwrap()
        .node()
        .unwrap()
        .unwrap();
    let who = Identity::generate("restorer");
    let op = mae_sync::rollback_op::RollbackOp {
        kb_id: KB.into(),
        node_id: "n1".into(),
        seq,
        base_seq: versions.last().unwrap().seq,
        author: who.fingerprint(),
        epoch: 0,
        issued_at: 1_800_000_000,
    };
    let request = mae_sync::kb::history::RestoreRequest {
        sig: op.sign(&who.secret_bytes()),
        author_pubkey: who.public().to_bytes(),
        op,
    };
    env.store
        .history_rollback(KB, "n1", &target, request)
        .await
        .unwrap();
    let name = mae_sync::kb_node_doc_name(KB, "n1");
    let restored = KbNodeDoc::from_bytes(&env.store.encode_state(&name).await.unwrap()).unwrap();
    assert_eq!(
        restored.properties()[KEY],
        "internal",
        "the version's value"
    );
    // The restore is the daemon's own write, so its authors are unknown (A3).
    let id = revision_id(&submit(&env, "n1").await.unwrap());
    let p = json!({"kb_id": KB, "revision_id": id, "acknowledge_unknown_authors": true,
        "override_reason": "restored from history"});
    as_(&env, &approver(&env), "kb/review.approve", p)
        .await
        .unwrap();
    assert_eq!(marking(&env, "n1").await, json!("internal"));
}

/// A small deterministic generator (xorshift64*), so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const POOL: [&str; 4] = ["public", "internal", "restricted", "secret"];

/// K6.7, a property over random sequences: value changes on two pages, list
/// changes, and request-then-approve with a list change between them. Every
/// request and approval succeeds exactly when the oracle (the value against
/// the list approved at that moment) says it may, and at the end no revision
/// in force holds a value outside the list approved at its approval. Kills
/// `membership-unchecked`.
#[tokio::test]
async fn no_revision_enters_force_with_a_value_outside_its_approved_list() {
    for seed in [0x9E37_79B9_7F4A_7C15u64, 7, 0xDEAD_BEEF, 1_234_567] {
        let env = env().await;
        classified(&env, json!({})).await;
        let editor = env.editor.clone();
        let mut rng = Rng(seed);
        let mut list: Vec<&str> = Vec::new(); // nothing approved yet
        let mut value: HashMap<&str, Option<&str>> = HashMap::new();
        let mut in_force: HashMap<&str, (String, Vec<&str>)> = HashMap::new();
        let pick_list = |rng: &mut Rng| -> Vec<&'static str> {
            let mut l: Vec<&str> = POOL.iter().copied().filter(|_| rng.below(2) == 0).collect();
            if l.is_empty() {
                l.push(POOL[rng.below(POOL.len())]);
            }
            l
        };
        for step in 0..24 {
            let page = ["n1", "n2"][rng.below(2)];
            match rng.below(3) {
                0 => {
                    let v = [None, Some(POOL[rng.below(POOL.len())])][rng.below(2)];
                    write(&env, page, &editor, KEY, v).await;
                    value.insert(page, v);
                }
                1 => {
                    list = pick_list(&mut rng);
                    approve_list(&env, &list.join(" ")).await;
                }
                _ => {
                    let v = value.get(page).copied().flatten();
                    let ok = |l: &[&str]| v.is_none_or(|v| l.contains(&v));
                    let r = submit(&env, page).await;
                    assert_eq!(
                        r.is_ok(),
                        ok(&list),
                        "seed {seed} step {step} request {v:?} {list:?}: {r:?}"
                    );
                    let Ok(r) = r else { continue };
                    if rng.below(2) == 0 {
                        list = pick_list(&mut rng);
                        approve_list(&env, &list.join(" ")).await;
                    }
                    let rev = revision_id(&r);
                    let a = approve(&env, &rev).await;
                    assert_eq!(
                        a.is_ok(),
                        ok(&list),
                        "seed {seed} step {step} approve {v:?} {list:?}: {a:?}"
                    );
                    if a.is_ok() {
                        in_force.insert(page, (rev, list.clone()));
                    } else {
                        let w = json!({"kb_id": KB, "request_id": r["request_id"], "reason": "x"});
                        call(&env, &editor, "kb/review.withdraw", w).await.unwrap();
                    }
                }
            }
        }
        each_in_force_within_its_list(&env, seed, &in_force).await;
    }
}

/// K6.7's end state: each page's value in force is the one recorded at its
/// approval, and in the list approved with it.
async fn each_in_force_within_its_list(
    env: &Env,
    seed: u64,
    in_force: &HashMap<&str, (String, Vec<&str>)>,
) {
    for (page, (rev, approved_with)) in in_force {
        let shown = marking(env, page).await;
        let id = rev.clone();
        let recorded = env
            .store
            .review_read(move |c| crate::review::store::marking(c, &id))
            .await
            .unwrap();
        assert_eq!(shown, json!(recorded), "seed {seed} {page}");
        if let Some(m) = recorded {
            assert!(
                approved_with.contains(&m.as_str()),
                "seed {seed} {page}: {m} not in {approved_with:?}"
            );
        }
    }
}

/// A store an earlier release left (the policy and revision tables without
/// Amendment 7's columns) opens with classification off and no recorded
/// values. Kills `migration-skipped`.
#[test]
fn an_earlier_store_upgrades_with_classification_off() {
    let c = sqlite::Connection::open(":memory:").unwrap();
    c.execute(
        "CREATE TABLE kb_review_policy (kb_id TEXT PRIMARY KEY, review_enabled INTEGER NOT NULL,
         in_force_on_approval INTEGER NOT NULL, required_acts TEXT NOT NULL,
         approval_record TEXT NOT NULL, code_prefixes TEXT NOT NULL,
         reviewers TEXT NOT NULL DEFAULT '[]', approvers TEXT NOT NULL DEFAULT '[]',
         draft_readers TEXT NOT NULL DEFAULT '[]', group_labels TEXT NOT NULL DEFAULT '{}',
         approval_requires_rendered_pdf INTEGER NOT NULL DEFAULT 0,
         approval_requires_mfa INTEGER NOT NULL DEFAULT 0, reauth_max_age_secs INTEGER);
         INSERT INTO kb_review_policy (kb_id, review_enabled, in_force_on_approval, required_acts,
           approval_record, code_prefixes) VALUES ('kb', 1, 0, '[\"approved\"]', 'act', '[]');
         CREATE TABLE kb_review_revisions (ord INTEGER PRIMARY KEY AUTOINCREMENT,
           revision_id TEXT NOT NULL UNIQUE, kb_id TEXT NOT NULL, node_id TEXT NOT NULL,
           request_id TEXT NOT NULL, doc_code TEXT, rev_no INTEGER, source_sha256 TEXT NOT NULL,
           version TEXT NOT NULL, cutoff_wal INTEGER NOT NULL, history_seq INTEGER NOT NULL,
           state TEXT NOT NULL, doc_type TEXT, template_id TEXT, template_sha256 TEXT,
           approval_record TEXT NOT NULL, replaces TEXT, created_by TEXT NOT NULL,
           created_by_kind TEXT NOT NULL, created_at INTEGER NOT NULL, approved_at INTEGER,
           in_force_since INTEGER, ended_at INTEGER);
         INSERT INTO kb_review_revisions (revision_id, kb_id, node_id, request_id, source_sha256,
           version, cutoff_wal, history_seq, state, approval_record, created_by, created_by_kind,
           created_at) VALUES ('rv-1', 'kb', 'n1', 'rq-1', 'aa', 'v', 1, 1, 'in_force', 'act',
           'p', 'person', 0);",
    )
    .unwrap();
    crate::review::store::ensure_schema(&c).unwrap();
    let p = crate::review::store::policy(&c, "kb").unwrap();
    assert!(p.review_enabled, "the row survives");
    assert_eq!(
        (
            &p.classification_key,
            p.classification_required,
            &p.classification_lowering_acts,
            &p.vocabulary_node
        ),
        (&None, false, &Vec::<String>::new(), &None)
    );
    assert_eq!(crate::review::store::marking(&c, "rv-1").unwrap(), None);
    crate::review::store::set_marking(&c, "rv-1", Some("internal")).unwrap();
    assert_eq!(
        crate::review::store::marking(&c, "rv-1")
            .unwrap()
            .as_deref(),
        Some("internal")
    );
    // And it is idempotent.
    crate::review::store::ensure_schema(&c).unwrap();
}
