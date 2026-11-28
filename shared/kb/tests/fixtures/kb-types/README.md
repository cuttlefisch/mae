# ADR-121 first-version test KB

Test data for ADR-121 (KB types). No code reads it yet. Each phase's first test loads it and fails
until that phase is built.

## Contents

- **`shop/`**: an invented web shop's infrastructure, the KB under test:
  - `type-shop-map.org` is its `kb-type` note;
  - every other file is one node, or a few headline nodes.
- **`kb.org` in every KB**: its declared identity (`:KB_ID:`).
- **`shop-copy/`**: an offline copy's declaration only, sharing `shop`'s identity.
- **`partner/`, `partner2/`**: two small KBs for D10. Each holds a `std:ctl-2`, so an unqualified
  link to it from `shop` is ambiguous. `std:ctl-1` exists in `shop` and `partner`, so it resolves
  in its own KB.
- **`runbooks/`**: a KB of a type tied to the shop's map (D16, `:MAP: tied`). Its procedures
  cover shop hosts and VMs. The hosts' `COVERED_BY` links name them unqualified and resolve across
  KBs, because the ids are absent from `shop` and present only here (D10).
- **`partner2/type-bare.org`**: a type with no `:MAP:` declaration. A map view of it is refused.
- **`restricted/`**: a KB the test reader may not read. A link into it is `unresolvable` whether its
  target exists (`sec:vault`) or not (`sec:missing`), and the two findings must be identical apart
  from the id the link names.
- **`expected/`**: the oracle.
  - `findings.json`: every finding the type's checks must report, located by file, line and the
    SHA-256 of the line's bytes without its newline. Also `must_not_fire`, the near misses that must
    stay silent.
  - `edges.json`: the `links` relation after T1, which does not depend on the type, plus what must
    not become an edge. It is the T0/T1 oracle.
  - `floor_model.json`: `floor_model/1` for the facet `layer` (T11).
  - `view-hosts-by-status.json`: the one stored view (D7).
  - `federation.json`: which KBs may and may not be federated together (D10).
  - `map-declarations.json`: which types are in the map, which are tied to it, and which are
    refused (D16).

Every check type in D6 is exercised by at least one violation in `findings.json` and, where a near
miss exists, by one entry in `must_not_fire`.

## How the oracle was made

- The findings are written by hand, one per crafted violation.
- Only each finding's location (line and hash) is computed from the files, so a fixture edit cannot
  silently move a finding.
- The edges are listed by applying T1's rule to the files.
- The generator scripts are not committed. Regenerating means re-running them, and a reviewer reads
  the JSON diff.

## Parameters a test must set

- **Evaluation instant:** `as_of` (2026-12-01). Every check relative to time takes it as an input,
  never the clock (ADR-121 D6). Findings marked `dated` never gate.
- **KB identities** come from each KB's `kb.org` (`:KB_ID:`, ADR-121 D10). The harness assigns
  nothing.
- **Access:** the reader may read `shop`, `runbooks`, `partner` and `partner2`, but not
  `restricted`.
- **Federation:** `shop-copy` declares `shop`'s `:KB_ID:`. Registering both is refused
  (`federation.json`).

## What each part exercises

- **Every D6 check type:** a crafted violation, and a near miss where one exists (`must_not_fire`).
- **D1's default filter:** in `edges.json`, `default_visible` is false only for property edges whose
  relation the pinned type does not declare (`status`, and `escalation` from a non-node headline's
  drawer, D5.2).
- **Suppressions (D6, D12):** `findings.json` lists them. The proposed `allow:storefront-ledger`
  suppresses nothing, so `svc:storefront-api`'s forbidden path is still reported.
- **Map placement (D16) and derived facets (D4):** the procedures sit in `floor_model.json`'s
  `tied` group with their derived layers, linked into the floors by `tie_links`, with the reverse
  index in `covered_by`. They are never on a floor.
- **`some_hidden` (floor_model):** true, from `svc:orphan`'s readable link into `restricted`.
- **Identity over time (D6):** `vm-moved` reports `identity-changed`; `vm-moved-recorded` records
  the move in `IDENTITY_ALIASES` and reports nothing.
- **Register rows (D5.9):** `dp:dns` and `dp:cdn` name rows by bare reference, which is allowed.
  `note:cdn-followup` links to a row, which is `dangling`.
- **Ambiguity:** an alias shared by two OS values (`Debian`, ADR-121 D4), and an id held by two other
  KBs (`std:ctl-2`, D10).

## Conventions this fixture follows

Each was raised while building the fixture and is now decided in ADR-121; the ADR's review record
lists them (H1 to H14):
- pipes in table patterns (D2);
- vocabulary membership (D4);
- `ref-form` scoped to relations (D6);
- selectors (D6.1);
- cycle and duplicate reporting (D6);
- multi-valued identity members (D6);
- `proposed` in `floor_model`;
- unresolved view groups (D7);
- the `:PROPOSAL:` spelling (D15);
- `rel` stored as the lower-cased key (D5.1);
- D1's type-note exception;
- the `field`/`column` marker of a table schema (D5.9);
- own-KB-first resolution (D10).

In a kind's main schema table, an absent `location` means `drawer`. Every row of a field-table
schema is located in that table.

A second batch of review findings, on the web core's seams, is still to come. Anything it changes is
fixed here in the same round.
