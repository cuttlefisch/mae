//! A node's claim hash and state hash (ADR-127 D1): what a reader relies on,
//! and, apart, the item's state.
//!
//! Its sibling is the version hash ([`crate::store::NodeVersion::compute_hash_v2`]),
//! which answers a different question. The version hash covers every
//! versioned field (all properties, priority), so it moves when a review is
//! stamped into the drawer or an access stamp is written. A claim hash must
//! not: other notes store it as "the target I was last checked against"
//! (`:LINK-CHECKED:`, ADR-127 D3), so a hash that moves on its own makes every
//! dependent read stale for nothing.
//!
//! The claim hash covers the title, the tags, the properties the KB's type
//! declares `claim: yes` ([`claim_spec`]), and the text (body, then
//! continuation). It leaves out the todo state and the property a kind names
//! as its `:STATE:`: those are the state hash's, because a status word that
//! moves (a task started, a question answered) does not make what cites the
//! item wrong (measured, ADR-127 D1). Each field is normalised, framed as a
//! netstring, and the frame hashed with SHA-256. The definition is ADR-127 D1,
//! byte for byte;
//! `docs/verification/fixtures/claim-hash/vectors.json` pins it, and an
//! implementation outside MAE reproduces it from the ADR alone.
//!
//! @ai-caution: [kb-truth] **Changing anything here moves every stored stamp.**
//! The frame, the order of fields, the normalisation and the truncation are
//! stored data's meaning: a change is a new scheme with a new prefix
//! ([`CLAIM_SCHEME`], [`CLAIM_HASH_PREFIX`]), never an edit of this one. The
//! vectors test fails on any edit; do not re-bless it.

use std::collections::BTreeSet;

use mae_kbtypes::{NameMatch, Reading, NEVER_CLAIM_KEYS};

use crate::types::{type_note_reading, TYPE_KIND};
use crate::Node;

/// The scheme name, the first frame of every payload.
pub const CLAIM_SCHEME: &str = "mae-claim/1";

/// The prefix of every claim hash of [`CLAIM_SCHEME`].
pub const CLAIM_HASH_PREFIX: &str = "c1:";

/// The state hash's scheme and prefix.
pub const STATE_SCHEME: &str = "mae-state/1";
pub const STATE_HASH_PREFIX: &str = "s1:";

/// Hex digits kept from the SHA-256 digest (both hashes): 128 bits. ADR-127 D1 says why
/// (a stamp is written once per dependency into a drawer a person reads; 128
/// bits keeps a second preimage out of reach where 64 would not).
pub const CLAIM_HEX_DIGITS: usize = 32;

/// The blanks a field is trimmed of: TAB, LF, CR and SPACE, and nothing else,
/// so every implementation trims the same set (Rust's `trim` and Python's
/// `strip` disagree on `U+001C`..`U+001F`, among others).
const FIELD_BLANKS: [char; 4] = ['\t', '\n', '\r', ' '];

/// The blanks dropped at the end of a line of text: TAB and SPACE.
const LINE_BLANKS: [char; 2] = ['\t', ' '];

/// Why a claim hash is not given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    /// No node with this id.
    NotFound(String),
    /// The node's continuation is not known here (a node materialised from
    /// its CRDT document, before it was read from the store). Hashing it as
    /// empty would give a headline node a second, wrong hash.
    ContinuationUnknown(String),
    /// The KB's types have declaration errors, so its type features are
    /// refused (ADR-121 D3) and the claim-bearing set is not known.
    TypeRefused { errors: usize, first: String },
    /// The node's kind resolves to two declarations (ADR-114 D3).
    AmbiguousKind(String),
    /// The kinds a kind includes name different `:STATE:` properties.
    AmbiguousState(String),
    /// The store failed.
    Store(String),
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "no KB node '{id}'"),
            Self::ContinuationUnknown(id) => write!(
                f,
                "node '{id}' was not read from its store, so its continuation is unknown"
            ),
            Self::TypeRefused { errors, first } => write!(
                f,
                "this KB's types have {errors} declaration error(s) (first: {first}), so which \
                 properties are claims is unknown and no claim hash is given (ADR-121 D3)"
            ),
            Self::AmbiguousKind(k) => {
                write!(f, "kind '{k}' resolves to two declarations (ADR-114 D3)")
            }
            Self::AmbiguousState(k) => write!(
                f,
                "kind '{k}' includes kinds that name different :STATE: properties"
            ),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl From<crate::KbStoreError> for ClaimError {
    fn from(e: crate::KbStoreError) -> Self {
        ClaimError::Store(e.to_string())
    }
}

/// What a node's kind declares for the two hashes (ADR-127 D2): its
/// claim-bearing keys and the key of its state, lower-cased as the store
/// keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaimSpec {
    pub claim_keys: BTreeSet<String>,
    pub state_key: Option<String>,
}

impl ClaimSpec {
    /// A spec of claim keys only (no state property).
    pub fn claims<I: IntoIterator<Item = S>, S: Into<String>>(keys: I) -> Self {
        ClaimSpec {
            claim_keys: keys.into_iter().map(Into::into).collect(),
            state_key: None,
        }
    }

    /// This spec, with `key` as the state property.
    pub fn with_state(mut self, key: &str) -> Self {
        self.state_key = Some(key.to_string());
        self
    }
}

/// `CR LF`, then any remaining `CR`, as `LF`.
fn lf(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn field(s: &str) -> String {
    lf(s).trim_matches(FIELD_BLANKS).to_string()
}

fn key(s: &str) -> String {
    s.trim_matches(FIELD_BLANKS).to_ascii_lowercase()
}

/// The text a reader reads: the body, then the continuation, joined as
/// `CozoKbStore::fold_continuations` joins them, so folding (detach) never
/// moves a hash. Then line ends as `LF`, blanks at each line's end dropped,
/// and empty lines at the start and end dropped. Blank lines inside are kept,
/// and so is their count: in Org two blank lines end a list.
fn text(body: &str, continuation: &str) -> String {
    let mut t = body.to_string();
    if !continuation.is_empty() {
        if !t.is_empty() && !t.ends_with('\n') {
            t.push('\n');
        }
        t.push_str(continuation);
    }
    let t = lf(&t);
    let lines: Vec<&str> = t
        .split('\n')
        .map(|l| l.trim_end_matches(LINE_BLANKS))
        .collect();
    let first = lines.iter().position(|l| !l.is_empty());
    let last = lines.iter().rposition(|l| !l.is_empty());
    match (first, last) {
        (Some(a), Some(b)) => lines[a..=b].join("\n"),
        _ => String::new(),
    }
}

/// A netstring: the byte length in ASCII decimal, `:`, the bytes, `,`.
fn ns(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(b.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(b);
    out.push(b',');
}

/// Whether `key` may be a claim at all ([`NEVER_CLAIM_KEYS`], ASCII case).
pub fn may_be_claim(key: &str) -> bool {
    !NEVER_CLAIM_KEYS
        .iter()
        .any(|k| k.eq_ignore_ascii_case(key.trim_matches(FIELD_BLANKS)))
}

/// The bytes a claim hash digests (ADR-127 D1), from the fields as given.
/// A property counts when its key is one of `spec`'s claim keys (ASCII
/// case), is not `spec`'s state key, and is not in [`NEVER_CLAIM_KEYS`].
pub fn claim_payload<'a>(
    title: &str,
    tags: impl IntoIterator<Item = &'a str>,
    properties: impl IntoIterator<Item = (&'a str, &'a str)>,
    spec: &ClaimSpec,
    body: &str,
    continuation: &str,
) -> Vec<u8> {
    let wanted: BTreeSet<String> = spec.claim_keys.iter().map(|k| key(k)).collect();
    let state = spec.state_key.as_deref().map(key);
    let tags: BTreeSet<String> = tags
        .into_iter()
        .map(field)
        .filter(|t| !t.is_empty())
        .collect();
    let props: BTreeSet<(String, String)> = properties
        .into_iter()
        .map(|(k, v)| (key(k), field(v)))
        .filter(|(k, v)| {
            !v.is_empty() && wanted.contains(k) && state.as_ref() != Some(k) && may_be_claim(k)
        })
        .collect();
    let mut tag_block = Vec::new();
    for t in &tags {
        ns(&mut tag_block, t.as_bytes());
    }
    let mut prop_block = Vec::new();
    for (k, v) in &props {
        ns(&mut prop_block, k.as_bytes());
        ns(&mut prop_block, v.as_bytes());
    }
    let mut out = Vec::new();
    ns(&mut out, CLAIM_SCHEME.as_bytes());
    ns(&mut out, field(title).as_bytes());
    ns(&mut out, &tag_block);
    ns(&mut out, &prop_block);
    ns(&mut out, text(body, continuation).as_bytes());
    out
}

/// The bytes a state hash digests (ADR-127 D1): the todo state, then the
/// state property (`spec`'s state key and the node's value for it), when
/// the kind names one and the node holds a value.
pub fn state_payload<'a>(
    todo_state: Option<&str>,
    properties: impl IntoIterator<Item = (&'a str, &'a str)>,
    spec: &ClaimSpec,
) -> Vec<u8> {
    let mut state_block = Vec::new();
    if let Some(s) = spec.state_key.as_deref().map(key) {
        let values: BTreeSet<String> = properties
            .into_iter()
            .filter(|(k, _)| key(k) == s)
            .map(|(_, v)| field(v))
            .filter(|v| !v.is_empty())
            .collect();
        for v in &values {
            ns(&mut state_block, s.as_bytes());
            ns(&mut state_block, v.as_bytes());
        }
    }
    let mut out = Vec::new();
    ns(&mut out, STATE_SCHEME.as_bytes());
    ns(&mut out, field(todo_state.unwrap_or("")).as_bytes());
    ns(&mut out, &state_block);
    out
}

fn digest(prefix: &str, payload: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hex = hex::encode(Sha256::digest(payload));
    format!("{prefix}{}", &hex[..CLAIM_HEX_DIGITS])
}

/// The claim hash of a payload: `c1:` and the first 32 lowercase hex digits
/// of its SHA-256.
pub fn claim_hash_of_payload(payload: &[u8]) -> String {
    digest(CLAIM_HASH_PREFIX, payload)
}

/// The state hash of a payload: `s1:` and the first 32 lowercase hex digits
/// of its SHA-256.
pub fn state_hash_of_payload(payload: &[u8]) -> String {
    digest(STATE_HASH_PREFIX, payload)
}

fn props(node: &Node) -> impl Iterator<Item = (&str, &str)> {
    node.properties
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
}

/// `node`'s claim hash under `spec`. Refused when its continuation is not
/// known ([`ClaimError::ContinuationUnknown`]): read the node from its store
/// first.
pub fn claim_hash(node: &Node, spec: &ClaimSpec) -> Result<String, ClaimError> {
    let continuation = node
        .continuation
        .as_deref()
        .ok_or_else(|| ClaimError::ContinuationUnknown(node.id.clone()))?;
    let payload = claim_payload(
        &node.title,
        node.tags.iter().map(String::as_str),
        props(node),
        spec,
        &node.body,
        continuation,
    );
    Ok(claim_hash_of_payload(&payload))
}

/// `node`'s state hash under `spec`.
pub fn state_hash(node: &Node, spec: &ClaimSpec) -> String {
    state_hash_of_payload(&state_payload(
        node.todo_state.as_deref(),
        props(node),
        spec,
    ))
}

/// What a node of `kind` declares for the two hashes, from a KB's type notes
/// (ADR-127 D2): the `claim: yes` rows of its kind's property schema and of
/// every kind it `:INCLUDES:` (transitively), and its `:STATE:` (its own, else
/// the one its included kinds agree on). A kind no type declares has neither.
/// A KB whose types do not compose, a kind that resolves to two declarations,
/// or included kinds naming different states, is refused rather than guessed.
pub fn claim_spec(types: &[Reading], kind: &str) -> Result<ClaimSpec, ClaimError> {
    let mut spec = ClaimSpec::default();
    if types.is_empty() {
        return Ok(spec);
    }
    let c = mae_kbtypes::compose(types, &[], mae_kbtypes::NATIVE_CATALOG);
    if c.refused() {
        return Err(ClaimError::TypeRefused {
            errors: c.errors.len(),
            first: c.errors[0].error.kind.code().to_string(),
        });
    }
    let mut own_state = None;
    let mut included_states = BTreeSet::new();
    let mut todo = vec![(kind.to_string(), true)];
    let mut seen = BTreeSet::new();
    while let Some((name, own)) = todo.pop() {
        if !seen.insert(mae_sync::portable_name::fold_key(name.trim())) {
            continue;
        }
        match c.kind(&name) {
            NameMatch::Found(k) => {
                spec.claim_keys.extend(
                    k.item
                        .properties
                        .iter()
                        .filter(|p| p.claim)
                        .map(|p| key(&p.key)),
                );
                if let Some(s) = k.item.state.as_deref() {
                    if own {
                        own_state = Some(key(s));
                    } else {
                        included_states.insert(key(s));
                    }
                }
                todo.extend(k.item.includes.iter().map(|i| (i.clone(), false)));
            }
            NameMatch::Ambiguous => return Err(ClaimError::AmbiguousKind(name)),
            NameMatch::Unknown => {}
        }
    }
    spec.state_key = match own_state {
        Some(s) => Some(s),
        None if included_states.len() > 1 => {
            return Err(ClaimError::AmbiguousState(kind.to_string()))
        }
        None => included_states.into_iter().next(),
    };
    if let Some(s) = &spec.state_key {
        spec.claim_keys.remove(s);
    }
    Ok(spec)
}

/// What [`claim_hash_in`] answers: both hashes, and what they were computed
/// over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub id: String,
    pub hash: String,
    pub state_hash: String,
    /// The node's kind, as the type layer resolved it.
    pub kind: String,
    /// The claim-bearing keys its kind declares (lower-cased, sorted).
    pub claim_keys: Vec<String>,
    /// The property its kind names as its state, if any.
    pub state_key: Option<String>,
}

/// The claim and state hashes of node `id` in `store`, with what its kind
/// declares read from the store's own type notes. A store without a kind index
/// refuses (`NotSupported`) rather than answering as if it had no types.
pub fn claim_hash_in(store: &dyn crate::KbStore, id: &str) -> Result<Claim, ClaimError> {
    let node = store
        .get_node(id)?
        .ok_or_else(|| ClaimError::NotFound(id.to_string()))?;
    let mut types = Vec::new();
    for tid in store.ids_of_kind(TYPE_KIND)? {
        if let Some(r) = store.get_node(&tid)?.as_ref().and_then(type_note_reading) {
            types.push(r);
        }
    }
    let kind = node.kind_str().to_string();
    let spec = claim_spec(&types, &kind)?;
    Ok(Claim {
        id: node.id.clone(),
        hash: claim_hash(&node, &spec)?,
        state_hash: state_hash(&node, &spec),
        kind,
        claim_keys: spec.claim_keys.iter().cloned().collect(),
        state_key: spec.state_key.clone(),
    })
}

#[cfg(test)]
#[path = "claim_tests.rs"]
mod tests;
