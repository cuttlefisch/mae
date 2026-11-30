//! A node's typed edges with their origin, for the traversal core
//! (ADR-121 D8, `crate::traverse`).
//!
//! `links` rows take their origin from their `link_meta` row (`body` or
//! `continuation`; a row with none, written before ADR-121 D5.4, is `body`),
//! and `prop_links` rows are `property`. One edge per `(node, rel, origin)`:
//! a fact written both in the body and in a drawer is two edges, and a path
//! spec's origins choose between them.

use super::util::{btree_params, cozo_err, dv_str};
use super::*;
use crate::traverse::TypedEdge;

/// `?[other, rel, origin]` for the node `$id`, outgoing (`src = $id`).
const OUT: &str = r#"
    body[o, r, g] := *links{src: $id, dst: o, rel_type: r}, *link_meta{src: $id, dst: o, rel_type: r, origin: g}
    body[o, r, g] := *links{src: $id, dst: o, rel_type: r}, not *link_meta{src: $id, dst: o, rel_type: r}, g = 'body'
    ?[o, r, g] := body[o, r, g]
    ?[o, r, g] := *prop_links{src: $id, dst: o, rel_type: r}, g = 'property'
"#;

/// The same, incoming (`dst = $id`).
const IN: &str = r#"
    body[o, r, g] := *links{src: o, dst: $id, rel_type: r}, *link_meta{src: o, dst: $id, rel_type: r, origin: g}
    body[o, r, g] := *links{src: o, dst: $id, rel_type: r}, not *link_meta{src: o, dst: $id, rel_type: r}, g = 'body'
    ?[o, r, g] := body[o, r, g]
    ?[o, r, g] := *prop_links{src: o, dst: $id, rel_type: r}, g = 'property'
"#;

/// Every typed edge, `?[src, dst, rel, origin]`: one scan of each relation.
const ALL: &str = r#"
    body[s, o, r, g] := *links{src: s, dst: o, rel_type: r}, *link_meta{src: s, dst: o, rel_type: r, origin: g}
    body[s, o, r, g] := *links{src: s, dst: o, rel_type: r}, not *link_meta{src: s, dst: o, rel_type: r}, g = 'body'
    ?[s, o, r, g] := body[s, o, r, g]
    ?[s, o, r, g] := *prop_links{src: s, dst: o, rel_type: r}, g = 'property'
"#;

impl CozoKbStore {
    /// Every typed edge in the store, each with its origin, sorted.
    ///
    /// @ai-caution: [kb-query] `links` and `prop_links` have no index on
    /// `dst` (#265, #753), so [`Self::typed_edges_to`] reads each relation
    /// whole, per call. An inverse walk of many hops reads it once here
    /// instead (`crate::traverse::EdgeIndex`).
    pub fn typed_edges_all(&self) -> Result<Vec<TypedEdge>, KbStoreError> {
        let rows = self.run_immut(ALL).map_err(cozo_err)?.rows;
        let s = |r: &Vec<DataValue>, i: usize| {
            r.get(i).and_then(|v| v.get_str()).unwrap_or("").to_string()
        };
        let mut edges: Vec<TypedEdge> = rows
            .iter()
            .map(|r| TypedEdge {
                src: s(r, 0),
                dst: s(r, 1),
                rel: s(r, 2),
                origin: s(r, 3),
            })
            .collect();
        edges.sort();
        Ok(edges)
    }

    /// `id`'s outgoing typed edges, each with its origin.
    pub fn typed_edges_from(&self, id: &str) -> Result<Vec<TypedEdge>, KbStoreError> {
        self.typed_edges(OUT, id, true)
    }

    /// The typed edges into `id`, each with its origin. A full read of
    /// `links` and `prop_links` (no `dst` index); see [`Self::typed_edges_all`].
    pub fn typed_edges_to(&self, id: &str) -> Result<Vec<TypedEdge>, KbStoreError> {
        self.typed_edges(IN, id, false)
    }

    fn typed_edges(
        &self,
        script: &str,
        id: &str,
        out: bool,
    ) -> Result<Vec<TypedEdge>, KbStoreError> {
        let rows = self
            .run_immut_params(script, btree_params([("id", dv_str(id))]))
            .map_err(cozo_err)?
            .rows;
        let s = |r: &Vec<DataValue>, i: usize| {
            r.get(i).and_then(|v| v.get_str()).unwrap_or("").to_string()
        };
        let mut edges: Vec<TypedEdge> = rows
            .iter()
            .map(|r| {
                let (other, rel, origin) = (s(r, 0), s(r, 1), s(r, 2));
                let (src, dst) = if out {
                    (id.to_string(), other)
                } else {
                    (other, id.to_string())
                };
                TypedEdge {
                    src,
                    dst,
                    rel,
                    origin,
                }
            })
            .collect();
        edges.sort();
        Ok(edges)
    }
}
