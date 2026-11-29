//! Collections and helpers a ported script needs that R7RS-small lacks:
//! hash tables (SRFI 69 names), a stable sort (SRFI 132's `list-sort`, plus
//! `sort` and `sort-by`), a total order over the values scripts sort by
//! (`default-compare`), and a seeded random generator.
//!
//! Everything here is deterministic: hash tables iterate in insertion order,
//! sorts are stable, and the generator is the reference PCG32
//! (pcg-random.org's `pcg32_srandom_r`), so a seed gives the same sequence on
//! every platform and release (a test pins the published vectors).

use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

use crate::hash_table::{HashKey, HashTable};
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::{ForeignFn, Value};
use crate::vm::Vm;

pub fn register(vm: &mut Vm) {
    register_hash_tables(vm);
    register_hash_table_views(vm);
    register_hash_table_whole(vm);
    register_compare(vm);
    register_random(vm);
    bootstrap(vm);
}

// ---------------------------------------------------------------- hash tables

fn table(v: &Value, name: &str) -> Result<Rc<RefCell<HashTable>>, LispError> {
    match v {
        Value::HashTable(t) => Ok(Rc::clone(t)),
        other => Err(LispError::type_error(
            format!("{name}: a hash table"),
            other.type_name(),
        )),
    }
}

fn register_hash_tables(vm: &mut Vm) {
    let pure = tier::PURE;
    vm.register_fn(
        "make-hash-table",
        "A new, empty hash table (keys compare with equal?; iteration is in insertion order)",
        Arity::Fixed(0),
        pure,
        |_| {
            Ok(Value::HashTable(Rc::new(
                RefCell::new(HashTable::default()),
            )))
        },
    );
    vm.register_fn(
        "hash-table?",
        "#t if the argument is a hash table",
        Arity::Fixed(1),
        pure,
        |a| Ok(Value::Bool(matches!(a[0], Value::HashTable(_)))),
    );
    vm.register_fn(
        "hash-table-set!",
        "Set KEY to VALUE in TABLE (a new key goes last in the order)",
        Arity::Fixed(3),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-set!")?;
            let k = HashKey::of(&a[1])?;
            t.borrow_mut()
                .entries
                .insert(k, (a[1].clone(), a[2].clone()));
            Ok(Value::Void)
        },
    );
    vm.register_fn(
        "hash-table-ref/default",
        "The value for KEY in TABLE, or DEFAULT",
        Arity::Fixed(3),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-ref/default")?;
            let k = HashKey::of(&a[1])?;
            let found = t.borrow().entries.get(&k).map(|(_, v)| v.clone());
            Ok(found.unwrap_or_else(|| a[2].clone()))
        },
    );
    for name in ["hash-table-contains?", "hash-table-exists?"] {
        vm.register_fn(
            name,
            "#t if TABLE has KEY",
            Arity::Fixed(2),
            pure,
            move |a| {
                let t = table(&a[0], name)?;
                let k = HashKey::of(&a[1])?;
                let has = t.borrow().entries.contains_key(&k);
                Ok(Value::Bool(has))
            },
        );
    }
    vm.register_fn(
        "hash-table-delete!",
        "Remove KEY from TABLE; the rest keep their order",
        Arity::Fixed(2),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-delete!")?;
            let k = HashKey::of(&a[1])?;
            t.borrow_mut().entries.shift_remove(&k);
            Ok(Value::Void)
        },
    );
}

/// What a table holds: its size, keys, values and entries, in insertion order.
fn register_hash_table_views(vm: &mut Vm) {
    let pure = tier::PURE;
    for name in ["hash-table-size", "hash-table-count"] {
        vm.register_fn(
            name,
            "The number of keys in TABLE",
            Arity::Fixed(1),
            pure,
            move |a| {
                let n = table(&a[0], name)?.borrow().entries.len();
                Ok(Value::Int(n as i64))
            },
        );
    }
    vm.register_fn(
        "hash-table-keys",
        "TABLE's keys, in insertion order",
        Arity::Fixed(1),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-keys")?;
            let keys: Vec<Value> = t
                .borrow()
                .entries
                .values()
                .map(|(k, _)| k.clone())
                .collect();
            Ok(Value::list(keys))
        },
    );
    vm.register_fn(
        "hash-table-values",
        "TABLE's values, in insertion order",
        Arity::Fixed(1),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-values")?;
            let vals: Vec<Value> = t
                .borrow()
                .entries
                .values()
                .map(|(_, v)| v.clone())
                .collect();
            Ok(Value::list(vals))
        },
    );
    vm.register_fn(
        "hash-table->alist",
        "TABLE as a list of (key . value), in insertion order",
        Arity::Fixed(1),
        pure,
        |a| {
            let t = table(&a[0], "hash-table->alist")?;
            let pairs: Vec<Value> = t
                .borrow()
                .entries
                .values()
                .map(|(k, v)| Value::cons(k.clone(), v.clone()))
                .collect();
            Ok(Value::list(pairs))
        },
    );
}

/// Emptying and copying a table.
fn register_hash_table_whole(vm: &mut Vm) {
    let pure = tier::PURE;
    vm.register_fn(
        "hash-table-clear!",
        "Remove every key from TABLE",
        Arity::Fixed(1),
        pure,
        |a| {
            table(&a[0], "hash-table-clear!")?
                .borrow_mut()
                .entries
                .clear();
            Ok(Value::Void)
        },
    );
    vm.register_fn(
        "hash-table-copy",
        "A new table with TABLE's entries, in the same order",
        Arity::Fixed(1),
        pure,
        |a| {
            let t = table(&a[0], "hash-table-copy")?;
            let entries = t.borrow().entries.clone();
            Ok(Value::HashTable(Rc::new(RefCell::new(HashTable {
                entries,
            }))))
        },
    );
}

// ------------------------------------------------------------------- ordering

/// Where a value's type sorts among the others in `default-compare`.
fn rank(v: &Value) -> Option<u8> {
    Some(match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Int(_) | Value::Float(_) => 2,
        Value::Char(_) => 3,
        Value::String(_) => 4,
        Value::Symbol(_) => 5,
        Value::Pair(_) => 6,
        Value::Vector(_) => 7,
        _ => return None,
    })
}

/// A total order over the values scripts sort by. Numbers compare by value
/// (exact and inexact together; NaN is an error), strings and symbols by
/// code point, lists and vectors element by element (shorter first on a
/// common prefix); values of different types by type, in `rank` order.
pub fn default_compare(a: &Value, b: &Value) -> Result<Ordering, LispError> {
    let (ra, rb) = match (rank(a), rank(b)) {
        (Some(x), Some(y)) => (x, y),
        _ => {
            let bad = if rank(a).is_none() { a } else { b };
            return Err(LispError::type_error(
                "default-compare: a number, string, symbol, char, boolean, list or vector",
                bad.type_name(),
            ));
        }
    };
    if ra != rb {
        return Ok(ra.cmp(&rb));
    }
    Ok(match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Int(_) | Value::Float(_), _) => {
            let (x, y) = (num(a)?, num(b)?);
            x.partial_cmp(&y)
                .ok_or_else(|| LispError::user("default-compare: NaN has no order", vec![]))?
        }
        (Value::Char(x), Value::Char(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Symbol(x), Value::Symbol(y)) => x.name().cmp(y.name()),
        (Value::Pair(_), Value::Pair(_)) => compare_seq(&list_items(a)?, &list_items(b)?)?,
        (Value::Vector(x), Value::Vector(y)) => compare_seq(&x.borrow(), &y.borrow())?,
        _ => Ordering::Equal, // Null against Null
    })
}

fn num(v: &Value) -> Result<f64, LispError> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(LispError::type_error("a number", other.type_name())),
    }
}

fn list_items(v: &Value) -> Result<Vec<Value>, LispError> {
    let mut out = Vec::new();
    let mut cur = v.clone();
    while let Value::Pair(p) = cur {
        out.push(p.0.clone());
        cur = p.1.clone();
    }
    Ok(out)
}

fn compare_seq(a: &[Value], b: &[Value]) -> Result<Ordering, LispError> {
    for (x, y) in a.iter().zip(b) {
        let o = default_compare(x, y)?;
        if o != Ordering::Equal {
            return Ok(o);
        }
    }
    Ok(a.len().cmp(&b.len()))
}

fn register_compare(vm: &mut Vm) {
    vm.register_fn(
        "default-compare",
        "-1, 0 or 1 as A sorts before, with or after B: numbers by value, strings \
         and symbols by code point, lists and vectors element by element, and \
         different types in a fixed order (null, boolean, number, char, string, \
         symbol, list, vector)",
        Arity::Fixed(2),
        tier::PURE,
        |a| {
            Ok(Value::Int(match default_compare(&a[0], &a[1])? {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            }))
        },
    );
}

// --------------------------------------------------------------------- random

/// The reference PCG32 (XSH-RR, 64-bit state), as `pcg32_srandom_r` and
/// `pcg32_random_r` in pcg-random.org's pcg_basic.c.
#[derive(Clone, Debug)]
pub struct Pcg32 {
    state: u64,
    inc: u64,
}

impl Pcg32 {
    const MULT: u64 = 6_364_136_223_846_793_005;

    pub fn new(seed: u64, stream: u64) -> Self {
        let mut g = Pcg32 {
            state: 0,
            inc: (stream << 1) | 1,
        };
        g.next_u32();
        g.state = g.state.wrapping_add(seed);
        g.next_u32();
        g
    }

    pub fn next_u32(&mut self) -> u32 {
        let old = self.state;
        self.state = old.wrapping_mul(Self::MULT).wrapping_add(self.inc);
        let xorshifted = (((old >> 18) ^ old) >> 27) as u32;
        let rot = (old >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    pub fn next_u64(&mut self) -> u64 {
        (u64::from(self.next_u32()) << 32) | u64::from(self.next_u32())
    }

    /// A float in [0, 1) from the top 53 bits of a 64-bit draw.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// An integer in [0, n), unbiased: draws in the uneven tail are redrawn.
    pub fn below(&mut self, n: u64) -> u64 {
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let x = self.next_u64();
            if x < zone {
                return x % n;
            }
        }
    }
}

/// The stream every generator uses, so a seed alone fixes the sequence (54 is
/// the reference demo's, which the test vectors use).
pub const STREAM: u64 = 54;

fn register_random(vm: &mut Vm) {
    vm.register_fn(
        "make-random-generator",
        "A random generator seeded with the exact integer SEED, as a procedure: \
         (g) is a float in [0, 1), (g N) an integer in [0, N). The same seed gives \
         the same sequence everywhere (reference PCG32).",
        Arity::Fixed(1),
        tier::PURE,
        |a| {
            let seed = match &a[0] {
                Value::Int(i) => *i as u64,
                other => {
                    return Err(LispError::type_error(
                        "make-random-generator: an exact integer seed",
                        other.type_name(),
                    ))
                }
            };
            let g = RefCell::new(Pcg32::new(seed, STREAM));
            Ok(Value::Foreign(Rc::new(ForeignFn {
                name: "random-generator".to_string(),
                func: Box::new(move |args| match args.first() {
                    None => Ok(Value::Float(g.borrow_mut().next_f64())),
                    Some(Value::Int(n)) if *n >= 1 => {
                        Ok(Value::Int(g.borrow_mut().below(*n as u64) as i64))
                    }
                    Some(other) => Err(LispError::type_error(
                        "random-generator: a positive exact integer N",
                        other.type_name(),
                    )),
                }),
                arity: Arity::Multi(vec![0, 1]),
                doc: "(g) a float in [0, 1); (g N) an integer in [0, N)".to_string(),
                tier: tier::PURE,
            })))
        },
    );
}

// ------------------------------------------------- Scheme-level definitions

/// What needs to call a Scheme procedure, written in Scheme. The sorts are
/// stable bottom-up merge sorts with tail-recursive loops, so a long list
/// cannot exhaust a stack.
fn bootstrap(vm: &mut Vm) {
    let code = r#"
        (define (%rev-onto acc tail)
          (if (null? acc) tail (%rev-onto (cdr acc) (cons (car acc) tail))))

        ;; Merge two sorted lists; on a tie the left one's element goes first.
        (define (%merge less? a b)
          (let loop ((a a) (b b) (acc '()))
            (cond ((null? a) (%rev-onto acc b))
                  ((null? b) (%rev-onto acc a))
                  ((less? (car b) (car a)) (loop a (cdr b) (cons (car b) acc)))
                  (else (loop (cdr a) b (cons (car a) acc))))))

        (define (%merge-pairs less? runs)
          (let loop ((rs runs) (acc '()))
            (cond ((null? rs) (%rev-onto acc '()))
                  ((null? (cdr rs)) (%rev-onto (cons (car rs) acc) '()))
                  (else (loop (cddr rs) (cons (%merge less? (car rs) (cadr rs)) acc))))))

        (define (%singletons lst)
          (let loop ((l lst) (acc '()))
            (if (null? l) (%rev-onto acc '()) (loop (cdr l) (cons (list (car l)) acc)))))

        ;; SRFI 132: a new list, sorted by LESS?, stable.
        (define (list-sort less? lst)
          (if (or (null? lst) (null? (cdr lst)))
              lst
              (let pass ((runs (%singletons lst)))
                (if (null? (cdr runs)) (car runs) (pass (%merge-pairs less? runs))))))

        ;; (sort SEQ LESS?): a list or a vector, sorted, stable.
        (define (sort seq less?)
          (if (vector? seq)
              (list->vector (list-sort less? (vector->list seq)))
              (list-sort less? seq)))

        ;; (sort-by KEY SEQ [LESS?]): sorted by (KEY x), each key computed once;
        ;; keys compare with default-compare unless LESS? is given. Stable.
        (define (sort-by key seq . less)
          (let* ((key<? (if (null? less)
                            (lambda (a b) (< (default-compare a b) 0))
                            (car less)))
                 (lst (if (vector? seq) (vector->list seq) seq))
                 (tagged (map (lambda (x) (cons (key x) x)) lst))
                 (sorted (map cdr (list-sort (lambda (a b) (key<? (car a) (car b))) tagged))))
            (if (vector? seq) (list->vector sorted) sorted)))

        ;; SRFI 69: the value for KEY, else (THUNK), else an error.
        (define (hash-table-ref table key . thunk)
          (if (hash-table-contains? table key)
              (hash-table-ref/default table key #f)
              (if (null? thunk)
                  (error "hash-table-ref: no such key" key)
                  ((car thunk)))))

        (define (hash-table-update!/default table key proc default)
          (hash-table-set! table key (proc (hash-table-ref/default table key default))))

        (define (hash-table-update! table key proc . thunk)
          (hash-table-set! table key (proc (apply hash-table-ref table key thunk))))

        ;; Call (PROC key value) for each entry, in insertion order, over a
        ;; snapshot, so PROC may change the table.
        (define (hash-table-walk table proc)
          (for-each (lambda (kv) (proc (car kv) (cdr kv))) (hash-table->alist table)))

        (define (alist->hash-table alist)
          (let ((t (make-hash-table)))
            (for-each (lambda (kv)
                        (if (not (hash-table-contains? t (car kv)))
                            (hash-table-set! t (car kv) (cdr kv))))
                      alist)
            t))
    "#;
    vm.eval(code)
        .unwrap_or_else(|e| panic!("failed to bootstrap collections: {e}"));
}

#[cfg(test)]
#[path = "collections_tests.rs"]
mod tests;
