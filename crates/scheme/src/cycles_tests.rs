//! The collector against an independent reachability oracle, on random heaps.
//!
//! A heap is built from cells, closures, vectors, pairs, hash tables and
//! continuations with arbitrary edges, so cycles of every shape occur. The test keeps strong references
//! only to a random set of roots and weak references to everything. After a
//! collection:
//! - **safety**: every node the roots reach still exists, and every cell,
//!   vector and table still holds exactly what it held;
//! - **completeness** (`Reach::All`): every other node is freed, except what
//!   a garbage cycle no registered cell reaches keeps alive. Such a cycle,
//!   a vector that contains itself for one, is out of the collector's reach by
//!   design: its candidates are the cells closures capture.

use super::*;
use crate::hash_table::HashKey;
use crate::lisp_error::Arity;
use crate::value::{CallFrame, Winder};
use proptest::prelude::*;

/// What a cell or vector slot holds.
#[derive(Clone, Copy, Debug)]
enum Slot {
    Nothing,
    Closure(usize),
    Vector(usize),
    Pair(usize),
    Table(usize),
    Cont(usize),
}

/// A continuation: its saved stack, one saved frame (captured cells, local
/// cells and a closure) and one dynamic-wind pair. It is immutable, so it
/// holds no continuation; cells, vectors and tables can hold it.
#[derive(Clone, Debug)]
struct ContShape {
    stack: Vec<Slot>,
    upvalues: Vec<usize>,
    local_cells: Vec<usize>,
    closure: Option<usize>,
    winder: (Slot, Slot),
}

#[derive(Clone, Debug)]
struct Shape {
    cells: Vec<Slot>,
    /// Each closure's captured cells.
    closures: Vec<Vec<usize>>,
    vectors: Vec<Vec<Slot>>,
    /// Each pair's car and cdr, closures only (pairs are immutable, so built
    /// after the closures).
    pairs: Vec<(usize, usize)>,
    /// Each table's values, under the keys 0, 1, …
    tables: Vec<Vec<Slot>>,
    conts: Vec<ContShape>,
    /// Roots: (kind, index) with kind 0 cell, 1 closure, 2 vector, 3 pair,
    /// 4 table, 5 continuation.
    roots: Vec<(u8, usize)>,
}

const N: usize = 8;
/// Node kinds.
const K: usize = 6;

fn slot() -> impl Strategy<Value = Slot> {
    prop_oneof![
        Just(Slot::Nothing),
        (0..N).prop_map(Slot::Closure),
        (0..N).prop_map(Slot::Vector),
        (0..N).prop_map(Slot::Pair),
        (0..N).prop_map(Slot::Table),
        (0..N).prop_map(Slot::Cont),
    ]
}

/// What a continuation can hold: anything made before it.
fn cont_slot() -> impl Strategy<Value = Slot> {
    slot().prop_map(|s| match s {
        Slot::Cont(_) => Slot::Nothing,
        s => s,
    })
}

fn cont() -> impl Strategy<Value = ContShape> {
    (
        prop::collection::vec(cont_slot(), 0..3),
        prop::collection::vec(0..N, 0..3),
        prop::collection::vec(0..N, 0..2),
        prop::option::of(0..N),
        (cont_slot(), cont_slot()),
    )
        .prop_map(
            |(stack, upvalues, local_cells, closure, winder)| ContShape {
                stack,
                upvalues,
                local_cells,
                closure,
                winder,
            },
        )
}

fn shape() -> impl Strategy<Value = Shape> {
    (
        prop::collection::vec(slot(), N),
        prop::collection::vec(prop::collection::vec(0..N, 0..3), N),
        prop::collection::vec(prop::collection::vec(slot(), 0..3), N),
        prop::collection::vec((0..N, 0..N), N),
        prop::collection::vec(prop::collection::vec(slot(), 0..3), N),
        prop::collection::vec(cont(), N),
        prop::collection::vec((0..K as u8, 0..N), 0..4),
    )
        .prop_map(
            |(cells, closures, vectors, pairs, tables, conts, roots)| Shape {
                cells,
                closures,
                vectors,
                pairs,
                tables,
                conts,
                roots,
            },
        )
}

struct Heap {
    cells: Vec<Rc<RefCell<Value>>>,
    closures: Vec<Rc<Closure>>,
    vectors: Vec<Rc<RefCell<Vec<Value>>>>,
    pairs: Vec<Rc<ConsCell>>,
    tables: Vec<Rc<RefCell<HashTable>>>,
    conts: Vec<Rc<Continuation>>,
}

impl Heap {
    fn build(shape: &Shape) -> Heap {
        let cells: Vec<_> = (0..N).map(|_| Rc::new(RefCell::new(Value::Void))).collect();
        let closures: Vec<_> = shape
            .closures
            .iter()
            .map(|caps| {
                Rc::new(Closure {
                    code: crate::compiler::Code::empty(),
                    upvalues: caps.iter().map(|&c| cells[c].clone()).collect(),
                    arity: Arity::Fixed(0),
                    name: None,
                    doc: None,
                    module_env: None,
                })
            })
            .collect();
        let pairs: Vec<_> = shape
            .pairs
            .iter()
            .map(|&(a, d)| {
                Rc::new(ConsCell(
                    Value::Closure(closures[a].clone()),
                    Value::Closure(closures[d].clone()),
                ))
            })
            .collect();
        let vectors: Vec<_> = (0..N).map(|_| Rc::new(RefCell::new(Vec::new()))).collect();
        let tables: Vec<_> = (0..N)
            .map(|_| Rc::new(RefCell::new(HashTable::default())))
            .collect();
        let mut heap = Heap {
            cells,
            closures,
            vectors,
            pairs,
            tables,
            conts: Vec::new(),
        };
        // Continuations hold no continuation, so all can be made now.
        heap.conts = shape.conts.iter().map(|k| heap.cont(k)).collect();
        for (i, s) in shape.cells.iter().enumerate() {
            *heap.cells[i].borrow_mut() = heap.value(*s);
        }
        for (i, slots) in shape.vectors.iter().enumerate() {
            *heap.vectors[i].borrow_mut() = slots.iter().map(|s| heap.value(*s)).collect();
        }
        for (i, slots) in shape.tables.iter().enumerate() {
            let mut t = heap.tables[i].borrow_mut();
            for (j, s) in slots.iter().enumerate() {
                t.entries.insert(
                    HashKey::Int(j as i64),
                    (Value::Int(j as i64), heap.value(*s)),
                );
            }
        }
        heap
    }

    fn cont(&self, k: &ContShape) -> Rc<Continuation> {
        let frame = CallFrame {
            code: crate::compiler::Code::empty(),
            ip: 0,
            bp: 0,
            function_name: None,
            upvalues: k.upvalues.iter().map(|&c| self.cells[c].clone()).collect(),
            local_cells: k
                .local_cells
                .iter()
                .enumerate()
                .map(|(slot, &c)| (slot, self.cells[c].clone()))
                .collect(),
            module_env: None,
            closure: k.closure.map(|c| self.closures[c].clone()),
        };
        Rc::new(Continuation {
            stack: k.stack.iter().map(|s| self.value(*s)).collect(),
            frames: vec![frame],
            invoked: false,
            winders: vec![Winder {
                before: self.value(k.winder.0),
                after: self.value(k.winder.1),
            }],
        })
    }

    fn value(&self, s: Slot) -> Value {
        match s {
            Slot::Nothing => Value::Int(7),
            Slot::Closure(i) => Value::Closure(self.closures[i].clone()),
            Slot::Vector(i) => Value::Vector(self.vectors[i].clone()),
            Slot::Pair(i) => Value::Pair(self.pairs[i].clone()),
            Slot::Table(i) => Value::HashTable(self.tables[i].clone()),
            Slot::Cont(i) => Value::Continuation(self.conts[i].clone()),
        }
    }
}

/// Node ids in the oracle: kind * N + index.
fn successors(shape: &Shape, id: usize) -> Vec<usize> {
    let slot_id = |s: Slot| match s {
        Slot::Nothing => None,
        Slot::Closure(i) => Some(N + i),
        Slot::Vector(i) => Some(2 * N + i),
        Slot::Pair(i) => Some(3 * N + i),
        Slot::Table(i) => Some(4 * N + i),
        Slot::Cont(i) => Some(5 * N + i),
    };
    let i = id % N;
    match id / N {
        0 => slot_id(shape.cells[i]).into_iter().collect(),
        1 => shape.closures[i].clone(),
        2 => shape.vectors[i]
            .iter()
            .filter_map(|&s| slot_id(s))
            .collect(),
        3 => vec![N + shape.pairs[i].0, N + shape.pairs[i].1],
        4 => shape.tables[i].iter().filter_map(|&s| slot_id(s)).collect(),
        _ => {
            let k = &shape.conts[i];
            let mut out: Vec<usize> = k.stack.iter().filter_map(|&s| slot_id(s)).collect();
            out.extend(k.upvalues.iter().chain(&k.local_cells));
            out.extend(k.closure.map(|c| N + c));
            out.extend(slot_id(k.winder.0));
            out.extend(slot_id(k.winder.1));
            out
        }
    }
}

/// What `starts` reach, `starts` included.
fn reachable(shape: &Shape, starts: impl IntoIterator<Item = usize>) -> Vec<bool> {
    let mut seen = vec![false; K * N];
    let mut stack: Vec<usize> = starts.into_iter().collect();
    while let Some(id) = stack.pop() {
        if !std::mem::replace(&mut seen[id], true) {
            stack.extend(successors(shape, id));
        }
    }
    seen
}

/// What must survive a full collection: what the roots reach, and what a
/// cycle that no surviving candidate cell reaches keeps alive.
fn kept(shape: &Shape, roots: &[usize]) -> Vec<bool> {
    let cyclic: Vec<usize> = (0..K * N)
        .filter(|&x| reachable(shape, successors(shape, x))[x])
        .collect();
    // Before the collection, refcounting has freed all but what the roots
    // or a cycle keep; the candidates are the cells among those.
    let before = reachable(shape, roots.iter().chain(&cyclic).copied());
    let from_candidates = reachable(shape, (0..N).filter(|&c| before[c]));
    let unseen = cyclic.into_iter().filter(|&x| !from_candidates[x]);
    reachable(shape, roots.iter().copied().chain(unseen))
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Closure(x), Value::Closure(y)) => Rc::ptr_eq(x, y),
        (Value::Vector(x), Value::Vector(y)) => Rc::ptr_eq(x, y),
        (Value::Pair(x), Value::Pair(y)) => Rc::ptr_eq(x, y),
        (Value::HashTable(x), Value::HashTable(y)) => Rc::ptr_eq(x, y),
        (Value::Continuation(x), Value::Continuation(y)) => Rc::ptr_eq(x, y),
        (Value::Int(x), Value::Int(y)) => x == y,
        _ => false,
    }
}

/// Weak references to every heap node, indexed by oracle id.
struct Weaks {
    cells: Vec<Weak<RefCell<Value>>>,
    closures: Vec<Weak<Closure>>,
    vectors: Vec<Weak<RefCell<Vec<Value>>>>,
    pairs: Vec<Weak<ConsCell>>,
    tables: Vec<Weak<RefCell<HashTable>>>,
    conts: Vec<Weak<Continuation>>,
}

impl Weaks {
    fn of(heap: &Heap) -> Weaks {
        Weaks {
            cells: heap.cells.iter().map(Rc::downgrade).collect(),
            closures: heap.closures.iter().map(Rc::downgrade).collect(),
            vectors: heap.vectors.iter().map(Rc::downgrade).collect(),
            pairs: heap.pairs.iter().map(Rc::downgrade).collect(),
            tables: heap.tables.iter().map(Rc::downgrade).collect(),
            conts: heap.conts.iter().map(Rc::downgrade).collect(),
        }
    }

    fn alive(&self, id: usize) -> bool {
        let i = id % N;
        match id / N {
            0 => self.cells[i].strong_count() > 0,
            1 => self.closures[i].strong_count() > 0,
            2 => self.vectors[i].strong_count() > 0,
            3 => self.pairs[i].strong_count() > 0,
            4 => self.tables[i].strong_count() > 0,
            _ => self.conts[i].strong_count() > 0,
        }
    }
}

/// Strong references to the roots: cells, and the other kinds as values.
fn hold_roots(shape: &Shape, heap: &Heap) -> (Vec<Rc<RefCell<Value>>>, Vec<Value>) {
    let mut cells = Vec::new();
    let mut values = Vec::new();
    for &(k, i) in &shape.roots {
        match k {
            0 => cells.push(heap.cells[i].clone()),
            1 => values.push(Value::Closure(heap.closures[i].clone())),
            2 => values.push(Value::Vector(heap.vectors[i].clone())),
            3 => values.push(Value::Pair(heap.pairs[i].clone())),
            4 => values.push(Value::HashTable(heap.tables[i].clone())),
            _ => values.push(Value::Continuation(heap.conts[i].clone())),
        }
    }
    (cells, values)
}

/// What each reachable cell, vector and table holds. Only reachable ones:
/// an expectation for an unreachable node would keep it alive.
type Expected = (
    Vec<Option<Value>>,
    Vec<Option<Vec<Value>>>,
    Vec<Option<Vec<Value>>>,
);

fn expectations(shape: &Shape, heap: &Heap, live: &[bool]) -> Expected {
    let cells = (0..N)
        .map(|i| live[i].then(|| heap.value(shape.cells[i])))
        .collect();
    let vectors = (0..N)
        .map(|i| live[2 * N + i].then(|| shape.vectors[i].iter().map(|&s| heap.value(s)).collect()))
        .collect();
    let tables = (0..N)
        .map(|i| live[4 * N + i].then(|| shape.tables[i].iter().map(|&s| heap.value(s)).collect()))
        .collect();
    (cells, vectors, tables)
}

/// Every reachable node exists and every reachable cell and vector is unchanged.
fn assert_safe(weaks: &Weaks, live: &[bool], expected: &Expected) -> Result<(), TestCaseError> {
    for id in (0..K * N).filter(|&id| live[id]) {
        prop_assert!(weaks.alive(id), "reachable node {} was freed", id);
    }
    for (i, want) in expected.0.iter().enumerate() {
        if let (Some(want), Some(cell)) = (want, weaks.cells[i].upgrade()) {
            prop_assert!(same(&cell.borrow(), want), "reachable cell {} changed", i);
        }
    }
    for (i, want) in expected.1.iter().enumerate() {
        if let (Some(want), Some(vector)) = (want, weaks.vectors[i].upgrade()) {
            let got = vector.borrow();
            prop_assert_eq!(got.len(), want.len(), "reachable vector {} changed", i);
            for (g, w) in got.iter().zip(want) {
                prop_assert!(same(g, w), "reachable vector {} changed", i);
            }
        }
    }
    for (i, want) in expected.2.iter().enumerate() {
        if let (Some(want), Some(table)) = (want, weaks.tables[i].upgrade()) {
            let got = table.borrow();
            prop_assert_eq!(
                got.entries.len(),
                want.len(),
                "reachable table {} changed",
                i
            );
            for ((key, g), w) in got.entries.values().zip(want) {
                prop_assert!(same(g, w), "reachable table {} changed", i);
                prop_assert!(matches!(key, Value::Int(_)), "a table key changed");
            }
        }
    }
    Ok(())
}

fn check(shape: &Shape, reach: Reach) -> Result<(), TestCaseError> {
    let heap = Heap::build(shape);
    let mut gc = CycleCollector::default();
    for c in &heap.cells {
        gc.register(c);
    }
    let roots = hold_roots(shape, &heap);
    let weaks = Weaks::of(&heap);
    let root_ids: Vec<usize> = shape
        .roots
        .iter()
        .map(|&(k, i)| k as usize * N + i)
        .collect();
    let live = reachable(shape, root_ids.iter().copied());
    let kept = kept(shape, &root_ids);
    let expected = expectations(shape, &heap, &live);
    // From here the test holds only the roots and the expectations.
    drop(heap);

    prop_assert!(gc.collect(reach).is_some());
    assert_safe(&weaks, &live, &expected)?;
    if reach == Reach::All {
        for (id, &keep) in kept.iter().enumerate() {
            prop_assert!(keep || !weaks.alive(id), "garbage node {} survived", id);
        }
    }
    drop(roots);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn full_collection_is_safe_and_complete(shape in shape()) {
        check(&shape, Reach::All)?;
    }

    #[test]
    fn closure_collection_is_safe(shape in shape()) {
        check(&shape, Reach::Closures)?;
    }
}

/// Without vectors and pairs, the automatic collection is complete too.
#[test]
fn closure_collection_frees_every_cell_and_closure_cycle() {
    // Two procedures that call each other, each through the other's cell,
    // and a third that captures its own cell: all unreachable.
    let cells: Vec<_> = (0..3).map(|_| Rc::new(RefCell::new(Value::Void))).collect();
    let make = |caps: &[usize]| {
        Rc::new(Closure {
            code: crate::compiler::Code::empty(),
            upvalues: caps.iter().map(|&c| cells[c].clone()).collect(),
            arity: Arity::Fixed(0),
            name: None,
            doc: None,
            module_env: None,
        })
    };
    let (even, odd, own) = (make(&[1]), make(&[0]), make(&[2]));
    *cells[0].borrow_mut() = Value::Closure(even.clone());
    *cells[1].borrow_mut() = Value::Closure(odd.clone());
    *cells[2].borrow_mut() = Value::Closure(own.clone());
    let mut gc = CycleCollector::default();
    for c in &cells {
        gc.register(c);
    }
    let weak: Vec<_> = [&even, &odd, &own]
        .iter()
        .map(|c| Rc::downgrade(c))
        .collect();
    drop((even, odd, own, cells));
    assert!(
        weak.iter().all(|w| w.strong_count() == 1),
        "a cycle should hold each"
    );

    let outcome = gc.collect(Reach::Closures).unwrap();
    assert_eq!(outcome.cleared, 3);
    assert!(
        weak.iter().all(|w| w.strong_count() == 0),
        "cycles survived"
    );
    assert_eq!((gc.collections, gc.cleared), (1, 3));
    assert_eq!(gc.live_candidates(), 0);
}

/// A walk that meets a borrowed cell gives up and changes nothing.
#[test]
fn a_borrowed_cell_aborts_the_collection() {
    let cell = Rc::new(RefCell::new(Value::Void));
    let own = Rc::new(Closure {
        code: crate::compiler::Code::empty(),
        upvalues: vec![cell.clone()],
        arity: Arity::Fixed(0),
        name: None,
        doc: None,
        module_env: None,
    });
    *cell.borrow_mut() = Value::Closure(own.clone());
    let mut gc = CycleCollector::default();
    gc.register(&cell);
    let weak = Rc::downgrade(&own);
    drop(own);
    {
        let _in_use = cell.borrow_mut();
        assert_eq!(gc.collect(Reach::All), None);
    }
    assert_eq!(gc.collections, 0);
    assert!(weak.strong_count() > 0);
    drop(cell);
    assert!(weak.strong_count() > 0, "the cycle alone keeps it");
    assert_eq!(gc.collect(Reach::All).map(|o| o.cleared), Some(1));
    assert_eq!(weak.strong_count(), 0);
}

/// The threshold follows the survivors, so re-walking live cells is paid
/// for by new registrations.
#[test]
fn the_threshold_doubles_the_survivors() {
    let mut gc = CycleCollector::default();
    let live: Vec<_> = (0..BASE_THRESHOLD)
        .map(|_| Rc::new(RefCell::new(Value::Int(1))))
        .collect();
    for c in &live {
        gc.register(c);
    }
    assert!(gc.due());
    assert_eq!(gc.collect(Reach::Closures).map(|o| o.cleared), Some(0));
    assert!(!gc.due());
    for c in &live[..BASE_THRESHOLD - 1] {
        gc.register(c);
    }
    assert!(!gc.due(), "due again before twice the survivors");
    gc.register(&live[0]);
    assert!(gc.due());
}
