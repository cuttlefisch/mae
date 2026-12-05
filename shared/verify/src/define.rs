//! A catalogue's definitions: named formula templates, expanded before
//! parsing (ADR-123 D7).
//!
//! `fresh`, `trusted` or `independent` are written once, as definitions, and
//! a requirement uses them like forms: `(fresh e 30)`. Expansion is
//! syntactic and happens before type checking, so the kernel and the report
//! only ever see the core language, and a verdict binds the hash of the
//! expanded formula.
//!
//! Expansion cannot loop or silently change meaning:
//! - a definition may use only definitions before it, and its body is
//!   expanded when it is defined, so every body is core;
//! - parameters are written `?name`, so a key, a kind or a variable is never
//!   replaced by accident, and every `?name` in a body must be a parameter;
//! - an argument that mentions a name the body binds is refused, rather than
//!   captured by that binder;
//! - an expansion larger than [`MAX_NODES`] is refused.
//!
//! A body's free names (keys, kinds, and any variable it does not bind) are
//! read where it is used. A definition that needs one of the caller's
//! variables should take it as a parameter.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::formula::{read_sx, FormulaError, Sx};

/// The most S-expression nodes one expansion may produce.
pub const MAX_NODES: usize = 100_000;

/// Names a definition may not take: the core forms and terms.
const RESERVED: &[&str] = &[
    "=", "<", "<=", "has", "same", "not", "and", "or", "implies", "forall", "exists", "at-least",
    "no-path", "unless", "attr", "instant", "+", "-", "from", "to",
];

/// A definition as written in a catalogue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub name: String,
    #[serde(default)]
    pub params: Vec<String>,
    /// The body, as an S-expression over the parameters.
    pub body: String,
}

fn err<T>(msg: impl Into<String>) -> Result<T, FormulaError> {
    Err(FormulaError(msg.into()))
}

/// Definitions, each body already expanded to core.
#[derive(Debug, Default)]
pub struct Library {
    defs: BTreeMap<String, (Vec<String>, Sx)>,
}

impl Library {
    /// Check and expand every definition, in order.
    pub fn new(defs: &[Definition]) -> Result<Library, FormulaError> {
        let mut lib = Library::default();
        for d in defs {
            lib.define(d)
                .map_err(|e| FormulaError(format!("definition {:?}: {}", d.name, e.0)))?;
        }
        Ok(lib)
    }

    fn define(&mut self, d: &Definition) -> Result<(), FormulaError> {
        if RESERVED.contains(&d.name.as_str()) || d.name.starts_with('?') || d.name.is_empty() {
            return err("that name is reserved");
        }
        if self.defs.contains_key(&d.name) {
            return err("defined twice");
        }
        let mut seen = BTreeSet::new();
        for p in &d.params {
            if !p.starts_with('?') || p.len() < 2 {
                return err(format!("parameter {p:?} must be written ?name"));
            }
            if !seen.insert(p) {
                return err(format!("parameter {p:?} is listed twice"));
            }
        }
        let body = self.expand(&read_sx(&d.body)?)?;
        let mut syms = BTreeSet::new();
        symbols(&body, &mut syms);
        if let Some(p) = syms
            .iter()
            .find(|s| s.starts_with('?') && !seen.contains(s))
        {
            return err(format!("{p} is not a parameter"));
        }
        if let Some(b) = binders(&body).iter().find(|b| b.starts_with('?')) {
            return err(format!("a parameter, {b}, cannot be bound"));
        }
        self.defs.insert(d.name.clone(), (d.params.clone(), body));
        Ok(())
    }

    /// Expand every use of a definition in `sx`. Parameters are left in
    /// place, so this also expands a definition's own body.
    pub fn expand(&self, sx: &Sx) -> Result<Sx, FormulaError> {
        let out = self.expand_in(sx)?;
        if size(&out) > MAX_NODES {
            return err(format!("the expansion exceeds {MAX_NODES} nodes"));
        }
        Ok(out)
    }

    fn expand_in(&self, sx: &Sx) -> Result<Sx, FormulaError> {
        let Sx::List(items) = sx else {
            return Ok(sx.clone());
        };
        let args: Vec<Sx> = items
            .iter()
            .map(|i| self.expand_in(i))
            .collect::<Result<_, _>>()?;
        let Some(Sx::Sym(head)) = items.first() else {
            return Ok(Sx::List(args));
        };
        let Some((params, body)) = self.defs.get(head) else {
            return Ok(Sx::List(args));
        };
        let args = &args[1..];
        if args.len() != params.len() {
            return err(format!(
                "({head} …) takes {} arguments, not {}",
                params.len(),
                args.len()
            ));
        }
        let bound = binders(body);
        for a in args {
            let mut syms = BTreeSet::new();
            symbols(a, &mut syms);
            if let Some(c) = syms.iter().find(|s| bound.contains(*s)) {
                return err(format!(
                    "an argument of ({head} …) names {c}, which its definition binds"
                ));
            }
        }
        let map: BTreeMap<&str, &Sx> = params.iter().map(String::as_str).zip(args).collect();
        let out = substitute(body, &map);
        if size(&out) > MAX_NODES {
            return err(format!("the expansion exceeds {MAX_NODES} nodes"));
        }
        Ok(out)
    }

    /// Expand a requirement's formula text: the result is core, with no
    /// `?name` left.
    pub fn expand_text(&self, text: &str) -> Result<Sx, FormulaError> {
        let out = self.expand(&read_sx(text)?)?;
        let mut syms = BTreeSet::new();
        symbols(&out, &mut syms);
        if let Some(p) = syms.iter().find(|s| s.starts_with('?')) {
            return err(format!("{p} is only meaningful inside a definition"));
        }
        Ok(out)
    }
}

fn substitute(sx: &Sx, map: &BTreeMap<&str, &Sx>) -> Sx {
    match sx {
        Sx::Sym(s) => map
            .get(s.as_str())
            .map_or_else(|| sx.clone(), |a| (*a).clone()),
        Sx::List(items) => Sx::List(items.iter().map(|i| substitute(i, map)).collect()),
        _ => sx.clone(),
    }
}

fn symbols(sx: &Sx, out: &mut BTreeSet<String>) {
    match sx {
        Sx::Sym(s) => {
            out.insert(s.clone());
        }
        Sx::List(items) => items.iter().for_each(|i| symbols(i, out)),
        _ => {}
    }
}

fn size(sx: &Sx) -> usize {
    match sx {
        Sx::List(items) => 1 + items.iter().map(size).sum::<usize>(),
        _ => 1,
    }
}

/// The variables `sx` binds anywhere: quantifiers, `at-least`, and
/// `no-path`'s selectors.
fn binders(sx: &Sx) -> BTreeSet<String> {
    fn first(sx: Option<&Sx>, out: &mut BTreeSet<String>) {
        if let Some(Sx::List(b)) = sx {
            if let Some(Sx::Sym(v)) = b.first() {
                out.insert(v.clone());
            }
        }
    }
    fn walk(sx: &Sx, out: &mut BTreeSet<String>) {
        let Sx::List(items) = sx else { return };
        if let Some(Sx::Sym(h)) = items.first() {
            match h.as_str() {
                "forall" | "exists" => first(items.get(1), out),
                "at-least" => first(items.get(2), out),
                "no-path" => {
                    first(items.get(1), out);
                    first(items.get(2), out);
                    if let Some(Sx::List(u)) = items.get(4) {
                        u.iter().skip(1).for_each(|s| first(Some(s), out));
                    }
                }
                _ => {}
            }
        }
        items.iter().for_each(|i| walk(i, out));
    }
    let mut out = BTreeSet::new();
    walk(sx, &mut out);
    out
}

impl fmt::Display for Sx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sx::Int(n) => write!(f, "{n}"),
            Sx::Bool(b) => f.write_str(if *b { "#t" } else { "#f" }),
            Sx::Str(s) => write!(f, "{}", serde_json::to_string(s).map_err(|_| fmt::Error)?),
            Sx::Sym(s) => f.write_str(s),
            Sx::List(items) => {
                f.write_str("(")?;
                for (i, x) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{x}")?;
                }
                f.write_str(")")
            }
        }
    }
}
