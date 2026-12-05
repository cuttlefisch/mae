# floor_model/1

The system map's floors model: what ADR-122's floors view reads. It is ADR-121 D16's `floor_model/1`, plus what the first view needs:
- node `label`, `status`, `state` and `page`;
- `columns`;
- `aspects`;
- `links` for the stairs a selection shows;
- `unanchored`;
- a `rel` on every tie link.

- **`floor_model.schema.json`:** the contract, as JSON Schema 2020-12. A reader ignores fields it doesn't know. It refuses any `schema` value other than `floor_model/1`.
  - A floor may declare `"placement": "none"` (default `"anchored"`) when its nodes rest on nothing below, as on an organisation floor of teams and roles. Its nodes are then never listed as unanchored gaps. This optional field was added after the contract froze; a reader that predates it ignores it, and lists those nodes as gaps.
  - ADR-121 Amendment 3 (E7–E12) adds optional fields only, and changes no existing one:
    - on a port row: `type` and `iftype`, `status`, `source`, `member`, `module`, `combo` and `from`, and on a stated row that took cells from its model, `filled` (the columns) and `model_source`;
    - on a port link: `kind` and `sources`;
    - on a port row, from E10: `panel`, `patch_port` and `cable`;
    - on a port conflict: `reason`. Each half of a combo pair used twice lists both uses, so a conflict still has at least two claims. A `patch-port-shared` conflict's node and port are a patch panel and its position;
    - on a node: `use` and `source`. A node's `status` keeps its five values, and `state` takes `offline`;
    - at the top level: `members`, `modules`, `sources`, `panels`, `address_conflicts` and `inventory_errors`;
    - a region's `members` may include a node placed in it, such as a VM placed in its cluster (E12).

    A reader that predates the amendment draws a logical link as a cable and shows none of the rest. `example.json` doesn't use these fields. The inventory estate's golden (`shared/kb/tests/fixtures/floor-inventory/expected/floor_model.json`) uses every one of them, and its test validates it against this schema.
- **`example.json`:** a synthetic estate (30 nodes on 6 floors) that uses every field. Every id it references exists, except `via` entries, which may name nodes outside the model.
- **`floor-model.org`:** how the model is carried in a git-seeded org KB until ADR-121's T11 serves it natively.

## How the model is carried and found (until T11)

The map KB holds one node whose `:ID:` is **`floor-model`**. A client reads it with `kb/query.get {kb_id, node_id: "floor-model"}`, under the KB's ordinary access check. The published view applies to readers of a review-enabled KB.

The node's body is exactly one `#+begin_src json` … `#+end_src` block, holding the model:

- **Extracting it:** the client takes the lines between the block's two marker lines and parses them as JSON.
- **Formatting it:** the JSON is pretty-printed with two-space indentation, so no line begins with `*` or `#+`, the lines org would read as structure.
- **No other text:** nothing else goes in the body.
- **Truncation:** if the answer says `body_truncated: true`, the client refuses to render and says why. It never draws a partial model.
- **Size:** the seed caps a node at 1 MiB, and `kb/query.get` at 10 MiB.
