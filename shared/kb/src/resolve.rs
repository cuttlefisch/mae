//! A KB's declared identity and the one target resolver (ADR-121 D10, T4).
//!
//! **Identity.** A KB declares itself in its own content: one node of kind
//! `kb-declaration`, id `kb:<KB_ID>`, carrying `:KB_ID:` (a UUID). It travels
//! with the files, so a copy keeps it. (Not [`crate::kb_identity`], which is
//! how a *registry* names a KB on this machine.)
//!
//! **Resolution.** A target is an id, optionally qualified by a KB identity
//! (`[[id:x?kb=<KB_ID>]]`). Unqualified, it resolves in its own KB first,
//! deliberately and without report; only an id absent there is looked up
//! among the other KBs the reader may read: one match resolves, two or more
//! are `Ambiguous` (never settled by KB order), none is `Dangling`.
//!
//! **Anchors.** An id may name a place inside a node rather than a node (a
//! headline or item id in its body, [`crate::CozoKbStore::node_of_anchor`]).
//! It resolves to the node that holds it, with the id kept as the `anchor`.
//! A node's own id always wins over an anchor of the same text, and an anchor
//! two nodes of one KB claim resolves to nothing (`AmbiguousAnchor`), in its
//! own KB as in any other: the conflict is reported, never settled by a pick.
//!
//! @ai-caution: [kb-access] A KB the reader may not read is never looked
//! into: a target qualified to it is `Unresolvable` whether the node exists
//! there or not, and identically when the KB is unknown or unavailable (no
//! existence oracle, ADR-115). An unqualified lookup skips it, so its
//! content cannot change the answer. Do not "improve" a result by peeking.

use std::collections::BTreeMap;

use crate::store::{KbStore, KbStoreError};
use crate::AnchorLookup;
use crate::Node;
use mae_sync::portable_name::fold_key;

/// The kind of the node that declares a KB's identity.
pub const DECLARATION_KIND: &str = "kb-declaration";

/// A KB's declared identity: the declaring node and its `:KB_ID:`, in
/// canonical form (lower-case hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KbDeclaration {
    pub node_id: String,
    pub kb_id: String,
}

/// A declaration that cannot stand (a declaration error, reported on the
/// node; the KB still reads, but no other KB can name it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarationError {
    /// More than one node declares the KB (their ids, sorted).
    Several(Vec<String>),
    /// `:KB_ID:` is missing or is not a UUID.
    BadKbId { node: String },
    /// The node's id is not `kb:<KB_ID>`.
    IdMismatch { node: String, kb_id: String },
}

impl std::fmt::Display for DeclarationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeclarationError::Several(ids) => {
                write!(f, "more than one node declares this KB: {}", ids.join(", "))
            }
            DeclarationError::BadKbId { node } => {
                write!(f, "{node}: :KB_ID: must be a UUID")
            }
            DeclarationError::IdMismatch { node, kb_id } => {
                write!(f, "{node}: a KB declaration's id must be kb:{kb_id}")
            }
        }
    }
}

/// `s` as a canonical UUID (8-4-4-4-12 hex digits, lower case), or `None`.
pub fn canonical_uuid(s: &str) -> Option<String> {
    let s = s.trim();
    let b = s.as_bytes();
    let shape = b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        });
    shape.then(|| s.to_ascii_lowercase())
}

/// The same caseless key the kind index uses (`ids_of_kind`), so the node
/// the index finds is the node read as the declaration.
fn is_declaration(n: &Node) -> bool {
    n.kind_written
        .as_deref()
        .is_some_and(|k| fold_key(k.trim()) == fold_key(DECLARATION_KIND))
}

/// The declaration among `nodes`: `None` when no node declares the KB.
pub fn declaration_in<'a>(
    nodes: impl IntoIterator<Item = &'a Node>,
) -> Result<Option<KbDeclaration>, DeclarationError> {
    let mut decls: Vec<&Node> = nodes.into_iter().filter(|n| is_declaration(n)).collect();
    decls.sort_by(|a, b| a.id.cmp(&b.id));
    let n = match decls.as_slice() {
        [] => return Ok(None),
        [n] => *n,
        many => {
            return Err(DeclarationError::Several(
                many.iter().map(|n| n.id.clone()).collect(),
            ))
        }
    };
    let raw = n
        .properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("kb_id"))
        .map(|(_, v)| v.as_str());
    let kb_id = raw
        .and_then(canonical_uuid)
        .ok_or_else(|| DeclarationError::BadKbId { node: n.id.clone() })?;
    let named =
        n.id.strip_prefix("kb:")
            .and_then(canonical_uuid)
            .is_some_and(|id| id == kb_id);
    if !named {
        return Err(DeclarationError::IdMismatch {
            node: n.id.clone(),
            kb_id,
        });
    }
    Ok(Some(KbDeclaration {
        node_id: n.id.clone(),
        kb_id,
    }))
}

impl crate::CozoKbStore {
    /// This store's declared identity (D10), through the kind index.
    pub fn kb_declaration(
        &self,
    ) -> Result<Result<Option<KbDeclaration>, DeclarationError>, KbStoreError> {
        let mut nodes = Vec::new();
        for id in self.ids_of_kind(DECLARATION_KIND)? {
            if let Some(n) = self.get_node(&id)? {
                nodes.push(n);
            }
        }
        Ok(declaration_in(&nodes))
    }
}

/// Where a KB holds an id: as a node (`NotAnchor`), as an anchor inside one
/// node, in conflict, or not at all. Existence only: no content is returned.
///
/// There is no default: a holder with no anchor index says so in its own
/// impl ([`AnchorLookup::of_node`]), so one that has an index cannot lose it
/// by forgetting to override a method.
pub trait NodeExists {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError>;
}

impl AnchorLookup {
    /// The answer of a holder that has nodes but no anchor index.
    pub fn of_node(exists: bool) -> AnchorLookup {
        if exists {
            AnchorLookup::NotAnchor
        } else {
            AnchorLookup::None
        }
    }
}

impl NodeExists for crate::CozoKbStore {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        self.node_of_anchor(id)
    }
}

/// A store held as `dyn KbStore`, for the resolver.
pub struct StoreNodes<'a>(pub &'a dyn KbStore);

impl NodeExists for StoreNodes<'_> {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        self.0.node_of_anchor(id)
    }
}

/// A KB's node ids and the anchors its nodes claim, held in memory: the
/// resolver's view of a KB whose nodes were read rather than a store's index.
/// One rule for every holder: a node's own id wins, one claimant resolves,
/// two or more are a conflict.
#[derive(Debug, Clone, Default)]
pub struct NodeSet {
    nodes: std::collections::BTreeSet<String>,
    anchors: BTreeMap<String, Vec<String>>,
}

impl NodeSet {
    /// `ids`, with `claims` as `(anchor, node)` pairs already known to be
    /// current (the caller checked each against its node's body).
    pub fn new(
        ids: impl IntoIterator<Item = String>,
        claims: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let mut anchors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (anchor, node) in claims {
            anchors.entry(anchor).or_default().push(node);
        }
        for holders in anchors.values_mut() {
            holders.sort();
            holders.dedup();
        }
        NodeSet {
            nodes: ids.into_iter().collect(),
            anchors,
        }
    }

    /// The set `nodes` make, their claims read from their own text by the
    /// store's rule ([`crate::CozoKbStore::anchors_of`]).
    pub fn from_nodes<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Self {
        let mut ids = Vec::new();
        let mut claims = Vec::new();
        for n in nodes {
            ids.push(n.id.clone());
            for a in crate::CozoKbStore::anchors_of(n) {
                claims.push((a, n.id.clone()));
            }
        }
        NodeSet::new(ids, claims)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.nodes.contains(id)
    }
}

impl NodeExists for NodeSet {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        if self.nodes.contains(id) {
            return Ok(AnchorLookup::NotAnchor);
        }
        Ok(match self.anchors.get(id).map(Vec::as_slice) {
            Some([one]) => AnchorLookup::Node(one.clone()),
            Some(many) if many.len() > 1 => AnchorLookup::Ambiguous(many.to_vec()),
            _ => AnchorLookup::None,
        })
    }
}

/// The in-memory KB keeps no anchor index: nodes only.
impl NodeExists for crate::KnowledgeBase {
    fn locate(&self, id: &str) -> Result<AnchorLookup, KbStoreError> {
        Ok(AnchorLookup::of_node(self.get(id).is_some()))
    }
}

/// One KB the resolver may look in: its registry name, its declared
/// identity (`None`: undeclared, so no qualified target can name it), and
/// its nodes.
pub struct ResolverKb<'a> {
    pub name: String,
    pub kb_id: Option<String>,
    pub nodes: &'a dyn NodeExists,
}

/// What a target resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// The node, in the KB named. `anchor` is the id as written when it names
    /// a place inside that node rather than the node itself.
    Resolved {
        kb: String,
        id: String,
        anchor: Option<String>,
    },
    /// In no KB the reader may read.
    Dangling,
    /// Absent from its own KB and in two or more others (their names, sorted).
    Ambiguous { kbs: Vec<String> },
    /// An anchor two or more nodes of one KB claim: it resolves to none of
    /// them (ADR-121 D10's no-pick rule). Their ids, sorted.
    AmbiguousAnchor { kb: String, nodes: Vec<String> },
    /// Names a KB the reader may not read, or one unknown or unavailable.
    Unresolvable,
}

/// Two KBs that declare one identity: federating them is refused (D10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameIdentity {
    pub kb_id: String,
    pub first: String,
    pub second: String,
}

impl std::fmt::Display for SameIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} and {} declare the same KB identity ({}); one of them is a copy, and they cannot be federated",
            self.first, self.second, self.kb_id
        )
    }
}

/// The one resolver (D8/D10): every check, walk and view resolves through it.
pub struct Resolver<'a> {
    kbs: Vec<ResolverKb<'a>>,
    readable: &'a dyn Fn(&str) -> bool,
}

impl<'a> Resolver<'a> {
    /// A resolver over `kbs`, under `readable` (the access predicate: the
    /// editor's "registered and readable", the daemon's per-principal
    /// `kb_access`). Refuses two readable KBs that declare one identity.
    ///
    /// A KB the reader may not read is dropped here, before anything else:
    /// it is then exactly a KB that is not registered, so neither an answer
    /// nor this refusal can name it or confirm its identity (D10, ADR-115).
    /// Refusing federation of same-identity KBs as such, which the operator
    /// sees whole, is T7's.
    ///
    /// Identity is self-declared: a readable KB that copies the identity of
    /// one the reader cannot see receives the targets qualified to it. Binding
    /// `:KB_ID:` to the daemon's `kb_id` when a KB is shared (ADR-105) is what
    /// closes that; until then a qualified target names a claim, not a proof.
    pub fn new(
        mut kbs: Vec<ResolverKb<'a>>,
        readable: &'a dyn Fn(&str) -> bool,
    ) -> Result<Self, SameIdentity> {
        kbs.retain(|k| readable(&k.name));
        kbs.sort_by(|a, b| a.name.cmp(&b.name));
        let mut seen: BTreeMap<String, &str> = BTreeMap::new();
        for kb in &kbs {
            let Some(id) = kb.kb_id.as_deref() else {
                continue;
            };
            let id = canonical_uuid(id).unwrap_or_else(|| id.to_string());
            if let Some(first) = seen.get(&id) {
                return Err(SameIdentity {
                    kb_id: id,
                    first: first.to_string(),
                    second: kb.name.clone(),
                });
            }
            seen.insert(id, &kb.name);
        }
        Ok(Resolver { kbs, readable })
    }

    fn kb(&self, name: &str) -> Option<&ResolverKb<'a>> {
        self.kbs.iter().find(|k| k.name == name)
    }

    /// Resolve `id`, written in KB `from`, qualified by `kb` when the link
    /// carries `?kb=`.
    pub fn resolve(&self, from: &str, id: &str, kb: Option<&str>) -> Resolution {
        match kb {
            Some(q) => self.qualified(id, q),
            None => self.unqualified(from, id),
        }
    }

    fn qualified(&self, id: &str, kb_id: &str) -> Resolution {
        let want = canonical_uuid(kb_id);
        let target = want.as_deref().and_then(|w| {
            self.kbs
                .iter()
                .find(|k| k.kb_id.as_deref().and_then(canonical_uuid).as_deref() == Some(w))
        });
        match target {
            Some(k) if (self.readable)(&k.name) => match k.nodes.locate(id) {
                Ok(AnchorLookup::None) => Resolution::Dangling,
                Ok(found) => in_kb(&k.name, id, found),
                Err(_) => Resolution::Unresolvable,
            },
            _ => Resolution::Unresolvable,
        }
    }

    fn unqualified(&self, from: &str, id: &str) -> Resolution {
        let own = match self.kb(from) {
            Some(k) if (self.readable)(&k.name) => k,
            _ => return Resolution::Unresolvable,
        };
        // Held in its own KB, as a node or an anchor, or claimed there by
        // several nodes: settled there. A conflict is not passed on to the
        // other KBs, which would let one of them pick.
        match own.nodes.locate(id) {
            Ok(AnchorLookup::None) => {}
            Ok(found) => return in_kb(&own.name, id, found),
            Err(_) => return Resolution::Unresolvable,
        }
        self.elsewhere(Some(from), id)
    }

    /// Resolve `id` written in no KB (a lookup by id alone, as `kb_get`
    /// without a KB): every readable KB counts alike, so one holder resolves
    /// and two are `Ambiguous`, by the same rule as an unqualified target's
    /// lookup outside its own KB.
    pub fn resolve_anywhere(&self, id: &str) -> Resolution {
        self.elsewhere(None, id)
    }

    fn elsewhere(&self, skip: Option<&str>, id: &str) -> Resolution {
        let mut found = Vec::new();
        let mut unavailable = false;
        for k in self
            .kbs
            .iter()
            .filter(|k| Some(k.name.as_str()) != skip && (self.readable)(&k.name))
        {
            match k.nodes.locate(id) {
                Ok(AnchorLookup::None) => {}
                Ok(at) => found.push((k.name.clone(), at)),
                Err(_) => unavailable = true,
            }
        }
        match (found.len(), unavailable) {
            (n, _) if n >= 2 => Resolution::Ambiguous {
                kbs: found.into_iter().map(|(kb, _)| kb).collect(),
            },
            // An unavailable KB might hold it too: one match is not "exactly one".
            (_, true) => Resolution::Unresolvable,
            (1, false) => {
                let (kb, at) = found.remove(0);
                in_kb(&kb, id, at)
            }
            _ => Resolution::Dangling,
        }
    }
}

/// What `id`, found in `kb` as `at` (never `AnchorLookup::None`), resolves to.
fn in_kb(kb: &str, id: &str, at: AnchorLookup) -> Resolution {
    match at {
        AnchorLookup::NotAnchor => Resolution::Resolved {
            kb: kb.to_string(),
            id: id.to_string(),
            anchor: None,
        },
        AnchorLookup::Node(node) => Resolution::Resolved {
            kb: kb.to_string(),
            id: node,
            anchor: Some(id.to_string()),
        },
        AnchorLookup::Ambiguous(nodes) => Resolution::AmbiguousAnchor {
            kb: kb.to_string(),
            nodes,
        },
        AnchorLookup::None => Resolution::Dangling,
    }
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
