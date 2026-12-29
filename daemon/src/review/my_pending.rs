//! ADR-117 D1: `kb/review.my_pending {cursor?, limit?}`, the caller's own
//! review work across every KB it may read, in one paged list
//! (`docs/verification/fixtures/review-api/my_pending.json`).
//!
//! It takes no `kb_id` and no principal: it answers only about the caller.
//! Each KB passes the gate every review method uses (`gate`, review on); a KB
//! that refuses contributes nothing and is never named. Within a KB the caller
//! sees open requests only where it may read drafts by the rule every read
//! surface uses (not a reader, or on a performer list), so every revision an
//! entry names is one `kb/query.get {revision}` and `kb/review.status` serve
//! to the same token.
//!
//! **Each list mirrors the act's own checks**, so `to_act` never offers what
//! the act would refuse: the performer list (`acts::on_list`), C3's one act
//! per person, the author check over the same set the act checks
//! (`acts::author_verdict`), the required acts before approval, the second
//! factor (`strength::required`) and the signed PDFs before entry into force.
//! A blocked entry gives the first reason that applies: the permanent one
//! (`already_acted`) first, then those an acknowledgement overrides, then
//! those that pass with time or with an upload.
//!
//! Totals cover every page, so each call classifies every open request the
//! caller can see: a scan (`tenant`), and it records nothing.
//!
//! @ai-caution: [security] Answers only about the caller. `waiting_for` names
//! a performer group by its owner's label and a member by the fact of being
//! one; their ids and fingerprints go only to the KB's owner, by the rule
//! `kb/review.policy` uses (`Gated::shows_ids_to`). Never the members of a
//! group.

use std::collections::{BTreeMap, HashMap};

use mae_mcp::protocol::McpError;
use serde_json::{json, Map, Value};

use super::acts::{author_verdict, on_list, Verdict};
use super::methods::OPEN_STATES;
use super::store::{self, Performer, Request, Revision};
use super::{gate, optional_str, page_limit, storage_fault, time, Gated};
use crate::collab_handler::Caller;
use crate::doc_store::DocStore;
use crate::kb_query::KbQueryLimits;
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use crate::storage::StorageError;

/// One member of an open request, read in the request's transaction.
struct Member {
    rev: Revision,
    /// `(act, principal, at)`, in order.
    acts: Vec<(String, String, i64)>,
    /// A current signed PDF is attached.
    signed: bool,
    /// A current rendered PDF is attached (what `approve` binds, B7).
    rendered: bool,
    /// The frozen source's title; `None` when the source does not verify.
    title: Option<String>,
    /// The acts a lowering of its value adds (Amendment 7, K4), in review.
    lowering: Vec<String>,
}

struct Open {
    req: Request,
    members: Vec<Member>,
}

/// One KB's context, shared by every entry it contributes.
struct Kb<'a> {
    id: String,
    title: Option<String>,
    g: Gated,
    who: &'a ValidatedPrincipal,
    /// The KB's second-factor rule refuses this token now.
    stale: bool,
    /// The caller's author verdict on each open revision, by id.
    verdicts: HashMap<String, Verdict>,
}

/// One request's entries, at its paging position.
struct Work {
    kb_id: String,
    ord: i64,
    to_act: Vec<Value>,
    blocked: Vec<Value>,
    waiting: Vec<Value>,
}

impl Work {
    fn is_empty(&self) -> bool {
        self.to_act.is_empty() && self.blocked.is_empty() && self.waiting.is_empty()
    }
}

/// `kb/review.my_pending`.
pub(super) async fn my_pending(
    store: &DocStore,
    who: &ValidatedPrincipal,
    params: &Value,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let after = cursor(params)?;
    let limit = page_limit(params, limits)?;
    let kind = who.kind.as_str();
    // ADR-098 Amendment 1 C1: an unbound subject is a member of nothing,
    // decided by its credential, never by its string against a member list.
    if who.credential == Credential::IdpUnbound {
        return Ok(empty(kind));
    }
    let mut all = Vec::new();
    for kb_id in store.list_collection_ids().await {
        all.extend(kb_work(store, &kb_id, who).await?);
    }
    all.retain(|w| !w.is_empty());
    all.sort_by(|a, b| (&a.kb_id, a.ord).cmp(&(&b.kb_id, b.ord)));
    let totals = totals(&all);
    let rest: Vec<Work> = all
        .into_iter()
        .filter(|w| {
            after
                .as_ref()
                .is_none_or(|(kb, ord)| (&w.kb_id, w.ord) > (kb, *ord))
        })
        .collect();
    let page = &rest[..rest.len().min(limit)];
    let next = (rest.len() > limit)
        .then(|| page.last().map(|w| cursor_of(&w.kb_id, w.ord)))
        .flatten();
    let flat = |f: fn(&Work) -> &Vec<Value>| -> Vec<Value> {
        page.iter().flat_map(|w| f(w).iter().cloned()).collect()
    };
    Ok(json!({
        "kind": kind,
        "to_act": flat(|w| &w.to_act),
        "blocked": flat(|w| &w.blocked),
        "waiting_on_others": flat(|w| &w.waiting),
        "totals": totals,
        "next_cursor": next,
    }))
}

/// The answer with nothing in it, for `kind`.
pub(crate) fn empty(kind: &str) -> Value {
    json!({
        "kind": kind,
        "to_act": [],
        "blocked": [],
        "waiting_on_others": [],
        "totals": {"to_act": 0, "blocked": 0, "waiting_on_others": 0, "blocked_by_reason": {}},
        "next_cursor": null,
    })
}

/// Counts over every page, by the same classification as the lists.
fn totals(all: &[Work]) -> Value {
    let mut by_reason: BTreeMap<&str, usize> = BTreeMap::new();
    for b in all.iter().flat_map(|w| &w.blocked) {
        if let Some(r) = b["reason"].as_str() {
            *by_reason.entry(r).or_default() += 1;
        }
    }
    let n = |f: fn(&Work) -> usize| all.iter().map(f).sum::<usize>();
    json!({
        "to_act": n(|w| w.to_act.len()),
        "blocked": n(|w| w.blocked.len()),
        "waiting_on_others": n(|w| w.waiting.len()),
        "blocked_by_reason": by_reason,
    })
}

const CURSOR_TAG: &str = "mp1.";

/// A position after request `ord` of `kb_id`. A position, not a grant: a KB
/// the caller lost between pages is skipped, and naming any KB in a cursor
/// changes nothing but where the page starts.
fn cursor_of(kb_id: &str, ord: i64) -> String {
    format!("{CURSOR_TAG}{}.{ord}", hex::encode(kb_id))
}

/// The cursor parameter: one [`cursor_of`] wrote, else `invalid_params`.
fn cursor(params: &Value) -> Result<Option<(String, i64)>, McpError> {
    let bad = || McpError::invalid_params("cursor", "cursor is not one this method issued".into());
    let Some(c) = optional_str(params, "cursor").map_err(|_| bad())? else {
        return Ok(None);
    };
    let parsed = c
        .strip_prefix(CURSOR_TAG)
        .and_then(|r| r.split_once('.'))
        .and_then(|(kb, ord)| {
            let canonical = ord.bytes().all(|b| b.is_ascii_digit()) && !ord.starts_with('0');
            let ord = ord.parse::<i64>().ok().filter(|_| canonical)?;
            let kb = String::from_utf8(hex::decode(kb).ok()?).ok()?;
            (!kb.is_empty()).then_some((kb, ord))
        });
    parsed.map(Some).ok_or_else(bad)
}

/// One KB's requests, classified. A KB whose gate refuses, or where the caller
/// may not read drafts, contributes nothing.
async fn kb_work(
    store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
) -> Result<Vec<Work>, McpError> {
    let Ok(g) = gate(store, kb_id, Some(&who.principal), true).await else {
        return Ok(Vec::new());
    };
    let caller = Caller::signed_in(who);
    // A reader who acts on nothing sees nothing, unless it reads drafts: then
    // the requests whose every member is unserved (ADR-113 Amendment 9 D4).
    let drafts_only = g.reader(caller) && !g.lists_performer(caller);
    if drafts_only && !g.draft_reader(caller) {
        return Ok(Vec::new());
    }
    let kb = kb_id.to_string();
    let open = store
        .review_read(move |c| {
            let open = read_open(c, &kb)?;
            if !drafts_only {
                return Ok(open);
            }
            let served = super::store::served_nodes(c, &kb)?;
            let unserved = |o: &Open| o.members.iter().all(|m| !served.contains(&m.rev.node_id));
            Ok(open.into_iter().filter(unserved).collect())
        })
        .await
        .map_err(storage_fault)?;
    if open.is_empty() {
        return Ok(Vec::new());
    }
    let mut verdicts = HashMap::new();
    for m in open.iter().flat_map(|o| &o.members) {
        let v = author_verdict(store, &m.rev, who).await?;
        verdicts.insert(m.rev.revision_id.clone(), v);
    }
    let name = crate::collab_handler::listed_kb_name(store, kb_id, &g.coll).await;
    let stale = super::strength::required(store, &g.policy, who).is_err();
    let kb = Kb {
        id: kb_id.to_string(),
        title: (!name.is_empty()).then_some(name),
        g,
        who,
        stale,
        verdicts,
    };
    Ok(open.iter().map(|o| classify(&kb, o)).collect())
}

/// Every open request of `kb` with its members, oldest first.
fn read_open(c: &sqlite::Connection, kb: &str) -> Result<Vec<Open>, StorageError> {
    let mut out = Vec::new();
    for req in store::open_requests(c, kb, 0, i64::MAX as usize)? {
        let mut members = Vec::new();
        for rev in store::request_revisions(c, &req.request_id)? {
            let src = store::source(c, kb, &rev.source_sha256)?;
            let title = super::published_anchors::verified(
                &rev.source_sha256,
                &rev.version,
                src.as_deref(),
            )
            .map(|n| n.title);
            let lowering = if rev.state == "in_review" {
                super::classification::lowering_acts(c, &rev)?
            } else {
                Vec::new()
            };
            members.push(Member {
                lowering,
                acts: store::timed_acts(c, &rev.revision_id)?,
                signed: super::attach_store::current(c, &rev.revision_id, "signed_pdf")?.is_some(),
                rendered: super::attach_store::current(c, &rev.revision_id, "rendered_pdf")?
                    .is_some(),
                title,
                rev,
            });
        }
        out.push(Open { req, members });
    }
    Ok(out)
}

/// One request's entries: per member, in the request's order, review then
/// approve then a signed PDF; then the request's entry into force; and each
/// member the caller filed or wrote, with what it waits for.
fn classify(kb: &Kb<'_>, o: &Open) -> Work {
    let mut w = Work {
        kb_id: kb.id.clone(),
        ord: o.req.ord,
        to_act: Vec::new(),
        blocked: Vec::new(),
        waiting: Vec::new(),
    };
    for m in &o.members {
        if m.rev.state == "in_review" {
            review_entry(kb, o, m, &mut w);
            approve_entry(kb, o, m, &mut w);
        } else if m.rev.state == "approved" {
            attach_entry(kb, o, m, &mut w);
        }
    }
    publish_entry(kb, o, &mut w);
    for m in &o.members {
        waiting_entry(kb, o, m, &mut w);
    }
    w
}

/// What stands between the caller and one act, as the act checks it.
#[derive(Default)]
struct Bars {
    /// C3: the caller performed an act on this revision already.
    already: bool,
    /// The author check over the set the act checks; `None`: not checked.
    author: Option<Verdict>,
    /// The KB forbids self-approval (ADR-124 D5): no acknowledgement passes
    /// the author check, so the entry offers none.
    forbid: bool,
    /// The required acts still to come first.
    awaiting: Vec<String>,
    /// The second-factor rule refuses this token now.
    stale: bool,
    /// The KB requires the approval to bind a rendered PDF, and none is attached.
    no_rendered: bool,
    /// A member lacks its signed PDF.
    no_pdf: bool,
}

impl Bars {
    /// The first reason that applies, with the parameter that overrides it.
    fn reason(&self, agent: bool) -> Option<(&'static str, Option<&'static str>)> {
        Some(if agent {
            ("agent_forbidden", None)
        } else if self.already {
            ("already_acted", None)
        } else if self.author == Some(Verdict::Author) {
            (
                "author_of_revision",
                (!self.forbid).then_some("acknowledge_self_approval"),
            )
        } else if self.author == Some(Verdict::Unknown) {
            (
                "authors_unknown",
                (!self.forbid).then_some("acknowledge_unknown_authors"),
            )
        } else if !self.awaiting.is_empty() {
            ("awaiting_prior_act", None)
        } else if self.stale {
            ("reauthentication_required", None)
        } else if self.no_rendered {
            ("rendered_pdf_required", None)
        } else if self.no_pdf {
            ("signed_pdf_required", None)
        } else {
            return None;
        })
    }
}

/// One act the caller is listed for.
struct Act<'a> {
    capacity: &'static str,
    method: &'static str,
    because: Value,
    /// The revision acted on; `None` for the whole request.
    member: Option<&'a Member>,
    bars: Bars,
    turn_since: Option<i64>,
}

/// The fields every entry shares. An entry for a whole request has its
/// revision fields null and lists the members in `revisions`.
fn head(kb: &Kb<'_>, o: &Open, m: Option<&Member>) -> Map<String, Value> {
    let mut e = json!({
        "kb_id": kb.id,
        "kb_title": kb.title,
        "request_id": o.req.request_id,
        "set_name": o.req.set_name,
        "revision_id": m.map(|m| &m.rev.revision_id),
        "node_id": m.map(|m| &m.rev.node_id),
        "doc_code": m.and_then(|m| m.rev.doc_code.as_ref()),
        "title": m.and_then(|m| m.title.as_ref()),
    });
    if m.is_none() {
        let revs: Vec<Value> = o
            .members
            .iter()
            .map(|m| {
                json!({ "revision_id": m.rev.revision_id, "node_id": m.rev.node_id,
                    "doc_code": m.rev.doc_code, "title": m.title })
            })
            .collect();
        e["revisions"] = json!(revs);
    }
    match e {
        Value::Object(map) => map,
        _ => unreachable!("json! of an object literal"),
    }
}

/// `to_act` when nothing bars the act, else `blocked` with the first reason.
fn place(kb: &Kb<'_>, o: &Open, a: Act<'_>, w: &mut Work) {
    let mut e = head(kb, o, a.member);
    e.insert("capacity".into(), json!(a.capacity));
    e.insert("method".into(), json!(a.method));
    e.insert("because".into(), a.because);
    e.insert("requested_at".into(), json!(time(o.req.created_at)));
    let agent = kb.who.kind != PrincipalKind::Person;
    match a.bars.reason(agent) {
        None => {
            e.insert("turn_since".into(), json!(a.turn_since.map(time)));
            w.to_act.push(Value::Object(e));
        }
        Some((reason, acknowledge)) => {
            e.insert("reason".into(), json!(reason));
            if reason == "awaiting_prior_act" {
                e.insert("awaiting".into(), json!(a.bars.awaiting));
            }
            e.insert("acknowledge".into(), json!(acknowledge));
            w.blocked.push(Value::Object(e));
        }
    }
}

/// Why `list` names the caller, by the rule the acts use: by name, else by
/// the first listed group its token carries. `None`: not listed.
fn because(kb: &Kb<'_>, list: &[Performer]) -> Option<Value> {
    let caller = Caller::signed_in(kb.who);
    if !on_list(list, caller) {
        return None;
    }
    let named = list
        .iter()
        .any(|p| matches!(p, Performer::Member(m) if *m == kb.who.principal));
    if named {
        return Some(json!({ "via": "named" }));
    }
    let group = list.iter().find_map(|p| match p {
        Performer::Group(g) if caller.groups.contains(g) => Some(g),
        _ => None,
    })?;
    let label = kb.g.policy.group_labels.get(group);
    Some(json!({ "via": "group", "group": group, "label": label }))
}

/// The caller's verdict over `revs`, as `author_gate` refuses: an author on
/// any member first, then authors unknown on any.
fn verdict_over<'r>(kb: &Kb<'_>, revs: impl IntoIterator<Item = &'r Revision>) -> Verdict {
    let mut out = Verdict::Clear;
    for r in revs {
        match kb.verdicts.get(&r.revision_id).copied() {
            Some(Verdict::Author) => return Verdict::Author,
            Some(Verdict::Clear) => {}
            Some(Verdict::Unknown) | None => out = Verdict::Unknown,
        }
    }
    out
}

/// The required acts other than `approved`, in the policy's order, then
/// those a lowering of `m`'s value adds (Amendment 7, K4).
fn before_approval<'k>(kb: &'k Kb<'_>, m: &'k Member) -> Vec<&'k String> {
    let required = &kb.g.policy.required_acts;
    required
        .iter()
        .chain(m.lowering.iter().filter(|a| !required.contains(a)))
        .filter(|a| *a != "approved")
        .collect()
}

fn acted(m: &Member, principal: &str) -> bool {
    m.acts.iter().any(|(_, p, _)| p == principal)
}

/// `kb/review.act` for a listed reviewer, while a required act other than
/// `approved` is one nobody has performed. Due from the request. Once someone
/// has performed it, `act` would still take another reviewer's, but nothing
/// waits for it, so it is no turn and is not listed.
fn review_entry(kb: &Kb<'_>, o: &Open, m: &Member, w: &mut Work) {
    let Some(because) = because(kb, &kb.g.policy.reviewers) else {
        return;
    };
    let outstanding = before_approval(kb, m)
        .into_iter()
        .any(|a| !m.acts.iter().any(|(k, _, _)| k == a));
    if !outstanding {
        return;
    }
    let bars = Bars {
        forbid: kb.g.policy.forbid_self_approval,
        already: acted(m, &kb.who.principal),
        author: Some(verdict_over(kb, [&m.rev])),
        ..Bars::default()
    };
    let act = Act {
        capacity: "review",
        method: "kb/review.act",
        because,
        member: Some(m),
        bars,
        turn_since: Some(o.req.created_at),
    };
    place(kb, o, act, w);
}

/// Whether approving `m` completes a set that enters into force on approval
/// by act, so `approve` checks the author over every member (`completing_set`).
fn completes_on_approval(o: &Open, m: &Member) -> bool {
    o.req.in_force_on_approval
        && o.members
            .iter()
            .all(|x| x.rev.revision_id == m.rev.revision_id || x.rev.state == "approved")
        && !o
            .members
            .iter()
            .any(|x| x.rev.approval_record == "signed_pdf")
}

/// `kb/review.approve` for a listed approver. Its turn starts with the
/// request, or with the last act approval waited for.
fn approve_entry(kb: &Kb<'_>, o: &Open, m: &Member, w: &mut Work) {
    let Some(because) = because(kb, &kb.g.policy.approvers) else {
        return;
    };
    let me = &kb.who.principal;
    let before = before_approval(kb, m);
    // As `approve` counts them: each by someone other than the approver.
    let awaiting = before
        .iter()
        .filter(|a| !m.acts.iter().any(|(k, p, _)| k == **a && p != me))
        .map(|a| (*a).clone())
        .collect();
    let author = if completes_on_approval(o, m) {
        verdict_over(kb, o.members.iter().map(|x| &x.rev))
    } else {
        verdict_over(kb, [&m.rev])
    };
    let last = m
        .acts
        .iter()
        .filter(|(k, _, _)| before.contains(&k))
        .map(|(_, _, at)| *at)
        .max();
    let bars = Bars {
        forbid: kb.g.policy.forbid_self_approval,
        already: acted(m, me),
        author: Some(author),
        awaiting,
        stale: kb.stale,
        no_rendered: kb.g.policy.approval_requires_rendered_pdf && !m.rendered,
        no_pdf: false,
    };
    let act = Act {
        capacity: "approve",
        method: "kb/review.approve",
        because,
        member: Some(m),
        bars,
        turn_since: Some(last.unwrap_or(o.req.created_at)),
    };
    place(kb, o, act, w);
}

/// `kb/review.attach_signed_pdf` on an approved revision whose record of
/// approval is the signed PDF and which has none yet. When it would complete a
/// set that enters into force on its last PDF, the author check covers every
/// member (`completing_members`).
fn attach_entry(kb: &Kb<'_>, o: &Open, m: &Member, w: &mut Work) {
    if m.rev.approval_record != "signed_pdf" || m.signed {
        return;
    }
    let Some(because) = because(kb, &kb.g.policy.approvers) else {
        return;
    };
    let completes = o.req.in_force_on_approval
        && o.members.iter().all(|x| x.rev.state == "approved")
        && o.members.iter().all(|x| {
            x.rev.revision_id == m.rev.revision_id
                || x.rev.approval_record != "signed_pdf"
                || x.signed
        });
    let bars = Bars {
        forbid: kb.g.policy.forbid_self_approval,
        author: completes.then(|| verdict_over(kb, o.members.iter().map(|x| &x.rev))),
        stale: kb.stale,
        ..Bars::default()
    };
    let act = Act {
        capacity: "publish",
        method: "kb/review.attach_signed_pdf",
        because,
        member: Some(m),
        bars,
        turn_since: m.rev.approved_at,
    };
    place(kb, o, act, w);
}

/// `kb/review.enter_into_force` once every member is approved, for a listed
/// approver: one entry for the request. Its turn starts with the last approval.
fn publish_entry(kb: &Kb<'_>, o: &Open, w: &mut Work) {
    if !o.members.iter().all(|m| m.rev.state == "approved") {
        return;
    }
    let Some(because) = because(kb, &kb.g.policy.approvers) else {
        return;
    };
    let bars = Bars {
        forbid: kb.g.policy.forbid_self_approval,
        author: Some(verdict_over(kb, o.members.iter().map(|m| &m.rev))),
        stale: kb.stale,
        no_pdf: o
            .members
            .iter()
            .any(|m| m.rev.approval_record == "signed_pdf" && !m.signed),
        ..Bars::default()
    };
    let act = Act {
        capacity: "publish",
        method: "kb/review.enter_into_force",
        because,
        member: None,
        bars,
        turn_since: o.members.iter().filter_map(|m| m.rev.approved_at).max(),
    };
    place(kb, o, act, w);
}

/// A member the caller filed (`requester`) or wrote (`author`), with the acts
/// still outstanding on it.
fn waiting_entry(kb: &Kb<'_>, o: &Open, m: &Member, w: &mut Work) {
    if !OPEN_STATES.contains(&m.rev.state.as_str()) {
        return;
    }
    let role = if o.req.requester == kb.who.principal {
        "requester"
    } else if kb.verdicts.get(&m.rev.revision_id) == Some(&Verdict::Author) {
        "author"
    } else {
        return;
    };
    let mut e = head(kb, o, Some(m));
    e.insert("as".into(), json!(role));
    e.insert("requested_at".into(), json!(time(o.req.created_at)));
    e.insert("waiting_for".into(), json!(outstanding(kb, o, m)));
    w.waiting.push(Value::Object(e));
}

/// What `m` still waits for, in the order the acts require: the acts before
/// approval (due from the request), approval (due once they are done), or,
/// once approved, entry into force (due once the whole set is approved).
fn outstanding(kb: &Kb<'_>, o: &Open, m: &Member) -> Vec<Value> {
    let p = &kb.g.policy;
    if m.rev.state != "in_review" {
        let ready = o.members.iter().all(|x| x.rev.state == "approved");
        let last = o.members.iter().filter_map(|x| x.rev.approved_at).max();
        return vec![due(kb, "publish", &p.approvers, last.filter(|_| ready))];
    }
    let done = |a: &String| m.acts.iter().any(|(k, _, _)| k == a);
    let before = before_approval(kb, m);
    let mut out: Vec<Value> = before
        .iter()
        .filter(|a| !done(a))
        .map(|_| due(kb, "review", &p.reviewers, Some(o.req.created_at)))
        .collect();
    let last = m
        .acts
        .iter()
        .filter(|(k, _, _)| before.contains(&k))
        .map(|(_, _, at)| *at)
        .max()
        .unwrap_or(o.req.created_at);
    let ready = before.iter().all(|a| done(a));
    out.push(due(kb, "approve", &p.approvers, ready.then_some(last)));
    out
}

/// One outstanding act: its performers as the policy names them (an id or a
/// fingerprint only to the KB's owner), and since when it has been due.
fn due(kb: &Kb<'_>, capacity: &str, list: &[Performer], since: Option<i64>) -> Value {
    let owner = kb.g.shows_ids_to(&kb.who.principal);
    let performers: Vec<Value> = list
        .iter()
        .map(|x| match x {
            Performer::Group(id) => json!({
                "group": owner.then_some(id),
                "label": kb.g.policy.group_labels.get(id),
            }),
            Performer::Member(fp) => json!({ "member": owner.then_some(fp) }),
        })
        .collect();
    json!({ "capacity": capacity, "performers": performers, "since": since.map(time) })
}
