//! A node's typed edges with their origin, for the traversal core
//! (ADR-121 D8, `crate::traverse`).
//!
//! A `links` row's origin comes from its `link_meta` row (`body` or
//! `continuation`); a `prop_links` row is `property`. One edge per
//! `(node, rel, origin)`: a fact written both in the body and in a drawer is
//! two edges, and a path spec's origins choose between them.
//!
//! @ai-caution: [kb-links] `link_meta` is trusted only when its `body_sha` is
//! the node's CURRENT body's, as `link_meta_from` and `fresh_prop_rows` trust
//! it: an older binary rewrites `links` and bodies without touching
//! `link_meta` or `prop_links`. So a `links` row with no fresh body or
//! continuation meta row (written before D5.4, or by an older binary since)
//! is a `body` edge, and a `prop_links` row with no fresh `property` meta row
//! is not an edge at all: the property it came from may be gone.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::links::EdgeEnd;
use super::util::cozo_err;
use super::*;
use crate::traverse::TypedEdge;

/// `?[src, dst, rel, origin, body_sha, body]`: every `links` row (with an
/// empty origin), each of its body and continuation `link_meta` rows, and
/// every `prop_links` row with its property `link_meta` row. `{cond}` binds
/// one end, as [`EdgeEnd::bind`] writes it.
fn script(cond: &str) -> String {
    format!(
        "rows[src, dst, rel_type] := {cond}*links{{src, dst, rel_type}}\n\
         ?[src, dst, rel_type, g, sha, body] := rows[src, dst, rel_type], g = '', sha = '', body = ''\n\
         ?[src, dst, rel_type, g, sha, body] := rows[src, dst, rel_type], \
             *link_meta{{src, dst, rel_type, origin: g, body_sha: sha}}, g != 'property', \
             *nodes{{id: src, body}}\n\
         ?[src, dst, rel_type, g, sha, body] := {cond}*prop_links{{src, dst, rel_type}}, \
             *link_meta{{src, dst, rel_type, origin: g, body_sha: sha}}, g = 'property', \
             *nodes{{id: src, body}}"
    )
}

impl CozoKbStore {
    /// Every typed edge in the store, each with its origin, sorted.
    ///
    /// @ai-caution: [kb-query] `links` and `prop_links` have no index on
    /// `dst` (#265, #753), so [`Self::typed_edges_to`] reads each relation
    /// whole, per call. An inverse walk of many hops reads it once here
    /// instead (`crate::traverse::EdgeIndex`).
    pub fn typed_edges_all(&self) -> Result<Vec<TypedEdge>, KbStoreError> {
        self.typed_edges(EdgeEnd::Any)
    }

    /// `id`'s outgoing typed edges, each with its origin.
    pub fn typed_edges_from(&self, id: &str) -> Result<Vec<TypedEdge>, KbStoreError> {
        self.typed_edges(EdgeEnd::Src(id))
    }

    /// The typed edges into `id`, each with its origin. A full read of
    /// `links` and `prop_links` (no `dst` index); see [`Self::typed_edges_all`].
    pub fn typed_edges_to(&self, id: &str) -> Result<Vec<TypedEdge>, KbStoreError> {
        self.typed_edges(EdgeEnd::Dst(id))
    }

    fn typed_edges(&self, end: EdgeEnd<'_>) -> Result<Vec<TypedEdge>, KbStoreError> {
        let (cond, params) = end.bind();
        let rows = self
            .run_immut_params(&script(cond), params)
            .map_err(cozo_err)?
            .rows;
        let s = |r: &Vec<DataValue>, i: usize| r[i].get_str().unwrap_or("").to_string();
        // The current body's fingerprint, once per node.
        let mut sha_of: HashMap<String, String> = HashMap::new();
        let mut fresh = |r: &Vec<DataValue>| {
            let current = sha_of
                .entry(s(r, 0))
                .or_insert_with(|| Self::body_sha(r[5].get_str().unwrap_or("")));
            *current == s(r, 4)
        };
        // links rows, and the fresh origins each has.
        let mut links: BTreeMap<(String, String, String), BTreeSet<String>> = BTreeMap::new();
        let mut edges = BTreeSet::new();
        for r in &rows {
            let key = (s(r, 0), s(r, 1), s(r, 2));
            match s(r, 3).as_str() {
                "" => {
                    links.entry(key).or_default();
                }
                "property" if fresh(r) => {
                    edges.insert(edge(key, "property"));
                }
                "property" => {}
                origin if fresh(r) => {
                    links.entry(key).or_default().insert(origin.to_string());
                }
                _ => {}
            }
        }
        for (key, origins) in links {
            if origins.is_empty() {
                edges.insert(edge(key.clone(), "body"));
            }
            for g in origins {
                edges.insert(edge(key.clone(), &g));
            }
        }
        Ok(edges.into_iter().collect())
    }
}

fn edge((src, dst, rel): (String, String, String), origin: &str) -> TypedEdge {
    TypedEdge {
        src,
        dst,
        rel,
        origin: origin.to_string(),
    }
}
