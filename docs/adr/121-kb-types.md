# ADR-121: KB types are a declared schema layer over the one projection

**Status:** Proposed (design), 2026-11-28. Nothing here is built. Open decisions for the owner are
listed at the end. The content of the first native type is not fixed here. A separate structure
experiment decides it, and that experiment's measures become the type's acceptance tests (D13).
**Extends:** ADR-114 (declared kinds), a **prerequisite**: a type's kinds are ADR-114 vocabulary
entries, and the lossy kind enum cannot carry them. Also ADR-030 (inline typed links), ADR-112 D4/D6
(the parse depends on text and declared data, never on code; KB-carried code is a later, sandboxed
layer) and ADR-029 (the CRDT is truth and Cozo a projection).
**Relates to:** ADR-101 (structured edges and their review lifecycle), ADR-092 (one write path),
ADR-104 (a compiled catalog with reserved names), ADR-105 (KB ids), ADR-113 (review), ADR-116
(history), ADR-119 (web core listings), ADR-068 (cross-KB links as bridges), ADR-087 (stored
positions are bytes).
**Evidence:** `docs/research/121-kb-types-study.md`.

## Context

A MAE KB is nodes, properties and links. Whatever structure a team needs lives in conventions each KB
reinvents and in scripts that do not travel:
- which nodes are services;
- which properties a service must carry;
- which links mean "runs on" and which mean "depends on";
- what an index lists.

The owner asked (2026-11-28) for built-in KB types, some shipped natively and some declared by users,
as a first-class feature with "top-tier" traversal and search.

The study found that MAE already holds most of the substrate, partly dead:
- an inline typed-link grammar (ADR-030);
- a `rel_types` relation with inverses that nothing reads;
- a `node_types` relation whose required fields are all empty;
- seeded Datalog `views`;
- a health report;
- a `(kb-add-rel-type!)` primitive that cannot write.

Nothing is declared per KB, and nothing travels with one. Links inside property drawers are not
edges. Traversal is untyped and undirected. Federated search concatenates per-KB rankings. ADR-030's
inline form also turns out to break Emacs and org-roam: both read `id:x?rel=r` as the literal id
`x?rel=r`.

## Decision

### D1. A type interprets the projection; it never shapes it

A KB type is a schema that MAE reads **over** the one canonical projection: nodes, properties,
ADR-114 kinds, and the `links` relation derived by `Node::edges()`. A type adds no projector, no
derivation rule and no stored rows on nodes. Adopting a type, changing it or removing it therefore
never re-projects anything. It recomputes findings, views and query results, which are all derived.
Two peers on different type versions still hold the same graph, as ADR-112 D4 requires.

There is one consequence for the link grammar, decided in D5 independently of any type: property
links become edges for every KB, typed or not.

### D2. A type is data: an org note, never evaluated

A type is a node of kind `kb-type` inside the KB. It therefore replicates, keeps history (ADR-116),
exports, and passes review (ADR-113) like any node. Its structure is org that mae-org reads in the
editor, the daemon and the browser:
- one headline per kind, relation, facet, view, check and test;
- each declaration's fields in the headline's property drawer;
- list-valued fields, such as a kind's properties, in an org table under the headline, read through
  the one table derivation. That derivation moves from `crates/scheme` into mae-org, beside its
  link view, so the editor, the daemon and the browser read tables through it. Org's special rows
  (`/ # ! $`) are refused in a type note, never interpreted.

```org
#+title: Service map
:PROPERTIES:
:ID: type:service-map
:KIND: kb-type
:TYPE_VERSION: 1
:END:
* Kind service
:PROPERTIES:
:DECL: kind
:NAME: service
:FACET_LAYER: layer:services
:END:
| property | required | value          |
|----------+----------+----------------|
| status   | yes      | ref(lifecycle) |
| owner    | yes      | ref(team)      |
* Vocabulary lifecycle
:PROPERTIES:
:DECL: kind
:NAME: lifecycle
:VOCABULARY: closed
:END:
** Planned
:PROPERTIES:
:ID: lifecycle:planned
:ORDER: 1
:END:
** Active
:PROPERTIES:
:ID: lifecycle:active
:ORDER: 2
:END:
* Relation depends-on
:PROPERTIES:
:DECL: relation
:NAME: depends-on
:INVERSE: dependency-of
:DOMAIN: service
:RANGE: service
:CARDINALITY: 0..n
:RULES: acyclic
:END:
```

Nothing in a type is evaluated. mae-scheme gets read and write primitives over the same data:
`(kb-type NAME)` returns it as an association list, and a `define-kb-type` helper writes the note
through the write path. The note stays the truth, and Scheme is a way to author it.

### D3. Native types are a frozen, versioned catalog; a KB pins what it uses

- **Native types** compile into the binary as a catalog with reserved names (ADR-104), each version
  frozen (ADR-114 D5's `mae-builtin/N` rule). A release that changes a native type adds a version and
  never edits one.
- **Adopting** a type: a KB's `kb-type` note names it (`:EXTENDS: native:service-map@1`) or declares
  its own.
- **Extending** a type adds kinds, relations, facets, views, checks and tests.
- **Overriding** an inherited declaration is an explicit `:REPLACES:` entry naming it, and MAE
  reports it. An override is never silent shadowing (ADR-104 records why silent shadowing misleads).
- A KB may hold several types, provided their names do not clash. A clash is a declaration error,
  shown where the type is edited, resolved by ADR-114 D3's tiered precedence, and never by insertion
  order.

### D4. Kinds carry property schemas; reuse is structural, never behavioural

A type's kinds are ADR-114 vocabulary entries: id, labels, aliases, and at most one behaviour class.
Each also carries a property schema, one row per property:
- **name**: a property key;
- **required**: yes or no;
- **value type**: `string`, `int`, `date`, `bool`, `pattern(…)` or `ref(KIND)`. A `ref` written as an
  id link is also an edge (D5); written as a bare id or a label, it is a typed reference (D5.8);
- **cardinality**: for a `ref`, with a declared separator when one property holds several values.

**Vocabularies are kinds, and each value is a node** (owner's decision, 2026-11-28: a value can then
be transcluded, linked and given its own facts, such as a release's end-of-support date). There is
no `enum(…)` value type. An enumerated property is a `ref` to a vocabulary kind:
- a value node is a file node or a headline node with an `:ID:`, so a small vocabulary stays one
  editable file;
- a property may hold the value's id, a link to it, or its label. A label resolves through ADR-114
  D3's match key over the vocabulary's ids, labels and aliases: an id beats a label, a label beats
  an alias, and a tie is `ambiguous`. Nothing is picked by insertion order;
- `:VOCABULARY: closed` means only accepted values count. `open` means a value that is not yet there
  may be proposed as a new value node (see Authoring), and until the owner accepts it, uses of it are
  reported as `unaccepted-value`;
- **facets** are vocabularies whose value nodes carry an `:ORDER:` when the facet is ordered. A kind
  states its facet values (`:FACET_LAYER: layer:services`): a facet value is implied by the kind,
  not set per note, and a note never holds two values of one facet;
- a native type ships its closed vocabularies (layers, lifecycle stages) as value nodes in the
  type's catalog entry, frozen with its version.

**Keys inside tables** (a key-value table's `Field | Value` rows) compare through ADR-114 D3's
function (NFC, then case fold). Table keys may be non-ASCII, unlike drawer keys
(`node_property.rs`).

A kind may `:INCLUDES:` another kind's property schema, which copies the rows. It does not inherit
behaviour or class, so ADR-114's rejection of kind inheritance stands. "Every `vm` is also a `host`"
is a query-only grouping (ADR-114's deferred `broader`), not inheritance.

### D5. Typed links: two authored forms, one projection, and a position on every edge

1. **Property form (new, recommended for structural relations).** Every KB link in a property value
   projects as an edge. The relation is the property key, folded through the relation match key
   (D5.4). The edge's `origin` is `property`.

   ```org
   :DEPENDS_ON: [[id:svc:payments][payments]] [[id:svc:catalog][catalog]]
   ```

   The form stays readable as text in Emacs and org-roam, and org-roam indexes these links by
   default (since 2.2). It shows cardinality at a glance, and the fact lives on the node it describes.
   Keys excluded from edges: `ROAM_REFS` (as org-roam excludes it), and the reserved keys of
   `node_property.rs`.
2. **Inline form (ADR-030, unchanged).** `[[id:x?rel=depends-on][x]]` is for relations stated in
   prose. Its `origin` is `body`. The ADR records that Emacs cannot follow it.
3. **The edge row** gains:
   - `origin`: `body` or `property`;
   - `span`: the byte range of the link in the node's org source, so a finding can cite a line;
   - `attrs`: the ADR-030 attributes, currently parsed and dropped;
   - `display`, currently written empty.

   This extends the one derivation (`Node::edges` → `derived_links`). It is not a second projector,
   and it bumps `DERIVATION_VERSION`.
4. **Relation match key.** Relation names compare through a fold: ASCII lower-case, with `_` and `-`
   equal. `DEPENDS_ON`, `depends_on` and `depends-on` are therefore one relation. The declared name is
   the canonical spelling.
5. **What a relation declares:** name, inverse, direction (directed or symmetric), domain kinds,
   range kinds, cardinality per end, and rules from a closed set (D6).
6. **Inverses are query-time equivalence, never stored twice.** `:HOSTED_ON:` written on the guest
   and `:HOSTS:` written on the host are one fact. Writing both is allowed. A contradiction between
   them is a finding.
7. **Machine-authored typed edges** are ADR-101 structured edges with provenance and review. A type
   never makes a machine write into prose.
8. **A bare id in a property is a typed reference, read by the type and never projected.** Authors
   and generators often write `:TO: svc:payments` rather than a link. Projecting bare values as edges
   would guess. An id-shaped value can be an external identifier (a VM or provider resource id), so
   the projection would mint false edges. Projecting only the keys a type declares would let the
   type shape the graph (D1). Instead:
   - a property declared `ref(KIND)` whose value is a bare id is a **typed reference** that the type
     layer reads at query time;
   - D8's traversal core walks the union of `links` edges and typed references, and labels each
     result step with its source;
   - checks apply to references as they do to edges (`dangling`, `range`, `cardinality`);
   - the `links` relation and every type-unaware surface (backlinks, the graph view, Emacs) do not
     see a reference until it is written as a link;
   - a `ref-form` check reports each bare reference, and migration (D11) proposes rewriting it as
     `[[id:…]]` through the write path, so a KB moves to links by review, never silently.

   A multi-valued property (several refs or enum values in one value) declares its separator in the
   kind's property schema, because a MAE property holds one string.
9. **Tables a type declares are read as fields and records, at query time, like references.** A type
   may declare a table under a kind, by `#+NAME` or headline path:
   - a **field table** (`Field | Value` rows) holds more fields of the note, typed by the kind's
     schema;
   - a **record table** holds repeated records. Its column schema names each column's value type,
     and it either belongs to one note (a service's port list) or is a register (one row per item,
     with the item's id in a declared column).

   Records in a register are addressable: a reference to `decision:x` may resolve to a register row.
   Checks and traversal read records; the `links` relation does not, for the same reasons as D5.8.
   Migration may propose promoting register rows to nodes, which this ADR recommends for any item
   that is referenced often.

   References made in prose by naming an item (`decision:x` in a sentence) are not read in the first
   version. Writing them as links is the recommended form, and a declared mention pattern is
   deferred.

### D6. Checks are declarations from a closed vocabulary, compiled by MAE to read-only queries

A shared type holds no Datalog and no Scheme: either would be KB-carried code, ADR-112 D6 layer 3,
which needs a sandbox and owner signing that do not exist. Checks are parameterised instances of a
closed set. A check applies to properties, field-table cells, record-table cells and headings alike.

The set was tested against a real model KB's whole rule inventory, about forty rules across eleven
scripts. Every rule mapped to a check type below, or is listed as local.

- **Presence**
  - `required`: a property, field or cell is present;
  - `has-heading`: a heading path exists in the note (template sections);
  - `one-of`: exactly one of several property groups is present;
  - `identified-by`: an ordered list of identity tuples. At least one tuple is fully present; the
    first present one is the identity, unique KB-wide across every kind that uses it, and the others
    corroborate. A conflict between tuples is `id-conflict`.
- **Values**
  - `value-type`;
  - `pattern`: a regular expression, run by a linear-time engine with a size limit;
  - `in-vocabulary`: a reference resolves to an accepted value of its vocabulary;
  - `value-in-when`: a conditional set, such as "if cell A is X, cell B is one of S";
  - `fresh`: a dated value is within its declared validity.
- **References**
  - `cardinality`, `domain`, `range`;
  - `dangling`: a target that does not exist;
  - `unresolvable`: a target in a KB that is unavailable or not accessible, which is never reported
    as dangling;
  - `ref-form`: a reference written as a bare id or label rather than a link (D5.8);
  - `inverse-consistent`: both directions are written, and they agree;
  - `agrees-with`: a value stated in one place equals the value at its declared home (a state
    written in a page equals the state in its register row).
- **Uniqueness**
  - `unique`: over a property or a tuple, scoped to a kind, several kinds or the KB, with exceptions
    named by a declared relation ("unless marked equal to another").
- **Graph** (over relation sets, with D8's path spec)
  - `acyclic`;
  - `order`: over an ordered facet, `not-up` (the target's order ≤ the source's) or `max-span N`;
  - `forbidden-path`: no path from a source set to a target set, except allowlist entries. Each
    entry is a node with a reason;
  - `reachable-from`: every node of a set is reachable from a root;
  - `covers`: the set reached through a relation contains the set a selector names.
- **Declarations**
  - `kind-declared`: ADR-114 strict mode.

MAE compiles each to a bounded, read-only query. A graph check that exceeds its budget reports
`not-evaluated`. It never passes silently. A new check type is a MAE release, as a new SHACL core
constraint is a spec revision.

**Local only, never in a shared type:**
- a check that compares a page with what its generator produces;
- heuristics over prose (a structured state against wording in the body);
- text-pattern detectors.

These run in the user layer, at the privileged tier that `(kb-raw-query)` already requires. The
shared fix for a prose heuristic is to make the claim structured, which turns it into `agrees-with`.

A **finding** is `{check, class, severity, kb, node, location, message, related}`, shaped after a
SHACL validation report.
- **Location:**
  - for an edge, a reference or a cell, its byte span;
  - for a property, its key;
  - for a heading, its path.
- **Line and hash:** a finding's line and its hash (SHA-256 of the line's UTF-8 bytes, without the
  newline) are computed at report time:
  - in an attached KB (ADR-110), from the source file on disk;
  - in a native KB, from the stored text. MAE re-renders a property drawer from the property map, so
    a drawer line's hash is defined over that rendering. This ADR documents that a hand-formatted
    drawer and its rendering can differ.
- **Surfaces:** a findings buffer, an MCP tool and a Scheme primitive all read one report.
- Findings are derived and never written into nodes.

### D7. Views are derived; storing one is opt-in and single-writer

A view is a selector plus grouping, sort and a template name:
- the selector draws on kinds, facet values, relations and traversals from the D8 path spec;
- the template renders in the editor (a buffer), in the web core (an ADR-119 listing component) and
  in export.

Views are not stored in node text, so "never hand-edited" holds by construction. A materialised copy
(for Emacs readers or a plain-git export) is opt-in per view:
- it lives in a delimited region of one designated note;
- one writer produces it: the daemon, or the single editor when `daemon_mode = off`;
- each regeneration is one edit group.

Regeneration by every peer is forbidden, because concurrent regenerations interleave in one `YText`.
Stored copies are in the first version: KBs read from files (git, PDF exports, Emacs) need their
indexes on disk.

### D8. Typed traversal is one core, with parity across surfaces

A **path spec** is relations (inverse-resolved), a direction, a depth bound, kind and facet filters,
and an optional KB scope. One core in `mae-kb` (`graph_query.rs`) evaluates it over the store query
layer and returns:
- **paths**, not endpoints (today's `shortest_path` returns only `[from, to]`);
- **reachable sets**;
- **cycles**, as strongly connected components over a relation set;
- **impact**, the reverse closure.

The core is reached through a Scheme primitive, an MCP tool and a command (principle #3). A backend
that cannot see relation types (today's in-memory `KnowledgeBase`) **refuses** a typed path spec and
never answers it untyped. The choice between a Rust walk and Cozo recursive rules is made by
measurement on the real function, not assumed.

### D9. Search uses the structure as filters first; ranking changes wait on a measured study

- **Filters (deterministic, no tuning):** kind or class, facet values, property values, "within the
  typed neighbourhood of node N" (a D8 reachable set) and KB.
- **Federated ranking** fuses per-KB result lists by rank (reciprocal rank fusion, which ADR-061 F2
  already uses) instead of concatenating them. It does not merge them by score: the per-KB rankers
  (Tantivy BM25, and the in-memory term scorer) produce scores that cannot be compared. This is a
  prerequisite for any cross-KB rank claim.
- **Ranking priors** may be declared per kind, but they default to neutral (1.0). A non-neutral
  default ships only with the measured study (D13) that justifies it.
- **Glossary synonyms** (query expansion from a declared `abbreviates`/`synonym-of` relation) come
  after that study.

### D10. Federation: KB-qualified targets, resolved at query time

- A cross-KB link may name its KB with the ADR-030 attribute `kb=<kb-id>` (ADR-105 ids), which the
  grammar already preserves: `[[id:svc:payments?kb=4f1c…][payments]]`. An unqualified target
  resolves in its own KB first, then across the federated KBs the reader can see.
  - The qualifier is optional. It is required only when an id resolves in more than one KB: an
    unqualified target that does is reported `ambiguous-target`, never resolved by KB order.
  - UUID ids rarely need it; namespaced ids often do (two KBs that both carry one standard's
    controls under the same prefix).
- Whole-KB copies (a test store seeded from another KB, an offline copy) share ids on purpose.
  Federating two KBs with the same instance identity is refused.
- A type spans several KBs when each pins the same type version. A KB whose pin differs is reported,
  not reconciled.
- Resolution happens at query time, per hop, under the reader's access to each KB (ADR-117). A target
  the reader cannot see is `unresolvable`, which is no existence oracle (ADR-115's rule).
- A shared cross-KB edge index is deferred, with ADR-102's escalation rule: build one only if the
  structure experiment's cross-KB cost misses a stated bar. The proposed bar, until the experiment
  measures it:
  - a typed traversal of depth ≤ 3 across the federation, p95 < 200 ms at about 3,500 nodes in two
    to eight KBs;
  - a faceted view, p95 < 500 ms.

  These are benchmarks, never gating tests.

### D11. Versions are immutable; adoption and change propose, never rewrite

- A type version is immutable. A KB pins it, so a type that adds a required property is a new
  version.
- When a KB moves to the new version, MAE reports nodes that lack the property as `required`
  findings. It never writes a default.
- Migration is driven by **declared classifier rules** that produce **proposals**. The signals are
  file path, existing `:KIND:` or role, id prefix, a field-table value, tags, title pattern and
  heading presence. Rules apply in declared order, and the first that matches wins.
  - A node no rule places goes into a reported **residue** for a human. It is never guessed. In the
    measured publication KB, path alone placed 98.6% of nodes; the residue was its top-level hub
    pages.
  - Proposals are applied as follows:
  - kind and property proposals are reviewed and applied as one revertible edit group through
    ADR-092's write path (ADR-114 D6's precedent);
  - edge proposals are ADR-101 `pending` structured edges.
- Nothing is applied without review, and a rejected proposal is recorded so it is not proposed again.

### D12. Editing a type is the owner's act (principle #16)

A type's checks bound what an agent's edits get flagged for. A check the agent can delete bounds
nothing. In a shared KB:
- creating, editing or retiring a `kb-type` note takes the Owner role (ADR-018), enforced where
  writes are authorised, as ADR-114 D2 already requires for the kind vocabulary;
- an agent may propose a type change for review (ADR-113) and never apply one;
- strict mode, which refuses a write that a check would flag, is the owner's per-KB opt-in, and it
  is set per writer class:
  - the recommended setting refuses for machine writers (an agent principal, ADR-117 Amendment 1's
    definition, and generators running through the agent surface);
  - for people, it writes and reports the finding.

  A KB whose files live in git may also gate commits on the findings report. That gate is the
  project's own tooling, outside MAE.

### D13. A type ships with its usability tests, and MAE runs them

A type's test headlines are **tasks**: `{id, audience, purpose, question, query, targets, source}`.
A declared share of tasks is **held out**: used to judge a structure, never to tune it.

The runner measures:
- **navigation success**: a target reached from the entry point within a hop budget (default 6),
  following links and generated views only;
- **direct success**: success without revisiting a node, tree testing's "direct";
- **first choice**: the first hop lies on a shortest path to a target;
- **search**: the first target's rank for `query`, reported as MRR and success@3.

These are deterministic numbers over a fixed corpus, so they can pin regressions. Timings are
benchmarks and never gate. A human tree test is documented as a protocol, not automated.

The structure experiment's tasks become the first native type's acceptance tests, in this format.

### D14. Authoring: one flow, one core, every surface

Every surface asks in its own way and produces the same thing. The surfaces are the AI helper, the
browser editor, Scheme and the editor. One core in `mae-kb` does the work, reached as a Scheme
primitive (`(kb-propose-node KIND FIELDS)`) and an MCP tool, and the forms and capture templates
are generated from the kind's schema. The core:

1. **Choose the kind**, from the KB's types.
2. **Identify first:** asks the kind's `identified-by` tuples and looks them up before anything is
   written, so a duplicate is caught at creation. The lookup is advisory: two peers can still create
   the same thing concurrently, and `identified-by` then reports it.
3. **Populate:** vocabularies offer their accepted values, nearest first (match key, then fuzzy,
   then aliases). A reference picker is filtered by the range kind and facet.
4. **Propose a new value** in an `open` vocabulary as a new value node with its required facts. The
   instance may use it at once, and `unaccepted-value` reports it until the vocabulary's owner
   accepts it.
5. **Place:** the note's facets and the views that show it are computed from its kind. An override
   records its reason.
6. **Review:** the result enters as a proposal, the checks run on it, and the owner accepts. No
   surface has a private path, and the AI helper never accepts its own proposal (D12).

Out of scope here:
- an AI helper's probes of live systems (read-only, declared targets, logged session);
- the browser editor's forms, which are ADR-100's surface;
- any visualisation of typed KBs (below).

### Visualisation is a separate decision

A stacked "floors" view of a typed KB (one floor per ordered facet value, each a 2D layout) belongs
to the web core's graph module (ADR-119). It gets its own ADR, owned by ADR-119's owner, after the
web core's hierarchical-view work. **This ADR owes that view one read contract, and it is the only
seam between them.** Neither side edits the other's files.

`mae_kb::types::floor_model(kb, type, facet) -> FloorModel`, served by the web core as JSON under the
KB's ordinary access check (ADR-119: authorized per request, derived per KB and view):

- `floors`: the facet's value nodes in `:ORDER:`, each `{id, label, order}`;
- `nodes`: each node of the type's kinds, `{id, kind, floor, facets, kb}`. `floor` is the node's
  value of that facet (implied by its kind, D4), or absent for kinds outside the facet, such as
  aspect kinds. A node never has two floors;
- `crossing`: the relations the type marks `:CROSSES_FACET: <facet>`, each `{name, inverse}`. Their
  edges and references are fetched on demand through D8's path spec, never shipped whole;
- `overlays`: the kinds and relations the type marks `:OVERLAY:`, each `{name, kinds, relations}`;
- `unresolvable`: the count of cross-KB targets the reader cannot see, per floor, with no ids (D10:
  no existence oracle).

The contract is versioned (`floor_model/1`), and the view ignores fields it does not know. Its
golden fixtures are generated from a test KB in `mae-kb` and checked in beside the web core's
tests. A change to the shape changes the fixtures in the same PR. The layout, camera and rendering
are entirely the view's own.

## First version

Owner's scope cut, from the first real user:
- **In:** D1, D2, D4, D5 (with D5.8 and D5.9), D6 (the full list above), D8, D11, D13 and D14's
  core, plus one native type and computed views with one stored index (D7).
- **Deferred:**
  - D3's catalogue beyond one native type;
  - D7 beyond that one stored index;
  - D9 beyond filters;
  - D10, until the structure experiment's sharded architectures need it;
  - D12's daemon enforcement: the first cut refuses in the editor, documented as not a boundary.

## Consequences

- **Prerequisites.** ADR-114's D1 and D3 (kinds stored as written, one match key) must land first.
  The per-KB declaration store that ADR-112 D4 and ADR-114 D2 assume becomes concrete here: it is the
  KB's `kb-type` and vocabulary notes.
- **The dead type system is retired.**
  - `rel_types` and `node_types` become the projection of the pinned types plus `mae-builtin`.
  - `(kb-add-rel-type!)` is removed or rewritten to write a type note. Today it enqueues an
    unregistered command and writes nothing.
  - The seeded relation list becomes native type data.
- **Graph change.** Property links become edges in every KB. That is a stored-data change: counts
  are measured on copies of real KBs before release, with a rederive through `rederive.rs`.
- **Emacs interop improves** for KBs that adopt the property form. KBs that keep the inline form
  keep its Emacs cost, which is now documented.
- **No new trust surface.** A shared type cannot run code. The privileged user layer is unchanged.

## Rejected

- **A second projection** for typed links (a relation table, or edges computed per type): two
  truths about one graph.
- **Raw Datalog or Scheme in shared types:** KB-carried code without a sandbox (ADR-112 D6).
- **Types that rewrite the graph** (declared-only property edges): every type edit becomes a
  re-projection, and peers on different versions disagree. This is open decision 1 below, because
  ADR-112 D4's text allows it.
- **Generated index notes written by every peer:** CRDT interleaving and history noise.
- **Kind inheritance of behaviour:** rejected in ADR-114. Only property-schema inclusion is kept.
- **YAML descriptors beside the notes** (Backstage): in MAE the note is the descriptor.

## Phases (each starts with a test that fails)

- **T0:** ADR-114 D1/D3. Edge rows gain `origin`, `span`, `attrs` and `display`. Retire
  `(kb-add-rel-type!)` (#1060).
- **T1:** Property links become edges, with a `DERIVATION_VERSION` bump. Counts are measured on
  copies of real KBs.
- **T2:** The `kb-type` note reader, the native catalog, pinning, and the Scheme read and write
  primitives. Vocabularies are value nodes, label resolution goes through the match key, and field and
  record tables are read through mae-org's one table derivation (which moves out of `crates/scheme`
  first).
- **T3:** Checks and findings: the closed vocabulary, one report, and parity across the buffer, MCP
  and Scheme.
- **T4:** The typed traversal core: paths, cycles and impact. The in-memory backend refuses a typed
  spec.
- **T5:** Derived views in the editor and the web core, and opt-in single-writer materialisation.
- **T6:** Search filters and a merged federated ranking. The ranking study runs on D13's runner.
- **T7:** KB-qualified targets and cross-KB checks under access control.
- **T8:** Classifier rules and reviewed proposals.
- **T9:** The usability-test runner, if T6 has not already built it.
- **T10:** D14's authoring core (`kb-propose-node`, the MCP tool, the schema export for forms and
  capture templates, with golden fixtures for the browser editor's renderer). It needs open
  decision 6 settled.
- **T11:** The `floor_model/1` read contract and its golden fixtures, for the floors view's ADR.

## Adversarial tests (principle #14)

- **Round trip:** a node with property-form and inline typed links survives org → store → org byte
  for byte, and yields the same edges on three peers.
- **Emacs:** a property-form KB opened by org-roam (the ADR-112 oracle harness) resolves every typed
  target.
- **D1's invariant:** adopting, editing or removing a type leaves the `links` relation and the CRDT
  state vector unchanged.
- **Determinism:** two peers with different pinned type versions hold the same graph.
- **No silent untyped answer:** a typed path spec over the in-memory backend is refused.
- **No existence oracle:** a cross-KB target the reader cannot access is `unresolvable`, and that is
  indistinguishable from an unavailable KB.
- **Principle #16:** an agent session cannot delete or weaken a check in a shared KB, on any surface.
- **Migration:** a type that adds a required property writes nothing to any node, and a rejected
  proposal is not proposed again.
- **Falsification:** each check kind is shown to fire on a crafted violation and to stay silent on its
  near miss.

## Open decisions for the owner

1. **Property links: all properties, or declared keys only?** This ADR recommends all properties
   (org-roam's default, with its `ROAM_REFS` exclusion), because it keeps D1: types never shape the
   graph. ADR-112 D4 permits declared node rules, so the stricter reading is also consistent with
   it.
2. **Relation names.** Is the `_`/`-` fold (D5.4) acceptable? MAE's seeds use `_`, ADR-030's examples
   use `-`, and property keys are commonly `UPPER_SNAKE`.
3. **Where owner-only enforcement of `kb-type` notes lands first:** the daemon's write authorisation
   (with ADR-117), or an editor-side refusal as a first cut that is documented as not a boundary.
   The first user proposes the editor first.
4. **Bare-id references (D5.8):** should references be read in place (this ADR's recommendation, so
   existing KBs work at adoption), or should adoption require rewriting them as links first?
5. **Draft requirement R3 asked for kind inheritance.** This ADR keeps ADR-114's rejection and offers
   `:INCLUDES:` (property schemas only) instead. The first user agrees.
6. **What a proposed node is.** D14 and open vocabularies need nodes that exist but are not yet
   accepted. MAE has no such state today: ADR-113's review publishes revisions of nodes that are
   already live, and ADR-101's `pending` applies to edges only. The options:
   - an ADR-113 draft that has never been approved, which only works in KBs with review on;
   - a reserved lifecycle property set by the core and cleared only by the owner's acceptance;
   - a separate proposals area outside the KB's nodes.

   This ADR leans to the reserved property, as the smallest change that works in every KB. It needs
   the owner-only clearing rule of D12. The first user agrees and adds what a proposed node must
   do:
   - **visible everywhere, with a clear marker**, so authors find it instead of creating a
     duplicate;
   - **excluded by default** from active counts, from views that list accepted content, and from
     published output (the ADR-119 export, and ADR-113's published view);
   - **references to it reported** as `unaccepted-value`, or as `unaccepted-target` for a non-value
     node;
   - **acceptance recorded as an act**, with who and when. In a daemon KB that is ADR-113's signed
     event log. Without a daemon it is the node's history entry (ADR-116), which records the editor
     but proves nothing against a writer who controls the store. The ADR says so;
   - **rejection kept**: a rejected proposal stays as a rejected record with its reason, so the same
     value is not proposed again (D11's rule, applied to nodes).
