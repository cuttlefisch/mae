//! `kb/query.floor_model` (ADR-121 T11b, ADR-122 D12): a map KB's
//! `floor_model/1`, served under the KB's ordinary access check.
//!
//! The model itself is `mae_kb::types::floor_model` (pure, T11a); this file
//! gathers what it reads, as the caller may read it:
//! - **The map KB**, gated like every `kb/query` method. Its map type is its
//!   `kb-type` note with `:MAP: in` (a call names one with `type` when there
//!   are several). An E2E KB is refused: the daemon cannot read its content.
//! - **The tied KBs**: among the KBs the caller may read, those whose type
//!   note (`type:*`, as `define-kb-type` names them) is `:MAP: tied` and ties
//!   to that type and version.
//! - **The resolver**, over every KB the caller may read, named by the
//!   daemon's KB id, each with its declared identity (`kb:<uuid>`, D10).
//!
//! What the caller may read, here, is what `kb/query` lets it read whole: a
//! KB it is gated into, not E2E, and of which it is not a mere reader of a
//! review-enabled KB. A reader of a review-enabled KB is refused the map
//! itself before it gets here (`reader_dispatch`: derived methods wait on a
//! published derivation, the owner's 2026-11-28 rule), and such a KB is
//! absent as a tied or resolved KB, exactly as an unreadable one: the rule
//! cannot be bypassed through a tie.
//!
//! The model is never partial: above `max_model_nodes` nodes (the map's and
//! its tied KBs' together) the call is refused, saying so. A view drawn from
//! part of a map would be drawn wrong. Port rows (ADR-121 Amendment 1, E3)
//! sit inside notes already counted, but grow the answer: above
//! `max_model_ports` rows the call is refused too, never truncated.

use crate::collab_handler::published_view::Caller;
use std::collections::BTreeSet;

use mae_kb::resolve::{NodeExists, NodeSet, Resolver, ResolverKb};
use mae_kb::types::{floor_model as derive, Audience, KbNodes};
use mae_kb::{KbStoreError, Node, NodeKind, NodeSource};
use mae_kbtypes::{KbType, MapRole};
use mae_mcp::protocol::McpError;
use mae_sync::kb::{Encryption, KbNodeDoc, Transport};
use serde_json::{json, Value};

use crate::collab_handler;
use crate::doc_store::DocStore;
use crate::kb_query::{load_gated, KbQueryLimits};

/// The default `max_model_nodes`, from a measurement (2026-11-30, release
/// build, `measure_floor_model_at_size` over mae-kb's generated estate):
///
/// | nodes read | model nodes | time     | response | peak memory added |
/// |------------|-------------|----------|----------|-------------------|
/// | 2,040      | 1,955       | 128 ms   | 0.6 MB   | +19 MB            |
/// | 5,389      | 5,115       | 579 ms   | 1.5 MB   | +44 MB            |
/// | 21,178     | 19,968      | 2,217 ms | 5.9 MB   | +167 MB           |
///
/// The cap counts every node read (the map's and its tied KBs', type notes
/// and declarations included), so ADR-122's 20,000-node estate reads about
/// 21,200. The binding budget is the response: about 280 bytes a node meets
/// `kb/query.get`'s 10 MiB body cap near 36,000 nodes. 25,000 serves the
/// 20,000-node estate with room (about 7 MB, 2.7 s and 200 MB, by the same
/// slopes), well inside ADR-109's per-host ceiling.
pub const DEFAULT_MAX_MODEL_NODES: usize = 25_000;

/// The default `max_model_ports`, from a measurement (2026-12-04, release
/// build, `measure_floor_model_ports_at_size`: switches of 48 rows, each row
/// a confirmed link with a mode, a VLAN and a patch position):
///
/// | port rows | links  | time     | response | peak memory added |
/// |-----------|--------|----------|----------|-------------------|
/// | 960       | 480    | 55 ms    | 0.17 MB  | +8 MB             |
/// | 9,600     | 4,800  | 386 ms   | 1.7 MB   | +40 MB            |
/// | 48,000    | 24,000 | 1,907 ms | 8.6 MB   | +154 MB           |
/// | 96,000    | 48,000 | 3,837 ms | 17.5 MB  | +280 MB           |
///
/// About 180 bytes and 40 µs a row, linear. The rows add to the nodes'
/// answer, so the budget is shared: 20,000 rows (about 3.6 MB and 0.8 s)
/// beside ADR-122's 20,000-node estate (5.9 MB) stays under `kb/query.get`'s
/// 10 MiB body cap, the same bound `DEFAULT_MAX_MODEL_NODES` was set against.
pub const DEFAULT_MAX_MODEL_PORTS: usize = 20_000;

/// A KB's node ids and the anchors its nodes hold (`node_anchors`, the same
/// claims `kb/query.get` resolves through), for the resolver; `Err` when its
/// claims could not be read, so the resolver treats it as unavailable
/// (`unresolvable`, hiding what might be there) rather than anchor-less.
struct Ids(BTreeSet<String>, Result<NodeSet, String>);

impl NodeExists for Ids {
    fn locate(&self, id: &str) -> Result<mae_kb::AnchorLookup, KbStoreError> {
        match &self.1 {
            Ok(set) => set.locate(id),
            Err(e) => Err(KbStoreError::Storage(e.clone())),
        }
    }
}

impl Ids {
    /// `kb_id`'s ids and fresh anchor claims. The documents read to get the
    /// claims count against `budget`, as every node read does.
    async fn of(
        doc_store: &DocStore,
        kb_id: &str,
        coll: &mae_sync::kb::KbCollectionDoc,
        budget: &mut Budget,
    ) -> Result<Ids, McpError> {
        let ids: BTreeSet<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
        let set = match crate::node_anchors::claims(doc_store, kb_id, coll).await {
            Ok((claims, read)) => {
                budget.take(read)?;
                Ok(NodeSet::new(ids.iter().cloned(), claims))
            }
            Err(e) => Err(e),
        };
        Ok(Ids(ids, set))
    }
}

/// A KB the caller may read whole, by its node ids.
struct Readable {
    kb_id: String,
    ids: Ids,
}

/// A KB's nodes, loaded, the type notes among them, and how many type notes
/// were refused for declaration errors.
struct Loaded {
    kb_id: String,
    nodes: Vec<Node>,
    types: Vec<KbType>,
    rejected_types: usize,
}

fn refuse(why: String) -> McpError {
    McpError::invalid_params("kb_id", why)
}

/// Every node document this call reads, counted against `max_model_nodes`
/// before it is read: the map's and its tied KBs' nodes, the `type:*` notes
/// read to find a tie (a tied KB's are read again when it is loaded, and
/// counted again), and the declarations of the other KBs the caller reads.
/// It counts document reads, so it is conservative. Nothing is read past it,
/// and a model is never served from part of what it needs.
struct Budget {
    used: usize,
    max: usize,
}

impl Budget {
    fn take(&mut self, n: usize) -> Result<(), McpError> {
        self.used = self.used.saturating_add(n);
        if self.used > self.max {
            return Err(refuse(format!(
                "the map, its tied KBs and the notes read to find them hold more than {} nodes \
                 (max_model_nodes): a partial model is never served",
                self.max
            )));
        }
        Ok(())
    }
}

/// Whether the caller may read `kb_id` whole (see the module doc).
async fn readable(
    doc_store: &DocStore,
    kb_id: &str,
    caller: Caller<'_>,
    budget: &mut Budget,
) -> Result<Option<Readable>, McpError> {
    let Ok((coll, enc)) = load_gated(doc_store, kb_id, caller.principal).await else {
        return Ok(None);
    };
    if enc == Encryption::E2e
        || collab_handler::published_view::is_reader(doc_store, kb_id, caller, Transport::Hub).await
    {
        return Ok(None);
    }
    Ok(Some(Readable {
        kb_id: kb_id.to_string(),
        ids: Ids::of(doc_store, kb_id, &coll, budget).await?,
    }))
}

async fn node_of(doc_store: &DocStore, kb_id: &str, id: &str) -> Option<Node> {
    let name = mae_sync::kb_node_doc_name(kb_id, id);
    let (state, _) = doc_store.encode_state_and_sv(&name).await.ok()?;
    let doc = KbNodeDoc::from_bytes(&state).ok()?;
    Some(Node::from_crdt_doc(
        &doc,
        NodeKind::Note,
        NodeSource::Federation,
    ))
}

/// `node` read as a type note, when it is one: `Ok(None)` for another kind,
/// `Err(())` for a type note with declaration errors. Its text is the node's
/// org source as the editor writes it (`mae_kb::export::node_to_org`,
/// ADR-092's edit surface), so a seeded and an editor-authored note read the
/// same; `id` and `kind` written as properties are dropped first, so neither
/// can be written twice.
fn as_type(node: &Node) -> Result<Option<KbType>, ()> {
    if !node.kind_str().trim().eq_ignore_ascii_case("kb-type") {
        return Ok(None);
    }
    let mut n = node.clone();
    n.properties
        .retain(|k, _| !k.eq_ignore_ascii_case("id") && !k.eq_ignore_ascii_case("kind"));
    let r = mae_kbtypes::read(&mae_kb::export::node_to_org(&n));
    if r.errors.is_empty() {
        Ok(Some(r.ty))
    } else {
        tracing::warn!(id = %node.id, errors = r.errors.len(), "kb/query.floor_model: type note refused");
        Err(())
    }
}

/// Load `ids` of `kb_id`, counted against `budget` first.
async fn load(
    doc_store: &DocStore,
    kb_id: &str,
    ids: &BTreeSet<String>,
    budget: &mut Budget,
) -> Result<Loaded, McpError> {
    budget.take(ids.len())?;
    let mut out = Loaded {
        kb_id: kb_id.to_string(),
        nodes: Vec::new(),
        types: Vec::new(),
        rejected_types: 0,
    };
    for id in ids {
        let Some(node) = node_of(doc_store, kb_id, id).await else {
            continue;
        };
        match as_type(&node) {
            Ok(Some(ty)) => out.types.push(ty),
            Ok(None) => {}
            Err(()) => out.rejected_types += 1,
        }
        out.nodes.push(node);
    }
    Ok(out)
}

/// How many type notes were refused, said in a refusal.
fn rejected(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => " (1 type note in it has declaration errors)".into(),
        n => format!(" ({n} type notes in it have declaration errors)"),
    }
}

/// The KB's usable `:MAP: in` types: what [`map_type`] chooses among, and
/// what [`declares_map`] asks about, so the two never disagree.
fn map_types(map: &Loaded) -> Vec<&KbType> {
    map.types
        .iter()
        .filter(|t| t.map == Some(MapRole::In))
        .collect()
}

/// `kb/query.capabilities`' `floor_map`: whether `kb_id` is a map this
/// daemon serves a model of. It reads the KB as [`floor_model`] reads it
/// (every node, the same type reading, under the same `max_model_nodes`
/// cap) and asks for at least one usable `:MAP: in` type, so a KB is a map
/// here exactly when the model can choose a map type (naming one, when it
/// has several). The caller is already gated; an E2E KB and a reader of a
/// review-enabled KB are never asked, as `floor_model` refuses both. A map
/// above the cap is not offered, as its model would be refused; tied KBs
/// still count against the model's cap when it is drawn.
pub(crate) async fn declares_map(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &mae_sync::kb::KbCollectionDoc,
    max_model_nodes: usize,
) -> bool {
    let ids: BTreeSet<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    let mut budget = Budget {
        used: 0,
        max: max_model_nodes,
    };
    match load(doc_store, kb_id, &ids, &mut budget).await {
        Ok(map) => !map_types(&map).is_empty(),
        Err(_) => false,
    }
}

/// The map type: the one named, or the KB's only `:MAP: in` type.
fn map_type<'a>(map: &'a Loaded, named: Option<&str>) -> Result<&'a KbType, McpError> {
    let maps = map_types(map);
    match (named, maps.as_slice()) {
        (Some(n), _) => map.types.iter().find(|t| t.id == n).ok_or_else(|| {
            McpError::invalid_params(
                "type",
                format!(
                    "no usable type note {n:?} in this KB{}",
                    rejected(map.rejected_types)
                ),
            )
        }),
        (None, [one]) => Ok(one),
        (None, []) => Err(McpError::no_map_type(format!(
            "no type in this KB declares :MAP: in{}: a declaration error, never inferred \
             from content (D16)",
            rejected(map.rejected_types)
        ))),
        (None, _) => Err(McpError::invalid_params(
            "type",
            format!(
                "this KB has {} map types; name one: {}",
                maps.len(),
                maps.iter()
                    .map(|t| t.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )),
    }
}

/// The type note of `kb` (read whole) tied to `map` at its version, if any.
/// Only its `type:*` notes are read (the ids `define-kb-type` writes), each
/// counted against `budget`, so a KB that ties nothing is never loaded whole.
/// A KB ties in once, by the first such note in id order.
async fn tied_type(
    doc_store: &DocStore,
    kb: &Readable,
    map: &KbType,
    budget: &mut Budget,
) -> Result<Option<KbType>, McpError> {
    for id in kb.ids.0.iter().filter(|i| i.starts_with("type:")) {
        budget.take(1)?;
        let Some(node) = node_of(doc_store, &kb.kb_id, id).await else {
            continue;
        };
        let Ok(Some(ty)) = as_type(&node) else {
            continue;
        };
        let ties = ty
            .ties_to
            .iter()
            .any(|p| p.name == map.id && Some(p.version) == map.version);
        if ty.map == Some(MapRole::Tied) && ties {
            return Ok(Some(ty));
        }
    }
    Ok(None)
}

/// The declared identity of a KB, from its `kb:*` notes (D10): from its
/// nodes when they are loaded already (the map, a tied KB), else read, each
/// counted against `budget`. A declaration that cannot stand is a note, and
/// no identity.
async fn identity(
    doc_store: &DocStore,
    kb: &Readable,
    loaded: Option<&Loaded>,
    budget: &mut Budget,
    notes: &mut Vec<Value>,
) -> Result<Option<String>, McpError> {
    let mut decl = Vec::new();
    if let Some(l) = loaded {
        decl.extend(l.nodes.iter().filter(|n| n.id.starts_with("kb:")).cloned());
    } else {
        for id in kb.ids.0.iter().filter(|i| i.starts_with("kb:")) {
            budget.take(1)?;
            if let Some(node) = node_of(doc_store, &kb.kb_id, id).await {
                decl.push(node);
            }
        }
    }
    match mae_kb::resolve::declaration_in(&decl) {
        Ok(d) => Ok(d.map(|d| d.kb_id)),
        Err(e) => {
            notes.push(json!({"subject": kb.kb_id, "why": e.to_string()}));
            Ok(None)
        }
    }
}

/// Identities declared by more than one KB the caller reads are dropped from
/// every KB but the map, with a note: a KB the caller merely reads cannot
/// deny the map by copying an identity (D10 refuses federating such copies;
/// here they are simply not resolvable by identity).
fn distinct_identities(world: &[Readable], ids: &mut [Option<String>], notes: &mut Vec<Value>) {
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    for id in ids.iter().flatten() {
        *seen.entry(id.clone()).or_default() += 1;
    }
    for (i, slot) in ids.iter_mut().enumerate().skip(1) {
        if slot.as_ref().is_some_and(|id| seen[id] > 1) {
            notes.push(json!({
                "subject": world[i].kb_id,
                "why": "declares an identity another readable KB declares: not resolvable by it"
            }));
            *slot = None;
        }
    }
}

/// `kb/query.floor_model {kb_id, type?}` for a member of the map KB.
///
/// The model carries ids, kinds, titles, facets and links, never a body: no
/// more than `kb/query.graph` and `titles` give every reader, so a
/// query-only member (ADR-067) takes no bulk copy of content through it.
pub(crate) async fn floor_model(
    doc_store: &DocStore,
    kb_id: &str,
    params: &Value,
    caller: Caller<'_>,
    limits: KbQueryLimits,
) -> Result<Value, McpError> {
    let principal = caller.principal;
    let (coll, enc) = load_gated(doc_store, kb_id, principal).await?;
    if enc == Encryption::E2e {
        return Err(refuse(
            "an end-to-end encrypted KB: the daemon cannot read its content to derive a map".into(),
        ));
    }
    let named = params.get("type").and_then(Value::as_str);
    let mut budget = Budget {
        used: 0,
        max: limits.max_model_nodes,
    };
    let ids = Ids::of(doc_store, kb_id, &coll, &mut budget).await?;
    // The map's own anchors must be readable: its model is built on them.
    if let Err(e) = &ids.1 {
        return Err(McpError::internal_fault(format!(
            "anchors of KB '{kb_id}': {e}"
        )));
    }
    let map = load(doc_store, kb_id, &ids.0, &mut budget).await?;
    let ty = map_type(&map, named)?.clone();
    // Every KB the caller may read whole, the map first: the resolver's
    // world, and the candidates to tie in.
    let mut world = vec![Readable {
        kb_id: kb_id.to_string(),
        ids,
    }];
    for other in doc_store.list_collection_ids().await {
        if other != kb_id {
            if let Some(r) = readable(doc_store, &other, caller, &mut budget).await? {
                world.push(r);
            }
        }
    }
    let mut tied = Vec::new();
    for kb in world.iter().skip(1) {
        if let Some(t) = tied_type(doc_store, kb, &ty, &mut budget).await? {
            tied.push((load(doc_store, &kb.kb_id, &kb.ids.0, &mut budget).await?, t));
        }
    }
    let mut notes = Vec::new();
    let mut identities = Vec::new();
    for (i, kb) in world.iter().enumerate() {
        let loaded = if i == 0 {
            Some(&map)
        } else {
            tied.iter().map(|(l, _)| l).find(|l| l.kb_id == kb.kb_id)
        };
        identities.push(identity(doc_store, kb, loaded, &mut budget, &mut notes).await?);
    }
    distinct_identities(&world, &mut identities, &mut notes);
    serve(
        &map,
        &ty,
        &tied,
        &world,
        identities,
        notes,
        limits.max_model_ports,
    )
}

fn serve(
    map: &Loaded,
    ty: &KbType,
    tied: &[(Loaded, KbType)],
    world: &[Readable],
    identities: Vec<Option<String>>,
    mut notes: Vec<Value>,
    max_model_ports: usize,
) -> Result<Value, McpError> {
    let all = |_: &str| true; // `world` holds only what the caller may read
    let entries = world
        .iter()
        .zip(identities)
        .map(|(kb, id)| ResolverKb {
            name: kb.kb_id.clone(),
            kb_id: id,
            nodes: &kb.ids as &dyn NodeExists,
        })
        .collect();
    let resolver = Resolver::new(entries, &all).map_err(|e| refuse(e.to_string()))?;
    let tied_nodes: Vec<KbNodes> = tied
        .iter()
        .map(|(t, x)| KbNodes {
            kb: &t.kb_id,
            ty: x,
            nodes: &t.nodes,
        })
        .collect();
    let map_nodes = KbNodes {
        kb: &map.kb_id,
        ty,
        nodes: &map.nodes,
    };
    let (model, more) = derive(&map_nodes, &tied_nodes, &resolver, Audience::Editor)
        .map_err(|e| refuse(e.to_string()))?;
    let rows = model.port_rows();
    if rows > max_model_ports {
        return Err(refuse(format!(
            "the map's port tables hold {rows} rows, more than {max_model_ports} \
             (max_model_ports): a partial model is never served"
        )));
    }
    notes.extend(
        more.iter()
            .map(|n| json!({"subject": n.subject, "why": n.why})),
    );
    let mut v = serde_json::to_value(model).map_err(|e| McpError::internal_error(e.to_string()))?;
    if !notes.is_empty() {
        v["notes"] = Value::Array(notes);
    }
    Ok(v)
}

#[cfg(test)]
#[path = "kb_floor_model_tests.rs"]
mod tests;
