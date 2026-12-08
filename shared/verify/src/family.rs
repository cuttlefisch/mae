//! Kind families: one quantifier over every part of a partitioned kind
//! (ADR-123 D7, `assemble_domain`).
//!
//! The assembler splits a kind's evidence by domain, so a host's version
//! evidence may be `evidence-hypervisor/version` or
//! `evidence-hypervisor@vcenter/version`. A requirement about every host
//! must look in every part, and must pick up a domain added later without
//! being rewritten. So a binder's kind may be a **family**, written with
//! one `@*`:
//!
//! ```text
//! (exists (e evidence-hypervisor@*/version) BODY)
//! ```
//!
//! Before parsing, against the snapshot's declared kinds, `X@*Y` stands for
//! the kind `XY` and every kind `X@dY` with `d` a domain name (lower-case
//! letters, digits and `_`, starting with a letter). An `exists` becomes the
//! `or` of one `exists` per member, a `forall` the `and`, in kind order. The
//! formula decided, typed and hashed is that expansion, so a verdict names
//! every part it looked in; the kernel never sees a family.
//!
//! A family with no member is refused, as an undeclared kind is. `at-least`
//! counts distinct objects across one kind, so a family there is refused
//! rather than counted per part.

use std::collections::BTreeMap;

use crate::assemble::plain_name;
use crate::define::MAX_NODES;
use crate::formula::{FormulaError, Sx};
use crate::model::KindDecl;

/// The marker a family's kind carries.
pub const FAMILY: &str = "@*";

fn err<T>(msg: impl Into<String>) -> Result<T, FormulaError> {
    Err(FormulaError(msg.into()))
}

/// The declared kinds a family names, in order.
pub fn members<'k>(family: &str, kinds: &'k BTreeMap<String, KindDecl>) -> Vec<&'k str> {
    let Some((head, tail)) = family.split_once(FAMILY) else {
        return Vec::new();
    };
    if tail.contains(FAMILY) {
        return Vec::new();
    }
    kinds
        .keys()
        .map(String::as_str)
        .filter(|k| {
            k.strip_prefix(head)
                .and_then(|r| r.strip_suffix(tail))
                .is_some_and(|mid| mid.is_empty() || mid.strip_prefix('@').is_some_and(plain_name))
        })
        .collect()
}

/// `sx` with every family expanded against `kinds`.
pub fn expand(sx: &Sx, kinds: &BTreeMap<String, KindDecl>) -> Result<Sx, FormulaError> {
    walk(sx, kinds)
}

fn walk(sx: &Sx, kinds: &BTreeMap<String, KindDecl>) -> Result<Sx, FormulaError> {
    let Sx::List(items) = sx else {
        return Ok(sx.clone());
    };
    let items: Vec<Sx> = items
        .iter()
        .map(|i| walk(i, kinds))
        .collect::<Result<_, _>>()?;
    let head = match items.first() {
        Some(Sx::Sym(h)) => h.as_str(),
        _ => return Ok(Sx::List(items)),
    };
    // `(at-least N (VAR KIND) …)` binds second, the quantifiers first.
    let at = if head == "at-least" { 2 } else { 1 };
    let Some(family) = items
        .get(at)
        .and_then(binder_kind)
        .filter(|k| k.contains(FAMILY))
    else {
        return Ok(Sx::List(items));
    };
    let join = match head {
        "exists" => "or",
        "forall" => "and",
        "at-least" => return err(format!("at-least cannot count across the family {family}")),
        _ => return Ok(Sx::List(items)),
    };
    let ms = members(family, kinds);
    if ms.is_empty() {
        return err(format!("no declared kind is in the family {family}"));
    }
    let mut each: Vec<Sx> = ms
        .into_iter()
        .map(|k| {
            let mut q = items.clone();
            if let Sx::List(b) = &mut q[1] {
                b[1] = Sx::Sym(k.to_string());
            }
            Sx::List(q)
        })
        .collect();
    let out = if each.len() == 1 {
        each.remove(0)
    } else {
        Sx::List(
            std::iter::once(Sx::Sym(join.to_string()))
                .chain(each)
                .collect(),
        )
    };
    // Checked at each level, so nested families cannot grow unchecked.
    if size(&out) > MAX_NODES {
        return err(format!("the expansion exceeds {MAX_NODES} nodes"));
    }
    Ok(out)
}

/// A binder's kind, if `sx` is `(VAR KIND)`.
fn binder_kind(sx: &Sx) -> Option<&str> {
    match sx {
        Sx::List(b) if b.len() == 2 => match (&b[0], &b[1]) {
            (Sx::Sym(_), Sx::Sym(k)) => Some(k.as_str()),
            _ => None,
        },
        _ => None,
    }
}

fn size(sx: &Sx) -> usize {
    match sx {
        Sx::List(items) => 1 + items.iter().map(size).sum::<usize>(),
        _ => 1,
    }
}
