//! ADR-113 Amendment 7: the classification value of a revision.
//!
//! - K1: one value per node, the property the policy's `classification_key`
//!   names (ASCII case ignored, as Org reads property names).
//! - K2: checked at `request` and at `approve` against the KB's **last
//!   approved** list: the `<KEY>_ALL` property of the vocabulary node's latest
//!   revision that is `approved` or `in_force` (C11). Its working copy counts
//!   for nothing, so a list drafted there grants nothing until approved.
//! - K4: a lowering is judged under the stricter policy: it needs the
//!   policy's `classification_lowering_acts` on top of `required_acts`.
//!
//! @ai-caution: [review] Read the list from an approved revision's frozen
//! source only, never from the vocabulary node's working copy: any editor,
//! and any agent, can write that, and the list is what bounds the value.

use std::collections::HashMap;

use mae_mcp::protocol::McpError;

use super::store::{self, Policy, Revision};
use crate::storage::StorageError;

/// The states in which a vocabulary revision's list is the KB's list.
const APPROVED: &[&str] = &["approved", "in_force"];

/// Every value `props` holds under `key`, ignoring ASCII case, distinct, in
/// key order (a node holds a key once unless two spellings of its case).
fn values_of(props: &HashMap<String, String>, key: &str) -> Vec<String> {
    let mut found: Vec<(&String, &String)> = props
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .collect();
    found.sort();
    let mut out: Vec<String> = Vec::new();
    for (_, v) in found {
        let v = v.trim().to_string();
        if !out.contains(&v) {
            out.push(v);
        }
    }
    out
}

/// The KB's approved list for `p`'s key, in its declared order, least
/// restricted first; `None` when no vocabulary node is named, none of its
/// revisions is approved, or the approved one declares no `<KEY>_ALL`.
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
    let src = store::source(c, kb_id, &rev.source_sha256)?;
    let Some(node) =
        super::published_anchors::verified(&rev.source_sha256, &rev.version, src.as_deref())
    else {
        return Ok(None);
    };
    let declared = values_of(&node.properties, &format!("{key}_all"));
    let Some(text) = declared.first() else {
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
/// (no key): `Ok(None)`, nothing checked.
pub(super) fn verdict(
    p: &Policy,
    list: Option<&[String]>,
    node_id: &str,
    props: &HashMap<String, String>,
) -> Result<Option<String>, McpError> {
    let Some(key) = &p.classification_key else {
        return Ok(None);
    };
    let values = values_of(props, key);
    let violation = |value: &str| {
        McpError::vocabulary_violation(
            "the classification value is not declared in the approved vocabulary".into(),
            node_id,
            key,
            value,
        )
    };
    match values.as_slice() {
        [] if p.classification_required => Err(McpError::classification_missing(
            format!("this KB requires a value of {key} on every revision"),
            node_id,
        )),
        [] => Ok(None),
        [v] if list.is_some_and(|l| l.contains(v)) => Ok(Some(v.clone())),
        [v] => Err(violation(v)),
        many => Err(violation(&many.join(" | "))),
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

/// What K2 and K4 decide for revision `rev` at approval, in the approval's
/// transaction: its frozen value under the current policy and approved list,
/// and the acts a lowering adds.
pub(super) struct Judged {
    pub marking: Option<String>,
    pub extra_acts: Vec<String>,
}

/// [`Judged`] for `rev`, or the refusal. Its frozen source is what is judged,
/// never the working copy.
pub(super) fn judge(
    c: &sqlite::Connection,
    rev: &Revision,
) -> Result<Result<Judged, McpError>, StorageError> {
    let p = store::policy(c, &rev.kb_id)?;
    if p.classification_key.is_none() {
        return Ok(Ok(Judged {
            marking: None,
            extra_acts: Vec::new(),
        }));
    }
    let list = approved_list(c, &rev.kb_id, &p)?;
    let src = store::source(c, &rev.kb_id, &rev.source_sha256)?;
    let Some(node) =
        super::published_anchors::verified(&rev.source_sha256, &rev.version, src.as_deref())
    else {
        return Err(StorageError::Sqlite(format!(
            "revision {}: its frozen source does not verify",
            rev.revision_id
        )));
    };
    let marking = match verdict(&p, list.as_deref(), &rev.node_id, &node.properties) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    let mut old = None;
    for prev in store::node_revisions_in(c, &rev.kb_id, &rev.node_id, &["in_force"])? {
        if prev.revision_id != rev.revision_id {
            old = store::marking(c, &prev.revision_id)?;
        }
    }
    let extra_acts = if lowers(list.as_deref(), old.as_deref(), marking.as_deref()) {
        p.classification_lowering_acts.clone()
    } else {
        Vec::new()
    };
    Ok(Ok(Judged {
        marking,
        extra_acts,
    }))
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
}
