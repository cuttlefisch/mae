//! The prover: decides a formula where the snapshot allows and builds the
//! certificate the kernel will check (ADR-123 D1).
//!
//! Nothing here is trusted. A wrong certificate is refused by the kernel and
//! the verdict becomes unknown; so the prover may be clever, and the kernel
//! stays small. Where it can't decide, it says which facts block it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::cert::{Blocked, Cert, Item};
use crate::formula::{Formula, ObjRef, Sel, Term};
use crate::kernel::{atom_value, closure_ok, resolve, Policy};
use crate::model::{Cell, Snapshot};

/// What the `unless` selectors say of one object: blocked (with the
/// selector that holds), certainly clear (one certificate per applicable
/// selector), or neither (with what blocks the decision).
type Clearance = (Option<Blocked>, Option<Vec<Cert>>, BTreeSet<String>);

/// What the prover found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    True(Cert),
    False(Cert),
    /// Undecided, with the facts that block a decision (deduplicated).
    Unknown(BTreeSet<String>),
}

impl Outcome {
    fn flip(self) -> Outcome {
        match self {
            Outcome::True(c) => Outcome::False(Cert::Not { p: Box::new(c) }),
            Outcome::False(c) => Outcome::True(Cert::Not { p: Box::new(c) }),
            u => u,
        }
    }
}

/// Decide `formula` on `snap`. The formula must type-check.
pub fn prove(snap: &Snapshot, policy: Policy, formula: &Formula) -> Outcome {
    Prover {
        snap,
        policy,
        env: Vec::new(),
    }
    .eval(formula)
}

struct Prover<'a> {
    snap: &'a Snapshot,
    policy: Policy,
    env: Vec<(String, usize)>,
}

fn merge(into: &mut BTreeSet<String>, o: Outcome) {
    if let Outcome::Unknown(b) = o {
        into.extend(b);
    }
}

impl Prover<'_> {
    fn under(&mut self, var: &str, i: usize, f: &Formula) -> Outcome {
        self.env.push((var.to_string(), i));
        let o = self.eval(f);
        self.env.pop();
        o
    }

    fn sel(&mut self, s: &Sel, i: usize) -> Outcome {
        self.under(&s.var, i, &s.body)
    }

    /// Name the unknown attributes an atom reads, for the report.
    fn blockers(&self, f: &Formula) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut cell = |o: &ObjRef, key: &str| {
            if let Some(i) = resolve(self.snap, &self.env, o) {
                if self.snap.objects[i].cell(key) == Cell::Unknown {
                    out.insert(format!("{}.{key} is unknown", self.snap.objects[i].id));
                }
            }
        };
        fn terms<'t>(t: &'t Term, acc: &mut Vec<(&'t ObjRef, &'t str)>) {
            match t {
                Term::Attr { of, key } => acc.push((of, key)),
                Term::Add { a, b } | Term::Sub { a, b } => {
                    terms(a, acc);
                    terms(b, acc);
                }
                _ => {}
            }
        }
        let mut reads = Vec::new();
        match f {
            Formula::Eq { a, b } | Formula::Lt { a, b } | Formula::Le { a, b } => {
                terms(a, &mut reads);
                terms(b, &mut reads);
            }
            Formula::Has { of, key } => reads.push((of, key.as_str())),
            _ => {}
        }
        for (o, k) in reads {
            cell(o, k);
        }
        if out.is_empty() {
            out.insert(format!("{f} overflows 64-bit arithmetic"));
        }
        out
    }

    fn eval(&mut self, f: &Formula) -> Outcome {
        match f {
            Formula::Const { .. }
            | Formula::Eq { .. }
            | Formula::Lt { .. }
            | Formula::Le { .. }
            | Formula::Has { .. }
            | Formula::Same { .. } => match atom_value(self.snap, &self.env, f) {
                Some(true) => Outcome::True(Cert::Atom),
                Some(false) => Outcome::False(Cert::Atom),
                None => Outcome::Unknown(self.blockers(f)),
            },
            Formula::Not { p } => self.eval(p).flip(),
            Formula::And { ps } => self.junction(ps, false),
            Formula::Or { ps } => self.junction(ps, true),
            Formula::Implies { a, b } => {
                let oa = self.eval(a);
                if let Outcome::False(c) = oa {
                    return Outcome::True(Cert::ImpLeft { p: Box::new(c) });
                }
                let ob = self.eval(b);
                match (oa, ob) {
                    (_, Outcome::True(c)) => Outcome::True(Cert::ImpRight { p: Box::new(c) }),
                    (Outcome::True(ca), Outcome::False(cb)) => Outcome::False(Cert::ImpBoth {
                        a: Box::new(ca),
                        b: Box::new(cb),
                    }),
                    (oa, ob) => {
                        let mut why = BTreeSet::new();
                        merge(&mut why, oa);
                        merge(&mut why, ob);
                        Outcome::Unknown(why)
                    }
                }
            }
            Formula::Forall { var, kind, body } => self.quantifier(var, kind, body, true),
            Formula::Exists { var, kind, body } => self.quantifier(var, kind, body, false),
            Formula::AtLeast {
                n,
                var,
                kind,
                body,
                key,
            } => self.at_least(*n as usize, var, kind, body, key),
            Formula::NoPath {
                src,
                dst,
                rels,
                unless,
            } => self.no_path(src, dst, rels, unless),
        }
    }

    /// `and` (`dominant` = false) or `or` (`dominant` = true): one operand
    /// with the dominant value decides; all with the other value decide.
    fn junction(&mut self, ps: &[Formula], dominant: bool) -> Outcome {
        let mut rest = Vec::new();
        let mut why = BTreeSet::new();
        for (i, p) in ps.iter().enumerate() {
            match self.eval(p) {
                Outcome::True(c) if dominant => {
                    return Outcome::True(Cert::Pick { i, p: Box::new(c) })
                }
                Outcome::False(c) if !dominant => {
                    return Outcome::False(Cert::Pick { i, p: Box::new(c) })
                }
                Outcome::True(c) | Outcome::False(c) => rest.push(c),
                u => merge(&mut why, u),
            }
        }
        if !why.is_empty() {
            return Outcome::Unknown(why);
        }
        let all = Cert::All { ps: rest };
        if dominant {
            Outcome::False(all)
        } else {
            Outcome::True(all)
        }
    }

    /// `forall` (`universal`) or `exists`.
    fn quantifier(&mut self, var: &str, kind: &str, body: &Formula, universal: bool) -> Outcome {
        let mut items = Vec::new();
        let mut why = BTreeSet::new();
        for &i in self.snap.of_kind(kind) {
            let id = self.snap.objects[i].id.clone();
            match (self.under(var, i, body), universal) {
                (Outcome::False(c), true) => {
                    return Outcome::False(Cert::Witness { id, p: Box::new(c) })
                }
                (Outcome::True(c), false) => {
                    return Outcome::True(Cert::Witness { id, p: Box::new(c) })
                }
                (Outcome::True(c), true) | (Outcome::False(c), false) => {
                    items.push(Item { id, p: c })
                }
                (u, _) => merge(&mut why, u),
            }
        }
        if let Err(e) = closure_ok(self.snap, self.policy, kind) {
            why.insert(e);
        }
        if !why.is_empty() {
            return Outcome::Unknown(why);
        }
        let each = Cert::Each { items };
        if universal {
            Outcome::True(each)
        } else {
            Outcome::False(each)
        }
    }

    fn at_least(&mut self, n: usize, var: &str, kind: &str, body: &Formula, key: &str) -> Outcome {
        let mut picked = Vec::new();
        let mut values = BTreeSet::new();
        let mut excluded = Vec::new();
        let mut why = BTreeSet::new();
        let mut known = BTreeSet::new();
        let mut unknown_keys = 0usize;
        for &i in self.snap.of_kind(kind) {
            let id = self.snap.objects[i].id.clone();
            let cell = self.snap.objects[i].cell(key);
            let o = self.under(var, i, body);
            if let Outcome::False(c) = o {
                excluded.push(Item { id, p: c });
                continue;
            }
            match &cell {
                Cell::Known(v) => {
                    known.insert(v.clone());
                }
                Cell::Unknown => unknown_keys += 1,
                Cell::Absent => {}
            }
            match o {
                Outcome::True(c) => {
                    if let Cell::Known(v) = cell {
                        if picked.len() < n && values.insert(v) {
                            picked.push(Item { id, p: c });
                        }
                    }
                }
                u => merge(&mut why, u),
            }
        }
        if picked.len() == n {
            return Outcome::True(Cert::AtLeastTrue { items: picked });
        }
        match closure_ok(self.snap, self.policy, kind) {
            Ok(()) if known.len() + unknown_keys < n => {
                Outcome::False(Cert::AtLeastFalse { excluded })
            }
            Ok(()) => {
                why.insert(format!(
                    "fewer than {n} objects of {kind} with distinct {key} are certain"
                ));
                Outcome::Unknown(why)
            }
            Err(e) => {
                why.insert(e);
                Outcome::Unknown(why)
            }
        }
    }

    /// The `unless` selectors that apply to object `i`, and what each says.
    fn clearance(&mut self, unless: &[Sel], i: usize) -> Clearance {
        let mut clear = Vec::new();
        let mut cleared = true;
        let mut why = BTreeSet::new();
        for (s, sel) in unless.iter().enumerate() {
            if sel.kind != self.snap.objects[i].kind {
                continue;
            }
            match self.sel(sel, i) {
                Outcome::True(c) => {
                    let id = self.snap.objects[i].id.clone();
                    return (Some(Blocked { id, sel: s, p: c }), None, why);
                }
                Outcome::False(c) => clear.push(c),
                u => {
                    cleared = false;
                    merge(&mut why, u);
                }
            }
        }
        (None, cleared.then_some(clear), why)
    }

    fn clearance_memo(
        &mut self,
        memo: &mut BTreeMap<usize, Clearance>,
        unless: &[Sel],
        i: usize,
    ) -> Clearance {
        if let Some(c) = memo.get(&i) {
            return c.clone();
        }
        let c = self.clearance(unless, i);
        memo.insert(i, c.clone());
        c
    }

    fn dst_memo(&mut self, memo: &mut BTreeMap<usize, Outcome>, dst: &Sel, i: usize) -> Outcome {
        if let Some(o) = memo.get(&i) {
            return o.clone();
        }
        let o = self.sel(dst, i);
        memo.insert(i, o.clone());
        o
    }

    fn no_path(&mut self, src: &Sel, dst: &Sel, rels: &[String], unless: &[Sel]) -> Outcome {
        // Edges out of each object, over the named relation kinds.
        let mut g = Search::default();
        for r in rels {
            for &e in self.snap.of_kind(r) {
                if let Some((a, _)) = self.snap.objects[e].ends {
                    g.out.entry(a).or_default().push(e);
                }
            }
        }
        let mut why = BTreeSet::new();
        let mut src_certs = BTreeMap::new();
        let mut possible_sources = Vec::new();
        let mut src_out = Vec::new();
        for &i in self.snap.of_kind(&src.kind) {
            match self.sel(src, i) {
                Outcome::True(c) => {
                    src_certs.insert(i, c);
                    possible_sources.push(i);
                }
                Outcome::False(c) => src_out.push(Item {
                    id: self.snap.objects[i].id.clone(),
                    p: c,
                }),
                u => {
                    possible_sources.push(i);
                    merge(&mut why, u);
                }
            }
        }
        if let Some(cert) = self.certain_path(&mut g, src_certs, dst, unless) {
            return Outcome::False(cert);
        }
        for r in rels {
            if let Err(e) = closure_ok(self.snap, self.policy, r) {
                why.insert(e);
            }
        }
        let inv = self.invariant(&mut g, &possible_sources, dst, unless, &mut why);
        if !why.is_empty() {
            return Outcome::Unknown(why);
        }
        Outcome::True(Cert::NoPathTrue {
            inv: inv
                .iter()
                .map(|&i| self.snap.objects[i].id.clone())
                .collect(),
            src_out,
            blocked: std::mem::take(&mut g.blocked).into_values().collect(),
            dst_out: std::mem::take(&mut g.dst_out).into_values().collect(),
        })
    }

    /// A certain path: breadth-first from certain sources, through objects
    /// certainly not blocked, to a certain destination.
    fn certain_path(
        &mut self,
        g: &mut Search,
        mut src_certs: BTreeMap<usize, Cert>,
        dst: &Sel,
        unless: &[Sel],
    ) -> Option<Cert> {
        let mut parent: BTreeMap<usize, usize> = BTreeMap::new(); // object -> edge entering it
        let mut queue: VecDeque<usize> = src_certs.keys().copied().collect();
        let mut seen: BTreeSet<usize> = queue.iter().copied().collect();
        while let Some(a) = queue.pop_front() {
            for e in g.edges_from(a) {
                let b = self.snap.objects[e].ends.expect("an edge").1;
                // Only objects certainly not blocked carry a certain path.
                let Some(clear_b) = self.clearance_memo(&mut g.clear, unless, b).1 else {
                    continue;
                };
                if self.snap.objects[b].kind == dst.kind {
                    if let Outcome::True(cd) = self.dst_memo(&mut g.dst, dst, b) {
                        let (edges, clear, at) = self.rebuild(g, &parent, unless, a, e, clear_b);
                        return Some(Cert::NoPathFalse {
                            edges,
                            src: Box::new(src_certs.remove(&at).expect("a certain source")),
                            dst: Box::new(cd),
                            clear,
                        });
                    }
                }
                if seen.insert(b) {
                    parent.insert(b, e);
                    queue.push_back(b);
                }
            }
        }
        None
    }

    /// The path that ends with edge `e` from `a`, back to its source: its
    /// edge ids, each entered object's clearances, and the source.
    fn rebuild(
        &mut self,
        g: &mut Search,
        parent: &BTreeMap<usize, usize>,
        unless: &[Sel],
        a: usize,
        e: usize,
        clear_b: Vec<Cert>,
    ) -> (Vec<String>, Vec<Vec<Cert>>, usize) {
        let mut edges = vec![e];
        let mut clears = vec![clear_b];
        let mut at = a;
        while let Some(&pe) = parent.get(&at) {
            edges.push(pe);
            clears.push(
                self.clearance_memo(&mut g.clear, unless, at)
                    .1
                    .expect("an object on a certain path is cleared"),
            );
            at = self.snap.objects[pe].ends.expect("an edge").0;
        }
        edges.reverse();
        clears.reverse();
        let ids = edges
            .iter()
            .map(|&e| self.snap.objects[e].id.clone())
            .collect();
        (ids, clears, at)
    }

    /// An invariant: everything reachable from every possible source
    /// through objects not certainly blocked. Records blocked objects and
    /// excluded destinations in `g`, and what stands in the way in `why`.
    fn invariant(
        &mut self,
        g: &mut Search,
        possible_sources: &[usize],
        dst: &Sel,
        unless: &[Sel],
        why: &mut BTreeSet<String>,
    ) -> BTreeSet<usize> {
        let mut inv: BTreeSet<usize> = possible_sources.iter().copied().collect();
        let mut queue: VecDeque<usize> = inv.iter().copied().collect();
        while let Some(a) = queue.pop_front() {
            for e in g.edges_from(a) {
                let b = self.snap.objects[e].ends.expect("an edge").1;
                let (blk, _, blk_why) = self.clearance_memo(&mut g.clear, unless, b);
                if let Some(bc) = blk {
                    g.blocked.insert(b, bc);
                    continue;
                }
                why.extend(blk_why);
                if self.snap.objects[b].kind == dst.kind {
                    self.exclude_destination(g, dst, b, why);
                }
                if inv.insert(b) {
                    queue.push_back(b);
                }
            }
        }
        inv
    }

    /// A reached object of the destination kind must certainly not be one.
    fn exclude_destination(
        &mut self,
        g: &mut Search,
        dst: &Sel,
        b: usize,
        why: &mut BTreeSet<String>,
    ) {
        if g.dst_out.contains_key(&b) {
            return;
        }
        match self.dst_memo(&mut g.dst, dst, b) {
            Outcome::False(c) => {
                let id = self.snap.objects[b].id.clone();
                g.dst_out.insert(b, Item { id, p: c });
            }
            Outcome::True(_) => {
                why.insert(format!("{} may be reached", self.snap.objects[b].id));
            }
            u => merge(why, u),
        }
    }
}

/// The state of one `no-path` search: edges out of each object, memoised
/// selector results, and the invariant's blocked and excluded objects.
#[derive(Default)]
struct Search {
    out: BTreeMap<usize, Vec<usize>>,
    clear: BTreeMap<usize, Clearance>,
    dst: BTreeMap<usize, Outcome>,
    blocked: BTreeMap<usize, Blocked>,
    dst_out: BTreeMap<usize, Item>,
}

impl Search {
    fn edges_from(&self, a: usize) -> Vec<usize> {
        self.out.get(&a).cloned().unwrap_or_default()
    }
}
