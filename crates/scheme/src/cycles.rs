//! Cycle collection for the refcounted Scheme heap.
//!
//! The heap is `Rc` refcounted, so a cycle is never freed by counting alone.
//! The compiler avoids the common one, a procedure reaching itself through
//! the cell of its own name (`Op::LoadSelf`); what remains, such as mutual
//! recursion or a closure stored in a variable it captures, goes through a
//! cell that a closure captured. Every such cell is registered here when it
//! is created, and a collection finds the ones only garbage can reach.
//!
//! **Trial deletion** (Bacon and Rajan, 2001; CPython's `gc` module works the
//! same way): from the candidates, explore the subgraph of cells and closures
//! (with [`Reach::All`], also pairs, vectors, hash tables and continuations).
//! A node's references from
//! outside that subgraph are its strong count minus the edges found inside
//! it. Every node with an outside reference is live, and so is everything it
//! reaches; the rest is garbage, and clearing its cells, vectors and tables
//! breaks every cycle in it: pairs, a closure's captures and a continuation
//! are immutable once made, so each cycle passes through one of those three.
//!
//! It is conservative by construction: a reference the walk does not see (a
//! VM frame, a library environment, a constant in compiled code, Rust code
//! holding an `Rc`) only ever counts as an outside reference, so it can keep
//! garbage alive but never makes a live node look dead. A walk that cannot
//! finish (a cell already borrowed, or more nodes than the budget) changes
//! nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::hash_table::HashTable;
use crate::value::{Closure, ConsCell, Continuation, Value};

type Cell = Rc<RefCell<Value>>;

/// Candidates registered before an automatic collection is due. After each
/// collection the threshold becomes twice the surviving candidates, so the
/// cost of re-walking live cells stays proportional to the cells created.
const BASE_THRESHOLD: usize = 10_000;

/// Nodes one walk may visit before giving up, as a multiple of the
/// candidates it starts from (with a floor), so a candidate that reaches a
/// very large structure cannot stall the VM.
const BUDGET_PER_CANDIDATE: usize = 64;
const BUDGET_FLOOR: usize = 1 << 20;

/// Which node kinds a collection walks through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Cells and closures: the automatic collection, whose cost does not
    /// depend on the size of the data closures hold.
    Closures,
    /// Also pairs, vectors, hash tables and continuations: `(gc-collect!)`.
    All,
}

/// What one collection did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Nodes walked.
    pub visited: usize,
    /// Cells, vectors and tables cleared because only garbage could reach
    /// them.
    pub cleared: usize,
}

enum Node {
    Cell(Cell),
    Closure(Rc<Closure>),
    Pair(Rc<ConsCell>),
    Vector(Rc<RefCell<Vec<Value>>>),
    Table(Rc<RefCell<HashTable>>),
    Continuation(Rc<Continuation>),
}

impl Node {
    fn key(&self) -> usize {
        match self {
            Node::Cell(c) => Rc::as_ptr(c) as *const () as usize,
            Node::Closure(c) => Rc::as_ptr(c) as *const () as usize,
            Node::Pair(p) => Rc::as_ptr(p) as *const () as usize,
            Node::Vector(v) => Rc::as_ptr(v) as *const () as usize,
            Node::Table(t) => Rc::as_ptr(t) as *const () as usize,
            Node::Continuation(k) => Rc::as_ptr(k) as *const () as usize,
        }
    }

    fn strong(&self) -> usize {
        match self {
            Node::Cell(c) => Rc::strong_count(c),
            Node::Closure(c) => Rc::strong_count(c),
            Node::Pair(p) => Rc::strong_count(p),
            Node::Vector(v) => Rc::strong_count(v),
            Node::Table(t) => Rc::strong_count(t),
            Node::Continuation(k) => Rc::strong_count(k),
        }
    }

    /// The nodes this one holds a strong reference to, one per reference;
    /// `None` when a cell, vector or table is borrowed, so the walk must
    /// give up.
    fn children(&self, reach: Reach) -> Option<Vec<Node>> {
        let mut out = Vec::new();
        match self {
            Node::Cell(c) => out.extend(as_node(&*c.try_borrow().ok()?, reach)),
            Node::Closure(c) => out.extend(c.upvalues.iter().cloned().map(Node::Cell)),
            Node::Pair(p) => {
                out.extend(as_node(&p.0, reach));
                out.extend(as_node(&p.1, reach));
            }
            Node::Vector(v) => {
                for item in v.try_borrow().ok()?.iter() {
                    out.extend(as_node(item, reach));
                }
            }
            // A key is kept as given: a pair or vector key is a reference.
            Node::Table(t) => {
                for (key, value) in t.try_borrow().ok()?.entries.values() {
                    out.extend(as_node(key, reach));
                    out.extend(as_node(value, reach));
                }
            }
            Node::Continuation(k) => continuation_children(k, reach, &mut out),
        }
        Some(out)
    }
}

/// A continuation's references: its saved stack, each saved frame's
/// captured cells (one edge per `Rc`, so a cell held twice is two edges) and
/// closure, and its dynamic-wind thunks. A frame's module environment is not
/// walked: it only ever counts as an outside reference.
fn continuation_children(k: &Continuation, reach: Reach, out: &mut Vec<Node>) {
    out.extend(k.stack.iter().filter_map(|v| as_node(v, reach)));
    for frame in &k.frames {
        out.extend(frame.upvalues.iter().cloned().map(Node::Cell));
        out.extend(frame.local_cells.values().cloned().map(Node::Cell));
        out.extend(frame.closure.iter().cloned().map(Node::Closure));
    }
    for w in &k.winders {
        out.extend(as_node(&w.before, reach));
        out.extend(as_node(&w.after, reach));
    }
}

fn as_node(value: &Value, reach: Reach) -> Option<Node> {
    match value {
        Value::Closure(c) => Some(Node::Closure(c.clone())),
        _ if reach == Reach::Closures => None,
        Value::Pair(p) => Some(Node::Pair(p.clone())),
        Value::Vector(v) => Some(Node::Vector(v.clone())),
        Value::HashTable(t) => Some(Node::Table(t.clone())),
        Value::Continuation(k) => Some(Node::Continuation(k.clone())),
        _ => None,
    }
}

/// The registered candidates and the collector's counters.
#[derive(Debug)]
pub struct CycleCollector {
    candidates: Vec<Weak<RefCell<Value>>>,
    threshold: usize,
    /// Collections that ran to completion.
    pub collections: u64,
    /// Cells and vectors cleared, over all collections.
    pub cleared: u64,
}

impl Default for CycleCollector {
    fn default() -> Self {
        CycleCollector {
            candidates: Vec::new(),
            threshold: BASE_THRESHOLD,
            collections: 0,
            cleared: 0,
        }
    }
}

impl CycleCollector {
    /// Record a cell a closure captured: the only place a cycle can start.
    pub fn register(&mut self, cell: &Cell) {
        self.candidates.push(Rc::downgrade(cell));
    }

    /// Whether enough candidates have accumulated for an automatic run.
    pub fn due(&self) -> bool {
        self.candidates.len() >= self.threshold
    }

    /// Registered candidates whose cell still exists.
    pub fn live_candidates(&self) -> usize {
        self.candidates
            .iter()
            .filter(|w| w.strong_count() > 0)
            .count()
    }

    /// Find and break the garbage cycles reachable from the candidates.
    /// `None` when the walk could not finish; nothing was changed then.
    pub fn collect(&mut self, reach: Reach) -> Option<Outcome> {
        self.candidates.retain(|w| w.strong_count() > 0);
        let budget = BUDGET_FLOOR.max(self.candidates.len() * BUDGET_PER_CANDIDATE);
        let roots: Vec<Cell> = self.candidates.iter().filter_map(Weak::upgrade).collect();
        let outcome = match Graph::walk(roots, reach, budget) {
            Some(graph) => {
                let visited = graph.nodes.len();
                let cleared = graph.clear_garbage();
                self.collections += 1;
                self.cleared += cleared as u64;
                Some(Outcome { visited, cleared })
            }
            None => None,
        };
        // The graph and everything it cleared are dropped by now.
        self.candidates.retain(|w| w.strong_count() > 0);
        self.threshold = BASE_THRESHOLD.max(self.candidates.len() * 2);
        if outcome.is_none() {
            self.threshold = self.threshold.saturating_mul(2);
        }
        outcome
    }
}

struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Vec<usize>>,
}

impl Graph {
    fn walk(roots: Vec<Cell>, reach: Reach, budget: usize) -> Option<Graph> {
        let mut graph = Graph {
            nodes: Vec::new(),
            edges: Vec::new(),
        };
        let mut index: HashMap<usize, usize> = HashMap::new();
        let mut work = Vec::new();
        let mut intern = |graph: &mut Graph, node: Node, work: &mut Vec<usize>| -> usize {
            let key = node.key();
            if let Some(&i) = index.get(&key) {
                return i; // `node`, a second clone, drops here.
            }
            let i = graph.nodes.len();
            graph.nodes.push(node);
            graph.edges.push(Vec::new());
            index.insert(key, i);
            work.push(i);
            i
        };
        for root in roots {
            intern(&mut graph, Node::Cell(root), &mut work);
        }
        while let Some(i) = work.pop() {
            if graph.nodes.len() > budget {
                return None;
            }
            for child in graph.nodes[i].children(reach)? {
                let j = intern(&mut graph, child, &mut work);
                graph.edges[i].push(j);
            }
        }
        Some(graph)
    }

    /// Clear every cell, vector and table that no outside reference reaches, and
    /// return how many. Consumes the graph: its clones must be gone before
    /// the cleared values drop, or they would keep each other alive.
    fn clear_garbage(self) -> usize {
        let n = self.nodes.len();
        // Outside references: strong count, minus the graph's own clone,
        // minus every edge inside the graph.
        let mut outside: Vec<usize> = self.nodes.iter().map(|n| n.strong() - 1).collect();
        for targets in &self.edges {
            for &j in targets {
                // Every edge is a strong reference, so this cannot underflow;
                // if it did, wrapping makes the node look live: the safe side.
                debug_assert!(outside[j] > 0, "an edge that is not a reference");
                outside[j] = outside[j].wrapping_sub(1);
            }
        }
        let mut live = vec![false; n];
        let mut stack: Vec<usize> = (0..n).filter(|&i| outside[i] > 0).collect();
        for &i in &stack {
            live[i] = true;
        }
        while let Some(i) = stack.pop() {
            for &j in &self.edges[i] {
                if !live[j] {
                    live[j] = true;
                    stack.push(j);
                }
            }
        }
        let mut dropped = Vec::new();
        let mut cleared = 0;
        for (node, _) in self.nodes.iter().zip(&live).filter(|(_, &l)| !l) {
            match node {
                Node::Cell(c) => {
                    if let Ok(mut v) = c.try_borrow_mut() {
                        dropped.push(std::mem::replace(&mut *v, Value::Void));
                        cleared += 1;
                    }
                }
                Node::Vector(v) => {
                    if let Ok(mut v) = v.try_borrow_mut() {
                        dropped.extend(v.drain(..));
                        cleared += 1;
                    }
                }
                Node::Table(t) => {
                    if let Ok(mut t) = t.try_borrow_mut() {
                        for (_, (key, value)) in t.entries.drain(..) {
                            dropped.push(key);
                            dropped.push(value);
                        }
                        cleared += 1;
                    }
                }
                Node::Closure(_) | Node::Pair(_) | Node::Continuation(_) => {}
            }
        }
        drop(self);
        drop(dropped);
        cleared
    }
}

#[cfg(test)]
#[path = "cycles_tests.rs"]
mod tests;
