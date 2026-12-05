//! Test oracle: the semantics of ADR-123 D2, executed.
//!
//! A *completion* fills every unknown attribute and may add objects of open
//! kinds. This module draws random completions of a snapshot and evaluates a
//! formula on one with plain two-valued logic, written independently of the
//! kernel and the prover. A verdict the kernel accepts must hold on every
//! completion drawn; that is soundness, sampled (the Lean proof is the
//! general argument).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::formula::{Formula, ObjRef, Sel, Term};
use crate::kernel::{closure_ok, Policy};
use crate::model::{Cell, Snapshot, Ty, Val};

/// A small deterministic generator, so a failing seed replays.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// One object of a complete model: its kind, every attribute (`None` is
/// absent), and an edge's ends.
pub type Obj = (
    String,
    BTreeMap<String, Option<Val>>,
    Option<(usize, usize)>,
);

/// A complete model: every attribute decided, every kind's set final.
pub struct Complete {
    pub instant: i64,
    pub objs: Vec<Obj>,
}

impl Complete {
    fn of_kind(&self, k: &str) -> Vec<usize> {
        (0..self.objs.len())
            .filter(|&i| self.objs[i].0 == k)
            .collect()
    }
}

/// The values worth trying for a type: those the formula and the snapshot
/// mention, their neighbours, and one fresh value.
pub fn candidates(snap: &Snapshot, f: &Formula) -> BTreeMap<Ty, Vec<Val>> {
    let mut ints = BTreeSet::from([
        0i64,
        1,
        -1,
        snap.instant,
        snap.instant - 1,
        snap.instant + 1,
    ]);
    let mut syms = BTreeSet::from(["zz-fresh".to_string()]);
    fn walk_t(t: &Term, ints: &mut BTreeSet<i64>, syms: &mut BTreeSet<String>) {
        match t {
            Term::Int { v } => {
                ints.insert(*v);
                ints.insert(v.saturating_add(1));
                ints.insert(v.saturating_sub(1));
            }
            Term::Sym { v } => {
                syms.insert(v.clone());
            }
            Term::Add { a, b } | Term::Sub { a, b } => {
                walk_t(a, ints, syms);
                walk_t(b, ints, syms);
            }
            _ => {}
        }
    }
    fn walk(f: &Formula, ints: &mut BTreeSet<i64>, syms: &mut BTreeSet<String>) {
        match f {
            Formula::Eq { a, b } | Formula::Lt { a, b } | Formula::Le { a, b } => {
                walk_t(a, ints, syms);
                walk_t(b, ints, syms);
            }
            Formula::Not { p } => walk(p, ints, syms),
            Formula::And { ps } | Formula::Or { ps } => ps.iter().for_each(|p| walk(p, ints, syms)),
            Formula::Implies { a, b } => {
                walk(a, ints, syms);
                walk(b, ints, syms);
            }
            Formula::Forall { body, .. }
            | Formula::Exists { body, .. }
            | Formula::AtLeast { body, .. } => walk(body, ints, syms),
            Formula::NoPath {
                src, dst, unless, ..
            } => {
                walk(&src.body, ints, syms);
                walk(&dst.body, ints, syms);
                unless.iter().for_each(|s| walk(&s.body, ints, syms));
            }
            _ => {}
        }
    }
    walk(f, &mut ints, &mut syms);
    for o in &snap.objects {
        for v in o.attrs.values().flatten() {
            match v {
                Val::Int(n) => {
                    ints.insert(*n);
                    ints.insert(n.saturating_add(1));
                    ints.insert(n.saturating_sub(1));
                }
                Val::Sym(s) => {
                    syms.insert(s.clone());
                }
                Val::Bool(_) => {}
            }
        }
    }
    BTreeMap::from([
        (Ty::Bool, vec![Val::Bool(false), Val::Bool(true)]),
        (Ty::Int, ints.into_iter().map(Val::Int).collect()),
        (Ty::Sym, syms.into_iter().map(Val::Sym).collect()),
    ])
}

fn pick(rng: &mut Rng, cands: &BTreeMap<Ty, Vec<Val>>, ty: Ty) -> Option<Val> {
    if rng.chance(15) {
        return None;
    }
    let vs = &cands[&ty];
    Some(vs[rng.below(vs.len())].clone())
}

/// Draw one completion. A kind counts as closed only if the kernel would
/// accept its closure claim under `policy`; up to `extra` objects are added
/// to every other kind.
pub fn complete(
    snap: &Snapshot,
    policy: Policy,
    cands: &BTreeMap<Ty, Vec<Val>>,
    extra: usize,
    rng: &mut Rng,
) -> Complete {
    let mut objs: Vec<_> = snap
        .objects
        .iter()
        .map(|o| {
            let decl = &snap.kinds[&o.kind];
            let attrs = decl
                .attrs
                .iter()
                .map(|(k, ty)| {
                    let v = match o.cell(k) {
                        Cell::Known(v) => Some(v),
                        Cell::Absent => None,
                        Cell::Unknown => pick(rng, cands, *ty),
                    };
                    (k.clone(), v)
                })
                .collect();
            (o.kind.clone(), attrs, o.ends)
        })
        .collect();
    // Entities first, so new edges can end at new entities.
    let mut kinds: Vec<(&String, _)> = snap.kinds.iter().collect();
    kinds.sort_by_key(|(_, d)| d.ends.is_some());
    for (k, decl) in kinds {
        if closure_ok(snap, policy, k).is_ok() {
            continue;
        }
        for _ in 0..rng.below(extra + 1) {
            let attrs = decl
                .attrs
                .iter()
                .map(|(a, ty)| (a.clone(), pick(rng, cands, *ty)))
                .collect();
            let ends = match &decl.ends {
                None => None,
                Some((f, t)) => {
                    let fs: Vec<usize> = (0..objs.len()).filter(|&i| &objs[i].0 == f).collect();
                    let ts: Vec<usize> = (0..objs.len()).filter(|&i| &objs[i].0 == t).collect();
                    if fs.is_empty() || ts.is_empty() {
                        continue;
                    }
                    Some((fs[rng.below(fs.len())], ts[rng.below(ts.len())]))
                }
            };
            objs.push((k.clone(), attrs, ends));
        }
    }
    Complete {
        instant: snap.instant,
        objs,
    }
}

/// Two-valued evaluation on a complete model.
pub fn eval(m: &Complete, env: &mut Vec<(String, usize)>, f: &Formula) -> bool {
    match f {
        Formula::Const { v } => *v,
        Formula::Eq { a, b } => term(m, env, a) == term(m, env, b),
        Formula::Lt { a, b } | Formula::Le { a, b } => match (term(m, env, a), term(m, env, b)) {
            (Some(T::I(x)), Some(T::I(y))) => {
                if matches!(f, Formula::Lt { .. }) {
                    x < y
                } else {
                    x <= y
                }
            }
            _ => false,
        },
        Formula::Has { of, key } => m.objs[obj(m, env, of)].1[key].is_some(),
        Formula::Same { a, b } => obj(m, env, a) == obj(m, env, b),
        Formula::Not { p } => !eval(m, env, p),
        Formula::And { ps } => ps.iter().all(|p| eval(m, env, p)),
        Formula::Or { ps } => ps.iter().any(|p| eval(m, env, p)),
        Formula::Implies { a, b } => !eval(m, env, a) || eval(m, env, b),
        Formula::Forall { var, kind, body } => m
            .of_kind(kind)
            .into_iter()
            .all(|i| under(m, env, var, i, body)),
        Formula::Exists { var, kind, body } => m
            .of_kind(kind)
            .into_iter()
            .any(|i| under(m, env, var, i, body)),
        Formula::AtLeast {
            n,
            var,
            kind,
            body,
            key,
        } => {
            let mut vals = BTreeSet::new();
            for i in m.of_kind(kind) {
                if under(m, env, var, i, body) {
                    if let Some(v) = &m.objs[i].1[key] {
                        vals.insert(v.clone());
                    }
                }
            }
            vals.len() >= *n as usize
        }
        Formula::NoPath {
            src,
            dst,
            rels,
            unless,
        } => !path_exists(m, env, src, dst, rels, unless),
    }
}

fn under(m: &Complete, env: &mut Vec<(String, usize)>, var: &str, i: usize, f: &Formula) -> bool {
    env.push((var.to_string(), i));
    let r = eval(m, env, f);
    env.pop();
    r
}

fn sel(m: &Complete, env: &mut Vec<(String, usize)>, s: &Sel, i: usize) -> bool {
    m.objs[i].0 == s.kind && under(m, env, &s.var, i, &s.body)
}

fn path_exists(
    m: &Complete,
    env: &mut Vec<(String, usize)>,
    src: &Sel,
    dst: &Sel,
    rels: &[String],
    unless: &[Sel],
) -> bool {
    let mut queue: VecDeque<usize> = (0..m.objs.len()).filter(|&i| sel(m, env, src, i)).collect();
    let mut seen: BTreeSet<usize> = BTreeSet::new();
    while let Some(a) = queue.pop_front() {
        for (e, o) in m.objs.iter().enumerate() {
            let _ = e;
            if !rels.contains(&o.0) {
                continue;
            }
            let Some((from, to)) = o.2 else { continue };
            if from != a {
                continue;
            }
            if unless.iter().any(|s| sel(m, env, s, to)) {
                continue;
            }
            if sel(m, env, dst, to) {
                return true;
            }
            if seen.insert(to) {
                queue.push_back(to);
            }
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum T {
    I(i128),
    B(bool),
    S(String),
}

fn obj(m: &Complete, env: &[(String, usize)], o: &ObjRef) -> usize {
    let lookup = |v: &str| {
        env.iter()
            .rev()
            .find(|(n, _)| n == v)
            .map(|(_, i)| *i)
            .expect("bound")
    };
    match o {
        ObjRef::Var { v } => lookup(v),
        ObjRef::From { v } => m.objs[lookup(v)].2.expect("an edge").0,
        ObjRef::To { v } => m.objs[lookup(v)].2.expect("an edge").1,
    }
}

fn term(m: &Complete, env: &[(String, usize)], t: &Term) -> Option<T> {
    match t {
        Term::Int { v } => Some(T::I(*v as i128)),
        Term::Bool { v } => Some(T::B(*v)),
        Term::Sym { v } => Some(T::S(v.clone())),
        Term::Instant => Some(T::I(m.instant as i128)),
        Term::Attr { of, key } => m.objs[obj(m, env, of)].1[key].as_ref().map(|v| match v {
            Val::Int(n) => T::I(*n as i128),
            Val::Bool(b) => T::B(*b),
            Val::Sym(s) => T::S(s.clone()),
        }),
        Term::Add { a, b } | Term::Sub { a, b } => match (term(m, env, a), term(m, env, b)) {
            (Some(T::I(x)), Some(T::I(y))) => Some(T::I(if matches!(t, Term::Add { .. }) {
                x + y
            } else {
                x - y
            })),
            _ => None,
        },
    }
}
