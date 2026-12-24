//! ADR-113 Amendment 7: the classification value of a revision.
//!
//! - K1: one value per node, the property the policy's `classification_key`
//!   names (ASCII case ignored, as Org reads property names); a key written
//!   twice is refused, even with one value. Values match exactly, case
//!   sensitively, after trimming whitespace.
//! - K2: checked at `request`, at `approve` and at entry into force against
//!   the KB's **last approved** list: the `<KEY>_ALL` property of the
//!   vocabulary node's latest revision that is `approved` or `in_force` (C11).
//!   Its working copy counts for nothing, so a list drafted there grants
//!   nothing until approved. The vocabulary node itself holds the list and is
//!   not checked against it.
//!   The vocabulary node is requested on its own, so no page in its set is
//!   judged against the list its revision replaces, and the policy's key and
//!   vocabulary node stay while a request is open.
//! - K4: a lowering is judged under the stricter policy: it needs the
//!   policy's `classification_lowering_acts` on top of `required_acts`.
//!
//! @ai-caution: [review] Read the list from an approved revision's frozen
//! source only, never from the vocabulary node's working copy: any editor,
//! and any agent, can write that, and the list is what bounds the value.

use std::collections::HashMap;

use mae_mcp::protocol::McpError;
use mae_sync::kb::MaterializedNode;

use super::store::{self, Policy, Revision};
use crate::storage::StorageError;

/// The states in which a vocabulary revision's list is the KB's list.
const APPROVED: &[&str] = &["approved", "in_force"];

/// Every value `props` holds under `key`, ignoring ASCII case, trimmed, one
/// per spelling, in key order. K1: more than one is refused, even when they
/// agree.
fn values_of(props: &HashMap<String, String>, key: &str) -> Vec<String> {
    let mut found: Vec<(&String, &String)> = props
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .collect();
    found.sort();
    found
        .into_iter()
        .map(|(_, v)| v.trim().to_string())
        .collect()
}

/// Whether `node_id` is the policy's vocabulary node (C11), which holds the
/// list and so is not checked against it.
pub(super) fn is_vocabulary(p: &Policy, node_id: &str) -> bool {
    p.vocabulary_node.as_deref() == Some(node_id)
}

/// K2: the vocabulary node is requested on its own. In a set, a page approved
/// first would be judged against the list the set itself replaces.
pub(super) fn vocabulary_alone(p: &Policy, nodes: &[String]) -> Result<(), McpError> {
    if nodes.len() > 1 && nodes.iter().any(|n| is_vocabulary(p, n)) {
        return Err(McpError::invalid_params(
            "nodes",
            "the vocabulary node is requested on its own".into(),
        ));
    }
    Ok(())
}

/// `set_policy` under the writer: `vocabulary_node` and `classification_key`
/// stay while a request is open (a revision in review, or approved and not
/// yet in force), so a pending node is never exempted or judged under another
/// key.
pub(super) fn pinned_while_open(
    c: &sqlite::Connection,
    kb_id: &str,
    current: &Policy,
    next: &Policy,
) -> Result<Result<(), McpError>, StorageError> {
    let field = if current.vocabulary_node != next.vocabulary_node {
        "vocabulary_node"
    } else if current.classification_key != next.classification_key {
        "classification_key"
    } else {
        return Ok(Ok(()));
    };
    if store::open_requests(c, kb_id, 0, 1)?.is_empty() {
        return Ok(Ok(()));
    }
    Ok(Err(McpError::invalid_params(
        field,
        format!(
            "{field} cannot change while a revision is in review or approved and not yet in force"
        ),
    )))
}

/// `rev`'s frozen source as a node, `None` when it does not verify.
fn frozen(
    c: &sqlite::Connection,
    rev: &Revision,
) -> Result<Option<MaterializedNode>, StorageError> {
    let src = store::source(c, &rev.kb_id, &rev.source_sha256)?;
    Ok(super::published_anchors::verified(
        &rev.source_sha256,
        &rev.version,
        src.as_deref(),
    ))
}

/// The KB's approved list for `p`'s key, in its declared order, least
/// restricted first; `None` when no vocabulary node is named, none of its
/// revisions is approved, or the approved one declares no `<KEY>_ALL`, or
/// declares it twice (K1).
pub(super) fn approved_list(
    c: &sqlite::Connection,
    kb_id: &str,
    p: &Policy,
) -> Result<Option<Vec<String>>, StorageError> {
    let (Some(key), Some(vocab)) = (&p.classification_key, &p.vocabulary_node) else {
        return Ok(None);
    };
    let Some(rev) = store::node_revisions_in(c, kb_id, vocab, APPROVED)?.pop() else {
        return Ok(None);
    };
    let Some(node) = frozen(c, &rev)? else {
        return Ok(None);
    };
    let declared = values_of(&node.properties, &format!("{key}_all"));
    let [text] = declared.as_slice() else {
        return Ok(None);
    };
    let mut list: Vec<String> = Vec::new();
    for v in text.split_whitespace() {
        if !list.iter().any(|x| x == v) {
            list.push(v.to_string());
        }
    }
    Ok((!list.is_empty()).then_some(list))
}

/// K2 for node `node_id` holding `props`: its value, `None` when it has none
/// (allowed only with `classification_required` off), or the refusal. Off
/// (no key): `Ok(None)`, nothing checked. The vocabulary node is checked for
/// K1 on its own `<KEY>_ALL` only, and records no value.
pub(super) fn verdict(
    p: &Policy,
    list: Option<&[String]>,
    node_id: &str,
    props: &HashMap<String, String>,
) -> Result<Option<String>, McpError> {
    let Some(key) = &p.classification_key else {
        return Ok(None);
    };
    let violation = |field: &str, value: &str| {
        McpError::vocabulary_violation(
            "the classification value is not declared in the approved vocabulary".into(),
            node_id,
            field,
            value,
        )
    };
    if is_vocabulary(p, node_id) {
        let field = format!("{key}_all");
        return match &values_of(props, &field)[..] {
            many @ [_, _, ..] => Err(violation(&field, &many.join(" | "))),
            _ => Ok(None),
        };
    }
    match &values_of(props, key)[..] {
        [] if p.classification_required => Err(McpError::classification_missing(
            format!("this KB requires a value of {key} on every revision"),
            node_id,
        )),
        [] => Ok(None),
        [v] if list.is_some_and(|l| l.contains(v)) => Ok(Some(v.clone())),
        [v] => Err(violation(key, v)),
        many => Err(violation(key, &many.join(" | "))),
    }
}

/// K4: whether going from `old` (the node's value in force) to `new` lowers
/// it in `list`. Unknown counts as lowering, so the stricter policy applies:
/// dropping the value, or a predecessor whose value the list no longer holds.
pub(super) fn lowers(list: Option<&[String]>, old: Option<&str>, new: Option<&str>) -> bool {
    let Some(old) = old else {
        return false;
    };
    if new == Some(old) {
        return false;
    }
    let pos = |v: &str| list.and_then(|l| l.iter().position(|x| x == v));
    match (pos(old), new.and_then(pos)) {
        (Some(was), Some(now)) => now < was,
        _ => true,
    }
}

/// What K4 compares a revision's value against: the value of the node's
/// revision most recently in force.
enum Prior {
    /// No revision of the node was ever in force.
    Never,
    /// It held this value, or none.
    Held(Option<String>),
    /// It cannot be told which value it held: judged as a lowering.
    Unknown,
}

/// K4's old value for `rev`: that of the node's revision most recently in
/// force other than `rev` (in force now, or since superseded or derogated).
/// Its recorded value; when none was recorded (approved with classification
/// off, or imported), the value its frozen source holds under `key`.
fn prior(c: &sqlite::Connection, key: &str, rev: &Revision) -> Result<Prior, StorageError> {
    // A node has one open request at a time, so `ord` order is the order its
    // revisions entered force.
    let Some(prev) = store::node_revisions(c, &rev.kb_id, &rev.node_id)?
        .into_iter()
        .rev()
        .find(|r| r.revision_id != rev.revision_id && r.in_force_since.is_some())
    else {
        return Ok(Prior::Never);
    };
    if let Some(m) = store::marking(c, &prev.revision_id)? {
        return Ok(Prior::Held(Some(m)));
    }
    let Some(node) = frozen(c, &prev)? else {
        return Ok(Prior::Unknown);
    };
    Ok(match &values_of(&node.properties, key)[..] {
        [] => Prior::Held(None),
        [v] => Prior::Held(Some(v.clone())),
        _ => Prior::Unknown,
    })
}

/// K4 over a [`Prior`].
fn lowering(prior: &Prior, list: Option<&[String]>, new: Option<&str>) -> bool {
    match prior {
        Prior::Never => false,
        Prior::Unknown => true,
        Prior::Held(old) => lowers(list, old.as_deref(), new),
    }
}

/// What K2 and K4 decide for revision `rev` at approval, in the approval's
/// transaction: its frozen value under the current policy and approved list,
/// and the acts a lowering adds.
pub(super) struct Judged {
    pub marking: Option<String>,
    pub extra_acts: Vec<String>,
}

/// [`Judged`] for `rev`, or the refusal. Its frozen source is what is judged,
/// never the working copy; a source that does not verify is refused
/// `internal_fault`.
pub(super) fn judge(
    c: &sqlite::Connection,
    rev: &Revision,
) -> Result<Result<Judged, McpError>, StorageError> {
    let p = store::policy(c, &rev.kb_id)?;
    let off = Judged {
        marking: None,
        extra_acts: Vec::new(),
    };
    let Some(key) = p.classification_key.clone() else {
        return Ok(Ok(off));
    };
    let list = approved_list(c, &rev.kb_id, &p)?;
    let Some(node) = frozen(c, rev)? else {
        tracing::warn!(revision = %rev.revision_id, "publication review: frozen source does not verify");
        return Ok(Err(McpError::internal_fault(
            "a revision's frozen source does not verify".into(),
        )));
    };
    let marking = match verdict(&p, list.as_deref(), &rev.node_id, &node.properties) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    if is_vocabulary(&p, &rev.node_id) {
        return Ok(Ok(off));
    }
    let extra_acts = if lowering(&prior(c, &key, rev)?, list.as_deref(), marking.as_deref()) {
        p.classification_lowering_acts.clone()
    } else {
        Vec::new()
    };
    Ok(Ok(Judged {
        marking,
        extra_acts,
    }))
}

/// The acts a lowering adds to `rev`, for the queues that show what it waits
/// for; none when its value is refused, which `approve` reports.
pub(super) fn lowering_acts(
    c: &sqlite::Connection,
    rev: &Revision,
) -> Result<Vec<String>, StorageError> {
    Ok(judge(c, rev)?.map(|j| j.extra_acts).unwrap_or_default())
}

/// `required` with a lowering's `extra` acts before `approved`, each once.
pub(super) fn needed(required: &[String], extra: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in required {
        if a == "approved" {
            out.extend(extra.iter().filter(|x| !required.contains(x)).cloned());
        }
        out.push(a.clone());
    }
    out
}

/// K2 and K4 at entry into force: each of `members`, judged as the list and
/// policy are now. A value removed from the list since its approval cannot
/// enter force, nor a revision that has become a lowering without the acts a
/// lowering needs; the first refusal. An approved revision takes no further
/// act, so either way its request is withdrawn and made again.
pub(super) fn entry_refusal(
    c: &sqlite::Connection,
    members: &[Revision],
) -> Result<Option<McpError>, StorageError> {
    for m in members {
        let judged = match judge(c, m)? {
            Ok(j) => j,
            Err(e) => return Ok(Some(e)),
        };
        let done = store::acts_of(c, &m.revision_id)?;
        if let Some(missing) = judged
            .extra_acts
            .iter()
            .find(|a| !done.iter().any(|(kind, _)| kind == *a))
        {
            return Ok(Some(McpError::invalid_transition(
                format!("this revision is waiting for its {missing} act first"),
                &m.state,
                "enter_into_force",
                None,
            )));
        }
    }
    Ok(None)
}

/// `set_policy` under the writer: `classification_required` turned on, or
/// kept on while the key or the vocabulary node changes, needs an approved
/// list for `next`, or every node but the vocabulary node is refused.
pub(super) fn required_needs_list(
    c: &sqlite::Connection,
    kb_id: &str,
    current: &Policy,
    next: &Policy,
) -> Result<Result<(), McpError>, StorageError> {
    let moved = !current.classification_required
        || current.classification_key != next.classification_key
        || current.vocabulary_node != next.vocabulary_node;
    if !(next.classification_required && next.classification_key.is_some() && moved) {
        return Ok(Ok(()));
    }
    if approved_list(c, kb_id, next)?.is_some() {
        return Ok(Ok(()));
    }
    Ok(Err(McpError::invalid_params(
        "classification_required",
        "classification_required needs the vocabulary node to have an approved list first".into(),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// K4's order, both ways, and every unknown judged as a lowering.
    #[test]
    fn lowering_follows_the_declared_order_and_unknown_is_stricter() {
        let list = l(&["public", "internal", "restricted"]);
        let lw = |o: Option<&str>, n: Option<&str>| lowers(Some(list.as_slice()), o, n);
        assert!(lw(Some("restricted"), Some("internal")));
        assert!(lw(Some("internal"), Some("public")));
        assert!(!lw(Some("public"), Some("restricted")));
        assert!(!lw(Some("internal"), Some("internal")));
        assert!(!lw(None, Some("public")));
        assert!(lw(Some("internal"), None), "dropping the value");
        assert!(
            lw(Some("retired"), Some("restricted")),
            "old value off the list"
        );
        assert!(lowers(None, Some("internal"), Some("public")), "no list");
    }

    /// The extra acts go before `approved`, once each, whatever the order.
    #[test]
    fn needed_puts_a_lowerings_acts_before_approval() {
        let r = l(&["reviewed"]);
        assert_eq!(needed(&l(&["approved"]), &r), l(&["reviewed", "approved"]));
        assert_eq!(
            needed(&l(&["reviewed", "approved"]), &r),
            l(&["reviewed", "approved"])
        );
        assert_eq!(needed(&l(&["approved"]), &[]), l(&["approved"]));
    }
}
