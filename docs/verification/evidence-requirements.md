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
| `evidence` | `source` → `asset` | `claim`, `holds`, `method`, `collected_at`, `verified`, `raw_sha256` | One record of what a source said about an asset. The assembler writes `evidence-<asset kind>/<claim>`, one per asset kind and claim. |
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

**`verified` is not the collector's to set.** The assembler (`mae-verify assemble`, below) sets
it, and copies only facts it checked. It never decides trust, freshness or precedence; those are
formulas.

**What `verified` checks today.** A record is `verified` when two files hash to the values that a
`SHA256SUMS`-format manifest in the store lists for them: the record's raw file, and its capture's
`manifest.json`. Every record also carries `integrity: "manifest-sha256"`, which names that check.
This shows the bytes are the ones listed. It does not show who listed them: anyone able to write the
store can rewrite a manifest.

**A collector's signature.** A collector signs its capture's own `SHA256SUMS` with an SSH key, in
OpenSSH's `sshsig` format under the namespace `maeverify-capture`:

```
ssh-keygen -Y sign -n maeverify-capture -f KEY SHA256SUMS      # writes SHA256SUMS.sig beside it
```

Given a **collector list** (`maeverify-collectors/1`, passed as `--collectors`), the assembler checks
it. The list names each collector (a plain principal: letters, digits and `. _ @ -`), its Ed25519
public key in OpenSSH form, and the sources it may sign for:

```json
{"format": "maeverify-collectors/1",
 "collectors": {"reader@host-1": {"key": "ssh-ed25519 AAAA…", "sources": ["src:vcenter"]}}}
```

A record is **signed** when its capture's `SHA256SUMS.sig` verifies over the exact bytes of that
capture's `SHA256SUMS`, under a listed key, in that namespace; the record's source is one that
collector may sign for; and the record verifies, with that signed listing naming its file, its
capture's `manifest.json` and its document, if any, at the hashes they have. A signed record carries
`integrity: "collector-sshsig"` and `signed_by`, the collector's name; every other record keeps
`manifest-sha256` and has no `signed_by`. A catalogue requires a signature through `integrity`, which
every record states: `(= (attr e integrity) "collector-sshsig")`.

The log lists every capture that carries a signature, as `signed`, `refused` with the reason (a key
the list does not name, another namespace, a listing changed after signing, a signature that is a
link or is no signature, a reading copied into another capture) or `unchecked` (no list was given).
A refused signature makes the run unclean (exit status 2); its records stay evidence, verified or
not by their hashes, and unsigned. `SHA256SUMS.sig` is not a raw output: it does not make its
capture unclean. `mae-verify signers LIST` prints the list as an OpenSSH `allowed_signers` file, each
key restricted to the namespace, so `ssh-keygen -Y verify` can check any capture independently of
this code.

What a signature does not show. It carries no trusted time: the `collected_at` it covers is the
collector's own claim, so removing a key from the list unsigns every record it ever signed, and the
list has no validity window. Nor does it name the capture's folder: a signed capture copied whole
into a second folder would verify twice. So a `manifest.json` whose exact bytes are in two captures
is one reading copied, and the signature of every copy is refused. A reading's own `collected_at`
keeps two real readings apart; a collector that could write the same manifest twice must date it
to the second. A key that several programs running as one user can reach shows only
that one of them signed; keep it in an agent that confirms each use. Attributing records to a person
or an agent is ADR-124's subject.

A pass over a hand-written snapshot, with no assembler involved, proves that the requirement follows
from the snapshot, not that the snapshot is true.

## The snapshot assembler

```text
mae-verify assemble SNAPSHOT.json CLAIMS.json OUT.json LOG.json STORE... [--source-kind KIND]
```

It reads a snapshot (typically a system map's projection) and one or more stores of captures. It
writes the same snapshot with evidence added, and a log of every record (`maeverify-assembly/1`).
Exit status: 0 when every record became verified evidence and every kind declared complete was
closed; 2 when any record was refused, unresolved or unverified, something in the store is `unread`
or `unpublished`, or a declared kind was left open; 3
when nothing could be assembled, and then nothing is written. SNAPSHOT, OUT and LOG must be three
different files however spelled, and OUT and LOG must not be links. Each output is written to a new
file beside it and renamed into place, the log first, so a reader never sees half of either; the log
carries the snapshot's SHA-256 (`snapshot_sha256`), so a log beside a snapshot it does not describe
shows itself. An error that would quote something looking like a credential is withheld.

**A store** is one or more folder trees, none inside another. Any folder holding a regular
`manifest.json` is a **capture**, labelled by the store's folder name and its path
(`store/2026-12-07-read`). A **manifest** is a regular file in `sha256sum` format, its paths relative
to its own folder. Inside a capture's folder tree only a file named exactly `SHA256SUMS` in a
capture's own folder is one: a raw output named `SHA256SUMS` or `*.sha256` (a host's own, copied with
the rest) is data, and must not vouch for its neighbours. Outside every capture,
`SHA256SUMS` and `*.sha256` both are. A file listed with two different hashes is a conflict and never
verifies. A manifest whose name contains `.before-` holds the hashes from before a redaction, and is
not read. Links, to files or folders, are never followed: a record whose file is reached through one
does not verify. Nor does a record whose file lies in another capture's folder nested inside its
own: a capture cites its own outputs. A manifest that cannot be read (a malformed line, a path
leaving its folder) makes every file under its folder **unreadable**: none of them verifies, and no
capture there is clean. The rest of the store is assembled. What may be a capture but cannot be read
as one (a `manifest.json` that is not a regular file, a link to a folder or to nothing) is counted in
the log's `unread`; any makes the run unclean and voids every closure.

A folder whose name starts with `.` is **unpublished**: it is never read. A collector writes a capture
under a hidden name and renames it once sealed, so a hidden folder is a capture not yet published, or
one whose publication was cut short; a sealed copy beside its published twin is therefore not counted
twice. A hidden folder holding a `manifest.json` at any depth is counted in the log's `unpublished`;
like `unread`, any makes the run unclean and voids every closure, since it may hold a later record.

**A capture's `manifest.json`** (`maeverify-capture/1`) states what each raw file says:

```json
{
  "format": "maeverify-capture/1",
  "source": "src:inventory", "method": "observed",
  "collected_at": "2026-12-07T10:31:00Z", "collector": "operator-1",
  "records": [
    {"file": "81-hw.txt", "asset_ref": {"inventory_id": "vm-1"}, "claim": "version", "value": "8.0", "holds": true},
    {"file": "81-hw.txt", "asset": "vm:b", "claim": "hosted_on", "value_ref": {"inventory_id": "host-1"}, "holds": true, "step": "read/2"}
  ],
  "unresolved": ["an id the capture could not parse"],
  "complete_for": [{"claim": "version", "over": "vm"}]
}
```

`source`, `method`, `collected_at` and `collector` are defaults that a record may override. Times are
RFC 3339 in UTC (`Z` or `+00:00`). `asset` names a map object by id; `asset_ref` names it by one
attribute, which must match exactly one object that is not an edge. A record has one or the other.

**The claim registry** (`maeverify-claims/1`) lists the claims a capture may make, and the form of
each one's value. A value is compared only in its claim's form, so a value in another form is
refused, never read as a mismatch.

| Form | Value |
|---|---|
| `none` | No value: `holds` is the fact. |
| `decimal` | A non-negative integer in canonical decimal: `30`, never `030`, ` 30` or `VLAN 30`. |
| `token` | One word: no whitespace, at most 128 characters. |
| `text` | No control characters, no surrounding whitespace, at most 256 characters. |
| `node` | A map object: `value` is its id, or `value_ref` resolves it as `asset_ref` does. |

A claim's name is lower-case letters, digits and `_`, since it is part of a kind's name. A claim may
also give `max_age`, in seconds: how old a reading of it may be (see closing, below). It must equal
the window the catalogue's freshness definition uses for that claim; the assembler does not read the
catalogue, so the two are kept in step by whoever writes them.

A claim may also give `"values": "many"` when several of its values hold at once for one asset, as
the VLANs a trunk allows do (`"one"` is the default, and any other word refuses the registry). It
changes only the contradictions list (below), never a record or a verdict. It is declared per claim,
never per asset kind: a trunk's allowed VLANs and an access port's VLAN are two claims, so two VLANs
on an access port are still listed. A claim with no value (`none`) cannot have many.

Every value must be in NFC. The collector must write the value in the form the map uses: if the map
says `vlan: "30"`, a capture reading `VLAN0030` writes `30`.

**Each record becomes exactly one of:**
- **evidence**, verified or not (an unverified record states why: unlisted, a conflict, an
  unreadable manifest, missing, not a regular file, in another capture's folder, or a changed hash, of
  its file or of the capture's `manifest.json`). Its `raw_sha256` is the listed hash only when it
  verified, and null otherwise;
- **refused**: a field is missing, unknown or malformed, its claim is not registered, its value is
  not in the claim's form, or a value or file name looks like a credential;
- **unresolved**: its asset, or its node value, names no map object or several.

The log counts each record exactly once. Nothing is dropped.

**Evidence kinds.** An edge's ends are each one kind, and the kernel closes a whole kind, so the
evidence about a `vm`'s `version` is of kind `evidence-vm/version`, from the source kind to `vm`
(or `evidence-vm@<domain>/version`, for a `vm` in a declared domain: see below).
The assembler declares one such kind per asset kind and claim it adds evidence about, or that a
capture declares complete, and refuses a snapshot that already declares one. A definition takes the
evidence kind as a parameter where it needs one. Each record has the attributes of the table above,
plus `value`, `integrity`, `collector`, `step`, `capture` and `file`, and the provenance below:
`asserted_by`, `collector_account`, `document` and `document_sha256`.

**Who asserted a record.** A record, or its capture as a default for all its records, may name:
- `asserted_by` (or `asserted_by_ref`, resolved as `asset_ref` is): the map object whose statement
  the record is. For a record read out of a document, that is the document's author, not whoever
  fetched it. A document's own author field is often empty or wrong, so the collector may write
  `"unknown"`. The snapshot then leaves the attribute out, which the kernel reads as unknown, so
  an unknown author is never counted as a second, independent asserter, and its record weighs
  `stated` whatever its method (below). A record that names no asserter has a null one: a probe
  rests on nobody's word. A map with an object named `unknown` makes the word ambiguous, and such a
  record is refused;
- `collector_account` (or `collector_account_ref`): the technical account the read ran under. It
  cannot be `unknown`;
- `document`: the file in the capture the record was read out of. It is checked as the record's own
  file is: if it does not verify, neither does the record, and `document_sha256` is its listed hash
  only when it does.

A party naming no map object, or several, leaves the record unresolved. Which asserters count is the
catalogue's to say, in formulas over these attributes. **Independence** is counted with `at-least`'s
distinct key: `(at-least 2 (e K) BODY asserted_by)` asks for two asserters, `… collector_account)`
for two accounts, and a requirement may ask for both with `and`. Records by one asserter through two
accounts are one asserter; records by two asserters through one account are one account.

**Contradictions.** The log's `contradictions` lists every asset and claim whose records disagree
(one value said to hold and not to hold, or two values said to hold), with each record's id, method,
asserter, `verified` and `collected_at`, oldest first. "Is 8.0" and "is not 7.0" agree. Stated
records are listed with measured ones: a document saying one thing and a probe another is the case a
reviewer most needs to see. Dates are shown, never used to dismiss a side: a value that changed
between two readings is listed too, as is a claim that may rightly hold two values (a machine on two
networks), unless the registry declares the claim `"values": "many"`. Then only one value said both
to hold and not to hold is listed, and every value that holds stays a record about the asset, in the
assembled snapshot. The list decides nothing; a catalogue's own consistency requirement does.

**Closing evidence.** "No record shows X" is a fail only if someone looked for X: a complete log of
captures that never listed backup jobs says nothing about backup jobs. So an evidence kind is closed
only where a capture declares that it enumerated: `complete_for: [{"claim": C, "over": K}]` says the
collector read claim C for every object of map kind K at its source, not only the ones it reported.
The declaration needs the capture's own `collected_at`; one naming an unregistered claim, or something
that is neither an entity kind of the map nor a declared domain (below), is refused whole, and that
capture closes nothing.

**Domains: a source that sees only part of a kind.** If a map kind mixes objects one source manages
with objects it cannot see (hosts of two platforms under one `hypervisor` kind, say), a complete
reading from that source must not close the kind for all of them: every object it cannot see would
fail "has a record". So the claim registry may declare **domains**, parts of a map kind:

```json
"domains": {"vcenter": {"kind": "hypervisor", "where": {"managed_by": "src:vcenter"}}}
```

A map object of the kind whose attributes match every `where` entry (as symbols) is in the domain,
and its evidence is of the kind `evidence-hypervisor@vcenter/version`; an object in no domain keeps
`evidence-hypervisor/version`. A capture declares `"over": "hypervisor@vcenter"` to close that part
only; `"over": "hypervisor"` still means the whole kind and closes every part, each with its own
`assembly-check`. The domains of one kind must not overlap: an object in two refuses the assembly,
named. A domain name is lower-case letters, digits and `_`, and a map whose entity kind has `@` in
its name is refused, since it would read as a part. Every part of a kind that has domains is
declared for every registered claim, read or not: an unread part is an open, empty kind, so its
objects stay unknown rather than being missed by a family. The log's `domains` lists every part of every kind that has domains, with
how many map objects it holds, the objects in no domain (`domain` null) included, so an empty or
partial domain is visible rather than silently closing nothing.

**Kind families.** A requirement about every host must look in every part, and must reach a domain
added later without being rewritten. So a quantifier's kind may be a family, written with one `@*`:
`(exists (e evidence-hypervisor@*/version) …)` stands for `evidence-hypervisor/version` and every
`evidence-hypervisor@<domain>/version` the snapshot declares (the assembler declares every part,
so none is skipped for want of a reading). Before type checking, an `exists` over
a family becomes the `or` of one `exists` per member, a `forall` the `and`, in kind order; the
formula decided, and hashed in the report, is that expansion, so a verdict names every part it
looked in. A family with no member is refused, as an undeclared kind is, and `at-least` refuses a
family, since it counts distinct objects within one kind. A catalogue definition written once over a
family (`has-version`, say) is expanded where it is used, against that snapshot's parts.

A declared pair is closed, as of the end of the newest declaring capture's reading (its
`collected_at`, or its own last record of the pair if later), only when:
- that capture is **clean**: its `manifest.json` verifies, every file in its folder (outside any
  capture nested in it) is listed and every listed file there verifies, no manifest over or in it is
  unreadable, every one of its records became verified evidence, and its own `unresolved` list is
  empty;
- no other capture has a record of the pair collected later (a later record **voids** the closure,
  and the log says so: run complete captures last in each round);
- no capture holds a part that could not be read (a capture refused whole, a record refused or
  unresolved, ids it could not parse, a refused declaration) unless every such part is dated no later
  than that time. What could not be read may be a later record of the pair; a part with no date that
  can be read voids every closure;
- nothing in the store is `unread` or `unpublished`;
- the time is not after the snapshot's instant, nor older than the claim's `max_age`. An absence ages
  like a reading. The catalogue's `max_closure_age` still bounds every closure.

The closure's basis is an `assembly-check` object (`assembly-check:vm/version`) recording when, how
many map objects of the kind there are (`in_scope`), how many have a verified record
(`with_record`), the captures relied on with their `manifest.json` hashes, and the map's SHA-256. A
declared pair left open is logged with its reason; with no closure, a missing record is unknown,
never a fail.

**Credentials never enter.** A value, file name, label or reference that looks like a credential (a
key or password marker, a PEM header, a long mixed base64 run, 40 or more hex digits) is refused, and
every text the log quotes from a record passes through the same check: what looks like a credential
is written as `(withheld: it looks like a credential)`. A capture whose label looks like one is
refused whole under that withheld label, and the rest of the store is assembled. A label is checked
one folder name at a time: the `/` the store puts between them is not part of a name, and a store
named in lower case joined to a timestamped folder would otherwise read as one long base64 run. The
check is a heuristic. A capture must
still never list a file holding key material.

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

## Coverage: what the verdicts speak for

A verdict says whether a requirement holds. `mae-verify coverage CATALOGUE [--snapshot SNAPSHOT]
[--level LEVEL] [OUT]` says how much of the catalogue the verdicts can speak for
(`maeverify-coverage/1`). Each requirement is **checked** (it has a formula, or is an "any of" group),
**evidence only** (no formula, but it lists the records that show it is done) or **uncovered**. The
headline reads "N of M applicable requirements machine-checked; K more have evidence listed; J have
neither", and never "compliant".

A requirement lists what its procedures must leave behind in `evidence`:

```json
{"id": "backup.restore-tested", "quote": "…", "evidence": [
  {"procedure": "proc.backup-restore", "step": "restore test",
   "kind": "evidence-vm/restored", "where": {"method": "observed"}, "max_age": 15724800},
  {"procedure": "proc.backup-restore", "step": "sign-off"}
]}
```

`procedure` and `step` are labels; a named procedure must be a map object, and the report says
whether it is. `kind` is the record kind, or a kind family; `where` keeps only records whose
attributes are those symbols; `dated_by` names the integer attribute that dates a record
(`collected_at` by default). An entry with no `kind` is a step that names no record yet: a gap even
without a snapshot.

Against a snapshot, a record **counts** when it is verified (if its kind has `verified`) and dated no
later than the instant. Each entry is then `present`, `stale` (its newest counting record is older
than `max_age`), `unusable` (records exist, none counts), `missing`, `undated` (`max_age` is set but
a kind lacks the `dated_by` attribute) or `unknown-kind`. The exit status is 0 with no gap, 2 with
one (an uncovered requirement, or an entry short of `present`), and 3 when an input cannot be read.
Coverage decides nothing: a present record may still fail a formula, and listing evidence changes no
verdict (a test holds `run` to the same results with and without it).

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

A record that is `inferred`, or not known to be verified, or whose asserter is unknown, is listed
but counts for nothing.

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

Every kind named `evidence-…` is an evidence kind too, since an edge's ends are each of one kind
and the snapshot assembler declares one evidence kind per asset kind and claim
(`evidence-vm/version`). Each
of them must carry the attribute names, except `asserted_by`: a kind without it weighs each record
by its method, and one with it must declare it a symbol. The evidence kind and its attribute names are the ones in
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
