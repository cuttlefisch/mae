//! KbStore trait — database-agnostic KB persistence interface.
//!
//! Implementation: `CozoKbStore` (v0.12.0+, CozoDB with SQLite storage).
//!
//! The in-memory `KnowledgeBase` remains the hot cache; `KbStore` is the
//! durable persistence layer that backs it.

use crate::Node;

/// A link between two KB nodes.
#[derive(Debug, Clone)]
pub struct Link {
    pub src: String,
    pub dst: String,
    pub rel_type: String,
    pub display: Option<String>,
    /// Edge weight (0.0–1.0). Default 1.0 for human-authored links.
    pub weight: f64,
    /// Confidence score (0.0–1.0). AI-generated links carry lower confidence.
    pub confidence: f64,
}

/// How many hubs a health report lists.
pub const HUB_COUNT: usize = 10;

/// The [`HUB_COUNT`] nodes of highest in-degree, ties broken by id, so the
/// same graph always gives the same list (an in-degree map's iteration
/// order is arbitrary, and a count-only sort kept it). The one ranking every
/// health report uses: the store's, the federated merge's and the daemon's.
pub fn top_hubs<K: Ord>(mut hubs: Vec<(K, usize)>) -> Vec<(K, usize)> {
    hubs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hubs.truncate(HUB_COUNT);
    hubs
}

/// What `link_meta` holds about one stored edge (ADR-121 D5.4).
#[derive(Debug, Clone, PartialEq)]
pub struct LinkMeta {
    pub dst: String,
    pub rel_type: String,
    /// `body` (the edge is a `links` row) or `property` (a `prop_links`
    /// row, ADR-121 T1).
    pub origin: String,
    /// Byte range of the link in the stored body it was derived from.
    pub span: Option<(usize, usize)>,
    /// ADR-030's unrecognised query keys, in source order.
    pub attrs: Vec<(String, String)>,
}

/// Which property-origin edges a reading of the graph includes (ADR-121
/// D1, the `kb_show_property_edges` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PropertyEdgeReading {
    /// Body edges (`links`) plus the property edges whose relation a pinned
    /// KB type declares. No type can be pinned before ADR-121 T2, so today
    /// this is `links` alone: every type-unaware surface is unchanged.
    #[default]
    Declared,
    /// Body edges and every property edge, each fact once.
    All,
}

impl PropertyEdgeReading {
    /// The option's spelling of this reading.
    pub fn as_option(self) -> &'static str {
        match self {
            PropertyEdgeReading::Declared => "declared",
            PropertyEdgeReading::All => "all",
        }
    }

    /// The reading an option value names, in any case; `None` for anything
    /// else, so a mistyped value is refused rather than read as the default.
    pub fn parse(value: &str) -> Option<Self> {
        [PropertyEdgeReading::Declared, PropertyEdgeReading::All]
            .into_iter()
            .find(|r| value.trim().eq_ignore_ascii_case(r.as_option()))
    }
}

/// ADR-121 D5.5's relation match key: ASCII lower case, `-` read as `_`.
pub fn rel_match_key(rel: &str) -> String {
    rel.to_ascii_lowercase().replace('-', "_")
}

/// `links` and `prop_links` read as one set of facts (ADR-121 D1, the T1
/// amendment). A body row in `drawer_dups` is the same written link as a
/// property row and is not counted; a property fact a body row already
/// states (same `src`, `dst` and relation match key) is not counted again.
/// Body rows keep their order, then property rows.
pub fn union_edges(
    body: Vec<Link>,
    props: Vec<Link>,
    drawer_dups: &std::collections::HashSet<(String, String, String)>,
) -> Vec<Link> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(body.len() + props.len());
    for l in body {
        if drawer_dups.contains(&(l.src.clone(), l.dst.clone(), l.rel_type.clone())) {
            continue;
        }
        if seen.insert((l.src.clone(), l.dst.clone(), rel_match_key(&l.rel_type))) {
            out.push(l);
        }
    }
    for l in props {
        if seen.insert((l.src.clone(), l.dst.clone(), rel_match_key(&l.rel_type))) {
            out.push(l);
        }
    }
    out
}

/// `node`'s outgoing edges under `reading` (ADR-121 D1), from the one
/// derivation a store writes its rows with, for a reader that has no store
/// (the in-memory KB). The same set a store holding `node`'s current rows
/// returns from `edges_from`. Sorted by `(dst, rel_type)`, the order a store
/// returns rows in, so the union keeps the same spelling of a relation
/// written two ways.
pub fn node_edges(node: &crate::Node, reading: PropertyEdgeReading) -> Vec<Link> {
    let link = |e: crate::org_ingest::EdgeRowFull| Link {
        src: node.id.clone(),
        dst: e.dst,
        rel_type: e.rel_type,
        display: (!e.display.is_empty()).then_some(e.display),
        weight: e.weight,
        confidence: e.confidence,
    };
    let sorted = |rows: Vec<crate::org_ingest::EdgeRowFull>| {
        let mut v: Vec<Link> = rows.into_iter().map(link).collect();
        v.sort_by(|a, b| (&a.dst, &a.rel_type).cmp(&(&b.dst, &b.rel_type)));
        v
    };
    let body = sorted(crate::CozoKbStore::derived_links_full(node));
    match reading {
        PropertyEdgeReading::Declared => body,
        PropertyEdgeReading::All => {
            let p = crate::CozoKbStore::derived_prop_links(node);
            let dups = p
                .drawer_only
                .into_iter()
                .map(|(dst, rel)| (node.id.clone(), dst, rel))
                .collect();
            union_edges(body, sorted(p.edges), &dups)
        }
    }
}

/// A search hit from FTS.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub id: String,
    pub score: f64,
}

/// A pending CRDT update queued for sync.
#[derive(Debug, Clone)]
pub struct PendingUpdate {
    pub rowid: i64,
    pub kb_id: String,
    pub node_id: String,
    pub update_bytes: Vec<u8>,
}

/// Subgraph result from neighborhood queries.
#[derive(Debug, Clone)]
pub struct SubGraph {
    pub nodes: Vec<(String, String)>,         // (id, title)
    pub edges: Vec<(String, String, String)>, // (src, dst, rel_type)
}

/// A member of a meta-node (ordered reference to another node).
#[derive(Debug, Clone)]
pub struct MetaMember {
    pub member_id: String,
    pub position: i32,
    /// Role: "content" (include body), "reference" (link only), "transclusion" (inline).
    pub role: String,
}

/// A paragraph-level block within a node.
#[derive(Debug, Clone)]
pub struct Block {
    pub block_idx: usize,
    pub content: String,
    /// Block type: "paragraph", "heading", "code", "list".
    pub block_type: String,
}

/// Filter for agenda queries.
#[derive(Debug, Clone)]
pub enum AgendaFilter {
    /// Nodes with a specific todo state (or any todo state if None).
    Todo(Option<String>),
    /// Nodes with priority >= the given char.
    Priority(char),
    /// Nodes with a specific tag.
    Tag(String),
    /// Nodes not updated in N days.
    Stale(u32),
    /// Nodes with no incoming or outgoing links.
    Orphan,
    /// Nodes with no outgoing links.
    DeadEnd,
    /// Nodes with no `:role:` property set (missing molecular-note classification).
    MissingRole,
    /// Nodes with fewer than N outgoing typed links.
    WeaklyLinked(u32),
    /// Raw Datalog query (CozoDB only).
    Custom(String),
}

/// A version snapshot of a node.
///
/// Each version carries a SHA-256 content checksum for tamper evidence.
/// On restore, the checksum is recomputed and verified before applying.
/// This supports SOC II audit trail requirements.
#[derive(Debug, Clone)]
pub struct NodeVersion {
    pub version: i64,
    pub title: String,
    pub body: String,
    pub tags_json: String,
    pub todo_state: String,
    pub priority: String,
    pub change_summary: String,
    pub author: String,
    pub created_at: i64,
    /// The node's properties when the version was kept, as a JSON object with
    /// its keys sorted ([`NodeVersion::canonical_properties`]).
    pub properties_json: String,
    /// Tamper evidence, checked on restore. A `v2:` hash
    /// ([`NodeVersion::compute_hash_v2`]) covers the properties as well; an
    /// unprefixed one, from before properties were versioned, covers only
    /// `title|body|tags_json|todo_state|priority`, so its properties are never
    /// restored.
    pub content_hash: String,
}

impl NodeVersion {
    /// The prefix of a hash that covers the properties.
    pub const HASH_V2: &'static str = "v2:";

    /// A node's properties as a JSON object with sorted keys: the form a
    /// version stores and a `v2:` hash covers, whatever the map's order.
    pub fn canonical_properties(props: &std::collections::HashMap<String, String>) -> String {
        let sorted: std::collections::BTreeMap<&String, &String> = props.iter().collect();
        serde_json::to_string(&sorted).unwrap_or_else(|_| "{}".to_string())
    }

    /// The `v2:` content hash: SHA-256 over the JSON array of every versioned
    /// field, properties included (canonical, sorted keys). A JSON array
    /// separates the fields unambiguously, which a `|` join does not.
    pub fn compute_hash_v2(
        title: &str,
        body: &str,
        tags_json: &str,
        todo_state: &str,
        priority: &str,
        properties_json: &str,
    ) -> String {
        use sha2::{Digest, Sha256};
        let canonical = serde_json::to_string(&(
            title,
            body,
            tags_json,
            todo_state,
            priority,
            properties_json,
        ))
        .unwrap_or_default();
        format!(
            "{}{}",
            Self::HASH_V2,
            hex::encode(Sha256::digest(canonical.as_bytes()))
        )
    }

    /// Compute a SHA-256 content hash for this version's fields (the hash of a
    /// version kept before properties were versioned; see [`Self::compute_hash_v2`]).
    ///
    /// The canonical form is `title|body|tags_json|todo_state|priority`
    /// hashed with SHA-256 and returned as a 64-char hex digest.
    /// This provides SOC II–compliant tamper evidence for audit trails.
    pub fn compute_hash(
        title: &str,
        body: &str,
        tags_json: &str,
        todo_state: &str,
        priority: &str,
    ) -> String {
        use sha2::{Digest, Sha256};
        let canonical = format!("{title}|{body}|{tags_json}|{todo_state}|{priority}");
        let hash = Sha256::digest(canonical.as_bytes());
        hex::encode(hash)
    }

    /// Verify this version's content_hash matches its fields.
    pub fn verify_integrity(&self) -> bool {
        if self.content_hash.starts_with(Self::HASH_V2) {
            return self.content_hash
                == Self::compute_hash_v2(
                    &self.title,
                    &self.body,
                    &self.tags_json,
                    &self.todo_state,
                    &self.priority,
                    &self.properties_json,
                );
        }
        let expected = Self::compute_hash(
            &self.title,
            &self.body,
            &self.tags_json,
            &self.todo_state,
            &self.priority,
        );
        self.content_hash == expected
    }
}

/// Error when a version's content hash doesn't match (tamper detected).
#[derive(Debug)]
pub struct IntegrityError {
    pub node_id: String,
    pub version: i64,
    pub expected_hash: String,
    pub actual_hash: String,
}

impl std::fmt::Display for IntegrityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "integrity check failed for {}@v{}: expected {}, got {}",
            self.node_id, self.version, self.expected_hash, self.actual_hash
        )
    }
}

/// A vector search result with distance score.
#[derive(Debug, Clone)]
pub struct VectorHit {
    pub id: String,
    /// Distance from query vector (lower = more similar for cosine).
    pub distance: f64,
}

/// Classification of why a link is broken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokenLinkReason {
    /// Target was not found in the corpus that was searched.
    ///
    /// Same caveat as `crate::BrokenLinkKind::TargetNotFound`: absence from the
    /// searched set is not evidence of deletion.
    TargetNotFound,
    /// Target ID is malformed.
    MalformedId,
}

/// A broken link with source context.
#[derive(Debug, Clone)]
pub struct BrokenLinkInfo {
    pub source: String,
    pub target: String,
    pub rel_type: String,
    pub reason: BrokenLinkReason,
}

/// Structured KB health report (CozoDB-sourced).
#[derive(Debug, Clone)]
pub struct HealthReport {
    pub total_nodes: usize,
    pub total_links: usize,
    pub namespace_counts: std::collections::HashMap<String, usize>,
    pub by_kind: std::collections::HashMap<String, usize>,
    pub by_rel_type: std::collections::HashMap<String, usize>,
    pub orphan_ids: Vec<String>,
    pub broken_links: Vec<BrokenLinkInfo>,
    pub hub_nodes: Vec<(String, usize)>,
    /// Per-instance breakdown, keyed by instance name — populated only by
    /// `FederatedQuery::health_report` (ADR-065 item 1) so a federated read
    /// aggregating counts across primary + registered instances doesn't hide
    /// *which* instance is unhealthy or unreachable behind a merged-only
    /// summary. Empty for a single-instance (non-federated) health report.
    pub by_instance: std::collections::HashMap<String, InstanceHealth>,
}

/// One instance's contribution to a federated `HealthReport::by_instance`
/// breakdown. `reachable: false` means this instance's own `health_report()`
/// call returned `None` (query failure, corrupt/unreadable store) — it
/// contributed nothing to the merged counts above, and callers must surface
/// that distinctly from "this instance is empty and healthy".
#[derive(Debug, Clone)]
pub struct InstanceHealth {
    pub reachable: bool,
    pub total_nodes: usize,
    pub orphan_count: usize,
    pub broken_link_count: usize,
}

/// A tracked source file whose on-disk mtime no longer matches what was
/// recorded at last import — a pre-promotion drift signal ("org file
/// changed since last reimport") for still file-tethered (`UserOrg`/
/// `Federation`-sourced) nodes. `Promoted` nodes are excluded automatically:
/// they have `source_file == None` and no `source_files` row of their own.
#[derive(Debug, Clone, PartialEq)]
pub struct ReimportStaleFile {
    pub file_path: std::path::PathBuf,
    pub node_ids: Vec<String>,
    pub stored_mtime: i64,
    pub current_mtime: i64,
    /// Re-hashed only when mtime differs, to avoid false positives from a
    /// touch-without-edit (`false` there means "stale mtime, same content").
    pub content_changed: bool,
}

/// Error type for KbStore operations.
#[derive(Debug)]
pub enum KbStoreError {
    /// Operation not supported by this backend (e.g., graph algorithms on SQLite).
    NotSupported(String),
    /// Underlying storage error — durable, and retrying will not help.
    Storage(String),
    /// Node not found.
    NotFound(String),
    /// A **transient** failure: lock contention, a busy store, or (for a
    /// networked backing) a partition. Retrying may succeed.
    ///
    /// @ai-caution: [error-classification] This distinction is not cosmetic.
    /// Without it a network partition is indistinguishable from disk corruption,
    /// so nothing above the store can retry intelligently — and the caller's
    /// only options are to treat every failure as fatal or to retry every
    /// failure, including the ones that will never succeed.
    ///
    /// The classifier lives in `cozo_store::db::is_busy`, which is deliberately
    /// conservative: a genuinely fatal write (disk full, corruption) must NOT
    /// land here, because it would then be retried until a deadline instead of
    /// failing fast.
    Transient(String),
}

impl KbStoreError {
    /// Whether retrying this operation could plausibly succeed.
    ///
    /// The point of the [`KbStoreError::Transient`] variant: a caller can back
    /// off and retry, or degrade, instead of guessing from an error string.
    pub fn is_transient(&self) -> bool {
        matches!(self, KbStoreError::Transient(_))
    }
}

impl std::fmt::Display for KbStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotSupported(msg) => write!(f, "not supported: {msg}"),
            Self::Storage(msg) => write!(f, "storage error: {msg}"),
            Self::NotFound(id) => write!(f, "node not found: {id}"),
            Self::Transient(msg) => write!(f, "transient storage error (retry may help): {msg}"),
        }
    }
}

impl std::error::Error for KbStoreError {}

/// Database-agnostic KB persistence interface.
///
/// Implementation: `CozoKbStore` (CozoDB with SQLite storage engine).
///
/// The trait is designed to be object-safe (`dyn KbStore`) so backends can
/// be swapped at runtime based on configuration.
pub trait KbStore: Send + Sync {
    // --- Node CRUD ---

    fn insert_node(&self, node: &Node) -> Result<(), KbStoreError>;
    fn update_node(&self, node: &Node) -> Result<(), KbStoreError>;
    fn delete_node(&self, id: &str) -> Result<(), KbStoreError>;
    fn get_node(&self, id: &str) -> Result<Option<Node>, KbStoreError>;

    /// [`Self::get_node`] without the `crdt_doc` blob.
    ///
    /// The returned [`Node`] always has `crdt_doc: None`, so this is **only**
    /// for callers that read metadata/title/body — never for the CRDT paths
    /// (`Node::to_crdt_doc`, `upsert_with_crdt`, the "has this node been
    /// CRDT-edited?" check in `kb_ops::nodes`), which need the real bytes.
    ///
    /// Provided rather than required: the default is `get_node`, which is
    /// always *correct*, just not always cheap. A backend that can skip
    /// decoding the blob overrides it. (Deliberately not another
    /// `NotSupported` default — see ADR-108's exit-ramp notes on this trait's
    /// 29 Cozo-only methods.)
    fn get_node_light(&self, id: &str) -> Result<Option<Node>, KbStoreError> {
        self.get_node(id)
    }

    /// Where `id` is held: a node, an anchor inside one node, claimed by
    /// several, or nowhere. No default: a store without an anchor index says
    /// so in its impl (`AnchorLookup::of_node`), rather than inheriting a
    /// silent "nowhere".
    fn node_of_anchor(&self, id: &str) -> Result<crate::AnchorLookup, KbStoreError>;

    fn list_ids(&self, prefix: Option<&str>) -> Result<Vec<String>, KbStoreError>;

    // --- Search ---

    fn fts_search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, KbStoreError>;

    // --- Links ---

    fn add_link(&self, src: &str, dst: &str, display: Option<&str>) -> Result<(), KbStoreError>;
    fn remove_link(&self, src: &str, dst: &str) -> Result<(), KbStoreError>;
    fn links_from(&self, id: &str) -> Result<Vec<Link>, KbStoreError>;
    fn links_to(&self, id: &str) -> Result<Vec<Link>, KbStoreError>;

    // --- Offline queue ---

    fn push_pending_update(
        &self,
        kb_id: &str,
        node_id: &str,
        update: &[u8],
    ) -> Result<(), KbStoreError>;
    fn drain_pending_updates(&self) -> Result<Vec<PendingUpdate>, KbStoreError>;
    fn ack_pending_update(&self, id: i64) -> Result<(), KbStoreError>;

    /// Count of durably-queued (un-acked) pending CRDT updates. ADR-020 observability:
    /// lets the editor answer "do I have unsynced/offline edits?" — the in-memory
    /// queue is empty when store-backed (B-16 single-source emit), so the durable
    /// queue is the source of truth. Default impl reuses the non-destructive drain;
    /// override with a `count(...)` query if it becomes hot.
    fn count_pending_updates(&self) -> Result<usize, KbStoreError> {
        Ok(self.drain_pending_updates()?.len())
    }

    // --- Bulk operations ---

    fn load_all(&self) -> Result<Vec<Node>, KbStoreError>;
    /// Replace the ENTIRE store with `nodes`: every existing node and every
    /// existing link is removed first, then these are inserted.
    ///
    /// @ai-caution: [data-loss] This is a whole-store replace, not a bulk
    /// upsert. Passing a subset DELETES everything else. It was called
    /// `save_all` and had no doc comment, which is exactly how
    /// `kb_widen_meta` came to call it with a single node and destroy the
    /// rest of the corpus. Use `update_node`/`insert_node` to persist one
    /// node; this is for building a fresh store (see `migrate.rs`).
    fn replace_all_nodes(&self, nodes: &[&Node]) -> Result<(), KbStoreError>;

    // --- Graph queries (optional, default NotSupported) ---

    /// Add a typed relationship between two nodes.
    fn add_typed_link(
        &self,
        _src: &str,
        _dst: &str,
        _rel_type: &str,
        _weight: f64,
    ) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "typed links require CozoDB backend".into(),
        ))
    }

    /// Query links by relationship type.
    fn links_typed(&self, _id: &str, _rel_type: &str) -> Result<Vec<Link>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "typed link queries require CozoDB backend".into(),
        ))
    }

    /// Return all known relationship type names.
    fn known_rel_types(&self) -> Result<std::collections::HashSet<String>, KbStoreError> {
        Ok(std::collections::HashSet::new())
    }

    /// Find shortest path between two nodes (BFS).
    fn shortest_path(&self, _from: &str, _to: &str) -> Result<Vec<String>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "shortest path requires CozoDB backend".into(),
        ))
    }

    /// BFS neighborhood subgraph around a node up to `depth` hops.
    fn neighborhood(&self, _id: &str, _depth: u32) -> Result<SubGraph, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "neighborhood queries require CozoDB backend".into(),
        ))
    }

    /// Graph-relatedness: `(id, score)` for nodes structurally related to
    /// `id` (co-citation / bibliographic coupling / shared tags), distinct
    /// from lexical search. Default `NotSupported`; only `CozoKbStore`
    /// overrides it (delegating to its inherent `related`). Added so the
    /// `(kb-related)` Scheme primitive can share `graph_query::related_enriched`
    /// with the `kb_related` MCP tool via a single `KbStore`-backed trait
    /// object, instead of reimplementing the ranking query.
    fn related(&self, _id: &str, _limit: usize) -> Result<Vec<(String, f64)>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "graph relatedness requires CozoDB backend".into(),
        ))
    }

    /// Execute a raw backend query (Datalog for CozoDB, SQL for SQLite).
    fn raw_query(&self, _script: &str) -> Result<(Vec<String>, Vec<Vec<String>>), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "raw queries require CozoDB backend".into(),
        ))
    }

    /// Detect tracked source files whose on-disk mtime has drifted from
    /// what was recorded at last import (`kb-reimport`/`kb-register`) — a
    /// pre-promotion "org file changed since last reimport" drift signal.
    /// Default `NotSupported`; only `CozoKbStore` overrides it (delegating
    /// to its inherent `detect_reimport_stale_files`).
    fn detect_reimport_stale_files(&self) -> Result<Vec<ReimportStaleFile>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "reimport-staleness detection requires CozoDB backend".into(),
        ))
    }

    // --- Meta-nodes (Phase D) ---

    /// Get ordered members of a meta-node.
    fn meta_members(&self, _meta_id: &str) -> Result<Vec<MetaMember>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "meta-nodes require CozoDB backend".into(),
        ))
    }

    /// Add a member to a meta-node at the given position.
    fn add_meta_member(
        &self,
        _meta_id: &str,
        _member_id: &str,
        _position: i32,
        _role: &str,
    ) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "meta-nodes require CozoDB backend".into(),
        ))
    }

    /// Remove a member from a meta-node.
    fn remove_meta_member(&self, _meta_id: &str, _member_id: &str) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "meta-nodes require CozoDB backend".into(),
        ))
    }

    /// Recompose a meta-node's body from its members.
    fn compose_meta_body(&self, _meta_id: &str) -> Result<String, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "meta-nodes require CozoDB backend".into(),
        ))
    }

    // --- Block addressing (Phase D) ---

    /// Get all blocks for a node (paragraph-level sub-nodes).
    fn get_blocks(&self, _parent_id: &str) -> Result<Vec<Block>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "blocks require CozoDB backend".into(),
        ))
    }

    /// Set blocks for a node (replaces existing).
    fn set_blocks(&self, _parent_id: &str, _blocks: &[Block]) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "blocks require CozoDB backend".into(),
        ))
    }

    /// Get a single block by parent ID and index.
    fn get_block(&self, _parent_id: &str, _idx: usize) -> Result<Option<Block>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "blocks require CozoDB backend".into(),
        ))
    }

    // --- Agenda queries (Phase E) ---

    /// Run an agenda query with the given filter.
    fn agenda_query(&self, _filter: &AgendaFilter) -> Result<Vec<Node>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "agenda queries require CozoDB backend".into(),
        ))
    }

    // --- Node versioning (Phase H) ---

    /// Get version history for a node.
    fn node_history(&self, _id: &str, _limit: usize) -> Result<Vec<NodeVersion>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "versioning requires CozoDB backend".into(),
        ))
    }

    /// Get a node at a specific version.
    fn node_at_version(&self, _id: &str, _version: i64) -> Result<Option<Node>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "versioning requires CozoDB backend".into(),
        ))
    }

    /// Restore a node to a previous version.
    fn restore_version(&self, _id: &str, _version: i64) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "versioning requires CozoDB backend".into(),
        ))
    }

    // --- Embeddings / Vector search (Phase G) ---

    /// Store a searchable embedding for a node under a model pin.
    ///
    /// `content_hash` is the `body_hash` of the body the vector was computed from,
    /// so a reader can tell a fresh hit from one whose node has been edited since.
    fn store_embedding(
        &self,
        _id: &str,
        _model: &str,
        _content_hash: &str,
        _vec: &[f32],
    ) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "embeddings require CozoDB backend".into(),
        ))
    }

    /// Brute-force cosine k-NN over the embeddings stored under `model`.
    ///
    /// Deliberately not an ANN index. A KB mutates on every edit, HNSW deletion is
    /// awkward, and its graph overhead (`M * 8-10` bytes/element) is around 3x a
    /// quantized vector -- while one scan of a fixed-width column measures 26ms at
    /// 8,000 nodes x 768 dims. The `model` argument is load-bearing rather than
    /// cosmetic: vectors from different models are not comparable, so a search
    /// that did not filter by pin would silently mix incomparable spaces.
    fn vector_search(
        &self,
        _model: &str,
        _vec: &[f32],
        _k: usize,
    ) -> Result<Vec<VectorHit>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "vector search requires CozoDB backend".into(),
        ))
    }

    /// GraphRAG query: vector-nearest neighbors expanded by 1 hop of graph links.
    /// Returns node IDs with scores (vector hits get their distance score,
    /// graph-expanded nodes get score 0.0).
    fn graphrag_search(
        &self,
        _model: &str,
        _vec: &[f32],
        _k: usize,
    ) -> Result<Vec<VectorHit>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "GraphRAG requires CozoDB backend".into(),
        ))
    }

    /// ADR-061 Phase B/C/E: look up a previously-computed embedding by its
    /// content-addressed cache key `(content_hash, model, chunk_version)`. On
    /// the trait (not just as a `CozoKbStore` inherent method) so
    /// `mae_kb::enrichment`'s sweep functions can operate against an
    /// `Arc<dyn KbStore>` handle (the editor's `KbState::store` field, which
    /// only ever concretely holds a `CozoKbStore` today, but is stored as a
    /// trait object) without needing a downcast.
    fn get_cached_embedding(
        &self,
        _content_hash: &str,
        _model: &str,
        _chunk_version: i64,
    ) -> Result<Option<Vec<f32>>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "embedding cache requires CozoDB backend".into(),
        ))
    }

    /// ADR-061 Phase B/C/E: record a freshly-computed embedding under its
    /// content-addressed cache key. See `get_cached_embedding`'s doc for why
    /// this is a trait method, not only a `CozoKbStore` inherent one.
    fn put_cached_embedding(
        &self,
        _content_hash: &str,
        _model: &str,
        _chunk_version: i64,
        _vec: &[f32],
    ) -> Result<(), KbStoreError> {
        Err(KbStoreError::NotSupported(
            "embedding cache requires CozoDB backend".into(),
        ))
    }

    // --- Health ---

    /// Compute a structured health report from the backing store.
    fn health_report(&self) -> Result<HealthReport, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "health report requires CozoDB backend".into(),
        ))
    }

    /// The health report under `reading` (ADR-121 D1). The default reads
    /// `Declared` through [`Self::health_report`] and answers `All` with
    /// `NotSupported`, as `KbQueryLayer`'s readers do.
    fn health_report_for(
        &self,
        reading: PropertyEdgeReading,
    ) -> Result<HealthReport, KbStoreError> {
        match reading {
            PropertyEdgeReading::Declared => self.health_report(),
            PropertyEdgeReading::All => Err(crate::property_edges_unsupported("this store")),
        }
    }

    /// Return (id, title) pairs for all nodes, optionally filtered by prefix.
    fn id_title_pairs(&self, _prefix: Option<&str>) -> Result<Vec<(String, String)>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "id_title_pairs requires CozoDB backend".into(),
        ))
    }

    // --- ADR-127 M1: the reads behind impact, the claim hash and the
    // suggestion list, so the editor's `dyn KbStore` and the daemon's store
    // answer them through one function each. A backend without them says so
    // (`NotSupported`); none answers "nothing" for "cannot tell". ---

    /// Every typed edge with its origin (ADR-121 D8): what
    /// [`crate::traverse::EdgeIndex`] indexes for a walk of many hops.
    fn typed_edges_all(&self) -> Result<Vec<crate::traverse::TypedEdge>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "typed edges require the CozoDB backend".into(),
        ))
    }

    /// The typed edges out of `id`.
    fn typed_edges_from(&self, _id: &str) -> Result<Vec<crate::traverse::TypedEdge>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "typed edges require the CozoDB backend".into(),
        ))
    }

    /// The typed edges into `id`.
    fn typed_edges_to(&self, _id: &str) -> Result<Vec<crate::traverse::TypedEdge>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "typed edges require the CozoDB backend".into(),
        ))
    }

    /// The ids of the nodes whose kind matches `kind` caselessly (ADR-114 D3),
    /// sorted: how a KB's type notes are found.
    fn ids_of_kind(&self, _kind: &str) -> Result<Vec<String>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "a kind index requires the CozoDB backend".into(),
        ))
    }

    /// The suggestion queue (`hygiene_suggestions`), by `status` (default
    /// `pending`) and optionally `category`.
    fn list_suggestions(
        &self,
        _category: Option<&str>,
        _status: Option<&str>,
    ) -> Result<Vec<crate::hygiene::HygieneSuggestion>, KbStoreError> {
        Err(KbStoreError::NotSupported(
            "the suggestion queue requires the CozoDB backend".into(),
        ))
    }

    // --- Lifecycle ---

    fn backend_name(&self) -> &str;
    // `db_path()` was removed here (C2): it forced every implementation to claim
    // a LOCAL FILESYSTEM PATH, which a networked or in-memory backing has no
    // honest answer for -- and it had **zero callers** across the whole
    // workspace, so the constraint bought nothing. `CozoKbStore` keeps its own
    // inherent `db_path()` for the callers that genuinely want the sqlite file.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_version_verify_integrity_passes_for_an_untampered_snapshot() {
        let content_hash = NodeVersion::compute_hash("Title", "Body text", "[]", "TODO", "A");
        let version = NodeVersion {
            version: 1,
            title: "Title".to_string(),
            body: "Body text".to_string(),
            tags_json: "[]".to_string(),
            todo_state: "TODO".to_string(),
            priority: "A".to_string(),
            change_summary: "initial".to_string(),
            author: "local".to_string(),
            created_at: 0,
            properties_json: "{}".to_string(),
            content_hash,
        };
        assert!(version.verify_integrity());
    }

    #[test]
    fn node_version_verify_integrity_detects_tampering() {
        // Adversarial per CLAUDE.md principle #14: this is the exact primitive
        // `daemon::maintenance::run_maintenance_scan` (ADR-065 item 2) relies on
        // to catch a corrupted/tampered version row — verify it actually
        // detects a mismatch, not just that it passes on the happy path.
        let content_hash = NodeVersion::compute_hash("Title", "Body text", "[]", "TODO", "A");
        let mut version = NodeVersion {
            version: 1,
            title: "Title".to_string(),
            body: "Body text".to_string(),
            tags_json: "[]".to_string(),
            todo_state: "TODO".to_string(),
            priority: "A".to_string(),
            change_summary: "initial".to_string(),
            author: "local".to_string(),
            created_at: 0,
            properties_json: "{}".to_string(),
            content_hash,
        };
        assert!(version.verify_integrity());

        // Simulate tampering: the body changed but content_hash was not
        // recomputed (e.g. a direct row edit or storage-layer bit rot).
        version.body = "Tampered body".to_string();
        assert!(
            !version.verify_integrity(),
            "a body mutated independently of its content_hash must fail integrity verification"
        );
    }
}
