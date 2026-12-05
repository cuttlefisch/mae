//! Certificates: the proof objects the kernel checks (ADR-123 D4).
//!
//! A certificate says *why* a formula has a value; the kernel re-derives
//! every step against the snapshot and enumerates every domain itself, so a
//! certificate can never skip an object. Its JSON form is what the Rust and
//! Lean kernels exchange.

use serde::{Deserialize, Serialize};

/// A sub-certificate about one object, named by id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub p: Cert,
}

/// An object a `no-path` stops at: which `unless` selector holds of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocked {
    pub id: String,
    pub sel: usize,
    pub p: Cert,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "c", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Cert {
    /// An atom or a constant: the kernel evaluates it.
    Atom,
    /// `not`: the operand has the opposite value.
    Not { p: Box<Cert> },
    /// `and` true / `or` false: every operand, in order.
    All { ps: Vec<Cert> },
    /// `and` false / `or` true: the operand at `i`.
    Pick { i: usize, p: Box<Cert> },
    /// `implies` true because its antecedent is false.
    ImpLeft { p: Box<Cert> },
    /// `implies` true because its consequent is true.
    ImpRight { p: Box<Cert> },
    /// `implies` false: antecedent true, consequent false.
    ImpBoth { a: Box<Cert>, b: Box<Cert> },
    /// `forall` true / `exists` false: one item per object of the (closed)
    /// kind, in the snapshot's order.
    Each { items: Vec<Item> },
    /// `forall` false / `exists` true: one object.
    Witness { id: String, p: Box<Cert> },
    /// `at-least n` true: n objects with distinct known keys.
    AtLeastTrue { items: Vec<Item> },
    /// `at-least n` false: the objects whose body is false; every other
    /// object of the closed kind is counted.
    AtLeastFalse { excluded: Vec<Item> },
    /// `no-path` true: an invariant set closed under the edges.
    NoPathTrue {
        inv: Vec<String>,
        src_out: Vec<Item>,
        blocked: Vec<Blocked>,
        dst_out: Vec<Item>,
    },
    /// `no-path` false: a path, and per object after the first, one
    /// certificate per applicable `unless` selector that it fails.
    NoPathFalse {
        edges: Vec<String>,
        src: Box<Cert>,
        dst: Box<Cert>,
        clear: Vec<Vec<Cert>>,
    },
}
