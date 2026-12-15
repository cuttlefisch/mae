# ADR-121: KB types are a declared schema layer over the one projection

**Status:** Proposed (design), 2026-11-28. Nothing here is built.
- The owner's six decisions are recorded as decided (2026-11-28, see the end).
- The first adversarial review's findings are answered in the review record at the end. A second,
  smaller batch on the web core's seams is still to come.
- The first native type's content is not fixed here. A separate structure experiment decides it,
  and its measures become that type's acceptance tests (D13).

**Extends:** ADR-114 (declared kinds), a **prerequisite**: a type's kinds are ADR-114 vocabulary
entries, and the lossy kind enum cannot carry them. Also ADR-030 (inline typed links), ADR-112 D4/D6
(the parse depends on text and declared data, never on code; KB-carried code is a later, sandboxed
layer) and ADR-029 (the CRDT is truth and Cozo a projection).
**Relates to:** ADR-101 (structured edges and their review lifecycle), ADR-092 (one write path),
ADR-104 (a compiled catalog with reserved names), ADR-105 (KB ids), ADR-113 (review), ADR-116
(history), ADR-117 (access), ADR-119 (web core), ADR-100 (browser edit surface), ADR-068 (cross-KB
links as bridges), ADR-087 (stored positions are bytes).
**Evidence:** `docs/research/121-kb-types-study.md`; the first-version test KB in
`shared/kb/tests/fixtures/kb-types/`.

## Context

A MAE KB is nodes, properties and links. Whatever structure a team needs lives in conventions each KB
reinvents and in scripts that do not travel:
- which nodes are services;
- which properties a service must carry;
- which links mean "runs on" and which mean "depends on";
- what an index lists.

The owner asked (2026-11-28) for built-in KB types, some shipped natively and some declared by users,
as a first-class feature with "top-tier" traversal and search. Multi-KB integration and views were
named as important for the first version.

The study found that MAE already holds most of the substrate, partly dead:
- an inline typed-link grammar (ADR-030);
- a `rel_types` relation with inverses that nothing reads;
- a `node_types` relation whose required fields are all empty;
- seeded Datalog `views`;
- a health report;
- a `(kb-add-rel-type!)` primitive that cannot write (#1060).

Nothing is declared per KB, and nothing travels with one. A KB has no identity of its own that
survives a copy or a clone: the registry's id is per machine, the store's `instance_id` is per store
file, and ADR-105's `kb_id` exists only once a KB is shared. Links inside property drawers are not
edges. Traversal is untyped and undirected. Federated search concatenates per-KB rankings. ADR-030's
inline form breaks Emacs and org-roam: both read `id:x?rel=r` as the literal id `x?rel=r`.

## Decision

### D1. A type interprets the projection; it never shapes it

A KB type is a schema that MAE reads **over** the one canonical projection: nodes, properties,
ADR-114 kinds, and the edges derived by `Node::edges()`. A type adds no projector, no derivation
rule and no stored rows on nodes. Adopting a type, changing it or removing it therefore never
re-projects anything. It recomputes findings, views and query results, which are all derived. Two
peers on different type versions hold the same graph, as ADR-112 D4 requires. This invariant covers
every node except the type note's own nodes (its vocabulary values), which arrive and leave with it.

**Property edges live in their own relation, so the default reading of the graph is unchanged by
construction.** D5 makes property links edges in every KB. The one derivation writes them to
`prop_links`, a sibling of `links` with the same shape, and never to `links` (D5.4). Reads go as
follows:
- **A surface that knows nothing about types** (backlinks, the graph view, the health report's
  hubs, orphans and broken links, any in-degree prior in search) reads `links`, as today. For a KB
  with no pinned type it is therefore unchanged by T1.
- **In a typed KB, the default reading** is `links` plus the `prop_links` rows whose relation a
  pinned type declares (inverses included).
- **The option `kb_show_property_edges`** (`declared` by default, or `all`) shows the rest on
  request.

Without this, a KB whose drawers carry template or document links would see those targets become
its largest hubs on upgrade, with nothing on those surfaces saying an edge came from a property.

**The union is set semantics.** A reader that combines `links` and `prop_links` (typed reading,
`all`, type-aware checks, traversal) treats a `(src, dst, rel)` found in both as **one fact**. The
same relation written in the body and in a drawer is deduplicated, and both origins keep their
`link_meta` rows (D5.4). `cardinality`, `inverse-consistent` and every count therefore count facts,
never origins. Relations compare through D5.5's match key before deduplication.

### D2. A type is data: an org note, never evaluated

A type is a node of kind `kb-type` inside the KB. It therefore replicates, keeps history (ADR-116),
exports, and passes review (ADR-113) like any node. Its structure is org:
- one headline per kind, vocabulary, relation, check, view and test;
- each declaration's fields in the headline's property drawer;
- list-valued fields in an org table under the headline. Tables are read through the one table
  derivation, which moves from `crates/scheme` into mae-org beside its link view, so the editor, the
  daemon and the browser read tables the same way. Org's special rows (`/ # ! $`) are refused in a
  type note, never interpreted.

An org table splits cells on `|`, so a pattern that needs alternation is written with Org's `\vert`.
A closed list of values is a vocabulary (D4), never an alternation.

```org
* Kind service
:PROPERTIES:
:DECL: kind
:NAME: service
:FACET_LAYER: layer:service
:END:
| property | required | value          | location | form |
|----------+----------+----------------+----------+------|
| status   | yes      | ref(lifecycle) | drawer   | link |
| name_id  | yes      | pattern(^[a-z][a-z0-9-]*$) | drawer | |
#+NAME: labels
| property | lang | label  | help                      |
|----------+------+--------+---------------------------|
| status   | en   | Status | Where the service is in its lifecycle |
| status   | es   | Estado | En qué punto de su ciclo de vida está |
* Vocabulary lifecycle
:PROPERTIES:
:DECL: kind
:NAME: lifecycle
:VOCABULARY: closed
:FACET: ordered
:END:
** Planned
:PROPERTIES:
:ID: lifecycle:planned
:ORDER: 1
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

Nothing in a type is evaluated. Selectors and conditions are a small declared grammar (D6.1), not
code. The type note's reader, the schema export and the composition rules (D14) live in a pure
crate with no I/O, `mae-kbtypes`, so the editor, the daemon and the browser run the same code. It
depends on mae-org and on `mae-names` only. `mae-names` holds ADR-114 D3's one caseless key
(`fold_key`), moved out of mae-sync, which re-exports it, so the pure crate needs neither the CRDT
crate nor Unicode case-folding data in mae-org's WASM. The key is stored identity, so its Unicode
crates are pinned exactly and its keys are pinned in tests. mae-scheme gets read and write primitives over the same data: `(kb-type
NAME)` returns it as an association list, and a `define-kb-type` helper writes the note through the
write path.

### D3. Native types are a frozen, versioned catalog; a KB pins what it uses

- **Native types** compile into the binary as a catalog with reserved names (ADR-104), each version
  frozen (ADR-114 D5's `mae-builtin/N` rule). A release that changes a native type adds a version and
  never edits one.
- **Adopting** a type: a KB's `kb-type` note names it (`:EXTENDS: native:service-map@1`) or declares
  its own.
- **A pinned version the binary does not have is a declaration error.** Type features (checks,
  views, typed traversal, authoring) are refused for that KB, and the report says why. Nothing falls
  back to an older version or to no type.
- **Extending** a type adds kinds, vocabularies, relations, checks, views and tests. **Overriding** an
  inherited declaration is an explicit `:REPLACES:` entry, reported. It is never silent shadowing.
  The entry sits on the overriding declaration and names the extended type whose declaration of
  that name it replaces, as a pin (`:REPLACES: native:service-map@1`). A `:REPLACES:` that names no
  extended type, or one with no such declaration, is a declaration error.
- A KB may hold several types, provided their names do not clash. A clash is a declaration error,
  resolved by ADR-114 D3's tiered precedence, never by insertion order. Declaration names are the
  id tier, so two types declaring one name tie, and the name resolves to nothing.
- **Every name a declaration uses resolves:** each kind in `ref(…)`, a domain or range, an
  `:INCLUDES:` entry, and a facet, its value or its relation. The KB's own types, with what they
  extend, come first. Then the types of the KBs it ties to or is tied from (D10, D16), supplied
  under access. Those only resolve names and are never merged into the KB's schema. A map may
  therefore name its tied type's `procedure` as the domain of `covers`. A name nothing declares is
  a declaration error, so a typo is never silently untyped.

### D4. Kinds carry property schemas; vocabularies are kinds; facets are implied or derived

**Property schema.** A type's kinds are ADR-114 vocabulary entries: id, labels, aliases, and at most
one behaviour class. Each also carries a property schema, one row per property. **Row order is
display order.** The columns are:
- `property`: a key;
- `required`: yes or no;
- `value`: `string`, `int`, `date`, `bool`, `pattern(…)` or `ref(KIND)`;
- `location`: `drawer` or `table:NAME`. **Every property has exactly one location.** Absent, it is
  `drawer` for the kind's main table, and the table itself for a field-table schema. The `location`
  check (D6) reports a key found elsewhere or in two places;
- `form`: for a `ref`, what a writer writes: `link` (the default), `id` or `label`. Readers accept
  all three; pickers and generated forms write the declared form;
- `separator`: for a multi-valued `ref`, because a MAE property holds one string.

Labels and help text are an optional `labels` table: `property | lang | label | help`, one row per
language. A form falls back from the reader's language to the type's default language, then to the
key.

A kind may `:INCLUDES:` another kind's property schema, which copies the rows. It does not inherit
behaviour or class (ADR-114's rejection of kind inheritance stands).

**Vocabularies are kinds, and each value is a node** (owner's decision). There is no `enum(…)` value
type. An enumerated property is a `ref` to a vocabulary kind:
- **Membership:** a value node belongs to a vocabulary by being a child headline of that
  vocabulary's heading in a type note, or by carrying `:KIND: <vocabulary>` anywhere in the KB. A
  value node is a file node or a headline node with an `:ID:`.
- **Resolution:** a property may hold the value's id, a link to it, or its label. A label resolves
  through ADR-114 D3's match key over the vocabulary's ids, labels and aliases. An id beats a label
  and a label beats an alias. A tie within a tier is `ambiguous-value` (D6), never a pick.
- **Open and closed:** `:VOCABULARY: closed` admits only the values present. `open` admits proposed
  values (D15), and their uses are reported `unaccepted-value` until accepted.
- **Native vocabularies:** a native type ships its closed vocabularies (layers, lifecycle stages) as
  value nodes in its catalog entry, frozen with its version.

**Keys inside tables** compare through ADR-114 D3's function (NFC, then case fold), so `UBICACIÓN`
matches a declared `Ubicación`. Table keys may be non-ASCII. Drawer keys stay ASCII
(`node_property.rs`).

**Facets** are vocabularies, ordered when their value nodes carry `:ORDER:`. A node's value of a
facet is one of two kinds, and is never typed by hand:
- **Implied by its kind** (`:FACET_LAYER: layer:service`): single-valued. Only an implied facet
  places a node on a floor (Visualisation).
- **Derived through a declared relation** (`:DERIVED_FACET_LAYER: covers`): the set of the facet
  values of what the node reaches by that relation. A procedure that covers a host and a VM has
  layers {physical, platform}. This is the case of a type tied to a map (D16). Derived facets drive
  views and filters; they never place a node on a floor.

### D5. Typed links: two authored forms, one projection, and a position on every edge

1. **Property form (recommended for structural relations).** Every KB link in a property value
   projects as an edge, in every KB, stored in `prop_links` (D5.4). Its relation is the property
   key, stored lower-cased (ASCII), as `owned_by`. Its `origin` is `property`.

   ```org
   :DEPENDS_ON: [[id:svc:payments][payments]] [[id:svc:catalog][catalog]]
   ```

   The form stays readable in Emacs and org-roam, and org-roam indexes these links by default (since
   2.2). The exclusions: `ROAM_REFS` (as org-roam excludes it), the reserved keys of
   `node_property.rs`, and web, mail and file links (never edges).
2. **Drawers of headlines that are not nodes.** A headline without an `:ID:` is part of its enclosing
   node's body. Links in its drawer are edges of that node, with origin `property` and the drawer's
   key as relation, by the same rule as the node's own drawer.
3. **Inline form (ADR-030, unchanged).** `[[id:x?rel=depends-on][x]]` is for relations stated in
   prose, with origin `body`. Emacs cannot follow it, and this ADR says so.
4. **Property edges and edge metadata go in sibling relations; `links` keeps its schema and its
   meaning.**
   - **`prop_links`** has `links`' shape and holds every property-origin edge. `links` holds body
     edges only, with its `display` column now filled.
   - **`link_meta {src, dst, rel_type, origin => span_start, span_end, attrs_json}`** is keyed by
     origin, because one fact may be written in both places and each keeps its own span.
   - All of them (with `drawer_body_links`, below) are written in one transaction by the one
     derivation.
   - **Rollback:** an older binary rederives at its own `DERIVATION_VERSION` (the check is `!=`). It
     writes `links` with its own script and never reads `prop_links` or `link_meta`. Its pass keeps
     typed `links` rows that no body declares, so property edges stored in `links` would have stayed
     visible after a rollback, on surfaces with no filter. Keeping them out of `links` is what makes
     rollback exact. A newer binary rederives all three on its next open.
   - **Rejected:** new columns on `links`; and property edges in `links`, for the rollback reason
     above. On new columns, measured on Cozo 0.7 (memory and SQLite engines): an older binary's
     `:put` that omits a column with a declared default is accepted, but it resets that column to
     its default on a row that already had a value. An older binary would therefore silently blank
     the metadata of every edge it rewrote. A sibling relation it never touches avoids that, and its
     stale rows are detected (`body_sha`). An earlier draft said such a `:put` is refused; it is not.
   - Readers join `link_meta` with the relation its origin names, so a row an older binary left
     behind is never read.
   - Spans are bytes into the node's stored org text (ADR-087).
   - **Drawer links inside a body (T1 amendment, measured).** The body derivation already reads
     property values, as org-roam does. So a link in a drawer that sits inside a body is also a
     body edge in `links`, rel `references` or its `?rel=`. Such a drawer is an ID-less headline's,
     or the node's own drawer in a body that still holds it (#1075). T1 keeps that `links` row, so
     `links` stays exactly what it was, and adds the property row beside it.
   - **The two rows are two derivations of one written link, never two facts.**
     `drawer_body_links {src, dst, rel_type => body_sha}` lists each `links` row whose every
     occurrence is such a link. A link under a key that names no relation is not one, because it
     makes no property row. Every reader of both relations skips the listed rows, and compares the
     rest through the D5.5 match key. A row is read only when its `body_sha` is the current body's,
     as for `link_meta`.
   - **Removing these rows from `links` is a later, separate stored-data change**, with its own
     gate: before-and-after counts on copies of real stores. It follows #1075's repair.
5. **Relation match key.** Relation names compare through a fold: ASCII lower-case, with `_` and `-`
   equal (owner's decision). `DEPENDS_ON`, `depends_on` and `depends-on` are one relation, and the
   declared name is its canonical spelling.
6. **What a relation declares:** name, inverse, direction, domain kinds, range kinds, cardinality,
   rules (D6), `:RECIPROCAL: required` when both directions must be written, `:PLACEMENT: true` for
   a placement relation (hosted-on, located-in), `:CROSSES_FACET:` and `:OVERLAY:` (Visualisation).
   A relation may also declare **edge attributes**, a schema for ADR-030 query keys its links
   already carry (`[[id:fw-2?rel=changes&plateau=lifecycle:active][fw-2]]`). Each attribute has a
   name, a value type (a `ref` to a vocabulary is typical: one value node per plateau), and checks,
   as a property does (D4, D6). The attributes are already in the projection (`link_meta.attrs`), so
   declaring them interprets an edge and never shapes it (D1). Any relation may declare one: a
   project's `changes` carries the plateau it moves a component to, and so can a planned binding.
7. **Inverses are query-time equivalence, never stored twice.** `:HOSTED_ON:` on the guest and
   `:HOSTS:` on the host are one fact.
8. **A bare id or label in a relation property is a typed reference** (owner's decision): read by
   the type layer at query time, never projected.
   - Projecting bare values would guess, since an id-shaped value can be an external identifier.
     Projecting only declared keys would let the type shape the graph.
   - D8 walks edges and references together, labelling each step's source, and checks apply to both.
   - Type-unaware surfaces (backlinks, the graph view, Emacs) see a reference only once it is written
     as a link.
   - `ref-form` (D6) reports it, and migration (D11) proposes the link.
9. **Tables a type declares are fields and records, read at query time.** A type declares a table
   under a kind, by `#+NAME` or headline path. The schema table's first header cell says which:
   `field` or `column`.
   - A **field table** (`field | value` rows) holds more fields of the note.
   - A **record table** holds repeated records with typed columns. It belongs to one note (a
     service's port list) or is a register (one row per item, the item's id in a declared column).
   - **A register row is addressable by the type layer and its checks only.** A bare reference may
     name it. **A link may not:** no node has that id, so the projection, the health report and
     backlinks report it broken, and the type's `dangling` check agrees with them. An item that is
     linked must be a node. Migration (D11) proposes promoting every row that a link or a reference
     names.
   - References made in prose by naming an item are not read in the first version.
10. **Machine-authored typed edges** are ADR-101 structured edges with provenance and review.
11. **Editor surfaces write links into properties through the properties panel's picker only.**
    Dropping a link into a drawer as text is refused (ADR-100's link rule), and the picker writes the
    schema's declared form.

### D6. Checks are declarations from a closed vocabulary, compiled to read-only queries

A shared type holds no Datalog and no Scheme: either would be KB-carried code (ADR-112 D6 layer 3),
which needs a sandbox and owner signing that do not exist. Checks are parameterised instances of a
closed set, over properties, field cells, record cells and headings alike. The set was tested against
a complete inventory of the mechanical rules a real team enforces with scripts: every rule mapped to
a check type below, or is listed as local.

- **Presence:** `required`; `has-heading` (a heading path exists); `one-of` (exactly one of several
  groups); `location` (a property only in its declared location).
- **Identity:** `identified-by`, an ordered list of identity tuples.
  - **The identity is the first tuple present when the node was created, and it is recorded.** The
    authoring core (D14) writes `:IDENTITY:` (`key=value` pairs) at creation. For an existing node,
    migration proposes it.
  - A later change to an identity tuple is an **alias event**, recorded in `:IDENTITY_ALIASES:`
    (`DATE key=value …` entries separated by ` ; `). A VM that moves host keeps its identity.
  - The check compares each node's current and aliased tuples with everyone else's:
    - `duplicate-identity` is reported on every holder;
    - `id-conflict` on the node whose tuples name different identities;
    - `identity-missing` when no tuple is present;
    - `identity-changed` when the current tuple differs from the recorded one and no alias records
      the change.
  - A tuple with a multi-valued member is a `cardinality` finding only; its identity is not
    evaluated.
- **Values:**
  - `value-type`;
  - `pattern` (a linear-time regex engine with a size limit);
  - `in-vocabulary`, whose classes are `not-in-vocabulary`, `ambiguous-value`, `unaccepted-value`
    and `unaccepted-target`;
  - `value-in-when` (a condition over one row);
  - `fresh` (a date within its validity).
- **References:**
  - `cardinality`, `domain`, `range`;
  - `dangling`;
  - `ambiguous-target` (D10);
  - `unresolvable` (D10; never reported as dangling);
  - `ref-form`: a **relation** property written as a bare id or label. It never fires on a
    vocabulary-valued property, whose label is an intended form, or on a reference to a register
    row, which cannot be a link;
  - `inverse-consistent`: for a relation declared `:RECIPROCAL: required`, each edge's inverse is
    written on the other node;
  - `agrees-with`: a value equals the value at its declared home, compared as resolved values.
- **Uniqueness:** `unique` over a property or a tuple, scoped to one kind, several kinds or the KB,
  with exceptions named by a declared relation.
- **Graph** (with D8's path spec):
  - `acyclic`: one finding per strongly connected component, on its smallest id, with the others in
    `related`;
  - `order` (`not-up`: the target's order ≤ the source's; or `max-span N`);
  - `forbidden-path` (except allowlist entries);
  - `reachable-from`;
  - `covers`.
- **Declarations:** `kind-declared` (ADR-114 strict mode).

**Suppressions are the owner's** (principle #16). An allowlist entry and an exception relation
silence a finding as effectively as deleting the check, so:
- they follow D12's owner-only rule;
- a suppression proposed by anyone else (D15) suppresses nothing until accepted;
- every report lists every suppression: active and proposed, with what it suppresses, its reason,
  and its author where history records one (D15's act record).

**Time.** Every report carries an explicit evaluation instant, an input that defaults to now. Checks
relative to it (`fresh`) are classed **dated**. They are excluded from strict mode and, by default,
from any gate. The same corpus and instant always give the same report.

**Budgets.** A graph check that exceeds its budget reports `not-evaluated`. It never passes silently.

**Local only, never in a shared type:**
- comparing a page with what its generator produces;
- heuristics over prose;
- text-pattern detectors.

These run in the user layer, at the privileged tier `(kb-raw-query)` requires. The shared fix for a
prose heuristic is to make the claim structured, which turns it into `agrees-with`.

**A finding** is `{check, class, severity, dated, kb, node, location, message, related}`, shaped
after a SHACL validation report.
- **Location:** a byte span for an edge, reference or cell; a key for a property; a path for a
  heading.
- **Line and hash:** the line and its hash (SHA-256 of the line's UTF-8 bytes, without the newline)
  are computed at report time:
  - from the source file on disk in an attached KB (ADR-110);
  - from the stored text in a native KB, where a drawer line's hash is over MAE's rendering of the
    drawer.
- **Surfaces:** one report, read by a findings buffer, an MCP tool and a Scheme primitive. Findings
  are never written into nodes.

#### D6.1 Selectors and conditions

```
selector := target [ "where" cond ]
target   := KIND { KIND } | "any" | NODE-ID
cond     := term { "and" term }
term     := [ "not" ] atom
atom     := field ("=" | "!=") value | field "in" "(" value { value } ")"
          | field ("<" | "<=" | ">" | ">=") value | "has" field | "(" cond ")"
field    := KEY [ "->" KEY ]
value    := NODE-ID | WORD | "\"" text "\""
path     := "over" REL { "," REL } [ "inverse" ] [ "depth" N ]
```

- **Comparison:**
  - vocabulary values compare as resolved value nodes (`Active`, `live` and `lifecycle:active` are
    equal);
  - a value that does not resolve equals nothing and is reported, never silently selected or
    dropped;
  - ordered comparisons are defined only on an ordered vocabulary, a date or an int.
- **Logic:** there is no `or`. `and` with `not` covers every combination, and compiled queries stay
  conjunctive.
- **Fields:** `->` follows one reference (`decision -> state`). A table rule's `:WHEN:` and `:THEN:`
  range over the columns of one row.
- **Compilation:** each selector compiles to one non-recursive rule; a path is the only recursion,
  bounded by depth. Nothing compiles to `:put` or `:rm`. A parse error is a declaration error on
  the type note's line.

### D7. Views are derived; storing one is opt-in and has one named writer

A view is a selector, plus grouping, sort and a template:
- a node whose grouping value does not resolve goes into a marked unresolved group, never dropped;
- proposed nodes are excluded unless the view asks for them (D15);
- a view may span KBs (D10), and each node then carries its KB;
- it renders in the editor (a buffer), in the web core (an ADR-119 listing component) and in export.

Views are not stored in node text, so "never hand-edited" holds by construction. A stored copy (for
git, PDF export and Emacs readers) is opt-in per view, in a delimited region of one designated note,
written as one edit group per regeneration, by **one writer**:
- in a daemon KB, the daemon;
- in an attached KB, only on an explicit command, or by a writer identity named in the KB's
  configuration. Never on open or save. Two machines regenerating one file in git would produce a
  merge conflict in a generated note.

Generators the owner runs outside MAE remain the owner's tooling.

### D8. Typed traversal and resolution are one core, with parity across surfaces

A **path spec** (D6.1) is relations (inverse-resolved), a direction, a depth bound, kind and facet
filters, and a KB scope. One core in `mae-kb` evaluates it over each KB's store and returns:
- paths, not endpoints;
- reachable sets;
- cycles (strongly connected components);
- impact (the reverse closure).

**Every target is resolved by one resolver** (D10), which checks, traversal and views all use. It
takes an **access predicate**: the editor passes "this KB is registered and readable", and the daemon
passes its own per-principal `kb_access` (ADR-117). The core is reached through a Scheme primitive,
an MCP tool and a command (principle #3).

A backend that cannot see relation types (today's in-memory `KnowledgeBase`) **refuses** a typed path
spec and never answers it untyped. Federated reads that go through it today move to the store
layer. A Rust walk versus Cozo recursive rules is chosen by measuring the real function.

### D9. Search uses the structure as filters first; ranking changes wait on a measured study

- **Filters (deterministic):** kind or class, facet values (implied and derived), property values,
  "within the typed neighbourhood of node N", and KB.
- **Federated ranking** fuses per-KB lists by rank (reciprocal rank fusion, as ADR-061 F2), never by
  score: Tantivy BM25 and the in-memory scorer's scores cannot be compared.
- **Ranking priors** default to neutral (1.0) until the measured study (D13) justifies one.
  Synonym expansion comes after that study.

### D10. Federation: a KB declares its identity; targets resolve own-KB first, under access

- **A KB declares its own identity in its content.** A node of kind `kb-declaration`, with id
  `kb:<KB_ID>`, carries `:KB_ID:` (a UUID). It travels with the files, survives a clone or an export,
  and is bound to the daemon's `kb_id` when the KB is shared (ADR-105). For a KB without one,
  migration proposes one (D11), as it proposes everything else. A KB with no declaration can still
  be read, but no other KB can name it in a qualified target.
- **Same-identity copies** (a test store seeded from another KB, an offline copy) share `:KB_ID:` on
  purpose. Federating two KBs with the same `:KB_ID:` is refused, with both named.
- **Qualified targets:** `[[id:svc:payments?kb=<KB_ID>][payments]]`, through the ADR-030 attribute the
  grammar already preserves.
- **Unqualified targets resolve in their own KB first.** That is deliberate and wins with no report.
  Only an id absent from its own KB is looked up among the other KBs the reader may read:
  - in exactly one, it resolves;
  - in two or more, it is `ambiguous-target`, never resolved by KB order;
  - in none, it is `dangling`.
- **Under access:** a target in a KB the reader may not read is `unresolvable`, whether it exists
  there or not, and identically when the KB is merely unavailable. There is no existence oracle
  (ADR-115).
- **Pins:** a type spans several KBs when each pins the same version. A differing pin is reported.
- **Limits of the first version:**
  - federation covers the KBs registered in the editor, plus what `remote_hub.rs` already reads. An
    MCP client cannot yet search a hub at all (ADR-111);
  - cross-KB views in the web core need an ADR-119 amendment (derivation and cache keyed by the KB
    set and the reader's access, authorised per KB per request), owned by ADR-119's owner;
  - a shared cross-KB index stays deferred (ADR-102's rule). It is built only if a stated latency
    bar for typed traversal and faceted views across the federation is missed. The structure
    experiment sets the bar from its measurements. Latencies are benchmarks, never gates.

### D11. Versions are immutable; adoption and change propose, never rewrite

- A type version is immutable and pinned. A new required property arrives as `required` findings,
  never a default.
- Migration runs **declared classifier rules** in order (file path, existing kind or role, id prefix,
  a field value, tags, title pattern, heading presence). The first match wins. A node no rule places
  is reported as **residue** for a human, never guessed. In practice a small, structural share (top-
  level hub pages) is what no rule places.
- Migration proposes:
  - kinds;
  - links for bare references;
  - promotion to a node of every register row that something names;
  - a recorded `:IDENTITY:` for existing nodes;
  - a `kb-declaration` node, for a KB that has none (D10).
- Node and property proposals apply as one revertible edit group through ADR-092's write path.
  Machine-proposed edges are ADR-101 `pending` structured edges.
- Nothing applies without review, and a rejected proposal is kept, so it is not proposed again
  (D15).

### D12. The owner edits types, suppressions and acceptance (principle #16)

A check bounds what an agent's edits get flagged for, and one the agent can delete or suppress bounds
nothing. In a shared KB, these take the Owner role (ADR-018):
- creating, editing or retiring a `kb-type` note;
- writing a suppression (an allowlist entry, an exception relation);
- accepting or rejecting a proposal (D15).

An agent may propose any of them and never apply one.

**Enforcement, first cut (owner's decision):** the editor refuses, which is documented as **not a
boundary**. Daemon enforcement comes with ADR-117. In a KB with signed content, clearing a proposal
needs daemon enforcement before the browser offers it.

**Strict mode**, which refuses a write that a check would flag, is the owner's per-KB opt-in, set per
writer class:
- recommended: refuse for machine writers (an agent principal, ADR-117 Amendment 1), flag for
  people;
- dated checks never take part;
- strict mode applies only to writes made through MAE. A KB in git may gate its commits on the
  report, which is its own tooling.

### D13. A type ships with its usability tests, and MAE runs them

A type's test headlines are **tasks**: `{id, audience, purpose, question, query, targets, source}`,
with a declared held-out share that judges a structure and never tunes it. The runner measures:
- **navigation success**: a target reached from the entry point within a hop budget (default 6),
  following links and generated views only;
- **direct success**: success with no revisited node;
- **first choice**: the first hop lies on a shortest path to a target;
- **search**: the first target's rank for `query`, reported as MRR and success@3.

Each run takes the evaluation instant as input, so its numbers are deterministic and can pin
regressions. Timings are benchmarks and never gate. A human tree test is a documented protocol.

### D14. Authoring: one flow, one core, every surface

The surfaces are the AI helper, the browser editor, Scheme (`(kb-propose-node KIND FIELDS)`), the
editor and an MCP tool. **Composition** (fields → the node's org bytes) and the **schema export**
(what a form needs: order, labels and help per language, value types, locations, write forms,
separators, vocabularies) live in `mae-kbtypes`. They therefore run in the browser too, so the
browser composes and signs its own bytes like any edit. **A server never composes content on a
browser's behalf.** Until the browser build exists, browser authoring is not offered.

The steps:
1. **Choose the kind**, from the KB's types.
2. **Identify first:** the kind's `identified-by` tuples are looked up through a `kb/query` method
   (never a client-side scan) before anything is written. The lookup is advisory: concurrent
   creation is still possible, and the check reports it. The first present tuple is recorded as
   `:IDENTITY:`.
3. **Populate:** vocabularies offer accepted values nearest first; reference pickers filter by range
   and facet and write the declared form (`link` by default).
4. **Propose a new value** in an open vocabulary (D15). The instance may use it at once.
5. **Place:** implied and derived facets and the views that show the node are computed. An override
   records its reason.
6. **Review:** the result enters as a proposal, the checks run, and the owner accepts. The AI helper
   never accepts its own proposal.

T10's fixtures cover:
- every value type;
- required and optional properties;
- closed and open vocabularies, with an alias–label tie and a proposed value;
- a non-ASCII table key and `:INCLUDES:`;
- multi-valued references, with their exact bytes after adding and removing a value, every other
  byte unchanged;
- the exact bytes written after filling a form.

Out of scope: probes of live systems by an AI helper; the browser editor's form rendering (ADR-100);
visualisation (below).

### D15. Proposals: one reserved lifecycle, honoured by every surface (owner's decision)

A node exists before it is accepted when it is:
- a proposed vocabulary value;
- a proposed node;
- a proposed suppression.

The lifecycle is reserved properties, written only by the core's propose, accept and reject
functions. `node_property.rs` refuses them through ordinary writes:
- `:PROPOSAL:` is absent (never proposed, so accepted), `proposed`, `accepted` or `rejected`;
- `:PROPOSAL_REASON:` holds the proposer's reason, or the rejection's;
- `:PROPOSAL_DECIDED:` and `:PROPOSAL_DECIDED_BY:` hold the decision's ISO date and principal. They
  are kept on accepted and rejected nodes as the act's record.

The record is evidence only where something enforces it:
- in a daemon KB, the act is also ADR-113's signed event log;
- without a daemon, the properties and the node's history name the decider but prove nothing
  against someone who controls the store. This ADR says so.

**What every surface does** (contract `proposal/1`, with fixtures):

| Surface | `proposed` | `rejected` |
|---|---|---|
| search, node buffer, graph view, `floor_model` | shown, marked | shown only on request, marked |
| active counts, views listing accepted content, index page lists | excluded | excluded |
| ADR-119 export, ADR-113 published view | excluded | excluded |
| references to it | `unaccepted-value` / `unaccepted-target` | `not-in-vocabulary` / `dangling` |
| suppression semantics | suppresses nothing | suppresses nothing |

`proposal/1` is a **second seam**. It is jointly owned with ADR-119's owner (the export and the
published view) and the browser editor (lists, and page creation through a signed manifest op, which
is not built yet). It is sequenced before T10.

### D16. A type is in a system map or tied to one, and says which (owner's decision)

Some KB types are a system map: their nodes sit on floors by their kind-implied facet (a component
model). Others only refer to a map and tie into it: procedures, guides, installation instructions,
designs and records. Those are never on a floor. Every type declares which it is:

- `:MAP: in`, with the facet that makes the floors (`:MAP_FACET: layer`). Its kinds with an implied
  value of that facet are placed on floors. Its aspects stay overlays on a floor's nodes.
- `:MAP: tied`, with:
  - `:TIES_TO:` the map type (and version) it ties into;
  - `:COVERS:` its covering path, a D6.1 path spec over declared relations (`covers`, or
    `has-step, covers` for a procedure composed of steps, which covers the union of its steps'
    targets). It also names the origins that count (`body`, `property`, `reference`). The depth is
    bounded and the walk cycle-safe. Only this path draws: body links and passing mentions never do;
  - `:MAP_GROUP:` the off-stack group it is drawn in (`documents`, `systems`), so platforms,
    systems and projects sit in their own column apart from the documents' rail. The view reads the
    group from the declaration and never infers it.

  Platforms, systems and projects are such a tied type: their covering path is `comprises`
  (many-to-many into components on any floor), with `part-of`, `depends-on` and `changes` declared
  inside the type. Whether a service offered to people is a map node or a tied node is left to the
  structure experiment's tasks; both fit.

  A tied type's kinds derive their facet values through `:COVERS:` (D4). A tied type may live in
  its own KB: a procedures KB ties into a components KB on the same daemon, resolved by D10.
- **No declaration is a declaration error**, as for a missing pinned version (D3). A map view of
  that KB is refused, and it says why. Nothing infers placement from content.

### Visualisation is a separate decision; one read contract is the seam

A stacked "floors" view (one floor per ordered facet value, each a 2D layout) belongs to the web
core's graph module (ADR-119) and gets its own ADR, owned by ADR-119's owner. This ADR owes it one
read contract, `floor_model/1`. Neither side edits the other's files.

`mae_kb::types::floor_model(kb, type, facet) -> FloorModel`, for a type declared `:MAP: in` (D16),
served as JSON under the KB's ordinary access check:
- `floors`: the facet's value nodes in `:ORDER:`, each `{id, label, order}`;
- `nodes`: each node of the map type's kinds with an implied value of the facet, `{id, kind, kb,
  floor, facets, quantity?, proposed?}`. `quantity` is a group atom's count, an `int` property of a
  kind the type marks `:GROUP_OF: <kind>` (twenty access switches modelled as one atom). The
  `:GROUP_OF:` kind names the unit.
  - `floor` is the implied facet value.
  - `facets` holds every implied and derived value.
  - `proposed: true` marks a proposed node (D15).
- `tied`: the **off-stack** groups, one per tied KB and type the reader may read, `{kb, type,
  group, covers, nodes: [{id, kind, facets, proposed?}]}`. `group` is the type's `:MAP_GROUP:`.
  - They are drawn beside the stack, never inside a floor's 2D map.
  - `facets` holds each node's derived set (a procedure covering a host and a VM has two layers).
- `tie_links`: `{src_kb, src, dst, rel, origin, via}`, from each tied node to each map node its
  type's `:COVERS:` path reaches, with the declared origins only. `via` lists the intermediate nodes
  the path went through (the step a procedure covers it through), empty for a direct link, so an
  inspector can show "covered via step X".
  - The view draws each link from the tied node's off-stack point to the map node on its floor,
    crossing floors as needed.
- `covered_by`: the reverse index, `{dst: [{src_kb, src}]}`, for every map node, across the tied KBs
  the reader may read.
  - Selecting a tied node highlights what it covers on every floor; selecting a map node lists what
    covers it. Those are the view's behaviours; the contract supplies both directions.
  - A tied KB or link the reader cannot read is never listed. It sets `some_hidden`, like any other
    unresolvable link.
- `anchors`: `{node: [target, …]}`, each map node's placement links one hop down, by the relations
  marked `:PLACEMENT: true`. They ship up front, for every node, because the view aligns each floor
  over the one below at layout time.
- `regions`: `[{id, kind, floor, members}]`, the modelled sets drawn as hulls (a cluster). A region
  is a node of a kind the type marks `:REGION: <member relation>`; its members are what that relation
  names. The view never invents a grouping.
- `crossing`: relations marked `:CROSSES_FACET:`, `{name, inverse}`. Their other edges are fetched on
  demand through D8, never shipped whole;
- `overlays`: what is marked `:OVERLAY:`, `{name, kinds, relations}`;
- `some_hidden`: one boolean. It is true when any link from a node in the model resolves
  `unresolvable`, for whatever reason. It is computed only from links in nodes the reader can already
  read, so it reveals nothing the reader could not count. It carries no count and no floor.

The view ignores fields it does not know. Golden fixtures come from the test KB and are checked in
beside the web core's tests. A change to the shape changes them in the same PR.

## First version

Revised after the owner named multi-KB integration and views as important.
- **In:**
  - D1, D2, D4, D5, D6 (the full list), D8;
  - D10's basics: declared KB identity, own-KB-first resolution, qualified targets, unresolvable
    under access, refusal of same-identity federation;
  - D7: computed views in the editor (across KBs) and one stored index;
  - D11, D12's editor-side cut, D13, D14's core, D15, D16;
  - one native type;
  - `floor_model/1`.
- **Deferred:**
  - D3's catalogue beyond one native type;
  - D9 beyond filters;
  - cross-KB views in the web core (waiting on the ADR-119 amendment);
  - the shared cross-KB index;
  - D12's daemon enforcement;
  - browser authoring (waiting on `mae-kbtypes` in WASM and signed page creation).

## Consequences

- **Prerequisites:**
  - ADR-114's D1 and D3;
  - mae-org's table view (moved from `crates/scheme`);
  - for browser authoring, `mae-kbtypes` in WASM and signed page creation.
- **The dead type system is retired.** `rel_types` and `node_types` become the projection of the
  pinned types plus `mae-builtin`. `(kb-add-rel-type!)` is removed (#1060). The seeded relation list
  becomes native type data.
- **A stored-data change:** property links become edges in every KB, stored in `prop_links`. Every
  type-unaware surface reads `links`, which is unchanged, and T1's release gate measures it.
- **New reserved keys** (`PROPOSAL*`; `IDENTITY` and `IDENTITY_ALIASES`, which the core writes) and
  a new option (`kb_show_property_edges`).
- **Emacs interop improves** for KBs that use the property form.
- **No new trust surface:** a shared type cannot run code. Suppressions and acceptance are the
  owner's.

## Rejected

- **A second projection** for typed links: two truths about one graph.
- **Raw Datalog or Scheme in shared types:** KB-carried code without a sandbox.
- **Declared-only property edges:** the type would shape the graph. The owner chose all properties,
  with D1's separate relation and typed reading instead.
- **New columns on `links`, or property edges in `links`:** an older binary silently resets a new
  column on every row it rewrites, and its rederive pass keeps typed property edges visible after a
  rollback (D5.4).
- **Links to register rows:** two surfaces would disagree about one link (D5.9).
- **A per-floor count of hidden targets:** an existence oracle.
- **Composing browser content on the server:** nobody would sign it.
- **Generated index notes written on open or by every peer:** merge conflicts and CRDT interleaving.
- **Kind inheritance of behaviour:** ADR-114.
- **YAML descriptors beside the notes:** in MAE the note is the descriptor.

## Phases (each starts with a test that fails; first-version order)

1. **T0:**
   - ADR-114 D1/D3;
   - `link_meta` (origin, span, attrs) and `display` filled;
   - remove `(kb-add-rel-type!)` (#1060).
2. **T1:** property links become edges in `prop_links` (including undeclared headlines' drawers),
   the typed reading and `kb_show_property_edges`, the union's set semantics, and a
   `DERIVATION_VERSION` bump. **Release gate**, on copies of at least two real KBs (one with drawer
   links, one without), counts only. Items 1 and 4 hold by construction, and are still measured, so
   the construction is shown and not assumed. Every criterion must hold:
   1. for a KB with no pinned type, every default surface is identical before and after:
      - health hubs (top 10), orphans and broken links;
      - every node's backlinks;
      - the graph view's edge set;
      - the top 10 for each query of a fixed query set;
   2. the new `prop_links` rows are exactly those the T1 rule predicts, reported by key, and `links`
      is byte-identical;
   3. with `kb_show_property_edges = all`, the differences are exactly those rows, each fact written
      in both places counted once;
   4. rollback: the old binary on the new store rederives to the old `links`, byte-identical, and no
      property edge is visible on any of its surfaces;
   5. rederive time is reported as a benchmark, never a gate.

   **T1 shipped in parts** (T1a: the relations and the derivation; T1b: the option and the editor's
   surfaces; T1c: the AI tools and Scheme primitives). In T1b:
   - the `links` readers (`links_from`, `links_to`, `health_report`, `neighborhood`,
     `linked_in_degree`) never change meaning. Each surface calls a reader that takes the reading;
   - a layer that cannot read property edges (the daemon client, a remote hub) answers `all` with
     `NotSupported`. The surface then shows the note-text links and says what it left out, never
     `links` as the whole graph;
   - the in-memory KB derives property edges on demand from the functions the store writes its
     rows with, and keeps no second reverse index;
   - destructive and published uses stay on `links` until decided separately: orphan cleanup and
     the HTML subgraph export.
3. **T2:**
   - the `kb-type` reader in `mae-kbtypes`;
   - vocabularies, label resolution and field and record tables (after mae-org's table view);
   - the native catalog and pinning;
   - the Scheme read and write primitives.

   **T2 ships in parts:**
   - T2a: the reader, vocabularies, label resolution, and field and record tables.
   - T2b: composition, pinning and the catalog. The catalog ships empty until the structure
     experiment fixes the first native type, so until then every `native:` pin is refused.
   - T2c: the Scheme primitives.
4. **T4:** the traversal core and the one resolver (with the access predicate), plus declared KB
   identity. The in-memory backend refuses typed specs.
5. **T3:** checks, suppressions and the one report, with parity across the buffer, MCP and Scheme.
6. **T7 (basics):** qualified targets, cross-KB checks under access, refusal of same-identity
   federation.
7. **T5:** views (editor, across KBs), and the stored index with one named writer.
8. **T9:** the usability-test runner.
9. **T10:** D14's core: `kb-propose-node`, the MCP tool, the schema export, and `proposal/1` (D15)
   with its fixtures. The `kb/query` identity method is a dependency.
10. **T11:** `floor_model/1` and its golden fixtures.

Later: T6 (search filters and fused ranking), T8 (classifier rules at scale), browser authoring, and
the web core's cross-KB views.

## Adversarial tests (principle #14)

- **Falsification:** each check type fires on a crafted violation and stays silent on its near miss.
  The first-version test KB holds one of each.
- **D1:**
  - adopting, editing or removing a type leaves `links` and every non-type node's CRDT state
    unchanged;
  - for a KB with no pinned type, every default surface is unchanged by T1.
- **Round trip:** property-form and inline links survive org → store → org byte for byte and yield
  the same edges on three peers.
- **Rollback:** an older binary on a T1 store rederives cleanly and writes `links` without error.
- **Emacs:** org-roam resolves every property-form target (the ADR-112 oracle harness).
- **No silent untyped answer:** a typed spec over the in-memory backend is refused.
- **No existence oracle:**
  - `unresolvable` is identical for an existing node, a missing node and an unavailable KB;
  - `some_hidden` is computable from readable text alone.
- **Principle #16:** an agent session cannot delete or weaken a check, write an active suppression,
  or accept a proposal, on any surface.
- **Time:** two runs with the same instant give byte-identical reports. A dated finding never gates.
- **Identity over time:** a VM that moves host with an alias keeps its identity. Without the alias,
  `identity-changed` is reported.
- **Map placement (D16):** a type with no `:MAP:` declaration gets no map view. A tied type's body
  links and passing mentions never draw; only its declared covering relation does. A tied KB the
  reader cannot read is never listed and sets `some_hidden`.
- **Federation:** two KBs with the same `:KB_ID:` are refused. An id in its own KB never reports
  ambiguity.
- **Migration:** a new required property writes nothing to any node. A rejected proposal is not
  proposed again.

## Owner's decisions (2026-11-28, as recommended)

1. **All property links become edges**, with the `ROAM_REFS` exclusion (D5.1) and D1's default
   filter.
2. **Relation names fold `_` and `-`** (D5.5).
3. **Owner-only enforcement starts editor-side**, documented as not a boundary. The daemon follows
   with ADR-117 (D12).
4. **Bare-id references are read in place**, and migration proposes links (D5.8).
5. **No kind inheritance.** `:INCLUDES:` reuses property schemas (D4).
6. **Proposed nodes are a reserved lifecycle property** (D15).

Also decided: **vocabularies are one note per value** (D4).

7. **Drawer links inside a body keep their body edge in T1** (coordinator's decision, 2026-11-28, on
   T1's measurement of copies of real stores). D5.4's T1 amendment: `links` stays the body
   derivation, the property row is added beside it, and `drawer_body_links` makes readers of both
   count the link once. Taking it out of `links` is a separate change with its own gate.

## Review record (first adversarial review, 2026-11-28)

Three reviewers: the first real user (C), the browser-editor side (W), and the author's own findings
from building the test KB (H). Each is answered as fixed, changed or rejected.

**C: the whole ADR**

- **C1 (H)**, property edges swamp type-unaware surfaces (drawer links to shared template pages
  would become the largest hubs). **Fixed:** D1's typed reading and option (since H15, a separate relation), and T1's explicit
  release gate.
- **C2 (H)**, links to register rows break type-unaware surfaces. **Fixed:** D5.9, no links to rows,
  and migration proposes promotion.
- **C3 (H)**, documents carry their subject's facet, which varies and can be a set. **Fixed:** D4's
  derived facets; these never place a node on a floor.
- **C4 (M)**, identity tuples change over time. **Fixed:** D6, the identity recorded at creation,
  alias events and `identity-changed`.
- **C5 (M)**, clock-dependent findings. **Fixed:** D6's evaluation instant; dated checks never gate.
- **C6 (H)**, suppressions bypass owner-only. **Fixed:** D6 and D12, suppressions are the owner's and
  listed in every report.
- **C7 (M)**, "single writer" is not single for attached KBs. **Fixed:** D7, an explicit command or a
  named writer.
- **C8 (L)**, own-KB-first beside "never by KB order". **Fixed:** D10 states it as deliberate.
- **C9 (H)**, proposed-node exclusions reach surfaces outside the contract. **Fixed:** D15's
  `proposal/1`, a second seam sequenced before T10.
- **C10 (M)**, a pinned version the binary lacks. **Fixed:** D3, a declaration error with no
  fallback.
- **C11 (H)**, the per-floor hidden count is an existence oracle. **Changed:** one `some_hidden`
  boolean computed from readable text, rather than dropping the field.
- **C12 (L)**, rollback of the derivation bump. **Changed:** D5.4's sibling relation, because new
  columns would have broken rollback, and T1 gate item 4.
- **C13 (L)**, links in drawers of headlines that are not nodes. **Fixed:** D5.2.

**W: the browser-editor side**

- **W1 (H)**, server-side composition defeats signing. **Fixed:** D2 and D14, `mae-kbtypes` runs in
  the browser, and no server composition.
- **W2 (H)**, the schema export lacks form semantics. **Fixed:** D4's order, `labels` table, `form`
  and `separator`.
- **W3 (H)**, one key in two locations. **Fixed:** D4's `location` and D6's `location` check.
- **W4 (M)**, pickers writing labels. **Fixed:** D4 and D14, `form` defaults to `link`, and the
  fixtures hold an ambiguous label.
- **W5 (M)**, multi-value write bytes. **Fixed:** D14's T10 fixtures.
- **W6 (M)**, the link-drop rule. **Fixed:** D5.11.
- **W7 (M)**, proposed values need signed page creation and list support. **Fixed:** D15's seam and
  D12's signing-KB note.
- **W8 (L)**, the identity lookup. **Fixed:** D14, a `kb/query` method.
- **W9 (L)**, T10's fixture coverage. **Fixed:** D14.

**H: building the test KB**

- **H1:** `|` in table patterns. **Fixed:** D2.
- **H2:** vocabulary membership. **Fixed:** D4.
- **H3:** `ref-form`'s scope. **Fixed:** D6.
- **H4:** a selector grammar. **Fixed:** D6.1.
- **H5:** cycle reporting. **Fixed:** D6.
- **H6:** duplicate-identity reporting. **Fixed:** D6.
- **H7:** a tuple with a multi-valued member. **Fixed:** D6.
- **H8:** `proposed` in `floor_model`. **Fixed:** Visualisation.
- **H9:** unresolved view groups. **Fixed:** D7.
- **H10:** the proposal spelling. **Fixed:** D15.
- **H11:** how the relation is stored. **Fixed:** D5.1.
- **H12:** D1's type-note exception. **Fixed:** D1.
- **H13:** a table's kind marker. **Fixed:** D5.9.
- **H14:** D10's resolution order. **Fixed:** D10.
- **New:** a KB has no identity that survives a copy. **Fixed:** D10's `:KB_ID:` declaration.
- **The floors view's seam, from its design draft (2026-11-28):** placement anchors up front,
  modelled regions, a group's quantity, coverage through a composition path with its provenance, an
  off-stack group label per tied type, and edge attributes on any relation. **Added:** D5.6's edge
  attributes and placement marker; D16's `:COVERS:` path and `:MAP_GROUP:`; `floor_model/1`'s
  `anchors`, `regions`, `quantity`, `group` and `via`. The test estate that exercises them extends
  the shop world and lands with T11.
- **Map placement, owner's decision (2026-11-28):** types are in a system map or tied to it, and
  tied ones stay outside the stacked floors and link into them by a declared covering relation.
  **Added:** D16, and `floor_model/1`'s `tied`, `tie_links` and `covered_by`. Tied kinds left
  `nodes`; nothing consumes the contract yet, so it stays version 1.
- **H15 (H), after the fix round:** the rederive pass keeps typed rows no body declares, so property
  edges in `links` would survive a rollback, on surfaces with no filter. **Changed:** D1 and D5.4 put
  them in `prop_links`, with set-semantics union and both origins in `link_meta`. The first user
  accepted this, on condition that T1's gate still measures items 1 and 4.

**M:** the web core's seam review is pending. It arrives as a second batch.

## Amendment 1 (2026-12-04): inventory in a map, port tables and containment

The owner asked for the system map's floors to carry the real inventory: every switch, server and router on
its own floor, tied to where it physically is, and every port with what it connects to. Two checks preceded
this text:
- the floors view's host checked it against its wrapper;
- the infrastructure session checked it against the real inventory's shapes: a firewall with a hardware
  switch, VLAN subinterfaces and a Wi-Fi controller, a hypervisor's VM NICs, and laptops on Wi-Fi and VPN.

Everything here is additive. `floor_model/1` stays the contract's version. Its schema admits fields it does
not name, and the view ignores fields it does not know (D16).

**E1. Port tables are record tables (D5.9) a kind marks `:PORTS:`.** A device note holds one table, named
by the kind's `:PORTS:` value (`:PORTS: ports`):

```org
#+NAME: ports
| port     | peer                    | peer_port | mode   | vlan                 | lag | parent |
|----------+-------------------------+-----------+--------+----------------------+-----+--------|
| ge-0/0/1 | [[id:srv-alpha][alpha]] | eno1      | access | [[id:vlan-100][100]] |     |        |
| ge-0/0/2 |                         |           |        |                      |     |        |
| ae0      |                         |           | trunk  |                      |     |        |
| ge-0/0/9 | [[id:sw-b][sw-b]]       | ge-0/0/9  |        |                      | ae0 |        |
| ae0.100  |                         |           |        | [[id:vlan-100][100]] |     | ae0    |
```

- **Columns.** Only `port` is required.
  - `port`: text, required, unique within the note.
  - `peer`: one or more links to nodes. A shared port (a bridge, an access point, an unmanaged switch)
    lists several, and then leaves `peer_port` empty.
  - `peer_port`: text, the port's name on the peer's side.
  - `mode` (`access` | `trunk`), `vlan` (a link to a VLAN node), `vlans` (links), `native` (a link).
  - `speed`, `media` (`copper` | `fibre` | `sfp`).
  - `lag`: the bond this port is a member of, a `port` of the same table.
  - `parent`: the port a logical interface sits on, a `port` of the same table. It covers a VLAN
    subinterface on a port or bond, a member of a hardware or virtual switch, and a bridge over its NIC.
  - `patch` and `jack`: text. The panel position and the wall jack are attributes; `peer` stays the
    logical end device.
  - `mac`, `ip`, `ssid`: text. `subnet`: a link to a subnet node. This is how an interface attaches to
    the network floor.
  - Any further column is a free text attribute.
- **Partial tables are normal.** A note may list some of its ports, and a device may have no table yet.
  Neither fails a check, and neither do one-sided or unspecified ends.
- **A device with no wired ports** (a laptop on Wi-Fi or VPN, a phone) carries a one-row table:
  `wifi | <the access point> | | | | | |` with its `ssid`, `ip` and `subnet`. Addresses live in port
  tables only, never in node properties, so there is one place to look.
- **Checks (D6), from the existing vocabulary** (declared here; not yet implemented: today's checker
  runs a body-link `dangling` check only, and reads no record-table column):
  - `required` and `unique` on `port`;
  - `ref-form` and `dangling` on the link columns;
  - `dangling` on `lag` and `parent`, which must name a row of the same table;
  - `acyclic` on `parent`.
  Agreement between the two ends of a connection is not a check in this version; the model reports it
  (E3).
- **The page renders the table as written.** Each peer cell is an ordinary body link, so the peer's
  backlinks show it.

**E2. A table's rows are read once, by `mae-kb`, over `mae-org`'s table parse.** D5.9's declaration
side is built (`mae_kbtypes` reads a kind's record-table schema). Nothing read an instance table's rows
before this amendment. The reader is built once, for `floor_model`, and D6's table checks, not yet built, are to use it.

**E3. `floor_model/1` gains three fields.**

```jsonc
"ports": {                        // per node with a table: every row, in table order
  "sw-a": [
    {"port": "ge-0/0/1", "peer": ["srv-alpha"], "peer_port": "eno1",
     "attrs": {"mode": "access", "vlan": ["vlan-100"]}},
    {"port": "ge-0/0/2"},
    {"port": "ae0.100", "attrs": {"parent": "ae0", "vlan": ["vlan-100"]}}
  ]
},
"port_links": [                   // one per connection, whichever side or sides state it
  {"a": {"node": "srv-alpha", "port": "eno1"}, "b": {"node": "sw-a", "port": "ge-0/0/1"},
   "stated_by": ["srv-alpha", "sw-a"]}
],
"port_conflicts": [               // two tables that disagree: never drawn, never picked (D10)
  {"node": "sw-a", "port": "ge-0/0/3", "claims": [ … ]}
]
```

- **A connection is one fact, written from either side (D5.7).**
  - Each stated `(port → peer, peer_port)` is a `port_link`. `stated_by` names the sides whose tables
    say so: one side is normal, both is confirmation.
  - An empty `peer`, or an empty `peer_port`, is unspecified, never a conflict.
  - A shared port's listed peers are each a link.
  - A **conflict** is when A says `A:p → B:q`, and B's one row `q` names peers that do not include A,
    or names A alone at a port other than `p`. Every claim touching `B:q` is listed under it in
    `port_conflicts`, and none is drawn, not even a claim both of its ends confirm.
- **Link-valued cells are edges.** A cell in a column the schema types as a link (`vlan`, `vlans`,
  `native`, `subnet`, `peer`) is given in `attrs` as node ids. So selecting a VLAN or a subnet lights
  the devices whose ports name it.
- **Hidden peers.** A peer the reader cannot read sets `some_hidden`, as any other link does, and is
  never listed.
- **Size.** Port rows sit inside notes the model already reads, so they do not count against
  `max_model_nodes`. They grow the answer, so they get their own cap, `max_model_ports`, set from a
  measurement as `max_model_nodes` was. Above it the model is refused with its reason, never truncated.

**E4. Containment is placement, with cardinality one, and is never a link.**
- A relation used for containment is `:PLACEMENT: true` and declares `:CARDINALITY: 0..1`: a node rests on at most one thing.
  - A node with two placement targets fails the type's cardinality check.
  - Placement must be acyclic (`acyclic`).
  - The view draws a node with two targets, or in a cycle, unplaced and names it. It never picks one.
- **Physical containment is placement at every depth:** site › building or area › room › rack › device.
  A room is `located-in` its area, a rack is `installed-in` its room, a device is `installed-in` its rack.
  A relation between a room and the racks in it that is not marked placement is a type error in a map
  type, not a style choice. The floors view draws the room as a region with its racks inside it. It never
  draws the room and the racks side by side with a line between them (ADR-122 Amendment 2, B3).
- **A placement range may name several kinds.** `installed-in` accepts a rack or a room, so an access
  point, a desk switch, a meeting-room screen or a NAS on a shelf sits directly in its room.
- **Feeding and stacking are not placement.** `powered-by` (a UPS or PDU feeding devices) and
  `stacked-with` (switches in one stack across racks) are ordinary relations. They are drawn as links, and
  never move a node.
- **A service on several hosts** is instances plus a logical service:
  - each instance node `runs-on` one host or VM, so each is placed once;
  - the logical service is a region (`:REGION: has-instance`, inverse `instance-of`) whose members are its
    instances. The view draws it as a hull over them.

  Nothing is ever placed in two places.

**E5. The example map type** (`docs/verification/fixtures/floor-model/`, fictional) declares the layer set
the owner asked for, in `:ORDER:`:
- **Physical:** site, area, room, desk, rack, device, UPS. `located-in` and `installed-in` are placement.
- **Data link:** switch and VLAN. A switch is `installed-in` its rack, carries `:PORTS:`, and may be
  `stacked-with` another switch.
- **Network:** subnet, router and firewall. A router or firewall is `installed-in` its rack and carries
  `:PORTS:`.
- **Hosts:** hypervisor, bare-metal OS and VM. A hypervisor `runs-on` its device, and a VM is `hosted-on`
  its hypervisor. Servers carry `:PORTS:` (their NICs).
- **Services and applications:** one floor. Each service `runs-on` a host or VM.
- **Organisation:** people and teams, as before.

Its estate has the shape of a real one, with every name invented:
- a server room with two racks and a lab with four;
- an office with numbered desks and two meeting rooms;
- UPS units in racks;
- a switch stack across two racks;
- full port tables, a bond, VLAN subinterfaces, hypervisors with VMs, and a service with two instances.

## Amendment 2 (2026-12-04): rack positions by U

The owner asked for racks to carry where each item sits, row by row, and for the map to show it. The form
was checked against the floors view's host (its phone list) and against the real inventory's shapes before
it was built: a disk array and a battery pack both stated on U04–05, an item on four separate Us, five small
switches on one shelf, a spare unit, and items standing loose in a room.

Everything here is additive. `floor_model/1` stays the contract's version.

**E6. A container kind may declare an elevation; its contents state their position by U.**
- **The declaration, on the container kind (D16: nothing inferred):**
  ```org
  * Kind rack
  :PROPERTIES:
  :ELEVATION: RACK_U
  :ELEVATION_HEIGHT: RACK_UNITS
  :END:
  ```
  - `:ELEVATION:` names the drawer property each item states its position in.
  - `:ELEVATION_HEIGHT:` names the container's own height property.
  - The type's `:ELEVATION_UNITS:` is the height of a container that states none. It is a declared default:
    without it, such a container is reported `no-height` and is not drawn as an elevation.
  - A kind without `:ELEVATION:` keeps the grid (rooms, hosts).
- **The position**, read only for an item whose one placement target is a node of an elevation kind:
  - `U16-15`: one span (U15 and U16). `U28, 25, 22, 14`: several spans. The `U` is optional on each item;
    a hyphen or an en dash, in either order; case and spaces do not matter. U1 is the bottom U.
  - `shelf`: in the container, on no U. `shelf U17-15`: on the shelf occupying that one span.
  - `free-standing`: beside the container, on no U.
  - No position is normal: the item is unstated, never an error.
  - A position carries no state. A spare that should show on the map is its own node at its own U.
  - An item standing in a room is placed in the room and has no position. A position on it is
    `not-in-elevation`.
- **The height** is a whole number from 1 to 100. Every standard rack height (up to 58U) fits, and the bound
  keeps a typo from stretching a slab without limit.
- **`floor_model/1` gains:**
  ```jsonc
  "nodes": [
    {"id": "dev:a", …, "position": {"mount": "u", "u": [[15, 16]]}},   // spans [low, high], sorted
    {"id": "dev:b", …, "position": {"mount": "shelf", "u": [[15, 17]]}},
    {"id": "dev:c", …, "position": {"mount": "shelf"}},
    {"id": "dev:d", …, "position": {"mount": "free-standing"}},
    {"id": "rack:a", …, "elevation": {"units": 42}}
  ],
  "position_conflicts": [{"in": "rack:a", "u": [4, 5], "claims": ["dev:x", "dev:y"]}],
  "position_errors": [{"node": "dev:z", "reason": "out-of-range"}]
  ```
  - **A conflict** is two or more claimants of one U in one container, whatever floor each is on (a switch
    on Data link and a server on Physical, both at U12, conflict). A claimant is an item on Us, or a shelf:
    every item stating the same shelf span is that one shelf, so they share it. An item on plain Us inside
    a shelf's span, or another shelf overlapping it, conflicts. There is one entry per maximal run of Us
    with the same claimants, naming every item involved. Every item keeps its stated position, and none is
    picked (D10): the view draws none of them at a U.
  - **Errors:** `unreadable`, `out-of-range`, `repeats-u` (one item naming a U twice), `not-in-elevation`,
    `unreadable-height` and `no-height`. The item is drawn as unstated, and the error names it.
  - Both are computed over the model's own nodes, so a conflict never names an item the reader cannot see.
  - The fields are absent when empty, so a model without containers is unchanged.

The inventory estate (`shared/kb/tests/fixtures/floor-inventory`) carries the seeds: the U04–05 overlap, an
item on four Us, two items sharing a shelf span, a bare shelf, a free-standing item, an unstated item, an
item with a position and two placement targets, and two 24U racks.

## Amendment 3 (2026-12-04, decided by the owner): the inventory at full granularity

**Status: decided (design), 2026-12-04.** The owner read the review and took its recommendation on every
open question (note §7). E7 to E11 are built, and E12 except ties to `node#port`, which wait as decided (see "As built" at the end). The owner
wants every VM on its host, every port on its switch and every NIC on its host. Amendments 1 and 2 cite
no prior art for the inventory form. The review, `docs/research/121-inventory-model-prior-art.md`, compares
them with NetBox and Nautobot, RackTables, openDCIM, Ralph, RFC 8345 and 8343, LLDP-MIB, vSphere, CIM and
a CMDB.

**The verdict:** keep the authoring form. A connection is stated on a port row from either side, and the
model derives one link and says who stated it. That is LLDP's and openDCIM's shape, and it fits notes.
What a row can say needs widening. Everything below is additive: today's tables keep their meaning, and
`floor_model/1` stays the version.

**E7. Interface type, and physical versus logical links** (note §3.4).
- A new `type` column takes one of `physical`, `lag`, `vlan`, `svi`, `bridge`, `tunnel`, `wireless`,
  `virtual`, `console` or `mgmt`. Each maps to its IANA ifType name in the model.
  - `virtual` is any interface with no connector: a VM's NIC, and a device's internal port to its own
    hosted apps or containers, which the device's OS lists beside its physical ports.
- **When `type` is empty, it is inferred:**
  - a row named in another row's `lag` is `lag`;
  - a row in a VM's table is `virtual`;
  - a row with no `parent`, which no row names as its `parent`, is `physical`;
  - a row with a `parent`, or named as one, is unspecified. E1's `parent` covers a subinterface, a bridge over a NIC and a
    member of a hardware switch. In the last case the child is physical, and the row it names (the
    fixture's `internal`) is not, while a port carrying subinterfaces (`port1`) is. Only a stated `type`
    tells them apart.
- **Each `port_link` gains a `kind`:**
  - `physical` when both ends are `physical`, `wireless` or `mgmt`;
  - `logical` when either end is `lag`, `vlan`, `svi`, `bridge`, `tunnel` or `virtual`, such as a
    tunnel's far end;
  - `unspecified` otherwise.

  The view never draws a logical link as a cable.
- **Two new checks:** a peer on a `lag` row, and a peer on an `svi` row.

**E8. Stacks: one logical switch, members as rack items** (note §3.3; decided: one logical switch).
- The logical switch is one node, with one port table written as its operating system shows it.
- Each member is a node `member-of` the stack. It is placed at its own U and carries no ports.
- A new `member` column links a physical row to the member it is on.
  - `lag` and `parent` stay within the one table, so a port-channel spanning members is written as
    usual.
  - A `member` cell must name a node `member-of` this stack, and only a physical row may have one.
- A member that is `instance-of` a model adds the model's rows to the stack's table. Their names take the
  member's `STACK_POSITION` where the template says `{member}`.
- `stacked-with` keeps its current meaning: two separate devices cabled as peers. It is no longer how a
  stack is written.

**E9. Hardware models, modules, combo ports** (note §3.5; decided: models now).
- **A model node** (kind `model`) carries:
  - a template port table in E1's form, plus `module` and faceplate `row`/`col`;
  - a `modules` table of slots;
  - a height in U.
- **A device is `instance-of` a model.** The model derives the device's full table:
  - rows the device states win, by port name;
  - the model's remaining rows are added, marked `"from": "model"`;
  - the note is never changed (D1).
- **A device's `modules` table** has the columns `slot`, `type`, `state` (`fitted` | `empty` | `unknown`),
  `serial` and `parent`.
  - A port row's `module` names a slot, checked like `lag`.
  - An `empty` slot adds no rows from the model.
  - An `unknown` slot adds them, marked unknown.
- **A storage controller is a module.**
- **A combo port is two rows,** one per medium, each naming the other in `combo`. If both have a peer,
  that is a `port_conflict` (`combo-both-used`).

**E10. Patch panels as nodes; a cable label** (note §3.1, §3.2).
- `patch` may be a link to a panel's node, with `patch_port` as text. Text in `patch` stays valid.
- The model derives each panel's occupancy from the connections that name it.
- **Conflicts:**
  - two connections through one `(panel, patch_port)`;
  - two rows naming one `cable` label for different connections.
- Cable nodes, with colour and length, wait until an estate needs them.

**E11. Status and provenance** (note §3.6; decided: a source per row).
- **Every in-map kind takes one `:STATUS:`** and the model splits it into the fields `floor_model/1`
  already has, so a reader that predates this amendment keeps working:
  - `planned`, `transitional`, `active`, `retiring` and `retired` (with `decommissioned` read as
    `retired`) go to the node's existing lifecycle `status`, whose enum is unchanged;
  - `spare` and `template` go to a new node field, `use`, which an older reader ignores;
  - `offline` (on record but not running, like a dead host) goes to the existing `state` as
    `{"declared": true, "observed": false}`.

  Any other value is an error, named on the node, and nothing is set. Ownership is a free attribute.
- **Port rows get `status`:** `active`, `planned`, `disabled`, or `in-use` (connected to something not
  recorded).
- **A `source` column** links a row to a source node. The device's `:SOURCE:` is the default for its
  rows.
- **A source node declares its `:EVIDENCE:`:** `live` (read from the device), `datasheet`, `record` (a
  note or a cabling sheet), or `provisional` (known to be in flux, such as a lab being rebuilt). Each
  fact carries its source's evidence.
  - Provisional is about how sure a fact is, not about the thing's life, so it is never a `STATUS`. A
    rack being rebuilt is still `active`, and its rows say `provisional` through their source.
- **The model marks how sure each fact is:**
  - `stated_by` gives one side or both;
  - `from: model` marks a row known only from the model;
  - `unsourced` marks a fact with no source.

**E12. Clusters, addresses, port ties** (note §3.7–§3.9).
- **A cluster is a region over its hosts** (`:REGION: has-host`).
  - `hosted-on` accepts a hypervisor or a cluster.
  - A host named for a VM in a cluster must belong to that cluster; otherwise it is a placement error.
- **A derived check, `duplicate-address`,** flags one `ip` on two rows in the same subnet.
- **A tie (D16) may target `node#port`,** resolved against the derived table. This waits until a tied
  type needs it.

**Not adopted, with reasons:**
- **Cable objects as the authoring form:** they need one record per hop, and most links are known from
  one end.
- **Ports as nodes:** a switch would become dozens of notes, and ports never sit on a floor.
- **Power outlets and VRFs:** `powered-by` and `subnet` cover what the map draws.
- **Rack face and depth:** E6 already reports two items sharing a U as a conflict, which is the safe
  default.

**Fixtures.** The inventory estate gains these seeds, each with a near miss:
- a three-member stack with a port-channel across members, and a spare;
- a model with a datasheet port count and an unmanaged instance;
- a host whose ports are onboard, on a card and on the BMC;
- an array with two controllers;
- a combo pair;
- a panel with an occupied position, and a second claim on it;
- a tunnel;
- a VM in a cluster with no host;
- one row of each status.

**As built (E7 to E12; 2026-12-05).** Where the text above names a relation, a kind or a rule,
the build follows D16 instead and has the type declare it. Each difference is listed here, so the text
above isn't read as describing the build.

- **E7:**
  - "a row in a VM's table is `virtual`" is the kind's `:PORT_TYPE: virtual`, which stands for every row
    of that kind's tables that states no type.
  - A `console` end carries a cable as `physical`, `wireless` and `mgmt` do.
- **E8:**
  - A stack is a node of a kind declaring `:MEMBERS: <relation>`. Its members are what that relation
    names from the stack, or what its `:INVERSE:` names from a member. `member-of` was not used, because
    it already means person to team.
  - A member is named by `member`, which is a link. The stack is anchored over its members, and the
    model lists them as `members`.
  - A member's model fills the stack's table and never the member's own.
  - A stack states its members' slots in its own `:MODULES:` table, as it states their ports in its
    ports table; a slot stated `empty` there keeps that member's model rows for it out.
  - A node two stacks claim is in neither and gets no rows, not even at its own position.
- **E9:**
  - A model is any off-floor node whose kind has `:PORTS:` or `:MODULES:`, not a kind named `model`.
  - A unit names its model through a relation declared `:TEMPLATE: true`. `instance-of` was not used,
    because it already means service instance to service.
  - A model's rows cite the model's `:SOURCE:` (its datasheet). A row the unit states cites the unit's.
  - A stated row takes from the model's row of the same name every cell it leaves blank (type, module,
    combo, text cells, and on a stack its member). Peers and link cells never come from a model. Such a
    row lists the columns it took as `filled`, and cites the model's source as `model_source` beside
    its own, so the datasheet a cell came from stays cited.
  - A unit outside a stack whose model names ports with `{member}` is filled at its own
    `:STACK_POSITION:`, on no member: a standalone unit of a stackable model. With none it gets no rows
    (`model-needs-stack`); a position is never assumed.
  - A row on an `unknown` slot is not marked on the row. Its `module` names the slot, and the slot's
    `state` says unknown.
  - Each half of a combo pair used twice lists both uses. A conflict therefore keeps the contract's two
    claims.
  - The faceplate `row`/`col` and a model's height in U pass through as text cells. Nothing draws them
    yet.
- **E11:**
  - `:STATUS:` is split only where the map type names the property, as `:INVENTORY_STATUS: STATUS`.
    Another type's `status` may be a vocabulary of its own (the kb-types estate's is), and is left to
    its own rules.
  - The model lists every cited source in `sources`, with its `evidence`.
  - A node's own `:SOURCE:` is listed on the node as `source`, whether or not it has ports, and is
    cited like a row's.
  - "Unsourced" is the absence of `source` on a row and of `sources` on a link. No field marks it.
- **Errors:**
  - Whatever cannot stand is named in `inventory_errors` (node, row, reason, value), and nothing is
    guessed around it.
  - The reasons are:
    - `unknown-type`, `unknown-status`, `unknown-row-status`, `unknown-evidence` and
      `unknown-module-state`;
    - `two-models`, `two-sources`, `two-members` and `member-of-two-stacks`;
    - `member-not-in-stack`, `member-mismatch`, `member-on-logical`, `no-stack-position`,
      `stack-position-taken`, `model-needs-stack` (a model whose names hold `{member}`, named outside a
      stack) and `model-names-no-member` (a member's model whose names don't);
    - `module-dangling`, `combo-dangling`, `peer-on-lag` and `peer-on-svi`.
- **E10:**
  - Only a `patch` cell that links names a panel (the row's `panel`). A `patch` written as text stays text.
  - The model lists each panel's uses in `panels`.
  - A shared position is a port conflict whose node and port are the panel and its position
    (`patch-port-shared`). Its connections are not drawn, as E3 rules.
  - A label that no single connection has on all of its rows names each of those rows in
    `inventory_errors` (`cable-shared`). It is not a port conflict, because it names no one port.
- **E12:**
  - A cluster is any kind declaring `:REGION:`.
  - Any placement relation may name a region node. The node joins the region's `members`, has no anchor
    to it, and is never unanchored.
  - Two new errors:
    - `host-not-in-cluster`, for a host named alongside the region that is not one of its members;
    - `region-on-other-floor`, for a node whose floor is not the region's.
  - A region that isn't drawn takes no one.
  - The fixture's `hosted-on` is `0..2`, so that a VM can name its cluster and its host.
  - Duplicate addresses are listed in `address_conflicts` (subnet, address, every row), not in
    `port_conflicts`, because an address is not a port. A row with no subnet is compared with nothing. A
    prefix length is not part of the address.
- **More errors:** E10 and E12 add the reasons `two-panels` (a `patch` cell linking two nodes),
  `cable-shared`, `host-not-in-cluster` and `region-on-other-floor`.

## Amendment 4 (2026-12-15): link checks within reach, and checks on change

Two requests from a team whose KB gates its commits on link checks:
- run the link checks over the nodes linked from one node, to a declared depth, reproducibly;
- run checks when a node changes, and tell the agent that made the change what needs review.

**E1. `*` is every relation.** A path spec (D6.1) may name `*`, alone or with other relations. It
matches every edge, untyped `[[id:]]` links (relation `references`) included. A KB written mostly in
plain links has almost no typed graph: in the requesting team's KB every link was untyped, so a typed
path alone could not walk it at all. `over *` is the default path for a check scope.

**E2. A check scope.** `dangling` (and the link checks that follow it) may run over the nodes a path
reaches from a start node: the start and every node within `depth` hops of it. Every link written in
one of those nodes is checked, including a node on the depth frontier, whose own links the walk does
not follow. A link that names no node cannot be followed, so it ends the walk there and is itself the
finding.
- The walk is D8's core, with its budgets. A walk that runs out reports one `not-evaluated` finding
  (D6, "Budgets"), and a run with no error but a `not-evaluated` is **not a pass**: `mae check` exits
  3 for it, distinct from 0 (clean), 1 (an error finding) and 2 (the check could not run). A start
  the KB does not hold is a 2, never a clean report.
- **Reproducible.** The report is a pure function of the files, the start and the spec. The run names
  its input and output: a corpus digest over every file read (path and content hash, in path order),
  and the report digest, the SHA-256 of the JSONL. Both go to stderr so stdout stays the D6 JSONL.

**E3. Checks on change, and the agent told.** A node write through MAE runs the link checks scoped
to the written node and the nodes linking to it (`over * inverse depth 1`), because a change can
break a link written elsewhere as well as its own.
- An agent's write tool returns the findings its write introduced in its own result, in ADR-086's
  shape, so the agent learns of them in the response to the write itself, with no notice to miss or
  poll for.
- Findings from writes the agent did not make (the human's saves, the file watcher) go to the
  notification bus (ADR-024) and to a review-queue read that the agent can call.
- A new hook, `kb-check-findings`, fires with each result, so a user can extend what happens next.
- **Principle #16.** The agent reads findings and never silences them: turning the checks on change
  off, or changing their scope, is the Privileged tier, like a suppression (D12).

**Not decided here.** Strict mode (D12) stays the owner's per-KB opt-in. E3 reports and never
refuses a write.
