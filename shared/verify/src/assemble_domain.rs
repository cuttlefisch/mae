//! Domains: a declared part of a map kind, so a source that reads only part
//! of a kind can close only that part (ADR-123 D7).
//!
//! A source rarely reads every object of a kind: one hypervisor manager
//! sees its own hosts, not the hosts another manages. The kernel closes a
//! whole kind, so the assembler partitions a kind's evidence instead. The
//! claim registry declares
//!
//! ```json
//! "domains": {"vcenter": {"kind": "hypervisor", "where": {"managed_by": "src:vcenter"}}}
//! ```
//!
//! and every map object of the kind whose attributes match every `where`
//! entry (as symbols) is in the domain. Its evidence then has the kind
//! `evidence-hypervisor@vcenter/version`; an object of the kind in no domain
//! keeps `evidence-hypervisor/version`. A capture may declare
//! `complete_for: [{"claim": "version", "over": "hypervisor@vcenter"}]` and
//! close that part only; `over: "hypervisor"` still means the whole kind,
//! and closes every part.
//!
//! The domains of one kind must not overlap: an object in two refuses the
//! assembly, naming it, since its evidence would have no single kind. A
//! domain may be empty; the log counts every part of every kind that has
//! domains, the objects outside every domain included, so an empty or
//! partial domain shows rather than silently closing nothing.
//!
//! A formula reaches every part with a kind family (`crate::family`):
//! `(exists (e evidence-hypervisor@*/version) …)`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::assemble::{looks_secret, plain_name};

/// One domain as the registry declares it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DomainDecl {
    /// The map kind it is a part of.
    pub kind: String,
    /// Attribute and symbol value every object in it has.
    #[serde(rename = "where")]
    pub where_: BTreeMap<String, String>,
}

/// How many objects one part of a kind holds: a domain, or (`domain` null)
/// the objects in none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DomainCount {
    pub kind: String,
    pub domain: Option<String>,
    pub objects: usize,
}

/// The registry's domains are usable: plain names, a kind, and a non-empty
/// `where` of plain values.
pub(crate) fn check_domains(domains: &BTreeMap<String, DomainDecl>) -> Result<(), String> {
    for (name, d) in domains {
        if !plain_name(name) {
            return Err(format!(
                "the domain name {name:?} is not lower-case letters, digits and _"
            ));
        }
        if d.kind.is_empty() || d.kind.contains('@') || d.where_.is_empty() {
            return Err(format!(
                "the domain {name:?} needs a kind (without @) and a where"
            ));
        }
        if d.where_
            .iter()
            .any(|(k, v)| k.is_empty() || v.is_empty() || looks_secret(v))
        {
            return Err(format!("the domain {name:?} has a where that is not plain"));
        }
    }
    Ok(())
}

/// The map's entities, each in its part: its kind, or `kind@domain`.
#[derive(Debug, Default)]
pub(crate) struct Partition {
    scope_of: BTreeMap<String, String>,
    /// Each kind that has domains, and their names.
    by_kind: BTreeMap<String, Vec<String>>,
}

/// The part of `kind` that `domain` names.
pub fn scope_name(kind: &str, domain: &str) -> String {
    format!("{kind}@{domain}")
}

impl Partition {
    /// Place every entity (an object of an entity kind) in its part. A
    /// domain of a kind the map lacks, or of a relation kind, and an object
    /// in two domains, are refused.
    pub(crate) fn new(
        domains: &BTreeMap<String, DomainDecl>,
        objects: &[Json],
        entity_kinds: &BTreeSet<&str>,
    ) -> Result<Partition, String> {
        // An entity kind named with `@` would read as a part of another
        // kind, and a family would reach it.
        if let Some(k) = entity_kinds.iter().find(|k| k.contains('@')) {
            return Err(format!(
                "the map kind {k:?} has @ in its name, which marks a domain's part"
            ));
        }
        let mut by_kind: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, d) in domains {
            if !entity_kinds.contains(d.kind.as_str()) {
                return Err(format!(
                    "the domain {name:?} is of {:?}, not an entity kind of the map",
                    d.kind
                ));
            }
            by_kind
                .entry(d.kind.clone())
                .or_default()
                .push(name.clone());
        }
        let mut scope_of = BTreeMap::new();
        for o in objects {
            let (Some(id), Some(kind)) = (o["id"].as_str(), o["kind"].as_str()) else {
                continue;
            };
            if !entity_kinds.contains(kind) {
                continue;
            }
            let hits: Vec<&String> = by_kind
                .get(kind)
                .into_iter()
                .flatten()
                .filter(|n| {
                    domains[*n]
                        .where_
                        .iter()
                        .all(|(a, v)| o["attrs"][a].as_str() == Some(v.as_str()))
                })
                .collect();
            let scope = match hits.as_slice() {
                [] => kind.to_string(),
                [one] => scope_name(kind, one),
                [a, b, ..] => {
                    return Err(format!("the object {id:?} is in two domains, {a} and {b}"))
                }
            };
            scope_of.insert(id.to_string(), scope);
        }
        Ok(Partition { scope_of, by_kind })
    }

    /// Every part of every kind that has domains: the kind itself (its
    /// objects in no domain) and each domain's part.
    pub(crate) fn parts(&self) -> Vec<String> {
        self.by_kind
            .iter()
            .flat_map(|(k, ds)| {
                std::iter::once(k.clone()).chain(ds.iter().map(|d| scope_name(k, d)))
            })
            .collect()
    }

    /// An entity's part.
    pub(crate) fn scope(&self, id: &str) -> Option<&str> {
        self.scope_of.get(id).map(String::as_str)
    }

    /// The parts a `complete_for`'s `over` names: a kind means all of it,
    /// so every part; `kind@domain` means that part. `None` if it names
    /// neither an entity kind nor a declared domain.
    pub(crate) fn over(&self, over: &str, entity_kinds: &BTreeSet<&str>) -> Option<Vec<String>> {
        if entity_kinds.contains(over) {
            let parts = self.by_kind.get(over).into_iter().flatten();
            return Some(
                std::iter::once(over.to_string())
                    .chain(parts.map(|d| scope_name(over, d)))
                    .collect(),
            );
        }
        if let Some((kind, domain)) = over.split_once('@') {
            let known = self
                .by_kind
                .get(kind)
                .is_some_and(|ds| ds.iter().any(|d| d == domain));
            return known.then(|| vec![over.to_string()]);
        }
        None
    }

    /// How many entities each part holds; a kind with no object is absent.
    pub(crate) fn in_scope(&self) -> BTreeMap<String, usize> {
        let mut n = BTreeMap::new();
        for s in self.scope_of.values() {
            *n.entry(s.clone()).or_insert(0) += 1;
        }
        n
    }

    /// Every part of every kind that has domains, with its count, empty
    /// parts and the objects outside every domain included.
    pub(crate) fn counts(&self) -> Vec<DomainCount> {
        let n = self.in_scope();
        let mut out = Vec::new();
        for (kind, domains) in &self.by_kind {
            for d in domains {
                out.push(DomainCount {
                    kind: kind.clone(),
                    domain: Some(d.clone()),
                    objects: n.get(&scope_name(kind, d)).copied().unwrap_or(0),
                });
            }
            out.push(DomainCount {
                kind: kind.clone(),
                domain: None,
                objects: n.get(kind).copied().unwrap_or(0),
            });
        }
        out
    }
}
