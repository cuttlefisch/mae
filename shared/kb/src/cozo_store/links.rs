//! Typed-link CRUD + link-derived query helpers: known relationship
//! types, adding/replacing typed links, filtering by rel_type, deriving
//! links from a node's body text (ADR-030), and bulk link loading.

use super::util::{btree_params, cozo_err, dv_str, parse_link_row};
use super::*;
use crate::LinkMeta;

/// `$id` bound to `id`, or no parameters.
fn id_param(id: Option<&str>) -> BTreeMap<String, DataValue> {
    id.map(|i| ("id".to_string(), dv_str(i)))
        .into_iter()
        .collect()
}

/// Which rows of an edge relation a read wants: every row, or those of one
/// source or one target.
#[derive(Clone, Copy)]
pub(super) enum EdgeEnd<'a> {
    Any,
    Src(&'a str),
    Dst(&'a str),
}

impl<'a> EdgeEnd<'a> {
    fn from_src(src: Option<&'a str>) -> Self {
        src.map_or(EdgeEnd::Any, EdgeEnd::Src)
    }

    /// The Datalog condition binding `$id`, and the `$id` parameter.
    pub(super) fn bind(self) -> (&'static str, BTreeMap<String, DataValue>) {
        match self {
            EdgeEnd::Any => ("", id_param(None)),
            EdgeEnd::Src(id) => ("src = $id, ", id_param(Some(id))),
            EdgeEnd::Dst(id) => ("dst = $id, ", id_param(Some(id))),
        }
    }
}

impl CozoKbStore {
    /// The graph edges a node's body declares -- the ONE derivation every
    /// write path stores (the editor's `insert_node` and the daemon projector,
    /// which goes through it, principle #8), and what
    /// [`Self::rederive_all_links`] re-applies when [`super::DERIVATION_VERSION`]
    /// moves:
    /// - [`Node::edges`]: `mae-org`'s KB links (ADR-112 O4), `?rel=&w=&c=`
    ///   honoured (ADR-030). A web, mail, file, `help:` or citation link, a
    ///   local `[[#c]]`/`[[*h]]`/`[[(r)]]`, and a link in a comment, an
    ///   excluded subtree or verbatim text is text, not an edge;
    /// - one edge per `(dst, rel_type)`, the LAST in body order -- what the
    ///   old per-link `:put`s left behind, kept so stored graphs do not
    ///   change.
    pub fn derived_links(node: &Node) -> Vec<(String, String, f64, f64)> {
        crate::org_ingest::edge_rows(node.edges().iter())
    }

    /// [`Self::derived_links`] with each row's `display` and `link_meta`
    /// payload (ADR-121 D5.4), from the same collapse.
    pub fn derived_links_full(node: &Node) -> Vec<crate::org_ingest::EdgeRowFull> {
        use crate::org_ingest::{ORIGIN_BODY, ORIGIN_CONTINUATION};
        let (body, cont) = (node.body_edges(), node.continuation_edges());
        crate::org_ingest::edge_rows_full_from(
            body.iter()
                .map(|l| (ORIGIN_BODY, l))
                .chain(cont.iter().map(|l| (ORIGIN_CONTINUATION, l))),
        )
    }

    /// `link_meta`'s definition (ADR-121 D5.4). `origin` is part of the key:
    /// one fact may be written both in the body and in a drawer, and each
    /// origin keeps its own span.
    pub(super) const LINK_META_DDL: &'static str = r#":create link_meta {
                src: String,
                dst: String,
                rel_type: String,
                origin: String
                =>
                span_start: Int?,
                span_end: Int?,
                attrs_json: String,
                body_sha: String
            }"#;

    /// `prop_links`' definition (ADR-121 D5.4): `links`' shape, holding every
    /// property-origin edge. An older binary never reads or writes it, which
    /// is what keeps rollback exact.
    pub(super) const PROP_LINKS_DDL: &'static str = r#":create prop_links {
                src: String,
                dst: String,
                rel_type: String
                =>
                display: String,
                weight: Float,
                confidence: Float,
                created_at: Int
            }"#;

    /// `drawer_body_links`' definition (ADR-121 T1 amendment): the `links`
    /// rows every occurrence of which is a link in a property-drawer value
    /// that also made a `prop_links` row. The same written link, derived
    /// twice; a reader of both relations counts it once. `body_sha` as in
    /// `link_meta`: a row an older binary left stale is never read.
    pub(super) const DRAWER_BODY_LINKS_DDL: &'static str = r#":create drawer_body_links {
                src: String,
                dst: String,
                rel_type: String
                =>
                body_sha: String
            }"#;

    /// The property edges of `node` (ADR-121 D5.1/D5.2) and its drawer-only
    /// body rows: [`crate::org_ingest::property_edges`] over its stored
    /// properties and body.
    pub fn derived_prop_links(node: &Node) -> crate::org_ingest::PropertyEdges {
        // Spans are compared against the body's drawer ranges, so each edge's
        // span must be an offset in `body`: a continuation's edges are placed
        // past its end (outside every drawer), never at their own offsets.
        let off = node.body.len() + 1;
        let edges: Vec<crate::org::ParsedLink> = node
            .body_edges()
            .iter()
            .cloned()
            .chain(node.continuation_edges().iter().cloned().map(|mut l| {
                l.span = l.span.map(|(s, e)| (s + off, e + off));
                l
            }))
            .collect();
        crate::org_ingest::property_edges(&node.id, &node.properties, &node.body, &edges)
    }

    /// A `drawer_body_links` row: `[src, dst, rel_type, body_sha]`.
    pub(super) fn drawer_row(
        src: &str,
        (dst, rel): &(String, String),
        body_sha: &str,
    ) -> DataValue {
        DataValue::List(vec![
            dv_str(src),
            dv_str(dst),
            dv_str(rel),
            dv_str(body_sha),
        ])
    }

    /// The fingerprint of the body a `link_meta` row was derived from. A row
    /// whose fingerprint differs from the node's current body is stale (an
    /// older binary rewrote the body and kept the row) and is never read.
    pub(super) fn body_sha(body: &str) -> String {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(body.as_bytes()))
    }

    /// One derived edge's `links` row and its `link_meta` row.
    pub(super) fn edge_row_values(
        src: &str,
        e: &crate::org_ingest::EdgeRowFull,
        created_at: DataValue,
        body_sha: &str,
    ) -> (DataValue, DataValue) {
        let span = |i: Option<usize>| i.map_or(DataValue::Null, |v| DataValue::from(v as i64));
        let attrs: Vec<serde_json::Value> = e
            .attrs
            .iter()
            .map(|(k, v)| serde_json::json!([k, v]))
            .collect();
        let link = DataValue::List(vec![
            dv_str(src),
            dv_str(&e.dst),
            dv_str(&e.rel_type),
            dv_str(&e.display),
            DataValue::from(e.weight),
            DataValue::from(e.confidence),
            created_at,
        ]);
        let meta = DataValue::List(vec![
            dv_str(src),
            dv_str(&e.dst),
            dv_str(&e.rel_type),
            dv_str(e.origin),
            span(e.span.map(|s| s.0)),
            span(e.span.map(|s| s.1)),
            dv_str(&serde_json::Value::Array(attrs).to_string()),
            dv_str(body_sha),
        ]);
        (link, meta)
    }

    /// The `link_meta` of `src`'s body edges. A row is read only when its
    /// `links` row still exists and it was derived from the node's CURRENT
    /// body (`body_sha`): an older binary rewrites `links` and bodies without
    /// touching `link_meta`, and a span into an older body could point past
    /// the current one or into the middle of a character.
    pub fn link_meta_from(&self, src: &str) -> Result<Vec<LinkMeta>, KbStoreError> {
        let rows = self
            .run_immut_params(
                "?[dst, rel_type, origin, span_start, span_end, attrs_json, body_sha, body] := \
                 *nodes{id: $src, body}, \
                 *links{src: $src, dst, rel_type}, \
                 *link_meta{src: $src, dst, rel_type, origin, span_start, span_end, attrs_json, body_sha}, \
                 origin = 'body' \n\
                 ?[dst, rel_type, origin, span_start, span_end, attrs_json, body_sha, body] := \
                 *nodes{id: $src, body}, \
                 *prop_links{src: $src, dst, rel_type}, \
                 *link_meta{src: $src, dst, rel_type, origin, span_start, span_end, attrs_json, body_sha}, \
                 origin = 'property' \
                 :order dst, rel_type, origin",
                btree_params([("src", dv_str(src))]),
            )
            .map_err(cozo_err)?
            .rows;
        let current = rows
            .first()
            .and_then(|r| r[7].get_str())
            .map(Self::body_sha);
        Ok(rows
            .iter()
            .filter(|r| r[6].get_str().map(str::to_string) == current)
            .map(|r| {
                let s = |i: usize| r[i].get_str().unwrap_or("").to_string();
                let n = |i: usize| r[i].get_int().map(|v| v as usize);
                let attrs: Vec<(String, String)> =
                    serde_json::from_str::<Vec<(String, String)>>(&s(5)).unwrap_or_default();
                LinkMeta {
                    dst: s(0),
                    rel_type: s(1),
                    origin: s(2),
                    span: n(3).zip(n(4)),
                    attrs,
                }
            })
            .collect())
    }

    /// The `prop_links` rows of `src` (ADR-121 T1) derived from its CURRENT
    /// body and properties (see [`Self::fresh_prop_rows`]).
    pub fn prop_links_from(&self, src: &str) -> Result<Vec<Link>, KbStoreError> {
        self.fresh_prop_rows(EdgeEnd::Src(src))
    }

    /// The `prop_links` rows into `dst` whose source's text they were derived
    /// from is current (see [`Self::fresh_prop_rows`]).
    pub fn prop_links_to(&self, dst: &str) -> Result<Vec<Link>, KbStoreError> {
        self.fresh_prop_rows(EdgeEnd::Dst(dst))
    }

    /// Every `prop_links` row derived from its node's current text, ordered
    /// as [`Self::load_all_links`] orders `links`.
    pub fn load_all_prop_links(&self) -> Result<Vec<Link>, KbStoreError> {
        self.fresh_prop_rows(EdgeEnd::Any)
    }

    /// `prop_links` rows (all, `src`'s or `dst`'s) whose property `link_meta` row was
    /// derived from the node's CURRENT body. `prop_links` carries no
    /// fingerprint of its own, so its `link_meta` row's `body_sha` is the
    /// freshness check: an older binary rewrites a body (or deletes a node)
    /// without touching either relation, and a rederive pass interrupted, or
    /// racing a writer, can leave rows of an older text. None of those is
    /// read. A row of a node's own properties is checked the same way: every
    /// write that changes the properties rewrites the node's rows with the
    /// new body's fingerprint.
    fn fresh_prop_rows(&self, end: EdgeEnd<'_>) -> Result<Vec<Link>, KbStoreError> {
        let head = "?[src, dst, rel_type, display, weight, confidence, body_sha, body] :=";
        let join = "*prop_links{src, dst, rel_type, display, weight, confidence}, \
                    *link_meta{src, dst, rel_type, origin, body_sha}, origin = 'property', \
                    *nodes{id: src, body}";
        let (cond, params) = end.bind();
        let script = format!("{head} {cond}{join} :order src, dst");
        let rows = self
            .run_immut_params(&script, params)
            .map_err(cozo_err)?
            .rows;
        let mut sha_of: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        Ok(rows
            .iter()
            .filter(|r| {
                let id = r[0].get_str().unwrap_or("").to_string();
                let current = sha_of
                    .entry(id)
                    .or_insert_with(|| Self::body_sha(r[7].get_str().unwrap_or("")));
                Some(current.as_str()) == r[6].get_str()
            })
            .filter_map(|r| parse_link_row(r))
            .collect())
    }

    /// The `drawer_body_links` rows (all, or `src`'s) derived from their
    /// node's CURRENT body: a row an older binary left behind after
    /// rewriting the body is never read (as [`Self::link_meta_from`]).
    pub fn drawer_dups(
        &self,
        src: Option<&str>,
    ) -> Result<std::collections::HashSet<(String, String, String)>, KbStoreError> {
        self.fresh_drawer_rows(EdgeEnd::from_src(src))
    }

    /// [`Self::drawer_dups`] for the rows of one end of an edge.
    fn fresh_drawer_rows(
        &self,
        end: EdgeEnd<'_>,
    ) -> Result<std::collections::HashSet<(String, String, String)>, KbStoreError> {
        let (cond, params) = end.bind();
        let script = format!(
            "?[src, dst, rel_type, body_sha, body] := {cond}\
             *drawer_body_links{{src, dst, rel_type, body_sha}}, *nodes{{id: src, body}}"
        );
        let rows = self
            .run_immut_params(&script, params)
            .map_err(cozo_err)?
            .rows;
        let s = |r: &[DataValue], i: usize| r[i].get_str().unwrap_or("").to_string();
        let mut sha_of: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        Ok(rows
            .iter()
            .filter(|r| {
                let fresh = sha_of
                    .entry(s(r, 0))
                    .or_insert_with(|| Self::body_sha(r[4].get_str().unwrap_or("")));
                *fresh == s(r, 3)
            })
            .map(|r| (s(r, 0), s(r, 1), s(r, 2)))
            .collect())
    }

    /// `src`'s outgoing edges under `reading` (ADR-121 D1).
    pub fn edges_from(
        &self,
        src: &str,
        reading: crate::PropertyEdgeReading,
    ) -> Result<Vec<Link>, KbStoreError> {
        let body = KbStore::links_from(self, src)?;
        match reading {
            crate::PropertyEdgeReading::Declared => Ok(body),
            crate::PropertyEdgeReading::All => Ok(crate::union_edges(
                body,
                self.prop_links_from(src)?,
                &self.drawer_dups(Some(src))?,
            )),
        }
    }

    /// `dst`'s incoming edges under `reading` (ADR-121 D1): the backlinks a
    /// surface shows.
    pub fn edges_to(
        &self,
        dst: &str,
        reading: crate::PropertyEdgeReading,
    ) -> Result<Vec<Link>, KbStoreError> {
        let body = KbStore::links_to(self, dst)?;
        match reading {
            crate::PropertyEdgeReading::Declared => Ok(body),
            crate::PropertyEdgeReading::All => Ok(crate::union_edges(
                body,
                self.prop_links_to(dst)?,
                &self.fresh_drawer_rows(EdgeEnd::Dst(dst))?,
            )),
        }
    }

    /// Every edge under `reading` (ADR-121 D1).
    pub fn all_edges(
        &self,
        reading: crate::PropertyEdgeReading,
    ) -> Result<Vec<Link>, KbStoreError> {
        let body = self.load_all_links()?;
        match reading {
            crate::PropertyEdgeReading::Declared => Ok(body),
            crate::PropertyEdgeReading::All => Ok(crate::union_edges(
                body,
                self.load_all_prop_links()?,
                &self.drawer_dups(None)?,
            )),
        }
    }

    /// The `meta_members` rows a node's body declares: its `#+TRANSCLUDE:`
    /// members `(member, role)`, in document order (ADR-112 O4).
    pub fn derived_members(node: &Node) -> Vec<(String, String)> {
        let mut out = crate::org_ingest::transclusions_of_body(&node.body);
        if !node.continuation_text().is_empty() {
            out.extend(crate::org_ingest::transclusions_of_body(
                node.continuation_text(),
            ));
        }
        out
    }

    /// The body of [`KbStore::insert_node`]: the node row, its link
    /// replacement, its meta-member replacement and its attachment-row
    /// replacement (ADR-115 D4) in one write transaction,
    /// retried as a whole on SQLite busy contention. Derived rows are computed
    /// with the same parsers the separate `update_*_for_node` helpers use, so
    /// what is stored does not change — only that it is stored together.
    pub(super) fn write_node_atomically(&self, node: &Node) -> Result<(), KbStoreError> {
        // A writer that never read the continuation (`None`) leaves the stored
        // one -- and the rows derived from it: derive from the stored text,
        // or its edges and members would be dropped by the replacement below.
        let node = &*self.with_stored_continuation(node)?;
        let node_params = self.node_put_params(node)?;
        let now = DataValue::from(self.now_epoch());
        let sha = Self::body_sha(&node.body);
        let (link_rows, mut meta_rows): (Vec<DataValue>, Vec<DataValue>) =
            Self::derived_links_full(node)
                .iter()
                .map(|e| Self::edge_row_values(&node.id, e, now.clone(), &sha))
                .unzip();
        let props = Self::derived_prop_links(node);
        let (prop_rows, prop_meta): (Vec<DataValue>, Vec<DataValue>) = props
            .edges
            .iter()
            .map(|e| Self::edge_row_values(&node.id, e, now.clone(), &sha))
            .unzip();
        meta_rows.extend(prop_meta);
        let drawer_rows: Vec<DataValue> = props
            .drawer_only
            .iter()
            .map(|k| Self::drawer_row(&node.id, k, &sha))
            .collect();
        let member_rows = Self::member_rows(node);
        let mut params = node_params;
        params.insert("link_rows".into(), DataValue::List(link_rows));
        params.insert("meta_rows".into(), DataValue::List(meta_rows));
        params.insert("prop_rows".into(), DataValue::List(prop_rows));
        params.insert("drawer_rows".into(), DataValue::List(drawer_rows));
        params.insert("member_rows".into(), DataValue::List(member_rows));
        for (key, rows) in [
            ("attachment_rows", Self::attachment_rows(node)),
            ("cont_rows", Self::continuation_rows(node)),
            ("anchor_rows", Self::anchor_rows(node)),
        ] {
            params.insert(key.into(), DataValue::List(rows));
        }
        // One script, one transaction (cozo runs the `{…}` blocks of a chained
        // script atomically). Deliberately NOT `DbInstance::multi_transaction`:
        // its commit replies before its background task releases the connection
        // and the store's write lock, so a store dropped right after a write
        // could still be held — a file opened next (backup, restore, migration)
        // then saw "database is locked".
        #[allow(unused_mut)]
        let mut script = format!(
            "{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}\n{{ {} }}",
            Self::NODE_PUT_SCRIPT,
            Self::LINKS_FROM_RM_SCRIPT,
            Self::LINK_BULK_SCRIPT.replace("$rows", "$link_rows"),
            Self::PROP_LINKS_FROM_RM_SCRIPT,
            Self::PROP_LINK_BULK_SCRIPT.replace("$rows", "$prop_rows"),
            Self::DRAWER_LINKS_FROM_RM_SCRIPT,
            Self::DRAWER_LINK_BULK_SCRIPT.replace("$rows", "$drawer_rows"),
            Self::LINK_META_FROM_RM_SCRIPT,
            Self::LINK_META_BULK_SCRIPT.replace("$rows", "$meta_rows"),
            Self::META_MEMBERS_RM_SCRIPT,
            Self::META_MEMBER_BULK_SCRIPT.replace("$rows", "$member_rows"),
            Self::ATTACHMENTS_RM_SCRIPT,
            Self::ATTACHMENTS_BULK_SCRIPT.replace("$rows", "$attachment_rows"),
            Self::CONTINUATION_RM_SCRIPT,
            Self::CONTINUATION_PUT_SCRIPT,
            Self::ANCHORS_RM_SCRIPT,
            Self::ANCHORS_PUT_SCRIPT,
            Self::ANCHORS_DERIVED_PUT_SCRIPT,
        );
        #[cfg(test)]
        if super::test_hooks::fail_after_node_row() {
            // A block that fails at RUN time (not when the script is compiled —
            // that would roll back before anything ran and prove nothing), after
            // the node row was written: the whole script must roll back.
            script.push_str("\n{ ?[x] <- [[1]] :assert none }");
        }
        self.run_mut_params(&script, params).map_err(cozo_err)?;
        Ok(())
    }
}

impl CozoKbStore {
    /// The `[id, text]` row of a node's continuation: none for an empty one
    /// (or one not known here, which writes nothing at all).
    pub(super) fn continuation_rows(node: &Node) -> Vec<DataValue> {
        match node.continuation.as_deref() {
            Some(text) if !text.is_empty() => vec![DataValue::List(vec![
                dv_str(&node.id),
                dv_str(text),
                dv_str(&Self::body_sha(&node.body)),
            ])],
            _ => Vec::new(),
        }
    }

    /// `node`, with its stored continuation when it carries none (`None`:
    /// not known to its writer), so its derived rows are computed from it.
    fn with_stored_continuation<'a>(
        &self,
        node: &'a Node,
    ) -> Result<std::borrow::Cow<'a, Node>, KbStoreError> {
        if node.continuation.is_some() {
            return Ok(std::borrow::Cow::Borrowed(node));
        }
        // What is stored is checked against the body STORED (the row it was
        // written beside), not this write's: a writer that edits the body
        // without reading the continuation (the projector, after a collab
        // edit) does not change the file it came from. This write re-stamps
        // it beside the new body.
        let mut n = node.clone();
        n.continuation = Some(
            self.get_node(&node.id)?
                .and_then(|stored| stored.continuation)
                .unwrap_or_default(),
        );
        Ok(std::borrow::Cow::Owned(n))
    }

    /// The `meta_members` rows `[meta_id, member_id, position, role]` a
    /// node's body and continuation declare.
    fn member_rows(node: &Node) -> Vec<DataValue> {
        Self::derived_members(node)
            .into_iter()
            .enumerate()
            .map(|(position, (member_id, role))| {
                DataValue::List(vec![
                    dv_str(&node.id),
                    dv_str(&member_id),
                    DataValue::from(position as i64),
                    dv_str(&role),
                ])
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Typed relationship extensions (CozoDB-specific)
// ---------------------------------------------------------------------------

impl CozoKbStore {
    /// Query all known relationship type names from the `rel_types` relation.
    /// Returns a set of type names (e.g., "teaches", "implements", "references").
    pub fn known_rel_types(&self) -> Result<std::collections::HashSet<String>, KbStoreError> {
        let result = self
            .run_immut("?[name] := *rel_types{name}")
            .map_err(cozo_err)?;
        Ok(result
            .rows
            .iter()
            .filter_map(|row| row.first()?.get_str().map(|s| s.to_string()))
            .collect())
    }
    /// Add a typed link between nodes with confidence score.
    pub fn add_typed_link(
        &self,
        src: &str,
        dst: &str,
        rel_type: &str,
        weight: f64,
    ) -> Result<(), KbStoreError> {
        // Strip fragment (e.g., "concept:buffer#rope-internals" → "concept:buffer")
        let dst_clean = dst.split('#').next().unwrap_or(dst);
        self.add_typed_link_with_confidence(src, dst_clean, rel_type, weight, 1.0)
    }
    /// Add a typed link with explicit confidence (0.0–1.0).
    /// AI-generated links should use lower confidence values.
    pub fn add_typed_link_with_confidence(
        &self,
        src: &str,
        dst: &str,
        rel_type: &str,
        weight: f64,
        confidence: f64,
    ) -> Result<(), KbStoreError> {
        let now = self.now_epoch();
        // A row written here is a fact of its own, never the duplicate of a
        // drawer link: its `drawer_body_links` row (if any) goes in the same
        // transaction.
        self.run_mut_params(
            r#"{ ?[src, dst, rel_type, display, weight, confidence, created_at] <- [[$src, $dst, $rel_type, "", $weight, $confidence, $now]]
            :put links {src, dst, rel_type => display, weight, confidence, created_at} }
            { ?[src, dst, rel_type] <- [[$src, $dst, $rel_type]]
            :rm drawer_body_links {src, dst, rel_type} }"#,
            btree_params([
                ("src", dv_str(src)),
                ("dst", dv_str(dst)),
                ("rel_type", dv_str(rel_type)),
                ("weight", DataValue::from(weight)),
                ("confidence", DataValue::from(confidence)),
                ("now", DataValue::from(now)),
            ]),
        )
        .map_err(cozo_err)?;
        Ok(())
    }
    /// Replace ALL of a node's outgoing links with the given typed links (ADR-030
    /// projection). It writes no `link_meta`: these edges come with no text to
    /// take a span from. Clear every link from `src`, then insert each
    /// `(dst, rel_type, weight, confidence)`. Used by the daemon projector to wire the
    /// typed graph parsed from a node's source text, superseding the generic links
    /// `insert_node` wires. Idempotent — re-projecting the same node yields the same set.
    pub fn replace_node_links(
        &self,
        src: &str,
        links: &[(String, String, f64, f64)],
    ) -> Result<(), KbStoreError> {
        self.run_mut_params(
            &format!(
                "{{ {} }}\n{{ {} }}\n{{ {} }}",
                Self::LINKS_FROM_RM_SCRIPT,
                Self::LINK_META_BODY_FROM_RM_SCRIPT,
                Self::DRAWER_LINKS_FROM_RM_SCRIPT
            ),
            btree_params([("id", dv_str(src))]),
        )
        .map_err(cozo_err)?;
        for (dst, rel_type, weight, confidence) in links {
            self.add_typed_link_with_confidence(src, dst, rel_type, *weight, *confidence)?;
        }
        Ok(())
    }
    /// Query links filtered by relationship type.
    pub fn links_typed(&self, id: &str, rel_type: &str) -> Result<Vec<Link>, KbStoreError> {
        let result = self
            .run_immut_params(
                // `rel_type` deliberately stays a POST-filter while `src` is
                // pre-bound. `links` is keyed `(src, dst, rel_type)`; binding
                // src and rel_type but not dst joins positions {0, 2}, which
                // `ra.rs:1509 join_is_prefix` rejects, and cozo falls back to
                // `stored_mat_join` — a full scan. Binding the shorter,
                // contiguous prefix and filtering the rest seeks. See
                // `tests/query_plan_tests.rs::links_typed_binds_only_the_contiguous_key_prefix`.
                "?[src, dst, rel_type, display, weight, confidence] := src = $id, *links{src, dst, rel_type, display, weight, confidence}, rel_type = $rel_type",
                btree_params([("id", dv_str(id)), ("rel_type", dv_str(rel_type))]),
            )
            .map_err(cozo_err)?;

        Ok(result
            .rows
            .iter()
            .filter_map(|row| parse_link_row(row))
            .collect())
    }
    /// The relationships [`Self::seed_typed_relationships`] writes, `(src,
    /// dst, rel_type, weight)`. Only code-generated ones remain here: content
    /// relationships (lesson↔concept, concept↔concept, tutorial chains) are
    /// inline typed links in `assets/manual/*.org`. A row of this set is
    /// re-seeded on every open of a primary store, so no body declares it and
    /// the typed-link repair leaves it alone (`typed_repair`).
    pub const SEEDED_RELATIONSHIPS: &'static [(&'static str, &'static str, &'static str, f64)] = &[
        // Index categorizes — kept because index.org links are plain links
        // and these establish the top-level graph structure.
        ("index", "concept:buffer", "categorizes", 1.0),
        ("index", "concept:mode", "categorizes", 1.0),
        ("index", "concept:ai-as-peer", "categorizes", 1.0),
        ("index", "concept:knowledge-base", "categorizes", 1.0),
        ("index", "concept:scheme-api", "categorizes", 1.0),
        ("index", "concept:debugging", "categorizes", 1.0),
    ];

    /// Seed typed relationships between known seed nodes.
    ///
    /// Since v0.13.0, content relationships (lesson→concept, concept→concept)
    /// are expressed as inline typed links in org files and extracted by the
    /// org parser during ingestion. This function now only seeds relationships
    /// that can't be expressed in org files (code-generated nodes like cmd:*).
    ///
    /// Idempotent — uses :put (upsert) so re-running is safe.
    pub fn seed_typed_relationships(&self) -> Result<usize, KbStoreError> {
        let relationships = Self::SEEDED_RELATIONSHIPS;
        // The one single-row writer of `links` (principle #8): the row, and the
        // `drawer_body_links` row it makes wrong, in one transaction.
        for (src, dst, rel_type, weight) in relationships {
            self.add_typed_link_with_confidence(src, dst, rel_type, *weight, 1.0)?;
        }
        Ok(relationships.len())
    }
    /// Load all links from CozoDB.
    pub fn load_all_links(&self) -> Result<Vec<Link>, KbStoreError> {
        let result = self
            .run_immut(
                r#"?[src, dst, rel_type, display, weight, confidence]
                   := *links{src, dst, rel_type, display, weight, confidence}
                   :order src, dst"#,
            )
            .map_err(cozo_err)?;

        let mut links = Vec::with_capacity(result.rows.len());
        for row in &result.rows {
            if let Some(link) = parse_link_row(row) {
                links.push(link);
            }
        }
        Ok(links)
    }
}
