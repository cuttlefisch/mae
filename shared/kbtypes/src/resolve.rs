//! Label resolution (ADR-121 D4): a property may hold a vocabulary value's
//! id, a link to it, or its label. An id beats a label and a label beats an
//! alias; labels and aliases compare through ADR-114 D3's one match key
//! (`mae_names::fold_key`). A tie within a tier is ambiguous, never a pick.

use crate::model::VocabValue;

/// What a written value names among a vocabulary's values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueMatch<'a> {
    Value(&'a VocabValue),
    /// Two or more values in the winning tier, in the order given.
    Ambiguous(Vec<&'a VocabValue>),
    Unknown,
}

/// Resolve `written` among `values`: the vocabulary's values from its type
/// note and from the KB's nodes of that kind, as the caller gathers them.
pub fn resolve_value<'a>(values: &'a [VocabValue], written: &str) -> ValueMatch<'a> {
    let written = written.trim();
    let target = link_target(written).unwrap_or(written);
    let ids: Vec<&VocabValue> = values.iter().filter(|v| v.id == target).collect();
    if !ids.is_empty() || link_target(written).is_some() {
        return pick(ids);
    }
    let key = mae_names::fold_key(written);
    let labels: Vec<&VocabValue> = values
        .iter()
        .filter(|v| mae_names::fold_key(&v.label) == key)
        .collect();
    if !labels.is_empty() {
        return pick(labels);
    }
    pick(
        values
            .iter()
            .filter(|v| v.aliases.iter().any(|a| mae_names::fold_key(a) == key))
            .collect(),
    )
}

fn pick(found: Vec<&VocabValue>) -> ValueMatch<'_> {
    match found.len() {
        0 => ValueMatch::Unknown,
        1 => ValueMatch::Value(found[0]),
        _ => ValueMatch::Ambiguous(found),
    }
}

/// The node id an `[[id:X]]` or `[[id:X][label]]` link names.
fn link_target(s: &str) -> Option<&str> {
    let inner = s.strip_prefix("[[")?.strip_suffix("]]")?;
    let target = inner.split_once("][").map_or(inner, |(t, _)| t);
    target.strip_prefix("id:").filter(|t| !t.is_empty())
}

/// Whether a written table or drawer key is the declared key (D4: table keys
/// compare through the match key, so `UBICACIÓN` is the declared `Ubicación`).
pub fn key_matches(declared: &str, written: &str) -> bool {
    mae_names::fold_key(declared.trim()) == mae_names::fold_key(written.trim())
}
