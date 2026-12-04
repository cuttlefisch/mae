//! Hash tables for Scheme (`make-hash-table` and the SRFI 69 names).
//!
//! Keys compare with `equal?` semantics over the values a script uses as keys:
//! strings, symbols, exact integers, characters, booleans, the empty list, and
//! lists or vectors of those (a Python tuple key). Any other key (a float, a
//! procedure, a port) is an error, never a silent identity key.
//!
//! Iteration (`hash-table-keys`, `hash-table->alist`, `hash-table-walk`) is in
//! insertion order, so a script's output is the same on every run: a tool
//! ported from Python, whose dicts keep insertion order, prints in the order
//! it did there. Deleting a key keeps the others in order.

use std::fmt;
use std::rc::Rc;

use indexmap::IndexMap;

use crate::lisp_error::LispError;
use crate::value::Value;

/// How deep a list or vector key may nest; deeper (or a cyclic list) is an error.
const MAX_KEY_DEPTH: usize = 32;

/// A key, as compared and hashed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HashKey {
    Null,
    Bool(bool),
    Int(i64),
    /// Canonical, so equal integers have equal keys (see `crate::numeric`).
    BigInt(Rc<num_bigint::BigInt>),
    Rational(Rc<num_rational::BigRational>),
    Char(char),
    Str(Rc<str>),
    Symbol(Rc<str>),
    List(Vec<HashKey>),
    Vector(Vec<HashKey>),
}

impl HashKey {
    /// The key for `v`, or an error naming what cannot be a key.
    pub fn of(v: &Value) -> Result<HashKey, LispError> {
        Self::at(v, 0)
    }

    fn at(v: &Value, depth: usize) -> Result<HashKey, LispError> {
        if depth > MAX_KEY_DEPTH {
            return Err(LispError::user(
                "hash table key nests too deeply (or is a cyclic list)",
                vec![],
            ));
        }
        Ok(match v {
            Value::Null => HashKey::Null,
            Value::Bool(b) => HashKey::Bool(*b),
            Value::Int(i) => HashKey::Int(*i),
            Value::BigInt(b) => HashKey::BigInt(Rc::clone(b)),
            Value::Rational(r) => HashKey::Rational(Rc::clone(r)),
            Value::Char(c) => HashKey::Char(*c),
            Value::String(s) => HashKey::Str(Rc::clone(s)),
            Value::Symbol(s) => HashKey::Symbol(Rc::from(s.name())),
            Value::Pair(_) => {
                let mut items = Vec::new();
                let mut cur = v.clone();
                while let Value::Pair(p) = cur {
                    if items.len() > 1 << 16 {
                        return Err(LispError::user("hash table key list is too long", vec![]));
                    }
                    items.push(Self::at(&p.0, depth + 1)?);
                    cur = p.1.clone();
                }
                if !matches!(cur, Value::Null) {
                    return Err(LispError::user(
                        "a hash table key must be a proper list",
                        vec![v.to_string()],
                    ));
                }
                HashKey::List(items)
            }
            Value::Vector(items) => HashKey::Vector(
                items
                    .borrow()
                    .iter()
                    .map(|x| Self::at(x, depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            other => {
                return Err(LispError::type_error(
                    "a hash table key (string, symbol, exact integer, char, boolean, \
                     or a list or vector of those)",
                    other.type_name(),
                ))
            }
        })
    }
}

/// A Scheme hash table: entries in insertion order, each keeping the key as given.
#[derive(Default)]
pub struct HashTable {
    pub entries: IndexMap<HashKey, (Value, Value)>,
}

impl fmt::Debug for HashTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#<hash-table {}>", self.entries.len())
    }
}
