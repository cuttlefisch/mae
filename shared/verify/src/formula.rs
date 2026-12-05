//! The formula language (ADR-123 D3): its syntax tree, its JSON form (what
//! the two kernels exchange), its S-expression form (what people write), and
//! its type checker.
//!
//! Formulas are data. Nothing here evaluates anything; a formula is
//! type-checked against a snapshot's schema before any kernel sees it, and an
//! ill-typed one is refused rather than evaluated.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{nfc, KindDecl, Ty};

/// An object a formula talks about: a bound variable, or an end of an edge
/// a variable is bound to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "o", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ObjRef {
    Var { v: String },
    From { v: String },
    To { v: String },
}

/// A term: a constant, an attribute, the instant, or integer arithmetic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Term {
    Int { v: i64 },
    Bool { v: bool },
    Sym { v: String },
    Attr { of: ObjRef, key: String },
    Instant,
    Add { a: Box<Term>, b: Box<Term> },
    Sub { a: Box<Term>, b: Box<Term> },
}

/// `(VAR KIND body)`: the objects of a kind satisfying a formula.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sel {
    pub var: String,
    pub kind: String,
    pub body: Box<Formula>,
}

/// A formula.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "f", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Formula {
    Const {
        v: bool,
    },
    Eq {
        a: Term,
        b: Term,
    },
    Lt {
        a: Term,
        b: Term,
    },
    Le {
        a: Term,
        b: Term,
    },
    Has {
        of: ObjRef,
        key: String,
    },
    Same {
        a: ObjRef,
        b: ObjRef,
    },
    Not {
        p: Box<Formula>,
    },
    And {
        ps: Vec<Formula>,
    },
    Or {
        ps: Vec<Formula>,
    },
    Implies {
        a: Box<Formula>,
        b: Box<Formula>,
    },
    Forall {
        var: String,
        kind: String,
        body: Box<Formula>,
    },
    Exists {
        var: String,
        kind: String,
        body: Box<Formula>,
    },
    /// At least `n` objects of `kind` satisfy `body` with pairwise distinct,
    /// known, present values of `key`.
    AtLeast {
        n: u32,
        var: String,
        kind: String,
        body: Box<Formula>,
        key: String,
    },
    /// No path of one or more `rels` edges from a `src` object to a `dst`
    /// object whose every object after the first fails every applicable
    /// `unless` selector.
    NoPath {
        src: Sel,
        dst: Sel,
        rels: Vec<String>,
        unless: Vec<Sel>,
    },
}

impl Formula {
    /// The formula's identity: SHA-256 of its JSON form, lowercase hex. A
    /// report binds each verdict to the hash of the formula it decided.
    pub fn hash(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("a formula always serializes");
        let digest = Sha256::digest(&bytes);
        let mut out = String::with_capacity(64);
        for b in digest {
            let _ = write!(out, "{b:02x}");
        }
        out
    }
}

// ---------------------------------------------------------------------------
// S-expression reading
// ---------------------------------------------------------------------------

/// Why a formula was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormulaError(pub String);

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "formula refused: {}", self.0)
    }
}

impl std::error::Error for FormulaError {}

fn ferr<T>(msg: impl Into<String>) -> Result<T, FormulaError> {
    Err(FormulaError(msg.into()))
}

/// A read S-expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sx {
    Int(i64),
    Bool(bool),
    Str(String),
    Sym(String),
    List(Vec<Sx>),
}

/// Read exactly one S-expression from `text`.
pub fn read_sx(text: &str) -> Result<Sx, FormulaError> {
    let chars: Vec<char> = text.chars().collect();
    let mut pos = 0;
    let sx = read_one(&chars, &mut pos)?;
    skip_ws(&chars, &mut pos);
    if pos != chars.len() {
        return ferr("text after the formula");
    }
    Ok(sx)
}

fn skip_ws(c: &[char], pos: &mut usize) {
    while *pos < c.len() {
        if c[*pos].is_whitespace() {
            *pos += 1;
        } else if c[*pos] == ';' {
            while *pos < c.len() && c[*pos] != '\n' {
                *pos += 1;
            }
        } else {
            break;
        }
    }
}

fn read_one(c: &[char], pos: &mut usize) -> Result<Sx, FormulaError> {
    skip_ws(c, pos);
    match c.get(*pos) {
        None => ferr("unexpected end of formula"),
        Some('(') => {
            *pos += 1;
            let mut items = Vec::new();
            loop {
                skip_ws(c, pos);
                match c.get(*pos) {
                    None => return ferr("unclosed ("),
                    Some(')') => {
                        *pos += 1;
                        return Ok(Sx::List(items));
                    }
                    _ => items.push(read_one(c, pos)?),
                }
            }
        }
        Some(')') => ferr("unexpected )"),
        Some('"') => {
            *pos += 1;
            let mut s = String::new();
            loop {
                match c.get(*pos) {
                    None => return ferr("unclosed string"),
                    Some('"') => {
                        *pos += 1;
                        return Ok(Sx::Str(nfc(&s)));
                    }
                    Some('\\') => {
                        match c.get(*pos + 1) {
                            Some('"') => s.push('"'),
                            Some('\\') => s.push('\\'),
                            Some('n') => s.push('\n'),
                            _ => return ferr("unknown string escape"),
                        }
                        *pos += 2;
                    }
                    Some(&ch) => {
                        s.push(ch);
                        *pos += 1;
                    }
                }
            }
        }
        Some(_) => {
            let start = *pos;
            while *pos < c.len()
                && !c[*pos].is_whitespace()
                && !matches!(c[*pos], '(' | ')' | '"' | ';')
            {
                *pos += 1;
            }
            let tok: String = c[start..*pos].iter().collect();
            Ok(match tok.as_str() {
                "#t" => Sx::Bool(true),
                "#f" => Sx::Bool(false),
                _ => {
                    let looks_numeric = tok
                        .strip_prefix('-')
                        .unwrap_or(&tok)
                        .chars()
                        .next()
                        .is_some_and(|ch| ch.is_ascii_digit());
                    if looks_numeric {
                        match tok.parse::<i64>() {
                            Ok(n) => Sx::Int(n),
                            Err(_) => return ferr(format!("{tok:?} is not a 64-bit integer")),
                        }
                    } else {
                        Sx::Sym(tok)
                    }
                }
            })
        }
    }
}

/// Parse a formula from its S-expression text.
pub fn parse(text: &str) -> Result<Formula, FormulaError> {
    formula(&read_sx(text)?)
}

/// Parse a formula from an S-expression already read (after definitions
/// are expanded, `crate::define`).
pub fn parse_sx(sx: &Sx) -> Result<Formula, FormulaError> {
    formula(sx)
}

fn sym(sx: &Sx, what: &str) -> Result<String, FormulaError> {
    match sx {
        Sx::Sym(s) => Ok(s.clone()),
        _ => ferr(format!("{what} must be a name")),
    }
}

fn list<'a>(sx: &'a Sx, what: &str) -> Result<&'a [Sx], FormulaError> {
    match sx {
        Sx::List(items) => Ok(items),
        _ => ferr(format!("{what} must be a list")),
    }
}

fn arity(items: &[Sx], n: usize, form: &str) -> Result<(), FormulaError> {
    if items.len() != n {
        return ferr(format!("({form} …) takes {} arguments", n - 1));
    }
    Ok(())
}

fn objref(sx: &Sx) -> Result<ObjRef, FormulaError> {
    match sx {
        Sx::Sym(v) => Ok(ObjRef::Var { v: v.clone() }),
        Sx::List(items) => match items.first() {
            Some(Sx::Sym(h)) if h == "from" || h == "to" => {
                arity(items, 2, h)?;
                let v = sym(&items[1], "an edge variable")?;
                Ok(if h == "from" {
                    ObjRef::From { v }
                } else {
                    ObjRef::To { v }
                })
            }
            _ => ferr("an object is a variable, (from VAR) or (to VAR)"),
        },
        _ => ferr("an object is a variable, (from VAR) or (to VAR)"),
    }
}

fn term(sx: &Sx) -> Result<Term, FormulaError> {
    match sx {
        Sx::Int(v) => Ok(Term::Int { v: *v }),
        Sx::Bool(v) => Ok(Term::Bool { v: *v }),
        Sx::Str(v) => Ok(Term::Sym { v: v.clone() }),
        Sx::Sym(s) if s == "instant" => Ok(Term::Instant),
        Sx::Sym(s) => ferr(format!(
            "{s:?} is not a term; quote a symbol constant as a string"
        )),
        Sx::List(items) => {
            let head = items.first().map(|h| sym(h, "a term's head")).transpose()?;
            match head.as_deref() {
                Some("attr") => {
                    arity(items, 3, "attr")?;
                    Ok(Term::Attr {
                        of: objref(&items[1])?,
                        key: sym(&items[2], "an attribute")?,
                    })
                }
                Some(op @ ("+" | "-")) => {
                    arity(items, 3, op)?;
                    let a = Box::new(term(&items[1])?);
                    let b = Box::new(term(&items[2])?);
                    Ok(if op == "+" {
                        Term::Add { a, b }
                    } else {
                        Term::Sub { a, b }
                    })
                }
                _ => ferr("a term is a constant, instant, (attr OBJ KEY), (+ t t) or (- t t)"),
            }
        }
    }
}

fn binder(sx: &Sx, form: &str) -> Result<(String, String), FormulaError> {
    let items = list(sx, &format!("{form}'s binder"))?;
    if items.len() != 2 {
        return ferr(format!("{form}'s binder is (VAR KIND)"));
    }
    Ok((sym(&items[0], "a variable")?, sym(&items[1], "a kind")?))
}

fn selector(sx: &Sx, what: &str) -> Result<Sel, FormulaError> {
    let items = list(sx, what)?;
    if items.len() != 3 {
        return ferr(format!("{what} is (VAR KIND formula)"));
    }
    Ok(Sel {
        var: sym(&items[0], "a variable")?,
        kind: sym(&items[1], "a kind")?,
        body: Box::new(formula(&items[2])?),
    })
}

fn formula(sx: &Sx) -> Result<Formula, FormulaError> {
    let items = match sx {
        Sx::Bool(v) => return Ok(Formula::Const { v: *v }),
        Sx::List(items) => items,
        _ => return ferr("a formula is #t, #f or a list"),
    };
    let head = match items.first() {
        Some(h) => sym(h, "a formula's head")?,
        None => return ferr("an empty list is not a formula"),
    };
    let rest = &items[1..];
    let many = |rest: &[Sx]| rest.iter().map(formula).collect::<Result<Vec<_>, _>>();
    Ok(match head.as_str() {
        "=" | "<" | "<=" => {
            arity(items, 3, &head)?;
            let (a, b) = (term(&rest[0])?, term(&rest[1])?);
            match head.as_str() {
                "=" => Formula::Eq { a, b },
                "<" => Formula::Lt { a, b },
                _ => Formula::Le { a, b },
            }
        }
        "has" => {
            arity(items, 3, "has")?;
            Formula::Has {
                of: objref(&rest[0])?,
                key: sym(&rest[1], "an attribute")?,
            }
        }
        "same" => {
            arity(items, 3, "same")?;
            Formula::Same {
                a: objref(&rest[0])?,
                b: objref(&rest[1])?,
            }
        }
        "not" => {
            arity(items, 2, "not")?;
            Formula::Not {
                p: Box::new(formula(&rest[0])?),
            }
        }
        "and" => Formula::And { ps: many(rest)? },
        "or" => Formula::Or { ps: many(rest)? },
        "implies" => {
            arity(items, 3, "implies")?;
            Formula::Implies {
                a: Box::new(formula(&rest[0])?),
                b: Box::new(formula(&rest[1])?),
            }
        }
        "forall" | "exists" => {
            arity(items, 3, &head)?;
            let (var, kind) = binder(&rest[0], &head)?;
            let body = Box::new(formula(&rest[1])?);
            if head == "forall" {
                Formula::Forall { var, kind, body }
            } else {
                Formula::Exists { var, kind, body }
            }
        }
        "at-least" => {
            arity(items, 5, "at-least")?;
            let n = match rest[0] {
                Sx::Int(n) if n >= 1 && n <= u32::MAX as i64 => n as u32,
                _ => return ferr("at-least's count is a positive integer"),
            };
            let (var, kind) = binder(&rest[1], "at-least")?;
            Formula::AtLeast {
                n,
                var,
                kind,
                body: Box::new(formula(&rest[2])?),
                key: sym(&rest[3], "at-least's distinct key")?,
            }
        }
        "no-path" => {
            if !(rest.len() == 3 || rest.len() == 4) {
                return ferr("(no-path SRC DST (REL …) [(unless SEL …)])");
            }
            let rels = list(&rest[2], "no-path's relations")?
                .iter()
                .map(|r| sym(r, "a relation kind"))
                .collect::<Result<Vec<_>, _>>()?;
            let unless = match rest.get(3) {
                None => Vec::new(),
                Some(u) => {
                    let u = list(u, "no-path's unless")?;
                    match u.first() {
                        Some(Sx::Sym(h)) if h == "unless" => {}
                        _ => return ferr("no-path's fourth part is (unless SEL …)"),
                    }
                    u[1..]
                        .iter()
                        .map(|s| selector(s, "an unless selector"))
                        .collect::<Result<Vec<_>, _>>()?
                }
            };
            Formula::NoPath {
                src: selector(&rest[0], "no-path's source")?,
                dst: selector(&rest[1], "no-path's destination")?,
                rels,
                unless,
            }
        }
        other => return ferr(format!("unknown formula {other:?}")),
    })
}

// ---------------------------------------------------------------------------
// Printing
// ---------------------------------------------------------------------------

fn q(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

impl fmt::Display for ObjRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjRef::Var { v } => write!(f, "{v}"),
            ObjRef::From { v } => write!(f, "(from {v})"),
            ObjRef::To { v } => write!(f, "(to {v})"),
        }
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Int { v } => write!(f, "{v}"),
            Term::Bool { v } => f.write_str(if *v { "#t" } else { "#f" }),
            Term::Sym { v } => f.write_str(&q(v)),
            Term::Attr { of, key } => write!(f, "(attr {of} {key})"),
            Term::Instant => f.write_str("instant"),
            Term::Add { a, b } => write!(f, "(+ {a} {b})"),
            Term::Sub { a, b } => write!(f, "(- {a} {b})"),
        }
    }
}

impl fmt::Display for Sel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({} {} {})", self.var, self.kind, self.body)
    }
}

impl fmt::Display for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let join = |ps: &[Formula]| ps.iter().map(|p| format!(" {p}")).collect::<String>();
        match self {
            Formula::Const { v } => f.write_str(if *v { "#t" } else { "#f" }),
            Formula::Eq { a, b } => write!(f, "(= {a} {b})"),
            Formula::Lt { a, b } => write!(f, "(< {a} {b})"),
            Formula::Le { a, b } => write!(f, "(<= {a} {b})"),
            Formula::Has { of, key } => write!(f, "(has {of} {key})"),
            Formula::Same { a, b } => write!(f, "(same {a} {b})"),
            Formula::Not { p } => write!(f, "(not {p})"),
            Formula::And { ps } => write!(f, "(and{})", join(ps)),
            Formula::Or { ps } => write!(f, "(or{})", join(ps)),
            Formula::Implies { a, b } => write!(f, "(implies {a} {b})"),
            Formula::Forall { var, kind, body } => write!(f, "(forall ({var} {kind}) {body})"),
            Formula::Exists { var, kind, body } => write!(f, "(exists ({var} {kind}) {body})"),
            Formula::AtLeast {
                n,
                var,
                kind,
                body,
                key,
            } => {
                write!(f, "(at-least {n} ({var} {kind}) {body} {key})")
            }
            Formula::NoPath {
                src,
                dst,
                rels,
                unless,
            } => {
                write!(f, "(no-path {src} {dst} ({})", rels.join(" "))?;
                if !unless.is_empty() {
                    let sels: Vec<String> = unless.iter().map(ToString::to_string).collect();
                    write!(f, " (unless {})", sels.join(" "))?;
                }
                f.write_str(")")
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Type checking
// ---------------------------------------------------------------------------

/// Check `formula` against a schema: every kind and attribute is declared,
/// every variable is bound, `from`/`to` apply only to edges, `<` and
/// arithmetic only to integers, and `=` only to terms of one type.
pub fn typecheck(
    kinds: &BTreeMap<String, KindDecl>,
    formula: &Formula,
) -> Result<(), FormulaError> {
    Checker {
        kinds,
        env: Vec::new(),
    }
    .formula(formula)
}

struct Checker<'a> {
    kinds: &'a BTreeMap<String, KindDecl>,
    env: Vec<(String, String)>,
}

impl Checker<'_> {
    fn kind(&self, k: &str) -> Result<&KindDecl, FormulaError> {
        self.kinds
            .get(k)
            .ok_or_else(|| FormulaError(format!("the kind {k:?} is not declared")))
    }

    fn var_kind(&self, v: &str) -> Result<String, FormulaError> {
        self.env
            .iter()
            .rev()
            .find(|(name, _)| name == v)
            .map(|(_, k)| k.clone())
            .ok_or_else(|| FormulaError(format!("the variable {v:?} is not bound")))
    }

    fn obj_kind(&self, o: &ObjRef) -> Result<String, FormulaError> {
        match o {
            ObjRef::Var { v } => self.var_kind(v),
            ObjRef::From { v } | ObjRef::To { v } => {
                let k = self.var_kind(v)?;
                let Some((from, to)) = &self.kind(&k)?.ends else {
                    return ferr(format!("{v} is a {k}, not an edge, so it has no ends"));
                };
                Ok(if matches!(o, ObjRef::From { .. }) {
                    from.clone()
                } else {
                    to.clone()
                })
            }
        }
    }

    fn attr_ty(&self, o: &ObjRef, key: &str) -> Result<Ty, FormulaError> {
        let k = self.obj_kind(o)?;
        self.kind(&k)?
            .attrs
            .get(key)
            .copied()
            .ok_or_else(|| FormulaError(format!("the kind {k:?} declares no attribute {key:?}")))
    }

    fn term(&self, t: &Term) -> Result<Ty, FormulaError> {
        match t {
            Term::Int { .. } | Term::Instant => Ok(Ty::Int),
            Term::Bool { .. } => Ok(Ty::Bool),
            // The S-expression reader normalises; a formula read from JSON
            // must already be NFC, or it would compare unequal to the same
            // symbol in a snapshot.
            Term::Sym { v } if nfc(v) != *v => ferr(format!("the symbol {v:?} is not in NFC")),
            Term::Sym { .. } => Ok(Ty::Sym),
            Term::Attr { of, key } => self.attr_ty(of, key),
            Term::Add { a, b } | Term::Sub { a, b } => {
                if self.term(a)? != Ty::Int || self.term(b)? != Ty::Int {
                    return ferr(format!("arithmetic on a non-integer in {t}"));
                }
                Ok(Ty::Int)
            }
        }
    }

    fn bound<R>(
        &mut self,
        var: &str,
        kind: &str,
        f: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, FormulaError> {
        self.kind(kind)?;
        self.env.push((var.to_string(), kind.to_string()));
        let r = f(self);
        self.env.pop();
        Ok(r)
    }

    fn sel(&mut self, s: &Sel) -> Result<(), FormulaError> {
        self.bound(&s.var, &s.kind, |c| c.formula(&s.body))?
    }

    fn formula(&mut self, f: &Formula) -> Result<(), FormulaError> {
        match f {
            Formula::Const { .. } => Ok(()),
            Formula::Eq { a, b } => {
                let (ta, tb) = (self.term(a)?, self.term(b)?);
                if ta != tb {
                    return ferr(format!("{f} compares a {ta} with a {tb}"));
                }
                Ok(())
            }
            Formula::Lt { a, b } | Formula::Le { a, b } => {
                if self.term(a)? != Ty::Int || self.term(b)? != Ty::Int {
                    return ferr(format!("{f} orders a non-integer"));
                }
                Ok(())
            }
            Formula::Has { of, key } => self.attr_ty(of, key).map(|_| ()),
            Formula::Same { a, b } => {
                self.obj_kind(a)?;
                self.obj_kind(b)?;
                Ok(())
            }
            Formula::Not { p } => self.formula(p),
            Formula::And { ps } | Formula::Or { ps } => ps.iter().try_for_each(|p| self.formula(p)),
            Formula::Implies { a, b } => {
                self.formula(a)?;
                self.formula(b)
            }
            Formula::Forall { var, kind, body } | Formula::Exists { var, kind, body } => {
                self.bound(var, kind, |c| c.formula(body))?
            }
            Formula::AtLeast {
                n,
                var,
                kind,
                body,
                key,
            } => {
                if *n == 0 {
                    return ferr("at-least's count is a positive integer");
                }
                if !self.kind(kind)?.attrs.contains_key(key) {
                    return ferr(format!("the kind {kind:?} declares no attribute {key:?}"));
                }
                self.bound(var, kind, |c| c.formula(body))?
            }
            Formula::NoPath {
                src,
                dst,
                rels,
                unless,
            } => {
                self.sel(src)?;
                self.sel(dst)?;
                if rels.is_empty() {
                    return ferr("no-path names no relation kinds");
                }
                for r in rels {
                    if self.kind(r)?.ends.is_none() {
                        return ferr(format!("{r:?} is not a relation kind"));
                    }
                }
                unless.iter().try_for_each(|s| self.sel(s))
            }
        }
    }
}
