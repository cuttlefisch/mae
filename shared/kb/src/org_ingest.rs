//! MAE's KB derivation from org text, built on `mae-org` (ADR-112 O4).
//! @ai-caution: [kb-links] This is THE derivation for ingest (every
//! `.org` -> node path: `KnowledgeBase::ingest_org_*`, federation's imports,
//! the import plan, `kb_build`, activity, ghost detection) and for stored
//! edges (#941 PR2/PR3). `crate::org` is left only for the node-buffer save's
//! segmentation (PR4) and the export/read-mode renderers (#942/#943); it is
//! held to this module by `tests/org_semantics_differential.rs`, which
//! requires every difference to be one `mae-org`'s divergence register lists.
//!
//! Every function here is a projection of [`mae_org::semantics_with`] under
//! [`org_options`]: nothing re-splits org text. Where `mae-org` and the old
//! parser represent the same fact differently, the adapter maps the
//! REPRESENTATION only, and says so:
//! - **properties** (#941 G2): keys lower-cased, as `crate::org` has always
//!   stored them, and `ID` dropped (it is the node's id). A file node's
//!   `KIND` and `ALIASES` are fields, not properties; a headline's or an
//!   item's stay in its properties as well, as `crate::org` kept them;
//! - **titles**: a missing title is the id (file, item) or empty (headline);
//! - **kind**: as written (`Node::with_kind_written`), its lossy enum
//!   derived from it (ADR-114 D1);
//! - **tags**: the file tags, then the node's own ([`Semantics::tags_of`]);
//! - **edges**: KB links with a target or a fragment ([`is_edge`]);
//! - **type notes** (ADR-121 D4): a file whose `:KIND:` is `kb-type` is one
//!   node, read whole ([`whole`]); its headline ids are anchors, as a seed
//!   stores it. Every other file is split as below.
//! - **bodies** (#941 G4): a node's body is its `body_span`, the write
//!   contract's unit, through [`store_body`]'s link rewrite. It stops at the
//!   first node nested in it and holds no front matter, unlike
//!   `crate::org`'s; its bytes are the file's (a CRLF file's body keeps its
//!   CRs), so a body can be spliced back where it came from.
//!
//! **The store form keeps the ADR-030 query.** `crate::org::rewrite_links`
//! dropped `?rel=&w=&c=` from every stored link, so an ingested node's
//! stored edges were all `references` at weight 1 whatever the file said;
//! only `kb_build`, which read the raw file, kept them. [`store_body`]
//! writes `[[TARGET#FRAGMENT?QUERY|DESCRIPTION]]`, which `mae-org`'s link
//! grammar (step 3: the store form's `|` first, then the query, then the
//! fragment) reads back to the same edge, so the edges of a stored body are
//! the edges of its source ([`edges_of_body`]). The help renderer already
//! strips the query from a target, and `export::convert_links_to_org`
//! carries it into `[[id:T?Q][D]]`, so no consumer of stored bodies is
//! harmed by it.

use crate::org::{IngestReport, OrgParseResult, ParsedLink};
use crate::{KnowledgeBase, Node, NodeKind};
use mae_org::{
    parse, semantics_with, Document, Link, LinkFormat, LinkKind, NodeOrigin, ParseOptions,
    SemanticLink, SemanticNode, Semantics, SemanticsOptions, SyntaxKind, TodoSequence,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

/// The declared configuration MAE parses org with (ADR-112 D4): one value,
/// so ingest, a dry-run import and edge derivation can never read the same
/// text differently.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct OrgOptions {
    pub parse: ParseOptions,
    pub semantics: SemanticsOptions,
}

/// MAE's TODO keywords, done states after the `|`: the six `crate::org`
/// recognises (`TODO_KEYWORDS`), split as the agenda and the highlighter
/// split them (`DONE`, `CANCELLED`, `DEFERRED` are done). `mae-org`'s own
/// default is Org's `TODO | DONE` (#941 G1). An in-file `#+TODO:` replaces
/// them, as in Org.
pub const TODO_STATES: [&str; 3] = ["TODO", "NEXT", "WAIT"];
/// See [`TODO_STATES`].
pub const DONE_STATES: [&str; 3] = ["DONE", "CANCELLED", "DEFERRED"];

/// The options every derivation in this module uses, built once.
pub fn org_options() -> &'static OrgOptions {
    static OPTIONS: OnceLock<OrgOptions> = OnceLock::new();
    OPTIONS.get_or_init(|| OrgOptions {
        parse: ParseOptions::default()
            .with_todo_sequences(vec![TodoSequence::new(TODO_STATES, DONE_STATES)]),
        semantics: SemanticsOptions::default(),
    })
}

/// `text` parsed and projected under [`org_options`].
pub(crate) fn derive(text: &str) -> (Document, Semantics) {
    let o = org_options();
    let doc = parse(text, &o.parse);
    let sem = semantics_with(&doc, &o.semantics);
    (doc, sem)
}

/// Every link in an Org file that is a graph edge ([`is_edge`]), with its
/// byte span in that file, for checks that report a file line (ADR-121 D6).
pub fn edge_links(text: &str) -> Vec<SemanticLink> {
    let (_, sem) = derive(text);
    sem.links.into_iter().filter(is_edge).collect()
}

/// Whether a link is a graph edge: a KB link naming a node or a fragment.
pub fn is_edge(l: &SemanticLink) -> bool {
    l.kind == LinkKind::Kb && !(l.target.is_empty() && l.fragment.is_none())
}

/// A link as `crate::org` represents an edge. `display` is the description
/// (source text) or the target.
fn parsed_link(l: &SemanticLink) -> ParsedLink {
    ParsedLink {
        target: l.target.clone(),
        display: l.description.clone().unwrap_or_else(|| l.target.clone()),
        rel_type: l.rel.clone(),
        fragment: l.fragment.clone(),
        weight: l.weight,
        confidence: l.confidence,
        attrs: l.attrs.clone(),
        span: Some((l.span.start as usize, l.span.end as usize)),
    }
}

/// The edges a body declares, in document order: every KB link of it,
/// whichever node of the body's own text it sits under (a body holds one
/// node's text; an old body that still holds nested nodes keeps counting
/// their links, as `crate::org::parse_typed_links` did). Raw org and
/// [`store_body`]'s form give the same edges.
pub fn edges_of_body(body: &str) -> Vec<ParsedLink> {
    let (_, sem) = derive(body);
    sem.links
        .iter()
        .filter(|l| is_edge(l))
        .map(parsed_link)
        .collect()
}

/// Rewrite the legacy store form of a KB link, `[[TARGET|DESCRIPTION]]`,
/// to Org's `[[TARGET][DESCRIPTION]]` wherever it sits in a table row, and
/// return the new body and how many links it rewrote; `None` when there is
/// nothing to rewrite (#941).
///
/// MAE's old ingest stored every KB link in the bar form. In a table the bar
/// is Org's cell separator, so `mae-org` reads such a link as two cells of
/// text and derives no edge from it: a native KB, with no file left to
/// re-ingest, would lose those links from its graph and from every rendering.
/// Only real table rows (the tree's `TABLE_ROW`, so never a table-looking
/// line inside a block) are touched, and only a link whose rewrite reads as
/// exactly one KB edge: each rewrite is kept only if, in the body, it adds
/// exactly one edge (so a link inside verbatim markup in a cell is left as
/// written without blocking the other rewrites of the same body).
pub fn repair_table_pipe_links(body: &str) -> Option<(String, usize)> {
    if !body.contains("[[") || !body.contains('|') {
        return None;
    }
    let edits = table_row_edits(body);
    if edits.is_empty() {
        return None;
    }
    keep_edge_adding_edits(body, &edits)
}

/// Every bar-form link `[[P|D]]` inside a real table row of `body` (the tree's
/// `TABLE_ROW`), with the Org form `[[P][D]]` to replace it by, in order.
fn table_row_edits(body: &str) -> Vec<(Range<usize>, String)> {
    let doc = parse(body, &org_options().parse);
    let rows: Vec<Range<usize>> = doc
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::TABLE_ROW)
        .map(|n| {
            let r = n.text_range();
            usize::from(r.start())..usize::from(r.end())
        })
        .collect();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for row in rows {
        let text = &body[row.clone()];
        let mut from = 0;
        while let Some(open) = text[from..].find("[[").map(|i| from + i) {
            let Some(close) = text[open + 2..].find("]]").map(|i| open + 2 + i) else {
                break;
            };
            let inner = &text[open + 2..close];
            from = close + 2;
            let Some((path, desc)) = inner.split_once('|') else {
                continue;
            };
            let plain = |s: &str| !s.is_empty() && !s.contains(['[', ']', '|']);
            if !plain(path) || !plain(desc) || path.contains(char::is_whitespace) {
                continue;
            }
            let link = format!("[[{path}][{desc}]]");
            edits.push((row.start + open..row.start + close + 2, link));
        }
    }
    edits
}

/// `body` with the `edits` that each add exactly one edge applied, and how
/// many: `None` when none does.
fn keep_edge_adding_edits(body: &str, edits: &[(Range<usize>, String)]) -> Option<(String, usize)> {
    let before = edges_of_body(body).len();
    // Fast path, one parse: every rewrite at once, kept if together they add
    // exactly one edge each (the common case; edit-by-edit below re-parses the
    // body per edit, which is quadratic in a note with hundreds of table links).
    let mut all = String::with_capacity(body.len() + edits.len());
    let mut at = 0;
    for (range, link) in edits {
        all.push_str(&body[at..range.start]);
        all.push_str(link);
        at = range.end;
    }
    all.push_str(&body[at..]);
    if edges_of_body(&all).len() == before + edits.len() {
        return Some((all, edits.len()));
    }
    // Last edit first, so the earlier ranges stay valid as the text changes.
    let mut out = body.to_string();
    let mut edges = before;
    let mut kept = 0;
    for (range, link) in edits.iter().rev() {
        let candidate = format!("{}{}{}", &out[..range.start], link, &out[range.end..]);
        let n = edges_of_body(&candidate).len();
        if n == edges + 1 {
            out = candidate;
            edges = n;
            kept += 1;
        }
    }
    (kept > 0).then_some((out, kept))
}

/// The `#+TRANSCLUDE:` members of a body, as `(member, role)` in document
/// order (MAE's `MEMBER [ROLE]` and org-transclusion's link form).
pub fn transclusions_of_body(body: &str) -> Vec<(String, String)> {
    let (_, sem) = derive(body);
    sem.transclusions
        .into_iter()
        .map(|t| (t.member, t.role))
        .collect()
}

/// The ids `text` holds below its file level: every headline and list item
/// with an `:ID:`, and every `:ID:` in a region Org does not render, sorted
/// and once each. In a stored body (a seeded file is one node, ADR-112) these
/// are the node's anchors: ids that name a place in it, not a node of their
/// own. The same set the seed calls anchors.
pub fn anchors_of_text(text: &str) -> Vec<String> {
    let (_, sem) = derive(text);
    let mut out: Vec<String> = sem
        .nodes
        .iter()
        .filter(|n| n.origin != mae_org::NodeOrigin::File)
        .map(|n| n.id.clone())
        .collect();
    for d in &sem.diagnostics {
        if let mae_org::SemanticDiagnostic::IdInUnrenderedRegion { id, .. } = d {
            out.push(id.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every node of an org file. See [`parse_file`].
pub fn parse_nodes(text: &str) -> Vec<Node> {
    parse_file(text).nodes
}

/// An org file's nodes, edges `(source, link)` and transclusions
/// `(source, member, role)`, each in document order. Links and
/// transclusions outside every node are not returned (they have no
/// source); a node's are its own, never also its ancestors'.
pub fn parse_file(text: &str) -> OrgParseResult {
    let (doc, sem) = derive(text);
    let edits = checked_edits(text, &doc, &sem).unwrap_or_default();
    match type_note(&sem) {
        Some(file) => whole(text, &sem, file, &edits),
        None => split(text, &sem, &edits),
    }
}

/// Every node of the file its own node, as every file but a type note reads.
fn split(text: &str, sem: &Semantics, edits: &[Edit]) -> OrgParseResult {
    let nodes = sem
        .nodes
        .iter()
        .map(|n| node_of(text, sem, n, edits))
        .collect();
    let typed_links = sem
        .links
        .iter()
        .filter(|l| is_edge(l))
        .filter_map(|l| Some((l.from.clone()?, parsed_link(l))))
        .collect();
    let transclusions = sem
        .transclusions
        .iter()
        .filter_map(|t| Some((t.from.clone()?, t.member.clone(), t.role.clone())))
        .collect();
    OrgParseResult {
        nodes,
        typed_links,
        transclusions,
    }
}

use crate::types::TYPE_KIND;

/// The file node of a type note: a file whose own `:KIND:` is `kb-type`.
fn type_note(sem: &Semantics) -> Option<&SemanticNode> {
    sem.nodes.iter().find(|n| {
        n.origin == NodeOrigin::File
            && n.kind
                .as_deref()
                .is_some_and(|k| k.trim().eq_ignore_ascii_case(TYPE_KIND))
    })
}

/// A type note read whole (ADR-121 D4, the seed contract): ONE node, its
/// body everything after the file's front matter, so the headlines that
/// declare its kinds and vocabulary values (their `:ID:`s included) stay in
/// its text as anchors rather than becoming nodes of their own, which loses
/// each value's membership of its vocabulary. Every link inside it is the
/// note's edge. Nothing in the file is dropped: the nested headlines' text is
/// the note's body, byte for byte (in store form).
fn whole(text: &str, sem: &Semantics, file: &SemanticNode, edits: &[Edit]) -> OrgParseResult {
    let mut node = node_of(text, sem, file, edits);
    let start = file.body_span.range().start;
    node.body = store_body(&apply_edits(text, start..text.len(), edits));
    node.continuation = Some(String::new());
    let typed_links = sem
        .links
        .iter()
        .filter(|l| is_edge(l) && l.from.is_some())
        .map(|l| (file.id.clone(), parsed_link(l)))
        .collect();
    let transclusions = sem
        .transclusions
        .iter()
        .filter(|t| t.from.is_some())
        .map(|t| (file.id.clone(), t.member.clone(), t.role.clone()))
        .collect();
    OrgParseResult {
        nodes: vec![node],
        typed_links,
        transclusions,
    }
}

/// One node in `crate::Node`'s representation (see the module doc).
fn node_of(text: &str, sem: &Semantics, n: &SemanticNode, edits: &[Edit]) -> Node {
    let title = n.title.clone().unwrap_or_else(|| match n.origin {
        NodeOrigin::Headline => String::new(),
        _ => n.id.clone(),
    });
    let written_kind = n.kind.as_deref().unwrap_or("");
    // A node's stored body is its store form read alone, which is how every
    // later reader re-derives it. The file's edits are all or nothing
    // ([`checked_edits`]), so text outside this node can refuse them and
    // leave the body's links as written; `store_body` puts the body in store
    // form on its own. It is idempotent per body.
    let body = store_body(&apply_edits(text, n.body_span.range(), edits));
    let mut node = Node::new(n.id.clone(), title, NodeKind::Note, body)
        .with_kind_written(written_kind)
        .with_tags(sem.tags_of(n));
    node.aliases = n.aliases.clone();
    node.properties = stored_properties(n);
    // The rest of the element, after the nested nodes: read-only text that is
    // the node's (mae-org's `continuation`), each piece in store form as the
    // body is.
    node.continuation = Some(
        n.continuation
            .iter()
            .map(|span| store_body(&apply_edits(text, span.range(), edits)))
            .collect(),
    );
    node.todo_state = n.todo.clone();
    node.priority = n.priority;
    node
}

/// The file node of `text` as `mae-org` reads it (Org's rule: a property
/// drawer with an `:ID:`, preceded by nothing but blank lines and comments):
/// its id, and the byte offset where its property drawer ends. `None` when
/// `text` has no file node. Only the drawer: what follows it (keywords, a
/// comment that starts the body) is the caller's to read.
pub fn file_node_drawer_end(text: &str) -> Option<(String, usize)> {
    let (doc, sem) = derive(text);
    let id = sem
        .nodes
        .iter()
        .find(|n| n.origin == NodeOrigin::File)?
        .id
        .clone();
    let end = doc.property_drawer()?.syntax().text_range().end();
    Some((id, usize::from(end)))
}

/// A node's properties as the store keeps them (#941 G2): keys lower-cased,
/// without `ID`, and for the file node without the `KIND`/`ALIASES` it holds
/// as fields. `mae-org` gives each key once (canonical, first-occurrence
/// order), so lower-casing cannot merge two.
pub fn stored_properties(n: &SemanticNode) -> HashMap<String, String> {
    let file = n.origin == NodeOrigin::File;
    let is_field = |k: &str| k == "ID" || (file && (k == "KIND" || k == "ALIASES"));
    n.properties
        .iter()
        .filter(|(k, _)| !is_field(k))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect()
}

// ------------------------------------------------------------ store form

/// One link of the text rewritten: its range and its replacement.
#[derive(Debug, Clone, PartialEq)]
struct Edit {
    range: Range<usize>,
    text: String,
}

/// `text` in the form the store keeps: every bracket link `mae-org` reads
/// rewritten the way `crate::org::rewrite_links_with_types` rewrote it,
/// with the differences `tests/org_semantics_differential.rs` lists
/// (`stored_bodies_differ_from_mae_kb_only_as_listed`): the ADR-030 query
/// is kept (see the module doc); a KB link is whatever `mae-org`'s grammar
/// says is one, so a bare id or an unknown scheme stays a link where
/// mae-kb flattened anything outside its `KB_NAMESPACES` to text (while
/// still making an edge of it); and verbatim and unrendered text is left
/// alone, where mae-kb's scanner rewrote `[[ … ]]` in it.
/// - a KB link becomes `[[TARGET#FRAGMENT?QUERY|DESCRIPTION]]`: no `id:`,
///   no `::search` option (an `id:` link's search is not part of the edge,
///   and mae-kb's `x::*h` target named no node);
/// - any other bracket link (web, mail, file, another scheme, a local
///   `[[*h]]`/`[[#c]]`/`[[(r)]]` target) becomes `DESCRIPTION (PATH)`, or
///   `(PATH)` without a description, so that consumers still reading
///   `[[…]]` as a KB link (the export and help renderers, until #942/#943)
///   never see one;
/// - a link the semantics do not read (in a comment, a drawer, an excluded
///   subtree, a table, verbatim text, a src block) and every plain or angle
///   link is left as written.
///
/// A rewrite is kept only when the replacement, read alone, is what the
/// link was: the same edge for a KB link, no edge for any other; and then
/// only if the whole result still makes the same edges ([`checked_edits`]).
/// Otherwise links stay as written, so the edges of the result are always
/// the edges of `text`. Idempotent.
pub fn store_body(text: &str) -> String {
    let (doc, sem) = derive(text);
    let edits = checked_edits(text, &doc, &sem).unwrap_or_default();
    apply_edits(text, 0..text.len(), &edits)
}

/// Which check of the all-or-nothing rewrite ([`store_body`], ADR-127 D1a)
/// refused `text`, leaving every link of it as written; `None` when it did
/// not. Asked of stored text (a body or continuation); it says nothing of
/// edges, which read the same in either form.
pub fn store_form_refusal(text: &str) -> Option<&'static str> {
    if !text.contains("[[") {
        return None;
    }
    let (doc, sem) = derive(text);
    checked_edits(text, &doc, &sem).err()
}

/// The reasons of [`store_form_refusal`].
pub const KEPT_OTHER_EDGES: &str = "kept as written: the rewritten text would give other edges";
/// See [`KEPT_OTHER_EDGES`].
pub const KEPT_STILL_REWRITABLE: &str =
    "kept as written: the rewritten text would still hold a link to rewrite";

/// [`store_edits`], kept only if the whole rewritten text makes the same
/// edges from the same nodes and has nothing left to rewrite; otherwise
/// the check that failed, and nothing is rewritten. Each replacement is
/// checked alone, but text around it can still change how it reads: a
/// flattened `[[https://e.org]]` inside `[[ ]]` makes a new link, and one
/// after `id:` makes a plain id link of its description. Rewriting all or
/// nothing keeps [`store_body`] idempotent (a second pass finds no edit, or
/// makes the same refusal) at the cost of one more parse, and a body refused
/// keeps its links as written, which every reader of stored bodies also
/// accepts.
fn checked_edits(text: &str, doc: &Document, sem: &Semantics) -> Result<Vec<Edit>, &'static str> {
    let edits = store_edits(text, doc, sem);
    if edits.is_empty() {
        return Ok(edits);
    }
    let result = apply_edits(text, 0..text.len(), &edits);
    let (rdoc, rsem) = derive(&result);
    if edge_keys(&rsem) != edge_keys(sem) {
        Err(KEPT_OTHER_EDGES)
    } else if !store_edits(&result, &rdoc, &rsem).is_empty() {
        Err(KEPT_STILL_REWRITABLE)
    } else {
        Ok(edits)
    }
}

/// An edge's source and payload, without its display text.
type EdgeKey<'a> = (
    Option<&'a str>,
    &'a str,
    Option<&'a str>,
    &'a str,
    u64,
    u64,
    &'a [(String, String)],
);

/// Every edge of `sem`, in document order, as [`EdgeKey`]s.
fn edge_keys(sem: &Semantics) -> Vec<EdgeKey<'_>> {
    sem.links
        .iter()
        .filter(|l| is_edge(l))
        .map(|l| {
            (
                l.from.as_deref(),
                l.target.as_str(),
                l.fragment.as_deref(),
                l.rel.as_str(),
                l.weight.to_bits(),
                l.confidence.to_bits(),
                l.attrs.as_slice(),
            )
        })
        .collect()
}

/// `text[range]` with the edits that fall inside it applied. Edits are
/// sorted and disjoint (one per link; links never overlap), so the ones in
/// `range` are found by binary search: a file of N nodes and M links costs
/// N·log M, not N·M.
fn apply_edits(text: &str, range: Range<usize>, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(range.len());
    let mut at = range.start;
    let first = edits.partition_point(|e| e.range.start < range.start);
    for e in edits[first..]
        .iter()
        .take_while(|e| e.range.start < range.end)
        .filter(|e| e.range.end <= range.end)
    {
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&text[at..range.end]);
    out
}

fn store_edits(text: &str, doc: &Document, sem: &Semantics) -> Vec<Edit> {
    let links = tree_links(doc);
    let candidates: Vec<(&SemanticLink, Edit)> = sem
        .links
        .iter()
        .filter_map(|l| Some((l, candidate(text, &links, l)?)))
        .collect();
    let readings = Readings::of(candidates.iter().map(|(_, e)| e.text.as_str()));
    let mut edits: Vec<Edit> = candidates
        .into_iter()
        .filter(|(l, e)| readings.confirm(&e.text, l))
        .map(|(_, e)| e)
        .collect();
    edits.sort_by_key(|e| e.range.start);
    // Defensive: links never overlap, but a pair that did must not make
    // `apply_edits` slice backwards.
    edits.dedup_by(|b, a| b.range.start < a.range.end);
    edits
}

/// The rewrite of one link, if it is a bracket link that has a store form
/// other than its text; not yet checked ([`Readings::confirm`]).
fn candidate(text: &str, links: &HashMap<usize, Link>, l: &SemanticLink) -> Option<Edit> {
    let range = l.span.range();
    let src = text.get(range.clone())?;
    let raw = RawLink::read(links.get(&range.start), src)?;
    let r = if l.kind == LinkKind::Kb {
        kb_store_form(l, &raw)
    } else {
        flattened(&raw)
    };
    (r != src).then_some(Edit { range, text: r })
}

/// What each distinct replacement reads as on its own, from ONE parse:
/// every one-line replacement on a line of its own (after a word, so a
/// replacement that starts like `#+begin_src` or `* ` opens nothing),
/// blank lines between them. A replacement over several lines could join
/// its neighbours, so it is read alone. A link per replacement parsed
/// separately cost a full parse each: 50,000 distinct links took minutes.
#[derive(Default)]
struct Readings(HashMap<String, Vec<SemanticLink>>);

/// What a one-line replacement is preceded by in the shared parse.
const READ_AFTER: &str = "x ";

impl Readings {
    fn of<'a>(replacements: impl Iterator<Item = &'a str>) -> Readings {
        let mut out = Readings::default();
        let (mut batch, mut at) = (String::new(), Vec::new());
        for r in replacements {
            if out.0.contains_key(r) {
                continue;
            }
            out.0.insert(r.to_string(), Vec::new());
            if r.contains(['\n', '\r']) {
                out.0.insert(r.to_string(), derive(r).1.links);
                continue;
            }
            batch.push_str(READ_AFTER);
            at.push((batch.len(), r));
            batch.push_str(r);
            batch.push_str("\n\n");
        }
        for mut l in derive(&batch).1.links {
            let i = at.partition_point(|(start, _)| *start <= l.span.start as usize);
            let Some(&(start, r)) = i.checked_sub(1).and_then(|i| at.get(i)) else {
                continue;
            };
            l.span.start -= start as u32;
            l.span.end -= start as u32;
            out.0.entry(r.to_string()).or_default().push(l);
        }
        out
    }

    /// Whether `replacement` is what `l` was: the same edge for a KB link,
    /// no edge for any other.
    fn confirm(&self, replacement: &str, l: &SemanticLink) -> bool {
        let links = self.0.get(replacement).map_or(&[][..], Vec::as_slice);
        if l.kind == LinkKind::Kb {
            reads_as_edge(links, replacement.len(), l)
        } else {
            reads_as_no_edge(links)
        }
    }
}

/// A bracket link's text as written: its path and description.
struct RawLink<'a> {
    path: &'a str,
    description: Option<&'a str>,
}

impl<'a> RawLink<'a> {
    /// The bracket link that `src` is (`link`: the tree's link starting
    /// where it does), unless it is not one or sits in a table (where the
    /// store form's `|` would split a cell). A link in a keyword or property
    /// value is not in the tree; its text alone is read.
    fn read(link: Option<&Link>, src: &'a str) -> Option<RawLink<'a>> {
        let inner = src.strip_prefix("[[")?.strip_suffix("]]")?;
        let link = match link {
            Some(link) => link.clone(),
            None => {
                let alone = parse(src, &org_options().parse);
                tree_links(&alone).remove(&0)?
            }
        };
        let in_table = link
            .syntax()
            .ancestors()
            .any(|a| matches!(a.kind(), SyntaxKind::TABLE | SyntaxKind::TABLE_ROW));
        if link.format() != LinkFormat::Bracket || in_table {
            return None;
        }
        let description = link.description_text();
        let path = match &description {
            // `[[PATH][DESCRIPTION]]`: the description is the end of `inner`.
            Some(d) => inner.strip_suffix(d.as_str())?.strip_suffix("][")?,
            None => inner,
        };
        let description = description.map(|d| &inner[inner.len() - d.len()..]);
        Some(RawLink { path, description })
    }
}

/// Every `LINK` node of `doc` by its start offset (the outermost, where
/// two start together), collected in one walk. Looking each link up from
/// the root instead (`token_at_offset`) scans a node's children at every
/// level, so a paragraph of N links costs N² (1 MB of links: minutes).
fn tree_links(doc: &Document) -> HashMap<usize, Link> {
    let mut out = HashMap::new();
    for l in doc.syntax().descendants().filter_map(Link::cast) {
        let start = usize::from(l.syntax().text_range().start());
        out.entry(start).or_insert(l);
    }
    out
}

/// `[[TARGET#FRAGMENT?QUERY|DESCRIPTION]]` for a KB link. The query and the
/// description are the source's text, so a second rewrite changes nothing.
fn kb_store_form(l: &SemanticLink, raw: &RawLink) -> String {
    // The store form's own description (`[[T|D]]`) when there is no
    // bracket one; the query is in the part before it.
    let (before_bar, bar_description) = match raw.path.split_once('|') {
        Some((p, d)) => (p, Some(d)),
        None => (raw.path, None),
    };
    let query = before_bar.split_once('?').map(|(_, q)| q);
    let description = raw.description.or(bar_description);
    let mut out = format!("[[{}", l.target);
    if let Some(f) = &l.fragment {
        out.push('#');
        out.push_str(f);
    }
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    if let Some(d) = description {
        out.push('|');
        out.push_str(d);
    }
    out.push_str("]]");
    out
}

/// `DESCRIPTION (PATH)`, or `(PATH)`: a link that is not an edge, as plain
/// text.
fn flattened(raw: &RawLink) -> String {
    match raw.description {
        Some(d) => format!("{d} ({})", raw.path),
        None => format!("({})", raw.path),
    }
}

/// Whether a replacement of `len` bytes whose links, read alone, are
/// `links` is exactly one link spanning all of it, making the same edge as
/// `l`.
fn reads_as_edge(links: &[SemanticLink], len: usize, l: &SemanticLink) -> bool {
    match links {
        [r] => {
            r.span.range() == (0..len)
                && is_edge(r) == is_edge(l)
                && r.kind == l.kind
                && r.target == l.target
                && r.fragment == l.fragment
                && r.rel == l.rel
                && r.weight.to_bits() == l.weight.to_bits()
                && r.confidence.to_bits() == l.confidence.to_bits()
                && r.attrs == l.attrs
        }
        _ => false,
    }
}

/// Whether a replacement whose links, read alone, are `links` makes no
/// edge.
fn reads_as_no_edge(links: &[SemanticLink]) -> bool {
    !links.iter().any(is_edge)
}

// ------------------------------------------------------------ edge rows

/// A stored `links` row's payload: `(dst, rel_type, weight, confidence)`.
pub type EdgeRow = (String, String, f64, f64);

/// The `links` rows a sequence of edges stores: one per `(dst, rel_type)`,
/// the LAST in body order (what the old per-link `:put`s left behind), in
/// first-occurrence order. The one collapse rule, used by
/// `CozoKbStore::derived_links` and by [`declare_edges`]'s check.
pub fn edge_rows<'a>(edges: impl IntoIterator<Item = &'a ParsedLink>) -> Vec<EdgeRow> {
    edge_rows_full(edges)
        .into_iter()
        .map(|e| (e.dst, e.rel_type, e.weight, e.confidence))
        .collect()
}

/// Where a stored edge came from (ADR-121 D5.4): the `origin` of its
/// `link_meta` row.
pub const ORIGIN_BODY: &str = "body";

/// The `origin` of an edge derived from a node's continuation (the text of
/// its element after its nested nodes, mae-org's `continuation`): its span
/// is relative to the continuation text.
pub const ORIGIN_CONTINUATION: &str = "continuation";

/// One stored edge with everything ADR-121 D5.4 keeps about it: the
/// `links` row's payload, its `display`, and its `link_meta` row.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeRowFull {
    pub dst: String,
    pub rel_type: String,
    pub weight: f64,
    pub confidence: f64,
    /// The link's description when it has one that differs from its target;
    /// empty otherwise (a stored empty `display` reads back as none).
    pub display: String,
    pub origin: &'static str,
    /// Byte range of the winning link in the body it was derived from.
    pub span: Option<(usize, usize)>,
    /// ADR-030's unrecognised query keys, in source order.
    pub attrs: Vec<(String, String)>,
}

/// [`edge_rows`] with each row's metadata, from the same collapse: the
/// metadata of a row is always that of the link whose payload it holds.
pub fn edge_rows_full<'a>(edges: impl IntoIterator<Item = &'a ParsedLink>) -> Vec<EdgeRowFull> {
    edge_rows_full_from(edges.into_iter().map(|l| (ORIGIN_BODY, l)))
}

/// [`edge_rows_full`] over edges that each carry their origin
/// ([`ORIGIN_BODY`], [`ORIGIN_CONTINUATION`]), collapsed by the same rule.
pub fn edge_rows_full_from<'a>(
    edges: impl IntoIterator<Item = (&'static str, &'a ParsedLink)>,
) -> Vec<EdgeRowFull> {
    let mut out: Vec<EdgeRowFull> = Vec::new();
    for (origin, l) in edges {
        let row = EdgeRowFull {
            dst: l.target.clone(),
            rel_type: l.rel_type.clone(),
            weight: l.weight,
            confidence: l.confidence,
            display: if l.display == l.target {
                String::new()
            } else {
                l.display.clone()
            },
            origin,
            span: l.span,
            attrs: l.attrs.clone(),
        };
        match out
            .iter_mut()
            .find(|e| e.dst == l.target && e.rel_type == l.rel_type)
        {
            Some(existing) => *existing = row,
            None => out.push(row),
        }
    }
    out
}

// ------------------------------------------------ property edges (ADR-121 T1)

/// Where a property-origin edge came from (ADR-121 D5.1/D5.2): the `origin`
/// of its `link_meta` row.
pub const ORIGIN_PROPERTY: &str = "property";

/// Drawer keys whose values are never property edges: the node fields and
/// drawer syntax `node_property` reserves, and org-roam's `ROAM_REFS`
/// (whose links the semantics already skip).
const NOT_EDGE_KEYS: &[&str] = &["id", "kind", "aliases", "end", "properties", "roam_refs"];

/// The relation a drawer key names (D5.1): ASCII lower-case, an appending
/// `+` dropped. `None` for a [`NOT_EDGE_KEYS`] key or a key that is not a
/// relation name (`mae_org::is_valid_rel`: digits, dots and the like).
pub fn property_rel(key: &str) -> Option<String> {
    let rel = key.strip_suffix('+').unwrap_or(key).to_ascii_lowercase();
    (!NOT_EDGE_KEYS.contains(&rel.as_str()) && mae_org::is_valid_rel(&rel)).then_some(rel)
}

/// What ADR-121 T1 derives from a node's drawers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropertyEdges {
    /// The `prop_links` rows: one per `(dst, rel_type)`, origin
    /// [`ORIGIN_PROPERTY`]. A row from a drawer inside the body has the
    /// link's span; one from the node's own properties has none.
    pub edges: Vec<EdgeRowFull>,
    /// The `links` rows `(dst, rel_type)` the body derivation makes ONLY from
    /// links in those drawers' values: each is the same written link as a
    /// property row, so a reader of both relations counts it once.
    pub drawer_only: Vec<(String, String)>,
}

/// The property edges of node `id` (ADR-121 D5.1, D5.2), from its own
/// properties and from the drawers in its body that are its own: a headline
/// drawer without an `:ID:` (the headline is part of this node), and a
/// drawer holding this node's own `:ID:` (#1075: a body that still holds its
/// node's drawer). A drawer with another `:ID:` belongs to that node.
///
/// Links are read exactly as the body derivation reads them (the semantics'
/// links, [`is_edge`]), so web, mail and file links and `ROAM_REFS` are
/// never edges; the key replaces any `?rel=`. Deterministic: the node's
/// properties by key, then the body in document order; per `(dst, rel)` the
/// last, so a body drawer's (with a span) over the node's own.
pub fn property_edges(
    id: &str,
    properties: &HashMap<String, String>,
    body: &str,
    body_edges: &[ParsedLink],
) -> PropertyEdges {
    let mut edges: Vec<EdgeRowFull> = Vec::new();
    let mut keys: Vec<(&String, &String)> = properties.iter().collect();
    keys.sort();
    let mut own = String::from(":PROPERTIES:\n");
    for (k, v) in &keys {
        // A key or value that would break the drawer line (a line break
        // forges a property or ends the drawer) is no property at all.
        if !v.contains(['\n', '\r']) && !k.is_empty() && !k.contains([':', ' ', '\t', '\n', '\r']) {
            own.push_str(&format!(":{k}: {v}\n"));
        }
    }
    own.push_str(":END:\n");
    if !keys.is_empty() {
        for e in drawer_value_edges(&own, |_| true).0 {
            push_property_edge(&mut edges, EdgeRowFull { span: None, ..e });
        }
    }
    // Most bodies hold no drawer: no `:PROPERTIES:` line, no property edge,
    // no duplicate, and no second parse of the body (the rederive pass pays
    // this per node).
    let (from_body, ranges) = if may_hold_drawer(body) {
        drawer_value_edges(body, |ids| ids.iter().all(|i| i == id))
    } else {
        (Vec::new(), Vec::new())
    };
    for e in from_body {
        push_property_edge(&mut edges, e);
    }
    PropertyEdges {
        edges,
        drawer_only: drawer_only_rows(body_edges, &ranges),
    }
}

/// Whether `text` may hold a property drawer: it has `:PROPERTIES:` in any
/// case, which every drawer's first line does.
fn may_hold_drawer(text: &str) -> bool {
    text.as_bytes()
        .windows(b":PROPERTIES:".len())
        .any(|w| w.eq_ignore_ascii_case(b":PROPERTIES:"))
}

/// Keep one row per `(dst, rel_type)`, the later winning. The node's own
/// properties are pushed before the body's drawers, so a row with a span
/// replaces one without.
fn push_property_edge(out: &mut Vec<EdgeRowFull>, row: EdgeRowFull) {
    match out
        .iter_mut()
        .find(|e| e.dst == row.dst && e.rel_type == row.rel_type)
    {
        Some(existing) => *existing = row,
        None => out.push(row),
    }
}

/// The property edges of the drawers of `text` that `own` accepts (given
/// the drawer's `:ID:` values), and the byte ranges of the values that name
/// a relation.
fn drawer_value_edges(
    text: &str,
    own: impl Fn(&[String]) -> bool,
) -> (Vec<EdgeRowFull>, Vec<Range<usize>>) {
    let (doc, sem) = derive(text);
    let mut values: Vec<(Range<usize>, Option<String>)> = Vec::new();
    for drawer in doc
        .syntax()
        .descendants()
        .filter_map(mae_org::PropertyDrawer::cast)
    {
        let props = drawer.properties();
        let ids: Vec<String> = props
            .iter()
            .filter(|p| p.key == "ID")
            .map(|p| p.value.clone())
            .collect();
        if !own(&ids) {
            continue;
        }
        for p in props {
            values.push((p.value_span.range(), property_rel(&p.key)));
        }
    }
    let edges = sem
        .links
        .iter()
        .filter(|l| is_edge(l))
        .filter_map(|l| {
            let at = l.span.range();
            let (_, rel) = values
                .iter()
                .find(|(r, _)| r.start <= at.start && at.end <= r.end)?;
            let mut row = edge_rows_full(std::iter::once(&parsed_link(l))).pop()?;
            row.rel_type = rel.clone()?;
            row.origin = ORIGIN_PROPERTY;
            Some(row)
        })
        .collect();
    // Only a value that makes property rows can make a body row a duplicate
    // of one: a link under a key that names no relation stays a body edge.
    let ranges = values
        .into_iter()
        .filter_map(|(r, rel)| rel.map(|_| r))
        .collect();
    (edges, ranges)
}

/// The `(dst, rel_type)` of the body edges every occurrence of which lies in
/// one of `ranges`.
fn drawer_only_rows(body_edges: &[ParsedLink], ranges: &[Range<usize>]) -> Vec<(String, String)> {
    let inside = |l: &ParsedLink| {
        l.span
            .is_some_and(|(s, e)| ranges.iter().any(|r| r.start <= s && e <= r.end))
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for l in body_edges {
        let key = (l.target.clone(), l.rel_type.clone());
        if out.contains(&key) {
            continue;
        }
        if body_edges
            .iter()
            .filter(|o| o.target == l.target && o.rel_type == l.rel_type)
            .all(inside)
        {
            out.push(key);
        }
    }
    out
}

// ------------------------------------------- declaring typed edges (#854)

/// The text `kb_add_link` appends to a node's body for one ADR-030 typed
/// link, on a line of its own: `[[DST?rel=REL&w=W][DST]]`, with `&c=C` when
/// a confidence is given. The one formatter for an appended typed link: the
/// editor's add-link path and the open-time repair ([`declare_edges`]) both
/// call it.
pub fn typed_link_line(dst: &str, rel: &str, weight: f64, confidence: Option<f64>) -> String {
    let mut query = format!("rel={rel}&w={weight}");
    if let Some(c) = confidence {
        query.push_str(&format!("&c={c}"));
    }
    format!("\n[[{dst}?{query}][{dst}]]")
}

/// One typed edge a body must declare.
#[derive(Debug, Clone, PartialEq)]
pub struct WantedEdge {
    pub dst: String,
    pub rel: String,
    pub weight: f64,
    pub confidence: f64,
}

impl WantedEdge {
    /// The weight and confidence the link grammar can carry: ADR-030's
    /// `[0, 1]`, a non-finite value read as absent (1.0), as `mae-org`
    /// reads them.
    fn unit(x: f64) -> f64 {
        if x.is_finite() {
            x.clamp(0.0, 1.0) + 0.0
        } else {
            1.0
        }
    }

    /// The `?query` that declares this edge on an existing link: `rel`, and
    /// `w`/`c` only where they are not the default.
    fn query(&self) -> String {
        let mut q = format!("rel={}", self.rel);
        let (w, c) = (Self::unit(self.weight), Self::unit(self.confidence));
        if w != 1.0 {
            q.push_str(&format!("&w={w}"));
        }
        if c != 1.0 {
            q.push_str(&format!("&c={c}"));
        }
        q
    }

    /// [`typed_link_line`] for this edge.
    fn line(&self) -> String {
        let c = Self::unit(self.confidence);
        typed_link_line(
            &self.dst,
            &self.rel,
            Self::unit(self.weight),
            (c != 1.0).then_some(c),
        )
    }

    /// Whether a link can declare this edge at all: its appended line,
    /// read alone, is exactly this edge. An external URL, or a target the
    /// link grammar cannot hold (`]`, `|`, `?`, `#`, a line break), cannot.
    pub fn is_declarable(&self) -> bool {
        let edges = edges_of_body(&self.line());
        matches!(edges.as_slice(), [e] if e.target == self.dst && e.rel_type == self.rel)
    }
}

/// What [`declare_edges`] did to a body.
#[derive(Debug, Clone, PartialEq)]
pub struct Declared {
    pub body: String,
    /// Edges declared by giving an existing untyped link to their target the
    /// relation.
    pub rewritten: usize,
    /// Edges declared by appending a [`typed_link_line`].
    pub appended: usize,
}

/// The link `raw` rewritten to carry `w`'s relation (and non-default weight
/// and confidence) in its query, in the form it was written in. `None` for a
/// link whose path already has a query, a fragment or a search option.
fn with_relation(raw: &RawLink, w: &WantedEdge) -> Option<String> {
    let (path, bar) = match raw.path.split_once('|') {
        Some((p, d)) => (p, Some(d)),
        None => (raw.path, None),
    };
    if path.contains(['?', '#']) || path.contains("::") {
        return None;
    }
    let mut text = format!("[[{path}?{}", w.query());
    if let Some(d) = bar {
        text.push('|');
        text.push_str(d);
    }
    if let Some(d) = raw.description {
        text.push_str("][");
        text.push_str(d);
    }
    text.push_str("]]");
    Some(text)
}

/// Whether two edge lists are the same, weights and confidences bit for bit.
fn same_edge_rows(a: &[EdgeRow], b: &[EdgeRow]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.0 == y.0
                && x.1 == y.1
                && x.2.to_bits() == y.2.to_bits()
                && x.3.to_bits() == y.3.to_bits()
        })
}

/// `body` changed so that it declares every edge of `wanted`, touching
/// nothing else: an untyped bracket link to an edge's target (`[[id:X][L]]`,
/// `[[X|L]]`, `[[X]]` -- one with no query, fragment or search option) is
/// given the relation (`[[id:X?rel=R][L]]`), each such link taking at most
/// one relation, in body order; an edge with no such link left is declared
/// by appending its [`typed_link_line`], as `kb_add_link` would. Prose,
/// every other link and every other edge are unchanged.
///
/// Checked, not trusted: the result must derive exactly the edges `body`
/// derives with those links' relations changed and the appended ones added
/// ([`edge_rows`] of both). Otherwise -- an edge that is not
/// [`WantedEdge::is_declarable`], a body whose end swallows an appended line
/// (an unterminated block) -- `None`, and the body is not changed.
pub fn declare_edges(body: &str, wanted: &[WantedEdge]) -> Option<Declared> {
    if wanted.is_empty() {
        return None;
    }
    let (doc, sem) = derive(body);
    let links = tree_links(&doc);
    let mut used = vec![false; sem.links.len()];
    let mut edits: Vec<Edit> = Vec::new();
    let mut appended: Vec<&WantedEdge> = Vec::new();
    // What each edge of the body becomes: (target, rel, w, c), by link index.
    let mut expected: Vec<Option<ParsedLink>> = sem
        .links
        .iter()
        .map(|l| is_edge(l).then(|| parsed_link(l)))
        .collect();
    for w in wanted {
        let slot = sem.links.iter().enumerate().find_map(|(i, l)| {
            let untyped = is_edge(l)
                && l.target == w.dst
                && l.fragment.is_none()
                && l.rel == mae_org::DEFAULT_REL
                && l.weight == 1.0
                && l.confidence == 1.0
                && l.attrs.is_empty();
            if used[i] || !untyped {
                return None;
            }
            let range = l.span.range();
            let raw = RawLink::read(links.get(&range.start), body.get(range.clone())?)?;
            let text = with_relation(&raw, w)?;
            Some((i, Edit { range, text }))
        });
        match slot {
            Some((i, edit)) => {
                used[i] = true;
                edits.push(edit);
                if let Some(Some(e)) = expected.get_mut(i) {
                    e.rel_type = w.rel.clone();
                    e.weight = WantedEdge::unit(w.weight);
                    e.confidence = WantedEdge::unit(w.confidence);
                }
            }
            None => appended.push(w),
        }
    }
    edits.sort_by_key(|e| e.range.start);
    let mut out = apply_edits(body, 0..body.len(), &edits);
    for w in &appended {
        out.push_str(&w.line());
    }
    let mut want: Vec<ParsedLink> = expected.into_iter().flatten().collect();
    want.extend(appended.iter().map(|w| ParsedLink {
        target: w.dst.clone(),
        display: w.dst.clone(),
        rel_type: w.rel.clone(),
        fragment: None,
        weight: WantedEdge::unit(w.weight),
        confidence: WantedEdge::unit(w.confidence),
        attrs: Vec::new(),
        span: None,
    }));
    let got = edges_of_body(&out);
    let same = same_edge_rows;
    same(&edge_rows(&got), &edge_rows(&want)).then_some(Declared {
        body: out,
        rewritten: edits.len(),
        appended: appended.len(),
    })
}

// ------------------------------------------------------------ ingest

impl KnowledgeBase {
    /// Walk `dir` recursively, parse every `.org` file, and insert both
    /// the file-level node (if it has `:ID:`) and any heading-level
    /// nodes (headings with their own `:PROPERTIES: :ID:` drawer).
    /// Existing nodes with the same id are overwritten. Returns counts
    /// for reporting to the user.
    pub fn ingest_org_dir(&mut self, dir: impl AsRef<std::path::Path>) -> IngestReport {
        let mut report = IngestReport::default();
        let mut seen_ids = std::collections::HashSet::new();
        for entry in walkdir::WalkDir::new(dir.as_ref())
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("org") {
                continue;
            }
            match std::fs::read_to_string(path) {
                Ok(content) => {
                    let nodes = parse_nodes(&content);
                    if nodes.is_empty() {
                        report.skipped_no_id += 1;
                        continue;
                    }
                    for mut node in nodes {
                        // `parse_nodes` only sees the file's text, not
                        // its own path, so it can never set this — must be
                        // stamped here, mirroring `ingest_org_file` (the
                        // watcher's single-file re-ingest path, which
                        // already does this correctly). Without it, every
                        // node picked up by the initial bulk directory
                        // scan has `source_file: None` forever (unless the
                        // file happens to be re-saved later, triggering
                        // the watcher path instead) — `help_edit_source`/
                        // `kb_node_source_file` then report "No source
                        // file" for a node whose file plainly exists.
                        node.source_file = Some(path.to_path_buf());
                        let id = node.id.clone();
                        if seen_ids.insert(id.clone()) {
                            self.insert(node);
                            report.indexed += 1;
                            report.ingested_ids.push(id);
                        } else {
                            report.read_errors.push(path.to_path_buf());
                        }
                    }
                }
                Err(_) => report.read_errors.push(path.to_path_buf()),
            }
        }
        report
    }

    /// Re-ingest a single file (for use by the watcher). Inserts every
    /// node found in the file (file-level + heading-level) and returns
    /// the list of upserted ids. Returns an empty vec if nothing parsed.
    pub fn ingest_org_file(&mut self, path: impl AsRef<std::path::Path>) -> Vec<String> {
        self.try_ingest_org_file(path).unwrap_or_default()
    }

    /// [`Self::ingest_org_file`], but an unreadable file is an error rather
    /// than a file that declares nothing: a caller that retracts what a file
    /// stopped declaring must not read a failed read (a file mid-write) as
    /// "every id removed".
    pub fn try_ingest_org_file(
        &mut self,
        path: impl AsRef<std::path::Path>,
    ) -> std::io::Result<Vec<String>> {
        let content = std::fs::read_to_string(path.as_ref())?;
        let nodes = parse_nodes(&content);
        let ids: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
        for mut n in nodes {
            n.source_file = Some(path.as_ref().to_path_buf());
            self.insert(n);
        }
        Ok(ids)
    }
}

#[cfg(test)]
#[path = "org_ingest_type_tests.rs"]
mod type_tests;
