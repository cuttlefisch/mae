//! The kernel: checks a certificate for a claimed verdict (ADR-123 D1, D4).
//!
//! This is the trusted part, kept small on purpose. It reads a validated
//! snapshot, a type-checked formula, a claimed value and a certificate, and
//! accepts only when every rule holds. It never searches: every choice is in
//! the certificate, and every domain is enumerated here, so a certificate
//! can't leave an object out.
//!
//! **Soundness** (proved for the Lean twin in `lean/`, and tested here
//! against completions): if `check` accepts `v`, the formula has value `v` in
//! every completion of the snapshot, so a pass can't be overturned by a fact
//! the snapshot doesn't have.
//!
//! @ai-caution: [verification] A rule here is a theorem in `lean/`. Changing
//! what one accepts without changing the Lean checker and its proof breaks
//! the two-kernel agreement the differential tests hold, and possibly
//! soundness. Change both, in one PR.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::cert::{Blocked, Cert, Item};
use crate::formula::{Formula, ObjRef, Sel, Term};
use crate::model::{Cell, Snapshot, Val};

/// What a check is allowed to rely on beyond the snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// A closure claim older than this (seconds before the instant) is not
    /// accepted.
    pub max_closure_age: i64,
}

/// Why the kernel refused a certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reject(pub String);

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "certificate refused: {}", self.0)
    }
}

impl std::error::Error for Reject {}

fn no<T>(msg: impl Into<String>) -> Result<T, Reject> {
    Err(Reject(msg.into()))
}

/// An accepted check: the closure claims it relied on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    pub closures: BTreeSet<String>,
}

/// Check that `formula` has value `claim` on `snap`, as `cert` says.
///
/// `formula` must have passed [`crate::formula::typecheck`] against
/// `snap.kinds`; a formula that didn't is refused here too, never trusted.
pub fn check(
    snap: &Snapshot,
    policy: Policy,
    formula: &Formula,
    claim: bool,
    cert: &Cert,
) -> Result<Accepted, Reject> {
    crate::formula::typecheck(&snap.kinds, formula).map_err(|e| Reject(e.0))?;
    let mut k = Kernel {
        snap,
        policy,
        env: Vec::new(),
        used: BTreeSet::new(),
    };
    k.check(formula, claim, cert)?;
    Ok(Accepted { closures: k.used })
}

struct Kernel<'a> {
    snap: &'a Snapshot,
    policy: Policy,
    env: Vec<(String, usize)>,
    used: BTreeSet<String>,
}

/// A term's value as the snapshot knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tv {
    Unknown,
    Absent,
    V(Val),
}

/// Evaluate a term against an environment; shared with the prover so both
/// read the snapshot the same way.
pub(crate) fn term_value(snap: &Snapshot, env: &[(String, usize)], t: &Term) -> Tv {
    match t {
        Term::Int { v } => Tv::V(Val::Int(*v)),
        Term::Bool { v } => Tv::V(Val::Bool(*v)),
        Term::Sym { v } => Tv::V(Val::Sym(v.clone())),
        Term::Instant => Tv::V(Val::Int(snap.instant)),
        Term::Attr { of, key } => match resolve(snap, env, of) {
            None => Tv::Unknown,
            Some(i) => match snap.objects[i].cell(key) {
                Cell::Unknown => Tv::Unknown,
                Cell::Absent => Tv::Absent,
                Cell::Known(v) => Tv::V(v),
            },
        },
        Term::Add { a, b } | Term::Sub { a, b } => {
            match (term_value(snap, env, a), term_value(snap, env, b)) {
                (Tv::Unknown, _) | (_, Tv::Unknown) => Tv::Unknown,
                (Tv::V(Val::Int(x)), Tv::V(Val::Int(y))) => {
                    let r = if matches!(t, Term::Add { .. }) {
                        x.checked_add(y)
                    } else {
                        x.checked_sub(y)
                    };
                    // An overflow is unknown: never wrapped, never decided.
                    r.map_or(Tv::Unknown, |n| Tv::V(Val::Int(n)))
                }
                (Tv::Absent, _) | (_, Tv::Absent) => Tv::Absent,
                // Ill-typed: impossible after type checking; decide nothing.
                _ => Tv::Unknown,
            }
        }
    }
}

/// The object an [`ObjRef`] names, or `None` if the environment can't say
/// (an unbound variable, or an end of a non-edge: refused by type checking).
pub(crate) fn resolve(snap: &Snapshot, env: &[(String, usize)], o: &ObjRef) -> Option<usize> {
    let lookup = |v: &str| env.iter().rev().find(|(n, _)| n == v).map(|(_, i)| *i);
    match o {
        ObjRef::Var { v } => lookup(v),
        ObjRef::From { v } => lookup(v).and_then(|i| snap.objects[i].ends).map(|e| e.0),
        ObjRef::To { v } => lookup(v).and_then(|i| snap.objects[i].ends).map(|e| e.1),
    }
}

/// An atom's three-valued value: `None` when the snapshot can't decide it.
pub(crate) fn atom_value(snap: &Snapshot, env: &[(String, usize)], f: &Formula) -> Option<bool> {
    match f {
        Formula::Const { v } => Some(*v),
        Formula::Eq { a, b } => match (term_value(snap, env, a), term_value(snap, env, b)) {
            (Tv::Unknown, _) | (_, Tv::Unknown) => None,
            (x, y) => Some(x == y),
        },
        Formula::Lt { a, b } | Formula::Le { a, b } => {
            match (term_value(snap, env, a), term_value(snap, env, b)) {
                (Tv::Unknown, _) | (_, Tv::Unknown) => None,
                (Tv::V(Val::Int(x)), Tv::V(Val::Int(y))) => {
                    Some(if matches!(f, Formula::Lt { .. }) {
                        x < y
                    } else {
                        x <= y
                    })
                }
                // An absent operand orders nothing.
                (Tv::Absent, _) | (_, Tv::Absent) => Some(false),
                _ => None,
            }
        }
        Formula::Has { of, key } => {
            let i = resolve(snap, env, of)?;
            match snap.objects[i].cell(key) {
                Cell::Unknown => None,
                Cell::Absent => Some(false),
                Cell::Known(_) => Some(true),
            }
        }
        Formula::Same { a, b } => Some(resolve(snap, env, a)? == resolve(snap, env, b)?),
        _ => None,
    }
}

/// Whether a closure claim on `kind` is acceptable under `policy`.
pub(crate) fn closure_ok(snap: &Snapshot, policy: Policy, kind: &str) -> Result<(), String> {
    let Some(c) = snap.closed.get(kind) else {
        return Err(format!("the kind {kind:?} is open"));
    };
    if c.basis.is_empty() {
        return Err(format!("the closure of {kind:?} has no basis"));
    }
    if let Some(b) = c.basis.iter().find(|b| snap.lookup(b).is_none()) {
        return Err(format!(
            "the closure of {kind:?} rests on {b:?}, which is not in the snapshot"
        ));
    }
    if c.as_of > snap.instant {
        return Err(format!(
            "the closure of {kind:?} is dated after the instant"
        ));
    }
    match snap.instant.checked_sub(c.as_of) {
        Some(age) if age <= policy.max_closure_age => Ok(()),
        _ => Err(format!(
            "the closure of {kind:?} is older than the policy allows"
        )),
    }
}

impl Kernel<'_> {
    fn closed(&mut self, kind: &str) -> Result<(), Reject> {
        closure_ok(self.snap, self.policy, kind).map_err(Reject)?;
        self.used.insert(kind.to_string());
        Ok(())
    }

    fn object(&self, id: &str) -> Result<usize, Reject> {
        self.snap
            .lookup(id)
            .ok_or_else(|| Reject(format!("{id:?} is not in the snapshot")))
    }

    fn object_of(&self, id: &str, kind: &str) -> Result<usize, Reject> {
        let i = self.object(id)?;
        if self.snap.objects[i].kind != kind {
            return no(format!("{id:?} is not a {kind}"));
        }
        Ok(i)
    }

    /// Check `body` has `claim` with `var` bound to object `i`.
    fn under(
        &mut self,
        var: &str,
        i: usize,
        body: &Formula,
        claim: bool,
        cert: &Cert,
    ) -> Result<(), Reject> {
        self.env.push((var.to_string(), i));
        let r = self.check(body, claim, cert);
        self.env.pop();
        r
    }

    fn sel(&mut self, s: &Sel, i: usize, claim: bool, cert: &Cert) -> Result<(), Reject> {
        self.under(&s.var, i, &s.body, claim, cert)
    }

    fn check(&mut self, f: &Formula, claim: bool, cert: &Cert) -> Result<(), Reject> {
        match (f, cert) {
            (
                Formula::Const { .. }
                | Formula::Eq { .. }
                | Formula::Lt { .. }
                | Formula::Le { .. }
                | Formula::Has { .. }
                | Formula::Same { .. },
                Cert::Atom,
            ) => match atom_value(self.snap, &self.env, f) {
                Some(v) if v == claim => Ok(()),
                Some(_) => no(format!("{f} is not {claim}")),
                None => no(format!("{f} is not decided by the snapshot")),
            },

            (Formula::Not { p }, Cert::Not { p: c }) => self.check(p, !claim, c),

            // and-true, or-false: every operand.
            (Formula::And { ps }, Cert::All { ps: cs }) if claim => self.all(ps, true, cs),
            (Formula::Or { ps }, Cert::All { ps: cs }) if !claim => self.all(ps, false, cs),
            // and-false, or-true: one operand.
            (Formula::And { ps }, Cert::Pick { i, p }) if !claim => self.pick(ps, *i, false, p),
            (Formula::Or { ps }, Cert::Pick { i, p }) if claim => self.pick(ps, *i, true, p),

            (Formula::Implies { a, .. }, Cert::ImpLeft { p }) if claim => self.check(a, false, p),
            (Formula::Implies { b, .. }, Cert::ImpRight { p }) if claim => self.check(b, true, p),
            (Formula::Implies { a, b }, Cert::ImpBoth { a: ca, b: cb }) if !claim => {
                self.check(a, true, ca)?;
                self.check(b, false, cb)
            }

            (Formula::Forall { .. } | Formula::Exists { .. }, _) => self.quantifier(f, claim, cert),

            (Formula::AtLeast { .. }, Cert::AtLeastTrue { items }) if claim => {
                self.at_least_true(f, items)
            }
            (Formula::AtLeast { .. }, Cert::AtLeastFalse { excluded }) if !claim => {
                self.at_least_false(f, excluded)
            }

            (
                Formula::NoPath {
                    src,
                    dst,
                    rels,
                    unless,
                },
                Cert::NoPathTrue {
                    inv,
                    src_out,
                    blocked,
                    dst_out,
                },
            ) if claim => self.no_path(src, dst, rels, unless, inv, src_out, blocked, dst_out),
            (
                Formula::NoPath {
                    src,
                    dst,
                    rels,
                    unless,
                },
                Cert::NoPathFalse {
                    edges,
                    src: cs,
                    dst: cd,
                    clear,
                },
            ) if !claim => self.path(src, dst, rels, unless, edges, cs, cd, clear),

            _ => no(format!("this certificate does not prove {f} {claim}")),
        }
    }

    /// `forall` true and `exists` false: every object of a closed kind.
    /// `forall` false and `exists` true: one object, with no closure needed,
    /// since completions only add objects.
    fn quantifier(&mut self, f: &Formula, claim: bool, cert: &Cert) -> Result<(), Reject> {
        let (universal, var, kind, body) = match f {
            Formula::Forall { var, kind, body } => (true, var, kind, body),
            Formula::Exists { var, kind, body } => (false, var, kind, body),
            _ => return no("not a quantifier"),
        };
        match cert {
            Cert::Each { items } if claim == universal => self.each(var, kind, body, claim, items),
            Cert::Witness { id, p } if claim != universal => {
                let i = self.object_of(id, kind)?;
                self.under(var, i, body, claim, p)
            }
            _ => no(format!("this certificate does not prove {f} {claim}")),
        }
    }

    /// `at-least n` true: n objects, each with the body true and a known,
    /// present key, the keys pairwise distinct.
    fn at_least_true(&mut self, f: &Formula, items: &[Item]) -> Result<(), Reject> {
        let Formula::AtLeast {
            n,
            var,
            kind,
            body,
            key,
        } = f
        else {
            return no("not an at-least");
        };
        if items.len() != *n as usize {
            return no(format!("at-least {n} needs exactly {n} items"));
        }
        let mut seen = BTreeSet::new();
        for it in items {
            let i = self.object_of(&it.id, kind)?;
            let Cell::Known(v) = self.snap.objects[i].cell(key) else {
                return no(format!("{:?}'s {key} is not known and present", it.id));
            };
            if !seen.insert(v) {
                return no(format!("{:?}'s {key} repeats another item's", it.id));
            }
            self.under(var, i, body, true, &it.p)?;
        }
        Ok(())
    }

    /// `at-least n` false: the kind closed, the excluded objects' body
    /// false, and fewer than n distinct keys possible among the rest.
    fn at_least_false(&mut self, f: &Formula, excluded: &[Item]) -> Result<(), Reject> {
        let Formula::AtLeast {
            n,
            var,
            kind,
            body,
            key,
        } = f
        else {
            return no("not an at-least");
        };
        self.closed(kind)?;
        let mut out = BTreeSet::new();
        for it in excluded {
            let i = self.object_of(&it.id, kind)?;
            self.under(var, i, body, false, &it.p)?;
            out.insert(i);
        }
        // Every other object counts, and an unknown key may take a value no
        // other object has.
        let mut known = BTreeSet::new();
        let mut unknown = 0usize;
        for &i in self.snap.of_kind(kind) {
            if out.contains(&i) {
                continue;
            }
            match self.snap.objects[i].cell(key) {
                Cell::Known(v) => {
                    known.insert(v);
                }
                Cell::Unknown => unknown += 1,
                Cell::Absent => {}
            }
        }
        if known.len().saturating_add(unknown) >= *n as usize {
            return no(format!(
                "up to {} distinct {key} values remain, not fewer than {n}",
                known.len() + unknown
            ));
        }
        Ok(())
    }

    fn all(&mut self, ps: &[Formula], claim: bool, cs: &[Cert]) -> Result<(), Reject> {
        if ps.len() != cs.len() {
            return no("one certificate per operand is needed");
        }
        ps.iter()
            .zip(cs)
            .try_for_each(|(p, c)| self.check(p, claim, c))
    }

    fn pick(&mut self, ps: &[Formula], i: usize, claim: bool, c: &Cert) -> Result<(), Reject> {
        match ps.get(i) {
            Some(p) => self.check(p, claim, c),
            None => no(format!("operand {i} does not exist")),
        }
    }

    fn each(
        &mut self,
        var: &str,
        kind: &str,
        body: &Formula,
        claim: bool,
        items: &[Item],
    ) -> Result<(), Reject> {
        self.closed(kind)?;
        let domain = self.snap.of_kind(kind);
        if items.len() != domain.len() {
            return no(format!(
                "{kind} has {} objects, the certificate covers {}",
                domain.len(),
                items.len()
            ));
        }
        for (&i, it) in domain.iter().zip(items) {
            if self.snap.objects[i].id != it.id {
                return no(format!(
                    "expected {:?}, found {:?}",
                    self.snap.objects[i].id, it.id
                ));
            }
            self.under(var, i, body, claim, &it.p)?;
        }
        Ok(())
    }

    /// Every source not in the invariant has a false source condition.
    fn sources_outside(
        &mut self,
        src: &Sel,
        members: &BTreeSet<usize>,
        src_out: &BTreeMap<&str, &Cert>,
    ) -> Result<(), Reject> {
        for &i in self.snap.of_kind(&src.kind) {
            if members.contains(&i) {
                continue;
            }
            let id = &self.snap.objects[i].id;
            let Some(c) = src_out.get(id.as_str()) else {
                return no(format!(
                    "source {id:?} is neither in the invariant nor excluded"
                ));
            };
            self.sel(src, i, false, c)?;
        }
        Ok(())
    }

    /// `no-path` true: every relation kind closed, and an invariant set
    /// closed under the edges (ADR-123 D4).
    #[allow(clippy::too_many_arguments)]
    fn no_path(
        &mut self,
        src: &Sel,
        dst: &Sel,
        rels: &[String],
        unless: &[Sel],
        inv: &[String],
        src_out: &[Item],
        blocked: &[Blocked],
        dst_out: &[Item],
    ) -> Result<(), Reject> {
        for r in rels {
            self.closed(r)?;
        }
        let members: BTreeSet<usize> = inv
            .iter()
            .map(|id| self.object(id))
            .collect::<Result<_, _>>()?;
        let src_out = by_id(src_out)?;
        let blocked = blocked_by_id(blocked)?;
        let dst_out = by_id(dst_out)?;

        self.sources_outside(src, &members, &src_out)?;
        // Every edge leaving the invariant enters a blocked object, or a
        // member that is not a destination.
        let mut checked_blocked = BTreeSet::new();
        let mut checked_dst = BTreeSet::new();
        for r in rels {
            for &e in self.snap.of_kind(r) {
                let Some((a, b)) = self.snap.objects[e].ends else {
                    return no(format!("{:?} has no ends", self.snap.objects[e].id));
                };
                if !members.contains(&a) {
                    continue;
                }
                let bid = self.snap.objects[b].id.clone();
                if let Some(&(s, c)) = blocked.get(bid.as_str()) {
                    if checked_blocked.insert(b) {
                        self.blocks(unless, b, s, c)?;
                    }
                    continue;
                }
                if !members.contains(&b) {
                    return no(format!(
                        "edge {:?} leaves the invariant to {bid:?}",
                        self.snap.objects[e].id
                    ));
                }
                if self.snap.objects[b].kind == dst.kind && checked_dst.insert(b) {
                    let Some(c) = dst_out.get(bid.as_str()) else {
                        return no(format!("{bid:?} is reached and may be a destination"));
                    };
                    self.sel(dst, b, false, c)?;
                }
            }
        }
        Ok(())
    }

    /// Object `b` satisfies `unless` selector `s`, which applies to its kind.
    fn blocks(&mut self, unless: &[Sel], b: usize, s: usize, c: &Cert) -> Result<(), Reject> {
        let Some(sel) = unless.get(s) else {
            return no(format!("unless selector {s} does not exist"));
        };
        if self.snap.objects[b].kind != sel.kind {
            return no(format!(
                "{:?} is not a {}",
                self.snap.objects[b].id, sel.kind
            ));
        }
        self.sel(sel, b, true, c)
    }

    /// `no-path` false: a path of one or more edges (ADR-123 D4).
    #[allow(clippy::too_many_arguments)]
    fn path(
        &mut self,
        src: &Sel,
        dst: &Sel,
        rels: &[String],
        unless: &[Sel],
        edges: &[String],
        cs: &Cert,
        cd: &Cert,
        clear: &[Vec<Cert>],
    ) -> Result<(), Reject> {
        if edges.is_empty() {
            return no("a path has at least one edge");
        }
        if clear.len() != edges.len() {
            return no("one clearance list per object after the first is needed");
        }
        let mut prev: Option<usize> = None;
        let mut first = None;
        for (k, id) in edges.iter().enumerate() {
            let e = self.object(id)?;
            if !rels.contains(&self.snap.objects[e].kind) {
                return no(format!("{id:?} is not an edge of {}", rels.join(", ")));
            }
            let Some((a, b)) = self.snap.objects[e].ends else {
                return no(format!("{id:?} has no ends"));
            };
            match prev {
                None => first = Some(a),
                Some(p) if p == a => {}
                Some(_) => return no(format!("{id:?} does not continue the path")),
            }
            // Every object entered must fail every selector that applies.
            let applicable: Vec<&Sel> = unless
                .iter()
                .filter(|s| s.kind == self.snap.objects[b].kind)
                .collect();
            if clear[k].len() != applicable.len() {
                return no(format!(
                    "{:?} needs {} clearances",
                    self.snap.objects[b].id,
                    applicable.len()
                ));
            }
            for (s, c) in applicable.into_iter().zip(&clear[k]) {
                self.sel(s, b, false, c)?;
            }
            prev = Some(b);
        }
        let (x0, xn) = (
            first.expect("a non-empty path"),
            prev.expect("a non-empty path"),
        );
        if self.snap.objects[x0].kind != src.kind || self.snap.objects[xn].kind != dst.kind {
            return no("the path's ends are not of the source and destination kinds");
        }
        self.sel(src, x0, true, cs)?;
        self.sel(dst, xn, true, cd)
    }
}

fn blocked_by_id(blocked: &[Blocked]) -> Result<BTreeMap<&str, (usize, &Cert)>, Reject> {
    let mut m = BTreeMap::new();
    for b in blocked {
        if m.insert(b.id.as_str(), (b.sel, &b.p)).is_some() {
            return no(format!("{:?} is blocked twice", b.id));
        }
    }
    Ok(m)
}

fn by_id(items: &[Item]) -> Result<BTreeMap<&str, &Cert>, Reject> {
    let mut m = BTreeMap::new();
    for it in items {
        if m.insert(it.id.as_str(), &it.p).is_some() {
            return no(format!("{:?} appears twice", it.id));
        }
    }
    Ok(m)
}
