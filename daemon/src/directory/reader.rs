//! Answering a read under a directory grant, on the HTTPS listener only.
//!
//! A validated identity-provider token reads a KB through a grant when its
//! own principal is not admitted to that KB and a grant names its exact
//! `(iss, sub)`. The request is then answered under a **directory principal**
//! ([`super::principal`]) whose credential is [`Credential::Directory`]: no
//! groups (so no draft, review or approver list reaches it through a group),
//! no sign-in, and the kind `agent`, so nothing that requires a person, review
//! above all, admits it. Its role, `viewer` at most, comes from
//! `member_role`'s one decision.
//!
//! The listener asks this module only for the read methods
//! ([`READ_METHODS`]), the live site and an attachment download. Every other
//! method sees the caller's own principal, as before.

use crate::collab_handler::{check_kb_read_access, AccessDecision};
use crate::doc_store::DocStore;
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};
use mae_sync::kb::Transport;

/// The `kb/query.*` methods a directory grant answers: reads of one KB's
/// content. `my_kbs` is merged separately ([`with_directory_kbs`]); the
/// caller's own wrapped key, review, history, the bin and every write are
/// never answered under a grant.
pub const READ_METHODS: &[&str] = &[
    "kb/query.agenda",
    "kb/query.capabilities",
    "kb/query.floor_model",
    "kb/query.get",
    "kb/query.graph",
    "kb/query.health",
    "kb/query.links",
    "kb/query.list",
    "kb/query.neighborhood",
    "kb/query.resolve",
    "kb/query.revisions",
    "kb/query.search",
    "kb/query.titles",
];

/// The `(iss, sub)` a validated token may read under through a grant: an
/// identity-provider sign-in, bound to a key or not, whatever the binding's
/// kind. A daemon-issued token never is.
///
/// @ai-caution: [security] Binding a key never removes a grant's reads
/// (ADR-117 Amendment 1, as amended 2026-12-14): a grant is the sign-in's own
/// `(iss, sub)`, read-only, and the key adds nothing to it. Do not bring back
/// a kind condition here; what a person may do beyond reading is decided at
/// the act, never by withholding reads.
pub fn eligible(vp: &ValidatedPrincipal) -> Option<(&str, &str)> {
    let sign_in = match vp.credential {
        Credential::IdpUnbound | Credential::IdpBound => true,
        Credential::SelfIssued | Credential::Directory => false,
    };
    let named = !vp.issuer.is_empty() && !vp.subject.is_empty();
    (sign_in && named).then_some((vp.issuer.as_str(), vp.subject.as_str()))
}

/// The directory principal `vp` would read under, if it is eligible.
pub fn as_reader(vp: &ValidatedPrincipal) -> Option<ValidatedPrincipal> {
    let (issuer, subject) = eligible(vp)?;
    Some(ValidatedPrincipal {
        principal: super::principal(issuer, subject),
        audience: vp.audience.clone(),
        expires_at: vp.expires_at,
        issuer: issuer.to_string(),
        subject: subject.to_string(),
        credential: Credential::Directory,
        kind: PrincipalKind::Agent,
        sign_in: None,
    })
}

/// The principal to answer a read of `kb_id` under, when it is a directory
/// grant's: `None` when the caller reads under its own principal (a member
/// keeps its own role, editor or owner included), when nothing grants it, or
/// when no grants are configured.
pub async fn read_as(
    store: &DocStore,
    vp: &ValidatedPrincipal,
    kb_id: &str,
) -> Option<ValidatedPrincipal> {
    store.directory_active().then_some(())?;
    let reader = as_reader(vp)?;
    if vp.credential == Credential::IdpBound && admitted(store, kb_id, &vp.principal).await {
        return None;
    }
    admitted(store, kb_id, &reader.principal)
        .await
        .then_some(())?;
    Some(reader)
}

/// Whether `principal` reads `kb_id`: `Allow` only. A refusal comes back as
/// `Ok(Deny)`, so `is_ok()` would count it as admitted.
async fn admitted(store: &DocStore, kb_id: &str, principal: &str) -> bool {
    matches!(
        check_kb_read_access(store, kb_id, Some(principal), Transport::Hub).await,
        Ok(AccessDecision::Allow)
    )
}

/// `params.kb_id`, when a read method names one.
pub fn kb_of<'a>(method: &str, params: &'a serde_json::Value) -> Option<&'a str> {
    if !READ_METHODS.contains(&method) {
        return None;
    }
    params.get("kb_id").and_then(|v| v.as_str())
}

/// `kb/query.my_kbs`'s answer with the KBs a grant reaches added, each marked
/// `"via": "directory"`. A KB the caller already lists under its own
/// principal keeps that entry.
pub async fn with_directory_kbs(
    store: &DocStore,
    vp: &ValidatedPrincipal,
    own: serde_json::Value,
    limits: crate::kb_query::KbQueryLimits,
) -> serde_json::Value {
    let Some(reader) = as_reader(vp).filter(|_| store.directory_active()) else {
        return own;
    };
    let caller = crate::collab_handler::Caller::signed_in(&reader);
    let params = serde_json::Value::Null;
    let via = crate::kb_query::dispatch("kb/query.my_kbs", &params, store, caller, limits).await;
    let Ok(via) = via else {
        return own;
    };
    merge(own, via)
}

fn merge(mut own: serde_json::Value, via: serde_json::Value) -> serde_json::Value {
    let kb_id = |e: &serde_json::Value| e.get("kb_id").and_then(|v| v.as_str()).map(String::from);
    let listed: std::collections::BTreeSet<String> = own["kbs"]
        .as_array()
        .map(|a| a.iter().filter_map(kb_id).collect())
        .unwrap_or_default();
    let mut added: Vec<serde_json::Value> = via["kbs"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| kb_id(e).is_some_and(|k| !listed.contains(&k)))
        .map(|mut e| {
            e["via"] = "directory".into();
            e
        })
        .collect();
    if added.is_empty() {
        return own;
    }
    let Some(kbs) = own.get_mut("kbs").and_then(|v| v.as_array_mut()) else {
        return own;
    };
    kbs.append(&mut added);
    kbs.sort_by_key(|e| kb_id(e).unwrap_or_default());
    own
}
