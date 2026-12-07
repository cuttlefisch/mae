# What a collector must provide (ADR-123 D7)

`mae-verify` decides requirements over a snapshot of a system. It cannot decide anything the
snapshot does not show. This document is for whoever builds the collectors and the snapshot
assembler. It says what they must provide, and what happens to a verdict when each piece is
missing.

A worked example sits in `shared/verify/examples/evidence/`:
- `snapshot.json` is the system;
- `catalogue.json` holds the requirements and the shared library of definitions.

`shared/verify/src/evidence_example_tests.rs` checks the example against this document. It
decides the example, then applies each gap listed below. For each gap it checks that exactly the
verdicts named here change, and no others. If this document and the code disagree, that test fails.

## The model

Kinds are declared in the snapshot's schema; nothing below is built into the kernel. The names are
the example's, and a catalogue can choose its own. The shared definitions read these names, so a
catalogue that renames a kind must rename it in them too.

| Kind | Ends | Attributes | What it is |
|---|---|---|---|
| `asset` | | `class` | A thing requirements are about. |
| `source` | | `name` | An upstream system evidence comes from, owned by the catalogue. |
| `evidence` | `source` → `asset` | `claim`, `holds`, `method`, `collected_at`, `verified`, `raw_sha256` | One record of what a source said about an asset. |
| `person` | | `class` (`person` or `agent`) | A resolved identity, not an account. |
| `procedure` | | `period` (seconds) | Something that must be done once per period. |
| `execution` | | `at`, `verified` | One run of a procedure. |
| `of` | `execution` → `procedure` | | Which procedure a run executed. |
| `performed-by`, `approved-by` | `execution` → `person` | | Who did it and who approved it. |
| `reconciliation` | | `at`, `inventories` | A dated check that a list is complete. A closure claim's basis. |

## The evidence record

Every field is needed: without it, some requirement can only be unknown, or can be fooled.

| Field | Set by | Without it |
|---|---|---|
| source (the edge's `from`) | collector | Independence cannot be counted. Two records from one source count once. |
| asset (the edge's `to`) | collector | The record is about nothing. |
| `claim`, `holds` | collector | Nothing is asserted. `holds: false` is a record *against* the claim. |
| `method` | collector | One of `observed` (a probe), `declared` (configuration), `attested` (a person signed it), `inferred` (a model or agent concluded it). `inferred` never counts. |
| `collected_at` | collector | Freshness is unknown. A record dated after the instant counts for nothing. |
| `raw_sha256` | collector | The verdict cannot be traced to the raw record. |
| `verified` | **assembler only** | See below. Absent, every requirement that needs the record is unknown. |

**`verified` is not the collector's to set.** The assembler sets it after checking two things.
- A registered collector key signed the record, over its `raw_sha256`.
- The raw bytes, kept outside MAE in immutable storage, hash to that value.

It copies only facts it checked. It never decides trust, freshness or precedence; those are
formulas.

**Not built yet: the assembler.** Until it exists, `verified` is whatever the snapshot's author
wrote, and the kernel cannot tell. A pass over a hand-written snapshot proves that the requirement
follows from the snapshot, not that the snapshot is true. Signing records and attributing them to a
person or an agent is ADR-124's subject.

## Completeness: closure claims

Unless a snapshot says otherwise, a kind is open: there may be objects of it that the snapshot
lacks. Some formulas need it closed:
- "for every X" passes only with X closed;
- "there is no X" passes only with X closed;
- "at least N" fails only with X closed.

"There is an X" and "at least N" need no closure to pass.

The kernel accepts a closure claim only when all three hold:
- it names a basis of objects that exist;
- it states an `as_of` no later than the instant;
- its `as_of` is no older than the catalogue's `max_closure_age`.

What the example closes, and why:

| Closed kind | Why | Basis in the example |
|---|---|---|
| `asset` | "Every server" ranges over it. | A reconciliation against three inventories. |
| `evidence` | "Contradicted by none" ranges over it. | The evidence log's reconciliation. |
| `source` | Refuting "two independent sources" ranges over it. The kernel does not reason that a new source has no evidence because the evidence log is closed. | The catalogue's register of sources. |
| `procedure` | "Every procedure" ranges over it. | The log's reconciliation. |
| `performed-by` | Four eyes compares the approver with **every** performer. | The log's reconciliation. |

**A complete inventory is the largest single collection task.** One reconciliation must:
- compare every inventory of the estate (a hypervisor's API, infrastructure-as-code state, DNS, a
  network scan);
- map each item one-to-one onto assets;
- be repeated more often than `max_closure_age`.

Without it, no "every asset" requirement can pass.

## Procedures

An execution record names:
- the procedure it executed;
- when it ran;
- whether its record verified;
- every performer;
- its approver.

People are resolved identities, so one person with two accounts is one `person`.
An agent is a `person` of class `agent`. It can perform a step, but it can never approve one.

## The shared definitions

Each lives in `catalogue.json`, and each is reached by a requirement there.

| Definition | Meaning |
|---|---|
| `(fresh AT MAX)` | `AT` is no later than the instant and no older than `MAX` seconds. |
| `(trusted E)` | `E` verified, and its method is `observed`, `declared` or `attested`. |
| `(usable E MAX)` | Trusted and fresh. |
| `(says E A CLAIM V)` | `E` is about `A` and says `CLAIM` is `V`. |
| `(shown N A CLAIM MAX)` | At least `N` distinct sources have a usable record that `CLAIM` holds for `A`. |
| `(contradicted A CLAIM MAX)` | A usable record says `CLAIM` does not hold for `A`. |
| `(four-eyes X)` | A person, not an agent, approved `X`, and performed none of it. |
| `(executed P)` | `P` has a verified execution within its period, with four eyes. |

A disagreement between usable records fails the requirement it touches, and also fails
`evidence.consistent`. It is never resolved by picking one record.

## Each gap, and what it does to a verdict

Starting from the example, where everything passes except `staff.trained`, which has no formula:

| Gap | Changes |
|---|---|
| A record is `inferred` | `mfa.servers` fails (one source left). |
| A record's signature did not verify | `mfa.servers` fails. |
| A record's `verified` is absent | `mfa.servers` is unknown. |
| A record is older than 30 days, or dated after the instant | `mfa.servers` fails. |
| The source register is not closed, and one source is left | `mfa.servers` is unknown, not failed. |
| Two records come from one source | They count once: `mfa.servers` fails. |
| A usable record says MFA is off | `mfa.servers` and `evidence.consistent` fail. |
| An `inferred` record says MFA is off | Nothing changes. |
| The evidence log is not closed | `mfa.servers` and `evidence.consistent` are unknown. |
| The inventory is not closed, or its claim is older than a day | `mfa.servers` is unknown. |
| A server has no evidence | `mfa.servers` fails. |
| A server's class is unknown | `mfa.servers` is unknown. |
| The reconciliation compared one inventory | `inventory.reconciled` is unknown. |
| The performer approved it, or an agent did, or the approver also performed | `procedures.four-eyes` fails. |
| The record of performers is not closed | `procedures.four-eyes` is unknown. |
| The run is outside its period, or its record did not verify | `procedures.four-eyes` fails. |
| A procedure was never run | `procedures.four-eyes` fails. |
| The list of procedures is not closed | `procedures.four-eyes` is unknown. |

Unknown is not a softer fail. It means the evidence does not decide the requirement either way, and
the report lists what blocks it. The command exits non-zero on any unknown: 2, or 1 when something
also failed. So a pipeline never reads "nothing failed" as "everything holds".

## What a verdict rests on

`mae-verify basis SNAPSHOT REPORT [OUT]` writes, for each requirement of a report, what its
verdict rests on (`maeverify-basis/1`). It decides nothing and changes no verdict. Each row has a
class:

| Class | Meaning |
|---|---|
| `measured` | The verdict rests on at least one verified `observed` record. |
| `documented` | It rests on verified `declared` or `attested` records, and on no observed one. |
| `stated` | It rests on no record that counts: only on the snapshot's own attributes, such as a system map. |
| `undecided` | The verdict is unknown, refused or not machine-checkable, so it rests on nothing. |

A record that is `inferred`, or not known to be verified, is listed but counts for nothing.

Each row also lists:
- every object the verdict rests on;
- the evidence records among them, with each record's method, `verified` and age (the instant
  minus `collected_at`);
- the oldest and newest of those ages;
- the closure claims the verdict relied on, each with its age and its own basis.

**"Rests on" is not "is mentioned by".** A pass rests on the objects that its certificate shows
to exist, such as the record that a "there is a record that …" check finds, and the sources
that an "at least N" check counts. A fail rests on its counterexample. Objects that a certificate only enumerates
are never part of the basis: "for every", "there is no" and a refuted "at least N" check each of
them against a closed kind. So in the example, `evidence.consistent` checks every record and
rests on none of them, and `mfa.servers` does not rest on the assistant's inferred record that
its "contradicted by none" check goes through. A pass of `mfa.servers` rests on the four records
from the scanner and the identity provider, and is `measured`. A fail caused by a contradicting
record rests on that server and that record.

Every kind named `evidence-<asset kind>` is an evidence kind too, since an edge's ends are each of
one kind and the snapshot assembler declares one evidence kind per asset kind (`evidence-vm`). Each
of them must carry the attribute names. The evidence kind and its attribute names are the ones in
this document by default. A catalogue
that chose its own passes them with `--names NAMES.json`. A name the snapshot's schema does not
declare is refused, rather than quietly making every row `stated`. The command checks each
certificate again against the snapshot it is given. A report decided over another snapshot is
refused, with exit status 3, and nothing is written. The exact rule is in
`shared/verify/src/basis.rs`.

## Retention

MAE holds hashes, not raw evidence.
- The raw records stay in immutable storage, keyed by `raw_sha256`.
- The report binds each verdict to the formula's hash and to the certificate the kernel checked.
- The OSCAL export (ADR-123 D8) names the snapshot, the catalogue and the report by SHA-256.

So a verdict can be traced to the bytes it rests on, and re-decided by anyone who has them.
