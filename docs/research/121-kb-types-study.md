# ADR-121 study: what MAE has for KB types, and what each requirement costs

Evidence for ADR-121. Read against `main` at 19f1d223 (0.14.220), 2026-11-28. Every claim names the
file it was read from; claims about Emacs and org-roam were read from their sources (Emacs 30.2
`org-id.el`, org-roam at 903bd4e). Examples use an invented web-shop infrastructure KB
(`svc:checkout`, `svc:payments`, `host:vm-12`).

## 1. How MAE stores and serves KB structure today

### Nodes and properties

- `nodes` (`shared/kb/src/cozo_store/schema.rs`) holds `kind: String`, `properties_json: String`,
  `tags_json`, `aliases_json`, `todo_state`, `priority`, `assignee`, `due_date`, `sprint` and the CRDT
  bytes. The CRDT is truth and the row is a projection (ADR-029, ADR-093).
- `Node::properties` is `HashMap<String, String>` (`shared/kb/src/lib.rs`): one string value per key,
  keys lower-cased by the ingest (`shared/kb/src/org_ingest.rs`).
- `node_property.rs` (#1055) gates writes: printable-ASCII keys, `ID`/`KIND`/`ALIASES`/`END`/
  `PROPERTIES` reserved, no trailing `+`, one-line values with no blank edges, and **one hard-coded
  closed value set**: `role` must be `source|atom|molecule|hub`. That single enum is the only value
  typing MAE has; a declared value set generalises it.
- `kind` is still converted to a 14-value enum by `NodeKind::from_str_lossy`, and an unknown kind
  becomes `note`. ADR-114 (accepted, **not built**) fixes this: no `kind_vocab`, `kind_raw` or match
  key exists in the code.

### Links

- `links {src, dst, rel_type => display, weight, confidence, created_at}`. Its only writer is
  `write_node_atomically` (`cozo_store/links.rs`), fed by `derived_links(node)` = `Node::edges()` =
  mae-org's KB links in the **body** (ADR-112 O4). `display` is written as `""`. A link's `attrs`
  (unknown `?key=value` pairs, ADR-030) are parsed and then dropped: there is no column for them. No
  source position is kept, so nothing can cite the line a link is on.
- **Links in property values are never edges.** The drawer left the body in #655, and the edge
  derivation reads only the body.
- The grammar is mae-org's `link_grammar.rs`: `[[id:T#F?rel=R&w=W&c=C][D]]`. `rel` must match
  `[a-z][a-z_-]{0,63}`, otherwise it defaults to `references`. The store form `T?Q|D` keeps the query,
  so a typed link survives MAE's own round trip (`org_ingest.rs` module doc).
- **The inline form breaks Emacs interop.** `org-id-open` (Emacs 30.2 `org-id.el`) splits only on
  `::`, so `[[id:abc?rel=depends-on]]` looks up the id `abc?rel=depends-on`. org-roam's
  `org-roam-db-insert-link` stores the same path as the destination. A KB opened in Emacs therefore
  gets dead links and no backlinks for every typed link.
- **org-roam already indexes links in property drawers.** Since 2.2 its default is
  `org-roam-db-extra-links-elements '(node-property keyword)`, excluding `ROAM_REFS`. It records them
  as ordinary `id` links and keeps no relation.

### The type system that already exists, and is dead

- `node_types {kind => label, description, namespace_prefix, icon, required_fields_json}` and
  `rel_types {name => label, description, inverse_name, directed}` exist in the schema. Their only
  writer is `seed_type_system()`, which writes 14 kinds (every `required_fields_json` is `"[]"`) and
  20 relations with inverses (`part_of`/`has_part`, `requires`/`required_by` …).
- Nothing reads `inverse_name` or `directed`. Every traversal is undirected (`graph.rs`,
  `graph_query.rs`). `known_rel_types()` is read only by the `(kb-rel-types)` primitive. Link
  relations are never checked against it, although ADR-101 assumes "validated at write".
- **Defect:** `(kb-add-rel-type! …)` (`crates/scheme/src/runtime/kb_primitives.rs`) enqueues the
  ex-command `kb-add-rel-type`, which no code registers. It also joins its arguments with spaces, so a
  description could not survive anyway. The primitive is documented with an example
  (`kb_seed/scheme_api.rs`), and no relation type can ever be added through it.
- These relations are local Cozo rows, re-seeded on open. They are not in the CRDT, so they never
  travel with a KB. `daemon/src` never calls `seed_type_system`.

### Views

- `views {id => title, kind, query, display_config_json, …}` holds six seeded views (kanban, backlog,
  sprint, timeline, agenda …). Each is a raw Datalog string plus a display JSON, selecting
  `kind = "task"`. `kb_view_query` runs them. Like the type relations, they are local, seeded and
  never replicated.
- ADR-119's web core derives listings and backlinks per KB. ADR-112 D6 puts dynamic blocks and views
  in the user (Scheme) layer, which is not built.

### Checks

- `health_report` (`cozo_store/health.rs`): counts, by-kind and by-rel breakdowns, orphans, broken
  links, hubs. `hygiene_suggestions` rows carry `category, message, confidence, status`. `kb_agenda`
  has `orphan`/`dead-end`/custom-Datalog modes.
- No declarative check, no finding format with a source position, nothing per KB.
- `(kb-raw-query)` is `tier::PRIVILEGED` (`io_packages.rs`). Arbitrary Datalog is treated as a
  privileged act, and it can write (`:put`/`:rm`).

### Traversal

- `bfs_neighborhood`/`neighborhood_over` (`graph_query.rs`): untyped and undirected, with a depth
  limit.
- `shortest_path` (`graph.rs`): undirected, capped at 10 hops, and it **returns only `[from, to]`**,
  never the path.
- `ScopedBackend::typed_links_from/to` give `(dst, rel)` from a store. The in-memory
  `KnowledgeBase` returns `None` for the relation ("the in-memory KB has no relation types"), so any
  federated path that walks in-memory instances loses relation types.
- No cycle detection, no reverse closure (impact), no direction or relation filter.

### Search

- There are two rankers:
  - Cozo/Tantivy FTS over `title . body . properties_json . aliases_json`, with a post-verification
    join (`kb_store_impl.rs`);
  - the in-memory term scorer `KnowledgeBase::search_ranked` (`lib.rs`), with `namespace_prior` and
    `kind_role_prior`: 0.85 for category/meta or `role: hub`.
- Optional vector RRF (ADR-061 F2), `required_tag` hard filtering (ADR-082), and sort modes
  (activity, alphabetical, recency).
- **Federated results are concatenated per KB, not merged by score** (`kb_federated_search_scoped_impl`,
  `crates/core/src/editor/kb_ops/search.rs`). The primary KB comes first, then instances in map order,
  then system KBs. A cross-KB rank is not meaningful today.
- Property values are full-text searchable through `properties_json`. Nothing filters on a property
  value, a kind or a neighbourhood.

### Federation and addresses

- A link target is a bare node id. Federated graph reads resolve an id "in whichever KB is consulted
  first" (`graph_query.rs`, `ScopedBackend` doc). ADR-105 gives KBs stable `kb_id`s, but no link
  syntax names one.
- No per-KB declaration store exists. ADR-112 D4 ("the KB's own settings … which properties become
  edges") and ADR-114 D2 ("the KB's declarations, replicated with the KB, edited by an Owner") both
  assume one. `grep` finds no `KbDeclarations`, `kind_vocab` or node-rule code.

## 2. The requirements against the code

Costs are relative: S is days, M is one or two weeks of PRs, L is several phases.

| # | Exists | Missing | Cost |
|---|---|---|---|
| R1 declarative | dead `node_types`/`rel_types`; seeded `views` | a per-KB declaration that travels with the KB; a reader | M |
| R2 native + user | ADR-104's compiled catalog; ADR-114 D5's frozen `mae-builtin/1` (design) | a type catalog, pinning, extension rules | S after R1 |
| R3 kinds + typed props | `kind` string (lossy); `properties` map; the `role` enum | **ADR-114 itself** (prerequisite, L); property schemas; validation | M + ADR-114 |
| R4 typed links | ADR-030 inline grammar; `rel_types` with inverses (unread) | property-form edges; domain/range; cardinality; rules; inverse-aware queries; source spans; `attrs` and `display` kept | M |
| R5 facets | tags; properties | closed, optionally ordered value sets; kind-level defaults | S over R3 |
| R6 generated views | `views` relation; ADR-119 listings | type-declared views; one renderer per surface; opt-in single-writer materialisation | M |
| R7 checks | `health_report`; hygiene; agenda modes | declarative checks; a finding format with a position; a safe query form | M |
| R8 traversal | untyped BFS; endpoint-only shortest path | typed, directed, bounded paths that return the path; cycles; impact; Scheme/MCP parity | M |
| R9 search | FTS; priors; `required_tag`; aliases indexed | facet/kind/neighbourhood filters; merged federated ranking; a measured ranking study | M + study |
| R10 federation | registry; scoped search; ADR-105 ids | KB-qualified targets; cross-KB checks; access-aware resolution | M–L |
| R11 migration | ADR-114 D6 edit groups; ADR-101 pending/accepted (design) | declared classifier rules; reviewed proposals through the write path | M |
| R12 measured | `model_exam`, self-test, search fixtures | a type test format and runner (search and traversal tasks) | S–M |

## 3. Risks found while reading

1. **KB-carried code.** A type that embeds Datalog or Scheme and replicates with a KB is ADR-112 D6
   layer 3: code from KB content running on other machines. That needs a sandbox, owner signing and
   principle #16 controls, none of which exist. Raw Datalog can also write, and MAE already gates it
   as privileged. So a shared type must be data drawn from a closed vocabulary that MAE compiles to
   read-only queries.
2. **A type that changes the graph forces re-projection on every type edit.** It also makes two
   peers with different type versions derive different graphs, which ADR-112 D4 forbids. Types
   should interpret the projection, never shape it.
3. **Generated text in CRDT notes.** If every peer regenerates an index note on change, the writes
   interleave in one `YText` and fill version history with noise (ADR-116). Views must be derived;
   any stored copy needs a single writer.
4. **Controls the agent can edit.** A check bounds what an agent's edits get flagged for. If the
   agent can delete the check, it bounds nothing (principle #16). ADR-114 D2 already makes the
   vocabulary Owner-edited.
5. **Silent untyped fallback.** The in-memory federation path drops relation types. A typed query
   that silently runs untyped returns wrong answers that look right. It must refuse, or the in-memory
   KB must carry relation types.
6. **A changed projection over existing data.** Projecting property links as edges adds edges to
   every existing KB that has id links in a drawer. It needs a `DERIVATION_VERSION` bump
   (`rederive.rs` exists for this) and edge counts measured on copies of real KBs before release.
