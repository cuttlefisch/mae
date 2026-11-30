# The floors view's test estate (ADR-122 F0)

An invented company with two sites, in four KBs. It is the gating fixture for `floor_model/1`
(ADR-121 D16) and for the floors view's layout and stability tests (ADR-122 F1 onwards).

Every name is invented. Every address is in an RFC 5737 documentation range.

## The KBs

| Directory | `:KB_ID:` | What it is |
|---|---|---|
| `map/` | `…0001` | The system map (`type:estate-map`, `:MAP: in`). It has five floors: site, hardware, network, platform and service. |
| `runbooks/` | `…0002` | Procedures composed of steps (`:MAP: tied`, `:COVERS: has-step, covers`). |
| `designs/` | `…0003` | Two designs and an installation guide (`:MAP: tied`, `:COVERS: covers`). |
| `restricted/` | `…0004` | The out-of-band network. The test reader may not read it. |

## Generated and hand-written parts

**Generated.** In `map/`, these files are the generator's output at `Params::BASE`:
- `site.org`
- `hardware.org`
- `platform.org`
- `network.org`
- `vms.org`
- `addresses.org`
- `services.org`

So is `runbooks/procedures.org`. The generator is `tests/estate_gen/mod.rs`. Regenerate these files with `cargo test -p mae-kb --test floor_estate write_base_estate -- --ignored` only when the base shape is meant to change, and then rewrite the oracle by hand.

**Hand-written.** Everything else:
- the type notes and the KB declarations;
- `map/seeds.org` and `runbooks/seeds.org`;
- `designs/`;
- `restricted/`.

The estate holds 157 ids, about 150 nodes.

## Seeded cases, each with its near miss

| Case | Seed | Near miss |
|---|---|---|
| Placement pointing up | `srv:upside-down` hosted on `vm:001` | `vm:001` on `hv:a1-1` |
| Service spanning layers | `svc:legacy` uses `srv:a1-1` | `svc:web` uses `svc:dns-1` |
| Unanchored | `vm:adrift` rests on nothing. `vm:offsite` rests on a host outside the map. | `vm:shadow` rests on a restricted host: anchored nowhere, and `some_hidden` is set |
| Address conflict | `addr:conflict` assigned to two servers | `fw:a` holds two addresses |
| Passing mention | `design:network` mentions `fw:a` in its prose | `design:storage` covers `fw:a` |
| Coverage through composition | `proc:failover`: three steps cover three components | `proc:restart-web`: direct covers, no steps |
| Members drawn twice | `cluster:edge` (the cluster kind also implies a floor) | `cluster:prod` |
| Proposed | `vm:planned`; `vm:rejected` | `vm:accepted` |

## The oracle

The oracle lives in `tests/floor_estate.rs`. It is written by hand from these files, never from
`floor_model`'s output. It covers:
- every seed and near miss;
- the node counts per audience;
- four of ADR-122's tasks:
  - which VMs stop if `rack:a1` loses power (a T4 impact walk);
  - which address is used twice;
  - which procedures cover the database;
  - what on the network floor has no procedure.

**Goldens.** `expected/floor_model.json` (editor) and `expected/floor_model.published.json` are
`floor_model`'s output. Both are validated against the frozen
`docs/verification/fixtures/floor-model/floor_model.schema.json`. Regenerate them with
`cargo test -p mae-kb --test floor_estate write_estate_goldens -- --ignored`, and read the diff.

**Not yet in the estate.** ADR-122's fifth task ("what changes when the planned firewall goes live")
needs lifecycle `status`. So do `columns`, `aspects`, an organisation floor (`placement: none`) and
`people`. None of them is derived until the owner approves their declarations (an ADR-121
amendment). Each arrives with its seed and near miss.

## At size

`cargo test -p mae-kb --test floor_estate write_sized_estate -- --ignored`, with `ESTATE_NODES` and
`ESTATE_OUT` set, writes about `ESTATE_NODES` map nodes. Measured: 2,000 gives 1,963, 5,000 gives
5,123, and 20,000 gives 19,976. The output includes this estate's types and declarations, for the
non-gating benchmark job.

The generator is deterministic, and its seed picks only coverage. Addresses stop at the 762 in the
documentation ranges, so no size makes a conflict by accident.
