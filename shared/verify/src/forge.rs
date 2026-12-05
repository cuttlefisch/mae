//! A certificate forger: an adversary the kernel must refuse whenever its
//! claim is false in some completion (test-only).
//!
//! The prover's certificates are correct by intent, and perturbing them
//! mostly yields malformed ones, so neither reaches a rule's boundary. The
//! forger instead builds certificates of every shape the formula allows,
//! for either claim, without deciding anything: it covers too few or too
//! many objects, counts against a closed kind with an unknown key, leaves an
//! edge out of an invariant, walks paths through guards. Whatever the kernel
//! accepts must then hold in every sampled completion.

use std::collections::BTreeSet;

use crate::cert::{Blocked, Cert, Item};
use crate::formula::{Formula, Sel};
use crate::model::Snapshot;
use crate::oracle::Rng;

pub struct Forger<'a> {
    pub rng: &'a mut Rng,
    pub snap: &'a Snapshot,
}

impl Forger<'_> {
    fn ids(&self, kind: &str) -> Vec<String> {
        self.snap
            .of_kind(kind)
            .iter()
            .map(|&i| self.snap.objects[i].id.clone())
            .collect()
    }

    /// Usually every object of the kind, in order; sometimes one too few,
    /// one repeated, or two swapped.
    fn cover(&mut self, kind: &str) -> Vec<String> {
        let mut ids = self.ids(kind);
        match self.rng.below(8) {
            0 if !ids.is_empty() => {
                let i = self.rng.below(ids.len());
                ids.remove(i);
            }
            1 if !ids.is_empty() => {
                let i = self.rng.below(ids.len());
                ids.push(ids[i].clone());
            }
            2 if ids.len() > 1 => ids.swap(0, 1),
            _ => {}
        }
        ids
    }

    fn items(&mut self, ids: Vec<String>, body: &Formula, claim: bool) -> Vec<Item> {
        ids.into_iter()
            .map(|id| Item {
                id,
                p: self.forge(body, claim),
            })
            .collect()
    }

    fn any_id(&mut self, kind: &str) -> String {
        let ids = self.ids(kind);
        if ids.is_empty() {
            "r".to_string()
        } else {
            ids[self.rng.below(ids.len())].clone()
        }
    }

    /// A certificate shaped for `claim` about `f`.
    pub fn forge(&mut self, f: &Formula, claim: bool) -> Cert {
        match f {
            Formula::Not { p } => Cert::Not {
                p: Box::new(self.forge(p, !claim)),
            },
            Formula::And { ps } => self.junction(ps, claim, true),
            Formula::Or { ps } => self.junction(ps, claim, false),
            Formula::Implies { a, b } => match (claim, self.rng.chance(50)) {
                (true, true) => Cert::ImpLeft {
                    p: Box::new(self.forge(a, false)),
                },
                (true, false) => Cert::ImpRight {
                    p: Box::new(self.forge(b, true)),
                },
                (false, _) => Cert::ImpBoth {
                    a: Box::new(self.forge(a, true)),
                    b: Box::new(self.forge(b, false)),
                },
            },
            Formula::Forall { kind, body, .. } => self.quantifier(kind, body, claim, true),
            Formula::Exists { kind, body, .. } => self.quantifier(kind, body, claim, false),
            Formula::AtLeast { n, kind, body, .. } => self.at_least(*n as usize, kind, body, claim),
            Formula::NoPath {
                src,
                dst,
                rels,
                unless,
            } => {
                if claim {
                    self.separation(src, dst, rels, unless)
                } else {
                    self.path(src, dst, rels, unless)
                }
            }
            _ => Cert::Atom,
        }
    }

    /// `and` (`conj`) is certified by every operand when true and by one
    /// when false; `or` the other way round.
    fn junction(&mut self, ps: &[Formula], claim: bool, conj: bool) -> Cert {
        let every = claim == conj;
        if every || ps.is_empty() {
            Cert::All {
                ps: ps.iter().map(|p| self.forge(p, claim)).collect(),
            }
        } else {
            let i = self.rng.below(ps.len());
            Cert::Pick {
                i,
                p: Box::new(self.forge(&ps[i], claim)),
            }
        }
    }

    fn quantifier(&mut self, kind: &str, body: &Formula, claim: bool, universal: bool) -> Cert {
        if claim == universal {
            let ids = self.cover(kind);
            Cert::Each {
                items: self.items(ids, body, claim),
            }
        } else {
            let id = self.any_id(kind);
            Cert::Witness {
                id,
                p: Box::new(self.forge(body, claim)),
            }
        }
    }

    fn at_least(&mut self, n: usize, kind: &str, body: &Formula, claim: bool) -> Cert {
        let ids = self.ids(kind);
        if claim {
            // Any n of them, distinct or not.
            let picked: Vec<String> = if ids.is_empty() {
                Vec::new()
            } else {
                (0..n)
                    .map(|_| ids[self.rng.below(ids.len())].clone())
                    .collect()
            };
            Cert::AtLeastTrue {
                items: self.items(picked, body, true),
            }
        } else {
            // Exclude a random subset; the kernel counts the rest.
            let excluded: Vec<String> = ids.into_iter().filter(|_| self.rng.chance(50)).collect();
            Cert::AtLeastFalse {
                excluded: self.items(excluded, body, false),
            }
        }
    }

    fn edges(&self, rels: &[String]) -> Vec<(usize, usize, usize)> {
        rels.iter()
            .flat_map(|r| self.snap.of_kind(r).iter())
            .filter_map(|&e| self.snap.objects[e].ends.map(|(a, b)| (e, a, b)))
            .collect()
    }

    /// An invariant: what the sources reach, with members sometimes
    /// dropped and targets sometimes claimed blocked by any selector.
    fn separation(&mut self, src: &Sel, dst: &Sel, rels: &[String], unless: &[Sel]) -> Cert {
        let edges = self.edges(rels);
        let sources: Vec<usize> = self.snap.of_kind(&src.kind).to_vec();
        let mut inv: BTreeSet<usize> = sources
            .iter()
            .copied()
            .filter(|_| self.rng.chance(70))
            .collect();
        let mut blocked: BTreeSet<usize> = BTreeSet::new();
        // Reached but left out of the invariant, certified as no destination.
        let mut dropped: BTreeSet<usize> = BTreeSet::new();
        let mut frontier: Vec<usize> = inv.iter().copied().collect();
        while let Some(a) = frontier.pop() {
            for &(_, x, b) in &edges {
                if x != a || inv.contains(&b) || blocked.contains(&b) || dropped.contains(&b) {
                    continue;
                }
                if !unless.is_empty() && self.rng.chance(40) {
                    blocked.insert(b);
                } else if self.rng.chance(90) {
                    inv.insert(b);
                    frontier.push(b);
                } else {
                    dropped.insert(b);
                }
            }
        }
        let id = |i: usize| self.snap.objects[i].id.clone();
        let src_out: Vec<String> = sources
            .iter()
            .filter(|i| !inv.contains(i))
            .map(|&i| id(i))
            .collect();
        let dst_ids: Vec<String> = inv
            .union(&dropped)
            .filter(|&&i| self.snap.objects[i].kind == dst.kind)
            .map(|&i| id(i))
            .collect();
        let blocked_ids: Vec<String> = blocked.iter().map(|&i| id(i)).collect();
        let inv_ids: Vec<String> = inv.iter().map(|&i| id(i)).collect();
        let src_out = self.items(src_out, &src.body, false);
        let dst_out = self.items(dst_ids, &dst.body, false);
        let blocked = blocked_ids
            .into_iter()
            .map(|id| {
                let sel = self.rng.below(unless.len().max(1));
                let p = match unless.get(sel) {
                    Some(s) => self.forge(&s.body, true),
                    None => Cert::Atom,
                };
                Blocked { id, sel, p }
            })
            .collect();
        Cert::NoPathTrue {
            inv: inv_ids,
            src_out,
            blocked,
            dst_out,
        }
    }

    /// A random walk of one to four edges, from any object.
    fn path(&mut self, src: &Sel, dst: &Sel, rels: &[String], unless: &[Sel]) -> Cert {
        let all = self.edges(rels);
        let mut walk: Vec<(usize, usize)> = Vec::new();
        if !all.is_empty() {
            let (e, _, mut at) = all[self.rng.below(all.len())];
            walk.push((e, at));
            for _ in 0..self.rng.below(4) {
                let next: Vec<_> = all.iter().filter(|(_, a, _)| *a == at).collect();
                if next.is_empty() {
                    break;
                }
                let &(e, _, b) = next[self.rng.below(next.len())];
                walk.push((e, b));
                at = b;
            }
        }
        let edges = walk
            .iter()
            .map(|&(e, _)| self.snap.objects[e].id.clone())
            .collect();
        let clear = walk
            .iter()
            .map(|&(_, b)| {
                let kind = self.snap.objects[b].kind.clone();
                unless
                    .iter()
                    .filter(|s| s.kind == kind)
                    .map(|s| self.forge(&s.body, false))
                    .collect()
            })
            .collect();
        Cert::NoPathFalse {
            edges,
            src: Box::new(self.forge(&src.body, true)),
            dst: Box::new(self.forge(&dst.body, true)),
            clear,
        }
    }
}
