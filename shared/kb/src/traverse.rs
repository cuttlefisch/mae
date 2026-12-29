//! Typed traversal (ADR-121 D8, T4): one core that evaluates a D6.1 path
//! spec over a KB's typed edges and returns paths, the reachable set, the
//! cycles among them and the impact (the reverse closure).
//!
//! A path spec is `over REL {, REL} [inverse] [depth N]`: the relations are
//! the edges a hop may follow (any of them, compared by ADR-121 D5.5's match
//! key, so `has-step` and `has_step` are one relation), `inverse` walks them
//! backwards, and `depth` bounds the hops (1 when absent). Origins (`body`,
//! `continuation`, `property`) narrow which edges count, as a covering path
//! declares (D16). The walk is the only recursion and it is bounded: by the
//! depth, and by a node and a path budget whose breach says `truncated`.
//!
//! @ai-caution: [kb-links] A backend that cannot see relation types (the
//! in-memory `KnowledgeBase`) REFUSES a typed spec (`TraverseError::Untyped`);
//! it never answers it untyped. Answering with untyped edges would make a
//! covering path or an impact list silently wrong.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::store::{rel_match_key, KbStoreError};

/// The most hops a path spec may ask for. A covering path is a few hops
/// (`has-step, covers` is two); the bound keeps a hostile spec from turning a
/// walk into a full scan.
pub const MAX_DEPTH: u32 = 16;

/// One typed edge with its origin (`body`, `continuation`, `property`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TypedEdge {
    pub src: String,
    pub dst: String,
    pub rel: String,
    pub origin: String,
}

/// Where a walk reads edges from. `None`: this backend cannot see relation
/// types, and a typed spec is refused.
pub trait EdgeSource {
    fn out_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError>;
    fn in_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError>;
}

/// Per hop: forward binds `src` before the relation (the pre-bound form
/// `cozo_store/tests/query_plan_tests.rs` pins as a prefix seek); a full read of `links` and
/// `prop_links` per inverse hop (no `dst` index). For a walk of more than one
/// hop, [`walk_store`] reads once into an [`EdgeIndex`] instead.
impl EdgeSource for crate::CozoKbStore {
    fn out_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        self.typed_edges_from(id).map(Some)
    }
    fn in_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        self.typed_edges_to(id).map(Some)
    }
}

/// Any [`crate::KbStore`], through its typed-edge reads (ADR-127 M1: the
/// editor holds its stores as `dyn KbStore`). A backend that has none
/// (`NotSupported`) cannot see relation types, so a typed spec is refused
/// ([`TraverseError::Untyped`]), never answered untyped.
pub struct StoreEdges<'a>(pub &'a dyn crate::KbStore);

fn typed_or_none(
    r: Result<Vec<TypedEdge>, KbStoreError>,
) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(KbStoreError::NotSupported(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

impl EdgeSource for StoreEdges<'_> {
    fn out_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        typed_or_none(self.0.typed_edges_from(id))
    }
    fn in_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        typed_or_none(self.0.typed_edges_to(id))
    }
}

/// The in-memory KB keeps no origin per edge and is not the store a typed
/// read must come from (D8): it refuses.
impl EdgeSource for crate::KnowledgeBase {
    fn out_edges(&self, _: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(None)
    }
    fn in_edges(&self, _: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(None)
    }
}

/// Every typed edge of a store, read once and indexed both ways: a walk
/// of many hops pays one read instead of one per hop, which matters most
/// for an inverse hop (a full read of the relations, `dst` having no index).
#[derive(Debug, Default)]
pub struct EdgeIndex {
    out: BTreeMap<String, Vec<TypedEdge>>,
    inn: BTreeMap<String, Vec<TypedEdge>>,
}

impl EdgeIndex {
    pub fn new(edges: impl IntoIterator<Item = TypedEdge>) -> Self {
        let mut ix = EdgeIndex::default();
        for e in edges {
            ix.inn.entry(e.dst.clone()).or_default().push(e.clone());
            ix.out.entry(e.src.clone()).or_default().push(e);
        }
        ix
    }

    pub fn from_store(store: &crate::CozoKbStore) -> Result<Self, KbStoreError> {
        Ok(EdgeIndex::new(store.typed_edges_all()?))
    }

    /// [`Self::from_store`] over any store: `None` when it cannot see
    /// relation types.
    pub fn from_kb_store(store: &dyn crate::KbStore) -> Result<Option<Self>, KbStoreError> {
        Ok(typed_or_none(store.typed_edges_all())?.map(EdgeIndex::new))
    }
}

impl EdgeSource for EdgeIndex {
    fn out_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(Some(self.out.get(id).cloned().unwrap_or_default()))
    }
    fn in_edges(&self, id: &str) -> Result<Option<Vec<TypedEdge>>, KbStoreError> {
        Ok(Some(self.inn.get(id).cloned().unwrap_or_default()))
    }
}

/// A parsed D6.1 path spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathSpec {
    /// The relations as written.
    pub rels: Vec<String>,
    pub inverse: bool,
    pub depth: u32,
    /// The origins that count; empty = all.
    pub origins: Vec<String>,
}

/// A path spec that does not parse: where and why (a declaration error on
/// the type note's line, D6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecError {
    pub start: usize,
    pub end: usize,
    pub message: String,
}

impl PathSpec {
    /// Parse `over REL {, REL} [inverse] [depth N]`.
    pub fn parse(text: &str) -> Result<PathSpec, SpecError> {
        let toks = tokens(text);
        let err = |i: usize, message: &str| {
            let (s, e) = toks.get(i).map_or((text.len(), text.len()), |t| (t.1, t.2));
            SpecError {
                start: s,
                end: e,
                message: message.to_string(),
            }
        };
        let word = |i: usize| toks.get(i).map(|t| t.0.as_str());
        if !word(0).is_some_and(|w| w.eq_ignore_ascii_case("over")) {
            return Err(err(0, "a path starts with `over`"));
        }
        let mut i = 1;
        let mut rels = Vec::new();
        loop {
            match word(i) {
                Some(w) if w != "," && !is_keyword(w) => {
                    if !mae_org::is_valid_rel(&w.to_ascii_lowercase()) {
                        return Err(err(i, "not a relation name"));
                    }
                    rels.push(w.to_string());
                    i += 1;
                }
                _ => return Err(err(i, "a relation name is expected here")),
            }
            if word(i) == Some(",") {
                i += 1;
                continue;
            }
            break;
        }
        let mut spec = PathSpec {
            rels,
            inverse: false,
            depth: 1,
            origins: Vec::new(),
        };
        if word(i).is_some_and(|w| w.eq_ignore_ascii_case("inverse")) {
            spec.inverse = true;
            i += 1;
        }
        if word(i).is_some_and(|w| w.eq_ignore_ascii_case("depth")) {
            let n = word(i + 1)
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=MAX_DEPTH).contains(n))
                .ok_or_else(|| err(i + 1, &format!("depth is a number from 1 to {MAX_DEPTH}")))?;
            spec.depth = n;
            i += 2;
        }
        if i < toks.len() {
            return Err(err(i, "nothing may follow the path"));
        }
        Ok(spec)
    }

    /// This spec, counting only edges of `origins`.
    pub fn with_origins<I: IntoIterator<Item = S>, S: Into<String>>(mut self, origins: I) -> Self {
        self.origins = origins.into_iter().map(Into::into).collect();
        self
    }

    fn matches(&self, e: &TypedEdge) -> bool {
        let key = rel_match_key(&e.rel);
        self.rels.iter().any(|r| rel_match_key(r) == key)
            && (self.origins.is_empty() || self.origins.contains(&e.origin))
    }
}

fn is_keyword(w: &str) -> bool {
    ["over", "inverse", "depth"]
        .iter()
        .any(|k| w.eq_ignore_ascii_case(k))
}

/// Words and commas, with their byte spans.
fn tokens(text: &str) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() || c == ',' {
            if let Some(s) = start.take() {
                out.push((text[s..i].to_string(), s, i));
            }
            if c == ',' {
                out.push((",".to_string(), i, i + 1));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push((text[s..].to_string(), s, text.len()));
    }
    out
}

/// How much a walk may read before it says `truncated`.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_nodes: usize,
    pub max_paths: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_nodes: 10_000,
            max_paths: 1_000,
        }
    }
}

/// What a walk found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    /// Every node reached (the start excluded), with the fewest hops to it,
    /// in breadth-first order.
    pub reached: Vec<(String, u32)>,
    /// Every simple path from the start, 1 to `depth` hops, as the edges it
    /// follows (each as stored: `src -> dst`, whichever way it was walked).
    pub paths: Vec<Vec<TypedEdge>>,
    /// The cycles among the nodes the walk expanded (the start and every
    /// node fewer than `depth` hops away; a node on the depth frontier is
    /// reached, not expanded, so its own edges are unread): each strongly
    /// connected component of more than one node, or a node with an edge to
    /// itself, its members sorted; the components sorted.
    pub cycles: Vec<Vec<String>>,
    /// A budget ran out: what is here is real, and incomplete.
    pub truncated: bool,
}

#[derive(Debug)]
pub enum TraverseError {
    /// The backend cannot see relation types; a typed spec is refused (D8).
    Untyped,
    Store(KbStoreError),
}

impl std::fmt::Display for TraverseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TraverseError::Untyped => {
                write!(
                    f,
                    "this KB backend cannot see relation types, so a typed path is refused"
                )
            }
            TraverseError::Store(e) => write!(f, "{e}"),
        }
    }
}

impl From<KbStoreError> for TraverseError {
    fn from(e: KbStoreError) -> Self {
        TraverseError::Store(e)
    }
}

/// The edges a hop from `id` may follow under `spec`, each with the node it
/// leads to.
fn hop(
    src: &dyn EdgeSource,
    spec: &PathSpec,
    id: &str,
) -> Result<Vec<(TypedEdge, String)>, TraverseError> {
    let edges = if spec.inverse {
        src.in_edges(id)?
    } else {
        src.out_edges(id)?
    };
    let edges = edges.ok_or(TraverseError::Untyped)?;
    Ok(edges
        .into_iter()
        .filter(|e| spec.matches(e))
        .map(|e| {
            let next = if spec.inverse {
                e.src.clone()
            } else {
                e.dst.clone()
            };
            (e, next)
        })
        .collect())
}

/// Evaluate `spec` from `start`.
pub fn walk(
    src: &dyn EdgeSource,
    spec: &PathSpec,
    start: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    let mut out = Walk::default();
    // Breadth-first, each node's hops read once.
    let mut adj: BTreeMap<String, Vec<(TypedEdge, String)>> = BTreeMap::new();
    let mut depth_of: BTreeMap<String, u32> = BTreeMap::from([(start.to_string(), 0)]);
    let mut queue = VecDeque::from([start.to_string()]);
    while let Some(id) = queue.pop_front() {
        let d = depth_of[&id];
        // `depth` is a public field: the bound holds however the spec was made.
        if d >= spec.depth.min(MAX_DEPTH) {
            continue;
        }
        let mut next = hop(src, spec, &id)?;
        for (_, n) in &next {
            if !depth_of.contains_key(n) {
                if out.reached.len() >= limits.max_nodes {
                    out.truncated = true;
                    continue;
                }
                depth_of.insert(n.clone(), d + 1);
                out.reached.push((n.clone(), d + 1));
                queue.push_back(n.clone());
            }
        }
        // An edge to a node the budget left out is not walked: every path
        // ends at a node in `reached`.
        next.retain(|(_, n)| depth_of.contains_key(n));
        adj.insert(id, next);
    }
    simple_paths(
        &adj,
        start,
        spec.depth.min(MAX_DEPTH),
        limits.max_paths,
        &mut out,
    );
    out.cycles = cycles(&adj);
    Ok(out)
}

/// [`walk`] over a store, reading it the cheaper way for `spec` (ADR-121
/// D8: chosen by measuring the real function). Measured on a copy of a real
/// store of 28,226 edges (2026-11-30, release build):
///
/// | read                       | 10 walks, depth 1 | 10 walks, depth 3 | 3 impacts, depth 3 |
/// |----------------------------|-------------------|-------------------|--------------------|
/// | per hop                    | 86 ms             | 9.6 s             | 110 s              |
/// | one read + [`EdgeIndex`]   | 524 ms + 8 ms     | 524 ms + 65 ms    | 524 ms + 33 ms     |
///
/// An inverse hop reads `links` whole (no `dst` index, #265/#753), so a
/// per-hop impact costs one full read per node it expands. Depth 1 reads per
/// hop (one read at most); deeper walks read once. Cozo recursive rules
/// found the depth-3 reachable sets in 136 ms (10 forward) and 289 ms (3
/// inverse) but return no paths, cycles or origins; a region read in Cozo
/// feeding this walk is the candidate when a surface needs one interactive
/// walk faster than one read.
pub fn walk_store(
    store: &crate::CozoKbStore,
    spec: &PathSpec,
    start: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    walk_kb_store(store, spec, start, limits)
}

/// [`walk_store`] over any [`crate::KbStore`], read the same way (per hop at
/// depth 1, one read and an [`EdgeIndex`] deeper). A store that cannot see
/// relation types refuses ([`TraverseError::Untyped`]).
pub fn walk_kb_store(
    store: &dyn crate::KbStore,
    spec: &PathSpec,
    start: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    if spec.depth <= 1 {
        walk(&StoreEdges(store), spec, start, limits)
    } else {
        let ix = EdgeIndex::from_kb_store(store)?.ok_or(TraverseError::Untyped)?;
        walk(&ix, spec, start, limits)
    }
}

/// [`impact`] over any [`crate::KbStore`], read as [`walk_kb_store`] reads it:
/// what the editor's and the daemon's surfaces call (ADR-127 M1).
pub fn impact_kb_store(
    store: &dyn crate::KbStore,
    spec: &PathSpec,
    node: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    let mut rev = spec.clone();
    rev.inverse = !rev.inverse;
    walk_kb_store(store, &rev, node, limits)
}

/// [`impact`] over a store, read as [`walk_store`] reads it.
pub fn impact_store(
    store: &crate::CozoKbStore,
    spec: &PathSpec,
    node: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    impact_kb_store(store, spec, node, limits)
}

/// The reverse closure of `node` under `spec`: what reaches it.
pub fn impact(
    src: &dyn EdgeSource,
    spec: &PathSpec,
    node: &str,
    limits: Limits,
) -> Result<Walk, TraverseError> {
    let mut rev = spec.clone();
    rev.inverse = !rev.inverse;
    walk(src, &rev, node, limits)
}

fn simple_paths(
    adj: &BTreeMap<String, Vec<(TypedEdge, String)>>,
    start: &str,
    depth: u32,
    max: usize,
    out: &mut Walk,
) {
    // Iterative depth-first search: (node, path so far, nodes on it).
    let mut stack: Vec<(String, Vec<TypedEdge>, BTreeSet<String>)> = vec![(
        start.to_string(),
        Vec::new(),
        BTreeSet::from([start.to_string()]),
    )];
    while let Some((id, path, on)) = stack.pop() {
        if path.len() as u32 >= depth {
            continue;
        }
        for (e, n) in adj.get(&id).into_iter().flatten().rev() {
            if on.contains(n) {
                continue; // simple paths only: a cycle is reported, not walked
            }
            let mut p = path.clone();
            p.push(e.clone());
            if out.paths.len() >= max {
                out.truncated = true;
                return;
            }
            out.paths.push(p.clone());
            let mut o = on.clone();
            o.insert(n.clone());
            stack.push((n.clone(), p, o));
        }
    }
}

/// Strongly connected components with a cycle (Tarjan's, iterative).
fn cycles(adj: &BTreeMap<String, Vec<(TypedEdge, String)>>) -> Vec<Vec<String>> {
    let mut t = Tarjan {
        adj,
        index: BTreeMap::new(),
        low: BTreeMap::new(),
        on_stack: BTreeSet::new(),
        stack: Vec::new(),
        out: Vec::new(),
    };
    for root in adj.keys() {
        if !t.index.contains_key(root) {
            t.visit_from(root);
        }
    }
    t.out.sort();
    t.out
}

/// Tarjan's algorithm, iterative (a deep graph must not overflow the stack).
struct Tarjan<'a> {
    adj: &'a BTreeMap<String, Vec<(TypedEdge, String)>>,
    index: BTreeMap<&'a String, usize>,
    low: BTreeMap<&'a String, usize>,
    on_stack: BTreeSet<&'a String>,
    stack: Vec<&'a String>,
    out: Vec<Vec<String>>,
}

/// A node being visited: it, its successors, the next one to look at.
type Frame<'a> = (&'a String, Vec<&'a String>, usize);

impl<'a> Tarjan<'a> {
    /// `n`'s successors among the expanded nodes.
    fn succ(&self, n: &str) -> Vec<&'a String> {
        let adj: &'a BTreeMap<String, Vec<(TypedEdge, String)>> = self.adj;
        adj.get(n)
            .map(|v| {
                v.iter()
                    .map(|(_, x)| x)
                    .filter(|x| adj.contains_key(*x))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn open(&mut self, v: &'a String) -> Frame<'a> {
        let n = self.index.len();
        self.index.insert(v, n);
        self.low.insert(v, n);
        self.stack.push(v);
        self.on_stack.insert(v);
        (v, self.succ(v), 0)
    }

    /// `v` is done: when it roots a component, pop it, and keep it if it
    /// is a cycle (more than one node, or a node with an edge to itself).
    fn close(&mut self, v: &'a String) {
        if self.low[v] != self.index[v] {
            return;
        }
        let mut comp = Vec::new();
        while let Some(x) = self.stack.pop() {
            self.on_stack.remove(x);
            comp.push(x.clone());
            if x == v {
                break;
            }
        }
        let self_loop = comp.len() == 1 && self.succ(v).contains(&v);
        if comp.len() > 1 || self_loop {
            comp.sort();
            self.out.push(comp);
        }
    }

    fn visit_from(&mut self, root: &'a String) {
        let mut work = vec![self.open(root)];
        while let Some((v, ss, i)) = work.last_mut() {
            let v = *v;
            let Some(&w) = ss.get(*i) else {
                work.pop();
                if let Some((p, _, _)) = work.last() {
                    let l = self.low[*p].min(self.low[v]);
                    self.low.insert(*p, l);
                }
                self.close(v);
                continue;
            };
            *i += 1;
            if !self.index.contains_key(w) {
                work.push(self.open(w));
            } else if self.on_stack.contains(w) {
                let l = self.index[w].min(self.low[v]);
                self.low.insert(v, l);
            }
        }
    }
}

#[cfg(test)]
#[path = "traverse_tests.rs"]
mod tests;
