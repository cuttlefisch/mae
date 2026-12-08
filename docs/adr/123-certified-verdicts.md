# ADR-123: Certified verdicts over typed system models

**Status:** Accepted (design), 2026-12-05. Phased (V1–V6, below). Built with this ADR: V1, V4 and V5, with the KB projection (D10) and the OSCAL export (D8) added on 2026-12-06, the daemon's periodic checks (D11) on 2026-12-07, and the first snapshot assembler (D7, hash manifests only) on 2026-12-07.
**Relates to:** ADR-121 D6 (checks as declarations from a closed vocabulary; this ADR is the layer that
decides requirements over evidence, and its formulas are data in the same sense), ADR-113 (review: a
requirement's formula is approved like any other controlled text), ADR-120 (the activity record, one
source of evidence), ADR-036 (signed content ops), CLAUDE.md principles #8, #14 and #16.
**Prior art:** listed under *Prior art* below.

## Context

A team that runs systems under a security framework has to show, measure by measure, that what the
framework requires holds of what it runs: every remote access path into a component of a given level
passes a second factor; every backup set has a restore test younger than its period; nobody approves
their own change. Today that is done by reading, by scripts whose output is trusted because someone
wrote them, and by a report that says "compliant" or not.

Three things make that weak, and each has bitten:
1. **An answer is only as good as the program that produced it.** A script that says "pass" has to be
   believed. Nothing lets a reviewer, or a second program, check that answer cheaply.
2. **Missing information turns into a pass.** "Every component has X" over an inventory that missed
   one component is true. A missing field read as false or empty is a silent decision.
3. **Evidence is judged outside the rules.** Which source wins a disagreement, what counts as fresh,
   and how trusted a record is are decided in glue code, so a proof of the rules says nothing about
   them.

MAE holds the inventory, the requirements and the evidence as KB nodes, and has an embedded Scheme.
This ADR adds the piece that decides requirements over them in a way that can be checked.

## Decision

### D1. An untrusted prover, a small kernel, and a certificate for every decided verdict

Each requirement gets one of three verdicts: **pass**, **fail** or **unknown**. A pass or a fail
carries a **certificate**: a proof object a separate, small **kernel** checks against the snapshot
without trusting whatever produced it. Anything the kernel can't verify is reported as unknown, so a
bug in the prover can cost precision, never correctness. This is the certifying-algorithm discipline
(a witness for both outcomes, checked by a simple checker) and the de Bruijn criterion of proof
assistants such as Lean (a large untrusted elaborator, a small trusted kernel).

- The **kernel** is `mae_verify::kernel`: no I/O, no parsing, no dependency beyond the crate's own
  types. It checks a certificate rule by rule and enumerates every domain itself, so a certificate
  can't omit an element.
- The **prover** is `mae_verify::prove`: it evaluates a formula and builds the certificate, or reports
  unknown with the facts that block a decision.
- A **second kernel** in Lean 4 (`shared/verify/lean`) checks the same certificates, and its soundness
  is proved in Lean (D5). Lean's checker is the authoritative gate; the Rust kernel is the fast path
  used while editing. They are kept in agreement by differential testing (D6).

### D2. The model: a snapshot of objects, with unknowns and open kinds

A **snapshot** (`maeverify/1`, JSON) is what the rules are evaluated over:

- `instant`: the evaluation time, an input. Never read from the clock; a report states it.
- `schema`: each **kind** declares its attributes and their types (`bool`, `int`, `sym`). A
  **relation kind** also declares the kinds of its `from` and `to` ends. An edge is an object of a
  relation kind, so it has attributes too (a port, a protocol, "crosses a boundary").
- `objects`: `{id, kind, attrs}`, plus `from`/`to` for an edge. Loading refuses a duplicate id, an
  undeclared kind or attribute, a value of the wrong type, and an edge whose end is missing or of the
  wrong kind.
- **Every JSON input is read strictly**, because two kernels must read one file the same way: an
  object that repeats a key is refused (a common JSON reader keeps the last, another may keep the
  first), a formula or certificate with a field its type does not have is refused, and a symbol
  constant must be in Unicode NFC (the S-expression reader normalises; JSON must arrive normalised).
- **Unknown is first-class.** An attribute that is absent is *unknown*. An attribute set to `null`
  is *known absent*. Neither is false, zero or empty.
- **Kinds are open unless closed.** `closed` lists the kinds whose set of objects the snapshot claims
  is complete. Each claim names its **basis** (the ids of objects, typically reconciliation evidence,
  that justify it) and an `as_of` time. The kernel accepts a claim only when its basis is non-empty
  and resolves, and `as_of` is no later than the instant and no older than the request's maximum
  closure age. Every verdict lists the closure claims it relied on. The kernel does not judge what
  the basis is: any object resolves it. Whether the basis is adequate evidence is for a requirement
  over the evidence kinds to say, or for the reader of the report, which names every claim used.

**Semantics: truth in every completion.** A *completion* of a snapshot fills each unknown attribute
with any value of its type or `null`, and adds any finite number of objects of each open kind (with
any attributes, and, for edges, any ends of the declared kinds). A formula **passes** when it is true
in every completion, **fails** when it is false in every completion, and is **unknown** otherwise.
So a pass can't be overturned by any fact the snapshot doesn't have, and an incomplete inventory is
modelled rather than assumed away. This is the supervaluation reading of a partial model; Kleene's
strong three-valued logic is sound for it, which is what the kernel's rules implement.

### D3. The formula language

Formulas are data (S-expressions as written, JSON as exchanged), never Scheme to evaluate, and are
type-checked against the schema before anything runs: an ill-typed formula is refused, not
evaluated.

```
term    := INT | #t | #f | "sym" | (attr OBJ KEY) | instant | (+ term term) | (- term term)
OBJ     := VAR | (from VAR) | (to VAR)
formula := #t | #f
         | (= term term) | (< term term) | (<= term term)   ; < and <= on ints only
         | (has OBJ KEY) | (same OBJ OBJ)
         | (not f) | (and f ...) | (or f ...) | (implies f f)
         | (forall (VAR KIND) f) | (exists (VAR KIND) f)
         | (at-least N (VAR KIND) f KEY)          ; ≥ N objects with distinct known KEY
         | (no-path (VAR KIND f) (VAR KIND f) (REL ...) [(unless (VAR KIND f) ...)])
```

- **Atoms** are three-valued: an atom that reads an unknown attribute is unknown. Arithmetic is on
  64-bit integers; an overflow makes the atom unknown, never wrapped.
- **`no-path (x K₁ φ) (y K₂ ψ) (R…) (unless (z₁ L₁ β₁) …)`** is graph separation: there is no path
  of **one or more** edges of kinds `R…`, followed in their direction, from an object of `K₁`
  satisfying φ to an object of `K₂` satisfying ψ, such that every object after the first — the last
  included — fails every `unless` selector that applies to it. A selector `(z L β)` applies to the
  objects of kind `L` only, and names what stops a path: an authentication hop, a mediator. An object
  satisfying an applicable selector cannot be entered. The `unless` part may be omitted.
  `(not (no-path …))` says a path exists.
- **`at-least N (x K) φ KEY`**: at least N objects of `K` satisfy φ with pairwise distinct, known,
  non-null values of `KEY`: "two independent sources" is `at-least 2` over evidence by its source.
- There is no recursion except `no-path`, and every quantifier ranges over a finite, named kind.

### D4. The certificate rules

The kernel decides `check(snapshot, env, φ, v, cert)` for a claimed value `v` ∈ {true, false}:

| Formula | Certificate for true | Certificate for false |
|---|---|---|
| atom | none: every attribute it reads must be known, and it must evaluate to the claim | same |
| `not φ` | φ false | φ true |
| `and` | each conjunct true | one conjunct (index) false |
| `or` | one disjunct (index) true | each disjunct false |
| `implies a b` | a false, or b true (tagged) | a true and b false |
| `forall (x K) φ` | K closed (a valid claim); φ true for **every** object of K, which the kernel enumerates | one object of K, φ false |
| `exists (x K) φ` | one object, φ true | K closed; φ false for every object |
| `at-least N` | N objects, φ true for each, KEY known, non-null and pairwise distinct | K closed; each object either has φ false (certified), or is counted; known distinct values + objects with an unknown KEY < N |
| `no-path` | every `R` closed, and an invariant set I: every object of K₁ is in I or has φ false; for every edge of `R` from a member of I to an object o, either an `unless` selector applying to o is true of it, or o is in I and (o is not of K₂ or ψ(o) is false) | a path: edges of `R` in order, its first object of K₁ with φ true, its last of K₂ with ψ true, every object after the first false for every `unless` selector applying to it |

With every `R` closed no edge can be added, so objects of open kinds can't start or extend a path,
and a path has at least one edge: that is why the pass rule needs only the existing graph. The
false-certificate for `forall` and the true-certificate for `exists` need no closure, because a
completion only adds objects.

### D5. What is proved, in Lean

`shared/verify/lean` is a Lean 4 project (toolchain pinned, no Mathlib). It defines the model, the
completions, a two-valued evaluator on complete models, and the checker, and proves:

- **Soundness:** if `check M φ true c` accepts, then `eval C φ = true` for every completion C of M;
  likewise for false.
- **Consistency:** no snapshot admits certificates for both values of one formula (soundness plus the
  existence of a completion, which is itself proved, so the soundness theorem is not vacuous).
- **Information monotonicity:** a verdict decided on a snapshot stays decided, the same way, on any
  snapshot that refines it (fills unknowns, closes kinds consistently). A corollary of soundness.

The project's build fails on `sorry` or any axiom beyond Lean's standard three (`propext`,
`Classical.choice`, `Quot.sound`). The Lean checker is compiled into an executable that reads the same
JSON as the Rust kernel.

**What the proofs do not cover**, stated so nobody reads more into them: the JSON and S-expression
parsers, the type checker, the snapshot assembler (which collects evidence and verifies its
signatures), and whether a requirement's formula says what the framework's text means. The last is the
reason a formula is controlled text with a human approver (D7).

### D6. The two kernels are held together by tests

- Golden fixtures: the same snapshot, formula, verdict and certificate files are accepted or rejected
  identically by both kernels.
- Differential testing: random snapshots and formulas, the prover's certificates, and **mutated**
  certificates (an element dropped, an index moved, a value flipped), through both kernels; any
  disagreement fails.
- A brute-force oracle on small snapshots enumerates completions (filling unknowns from the values
  that matter to the formula, and adding up to N+1 objects per open kind) and checks every verdict
  the Rust kernel accepts against all of them.

### D7. Requirements, evidence and procedures are data over the same model

There is no special case for evidence or procedures in the logic; they are kinds, and the rules about
them are formulas, so they are inside the proof rather than in glue code:

- **Evidence** is a kind whose objects record what was observed about which subject, by which
  method (observed by a probe, declared in configuration, attested by a person, inferred), from
  which `source` (a catalogue-owned object, so two collectors can't name one upstream system twice),
  when, and whether the assembler verified its signature. **Trust, freshness, independence and
  disagreement are formulas over these objects**, written once in a shared library of definitions
  (`fresh` is "collected no later than the instant and no older than the catalogue's maximum age";
  a disagreement between two fresh, trusted records is a fail of its own requirement, never silently
  resolved).
- **Procedures** are kinds too: a procedure with its steps, an execution with its evidence per step,
  its performer and its approver. "Every execution's approver is a different person from its
  performer" compares resolved person identities, not account ids, so an agent acting for a person
  is that person for this purpose.
- **Requirements** form a catalogue: an id, the level from which it applies, the formula, a quote of
  the framework text it implements, and who approved it. A requirement that replaces another for
  named subjects (a compensating measure) names what it replaces, and both appear in the report.
  A requirement the framework lets be met by **any one of several alternatives** is an `any_of`
  group naming them. It states no formula: its formula is the disjunction of theirs, decided and
  certified like any other, so the kernels check its pass or fail. Each alternative is also
  decided and reported as an alternative of the group, and an alternative's fail is not the
  requirement failing. An alternative with no formula may still be met, so the others failing
  makes the group unknown, never a fail.
  The catalogue is checked for **level monotonicity**: what applies at a level also applies at every
  higher level, and a stronger form at a higher level is the weaker one's formula conjoined with more.
- **The snapshot assembler** only copies facts it has verified (a signature over the raw record's
  hash, the signer's identity) into objects. It never decides trust, freshness or precedence.
  Its first form is built (`mae-verify assemble`, 2026-12-07): `verified` means the record's raw
  file and its capture's metadata hash to what the store's `SHA256SUMS` manifests list, and every
  record names that check as `integrity: "manifest-sha256"`. That shows the bytes are the ones
  listed, not who listed them. A collector's signature is the second `integrity` value
  (`collector-sshsig`, 2026-12-08): the collector signs its capture's own `SHA256SUMS` with
  `ssh-keygen -Y sign` (OpenSSH `sshsig`, Ed25519, namespace `maeverify-capture`), and a record is
  signed, with `signed_by` naming the collector, only when a key in an operator's collector list
  signed that exact listing, the list lets that collector sign for the record's source, and the
  listing names the record's file, its `manifest.json` and its document at the hashes they have. A
  signature carries no trusted time, so the list has no validity window. A value is compared only in the form its claim registers, and a
  record in another form, or one that looks like a credential, is refused, never evidence.
  Evidence is one kind per asset kind and claim (`evidence-vm/version`), and a kind is closed only
  where a clean capture declares it enumerated that claim over that kind (`complete_for`), no later
  record voids it, and it is within the claim's `max_age`: "no record" is a fail only when someone
  looked. A source that sees only part of a kind reads a **domain**: the claim registry declares
  disjoint parts of a map kind by attribute, evidence about an object in one is of its own kind
  (`evidence-hypervisor@vcenter/version`), and a capture closes that part only. The kernel still
  closes whole kinds and is unchanged; a quantifier over a **kind family**
  (`evidence-hypervisor@*/version`) is expanded against the snapshot's parts before type checking,
  so a requirement reaches a domain added later, and its hashed formula names every part.
  A record names who **asserted** it (for a document, its author, who may be `unknown`), the
  **account** it was read through, and the **document** it came from, checked like its file. An
  unknown asserter is unknown to the kernel, so it is never a second source and weighs `stated`;
  independence counts distinct asserters and distinct accounts with `at-least`, separately. The
  assembly log lists every asset and claim whose records disagree, stated records included.
  **Coverage** (`mae-verify coverage`) says how many applicable requirements are machine-checked,
  how many only list the records their procedures must leave, and how many have neither; against a
  snapshot it says whether each listed record is present, stale, unusable or missing. It decides
  nothing.

**What a collector must provide** is specified in `docs/verification/evidence-requirements.md`,
over a worked example in `shared/verify/examples/evidence/`. The example's catalogue carries the
shared definitions (`fresh`, `trusted`, `usable`, `shown`, `contradicted`, `four-eyes`,
`executed`). A test applies every gap the document lists, from an inferred record to self-approval,
and holds the verdicts to the ones the document states.

Building it found one rule a collector must know. To refute "at least N sources", the kernel needs
the source kind closed. A closed evidence log is not enough, because the kernel does not reason
that a new source would have no evidence. Sources are owned by the catalogue, so their register is
closed.

### D8. The report never says "compliant"

A report lists, for each requirement and subject: the verdict; the certificate; for an unknown, the
facts that block it; the closure claims relied on; the evidence objects a certificate cites; the
hash of the formula decided. Its header counts pass, fail and unknown, and how many requirements are
not machine-checkable at all. A pass over an empty domain is flagged as vacuous. The report can be
exported in the shape of OSCAL assessment results (observations from evidence, one finding per
requirement), so it can travel to tools that read that format.

**The OSCAL export** (`mae_verify::oscal`, OSCAL 1.1.3) is built on these rules:
- **Only a pass is `satisfied`.** A fail, an unknown, a refusal and a requirement with no formula
  are all `not-satisfied` (reason `fail` for a fail, `other` otherwise). Each finding carries the
  verdict as a property in the namespace `urn:mae:verify`, so a reader that sees only the state
  never takes "not shown to fail" for "holds". A vacuous pass is `satisfied` and flagged.
- **Only what the prover examined is observed.** A pass, a fail or an unknown gets one observation
  (method `TEST`, collected at the snapshot's instant), with the formula's hash, and the blockers
  and closure claims in its remarks. A refusal or a requirement with no formula observed nothing,
  so it gets none.
- **There is no assessment plan.** `import-ap` names the catalogue by its SHA-256 and says so.
- **The inputs are named by hash.** The result carries the SHA-256 of the snapshot text and the
  catalogue text, and of the report file `mae-verify run` writes for them, so anyone can re-decide
  the inputs and compare.
- **Every UUID is version 5**, derived from those hashes. The same inputs always export the same
  document, and a different decision gets a different one.
- **The export refuses rather than rewrites what OSCAL cannot carry:** a requirement id that is not
  an ASCII token, a level that is not an OSCAL string, and an instant outside 1900–2999.
  - OSCAL's tokens admit any Unicode letter. Checking that exactly needs Unicode category tables,
    which the standard library lacks, so the export accepts only the ASCII subset.
- **Certificates are not copied.** They live in the report the `report-sha256` property names.

The output validates against NIST's published JSON schema for assessment results 1.1.3. The check
used Python `jsonschema`, with `\p{L}` and `\p{N}` rewritten into the Unicode classes of Python's
`re`; five deliberately broken documents were each refused.

### D9. Surfaces

The same core (`mae_verify::api`, JSON text in and out) serves:
- **Scheme**, as the `(mae verify)` library: `verify-run`, `verify-oscal`, `verify-check`,
  `verify-check-reason` and `verify-formula-hash`, all pure. A snapshot is built as Scheme data and encoded with `json-encode`.
- **A `mae-verify` command** for pipelines: `run`, `oscal` (the same decision, written as OSCAL
  assessment results) and `check`. Exit 0 when every verdict passes, 1 on
  any fail, 2 on any unknown, refusal or requirement that is not machine-checkable (so a gate never
  reads "nothing failed" as "everything holds"), 3 on an input error.
- **The MCP tool `verify_run`**, read-only and pure; `format: "oscal"` returns the OSCAL export.
- **The MCP tool `kb_verify`**, read-only: projects a registered KB through a mapping (D10) and
  decides a catalogue against the result. `verify-project` is the same projection from Scheme, over
  nodes the caller supplies.
- **The daemon's periodic checks** (D11): the same projection and decision on a schedule, through
  the Lean checker.

None of them evaluates a formula any other way.

**Which kernels checked a report.** Every report names them (`gate.kernels`, report format `/2`). The
Lean checker gates a report through `mae-verify run|oscal --lean EXE`: each pass and fail is sent to
it as well, one it does not accept becomes unknown and is counted as a kernel disagreement, the report
records the checker's SHA-256, and a checker that cannot be run or does not answer every case gives
exit status 3 and no report. The editor's surfaces report `rust` alone: an editor option naming a
program would let an agent choose what runs (principle #16). Lean gates reports where the operator
names the program: the command line, and the daemon's periodic checks (D11), whose configuration no
client or agent can write.

### D10. Projecting a KB into a snapshot

The evidence MAE holds is KB nodes. A **mapping** (`maeverify-map/1`) says, as data kept beside the
catalogue, how nodes become a snapshot. `mae_verify::project` is pure; `kb_verify` reads one
registered KB's store, which is its truth (ADR-110), and calls it.

**What a mapping declares.**
- **Each kind's selector:** a tag, a property equal to a value, or the node's **kind as written**
  (`{"kind": "vm"}`, ADR-114 D1), matched exactly. Never the store's kind enum, which reads a domain
  kind back as `note`: the adapter passes the written kind only when the store knows it and it still
  names the stored kind, and a `kind` selector never chooses a node whose written kind is unknown
  (each such node is reported). This is the only selector that works on a seeded KB, written one
  file per node: a file node's `:KIND:` is a field, not a property, so a property selector on `kind`
  chooses nothing there. A node that two selectors choose refuses the projection, and **every kind
  whose selector chose no node is reported**: an empty kind and a selector that matches nothing read
  alike in every verdict, so only the diagnostic (and, for a closed kind, the count) tells them apart.
- **Each attribute's property and type.** A `values` table maps written words to values. `date` reads
  an org date into an `int`, at an offset the mapping must state (`utc_offset_minutes`, between −12:00
  and +14:00), since an org date carries none. The offset is fixed: in a zone with daylight saving,
  dates of the other season read an hour off. The summer offset reads every date at its earliest,
  which is the conservative choice for `as_of` and for freshness.
- **Relation kinds**, in two forms: a node whose two properties name its ends (an edge with
  attributes), or the KB's links of one rel between two kinds.
- **Null words, per attribute**, which mean known absent for that attribute only: a word that is
  null for one attribute can be a real symbol of another.
- **Closure claims:** the kind; its basis nodes; the basis's property holding `as_of`; and the
  property holding the **count** of objects the basis found.

**Information lost is unknown, never a guess.** A random-KB test checks this against the completions
oracle: damaging a KB never flips a verdict, and every verdict decided on the damaged KB holds on the
whole one.
- An absent property is unknown, and a null word is `null`. A value that does not read as its type,
  or a key written twice in different case, is unknown, with a diagnostic.
- An edge whose end cannot be placed (no such node, a node of another kind, not exactly one node) is
  dropped, and its relation kind can no longer be claimed closed. Dropping an edge from an open kind
  is sound, since a completion can add it back. Dropping one from a closed kind would prove a
  separation the system does not have.
- A closure claim is dropped, leaving the kind open, when:
  - the adapter could not read the whole KB;
  - the kind lost an edge;
  - a basis node was not projected;
  - a basis node has no readable `as_of` or count;
  - the count differs from the number of objects projected. Only the count can notice a node whose
    selector was mistyped, which otherwise leaves its kind without a trace.
- Every dropped claim, edge and unread value is reported, by node.

**What it cannot catch, stated.**
- **A mistyped symbol** is a valid, different symbol. A `values` table (an enumerated vocabulary)
  turns it into unknown. Without one, two sources, one of them misspelt, count as two.
- **A closure claim** is only as good as the reconciliation behind it. The report names each claim
  it used.
- **KB content is declared evidence**, not verified evidence (D7). A requirement that needs verified
  evidence cannot be met by a projected attribute alone.

**What the KB must hold** for a requirement to be decided rather than unknown:
- every object of a kind the requirement quantifies over, carrying that kind's selector;
- each attribute the formula reads, written as a property in a form its type reads;
- an explicit null word where a fact is known not to hold;
- for each kind a `forall`, `no-path` or count-based fail needs closed, a reconciliation node that
  states when it was made and how many it found;
- for a relation used by `no-path`, every edge, with both ends resolvable.

**Reading the store.** The bulk load skips rows it cannot read, silently, and it and the id list
both skip a node whose title is empty. The adapter therefore compares the load with every row of the
store, fetches each missing node on its own, and marks the read incomplete for any that fails. Edges
are derived from each node's own text by the store's own derivation, not read from cached link rows,
which a stale or unparseable row can shorten silently. A KB attached to its org files (ADR-110),
whose files are its truth, is read as incomplete: its store may lag them, so no closure claim stands
on it.

**Time.** `kb_verify` decides at the time it reads the KB, and the result states that time. It takes
no instant: the KB is read as it is now, and an earlier instant would make a stale reconciliation
look fresh. The pure surfaces keep the instant as an input, because their caller supplies the
snapshot too.

**Residency (ADR-048).** `kb_verify` reads the one KB it names and is gated on it. For a
`local_models_only` KB and a requester that is not local, it refuses outright and never projects
part of the KB: a KB with nodes withheld is an incomplete read.

### D11. Periodic checks in the daemon

A requirement holds or fails as its evidence changes and ages, so a verdict computed once goes stale.
The daemon therefore decides catalogues against KBs on a schedule, and the Lean checker is the gate
for every run.

- **The operator names everything a check runs**, in `daemon.toml`'s `[verify]`: the Lean checker's
  path (optionally pinned by SHA-256), its time limit, a results directory, and for each check the KB,
  the mapping, the catalogue, the level and the interval. No KB, client or agent can name a program
  for the daemon to run, or change what a check decides (principle #16). This is why Lean runs here
  rather than behind an editor option. The time limit and the interval have no defaults: one is a
  measurement of the host, the other the requirement owner's decision. An interval is at least
  60 seconds, how often the scheduler looks for due checks.
- **A run decides through Lean, or records why it did not.** A checker that is missing, is not the
  pinned build, does not finish within its limit, or answers out of protocol gives an error record
  and no report. A run never falls back to the Rust kernel alone. A checker past its limit is stopped
  with every process it started.
- **The read is D10's.** The store is read whole by the same code `kb_verify` uses
  (`mae_verify::kb`, a feature of this crate, not a copy). A KB attached to its org files is read as
  incomplete. The run is decided at the time of the read, and its time is recorded.
- **Evidence is assembled on every run** when a check names it (a claims registry and stores, as
  for `mae-verify assemble`, by the same function). The projected map is the base, the run's instant
  is the assembly's, and the stores are read again each time, so a record ages out between runs and a
  file changed since it was listed stops verifying. Evidence that cannot be assembled is an error
  record, never a decision over the bare map. This is how an item's done condition, a catalogue
  entry, is re-decided every night (D7).
- **Each decided run reports coverage** beside its verdicts: whether the records each requirement's
  procedures must leave are present, stale or missing. A pass and full coverage together are what
  "done" means; neither alone is.
- **What the daemon cannot read, it does not judge.** A KB that is end-to-end encrypted, by its signed
  op-log or its collection's own flag, gives an error record, and so does a shared KB whose collection
  cannot be loaded. The daemon holds no key to such content, and a projection of ciphertext would be
  a snapshot of nothing that still looks like an answer.
- **Each run is a record.** It is a directory written under a temporary name and renamed into place
  once complete, never overwritten, never deleted by the daemon, and owner-only. It holds the run
  record (every input's SHA-256, the kernels, the checker's SHA-256, the counts, or the error), the
  snapshot exactly as hashed, the report, its OSCAL export, and the projection's diagnostics.

**Not decided here:** publishing results into a KB, or exposing them over the daemon's API. Both are
later surfaces over the same records.

## Prior art

- K. Mehlhorn et al., *Certifying algorithms*, Computer Science Review 5(2), 2011: a witness for every
  output, both outcomes (a bipartite graph's 2-colouring, or its odd cycle), and a simple checker
  that makes the main program untrusted. LEDA is built this way.
- G. Bruns and P. Godefroid, *Model checking partial state spaces with 3-valued temporal logics*,
  CAV 1999, and Godefroid's later work on three-valued models: Kleene's strong logic over a partial
  model is sound — a true or false answer holds in every completion; supervaluation is more precise.
- C. Disselkoen et al., *How we built Cedar: a verification-guided approach*, 2024: Lean models and
  proofs for an authorization language, held to the Rust implementation by differential random
  testing. This ADR takes the method and reverses one choice: here Lean also checks every shipped
  verdict, because the checker is small enough to run.
- Independent Lean kernels (nanoda, in Rust, among those the Lean reference lists): an independent
  kernel is a known pattern. Embedding one is rejected for now: the export format it reads was still
  changing in late 2025, and checking these certificates needs nothing like the full type theory.
- NIST OSCAL Assessment Results: the vocabulary of observations, relevant evidence and findings used
  for export. Rejected as the internal model: it is too loose to prove anything about.

## Consequences

- A verdict can be re-checked by anyone with the snapshot, without trusting MAE or its prover.
- An inventory that is not shown complete can't produce a "for every component" pass. That will
  surface many unknowns at first; each one names what is missing, which is the useful output.
- The logic is deliberately small. A requirement that can't be written in it stays outside
  automation and is counted as such, rather than escaping to code.
- The Lean toolchain is a CI dependency of changes under `shared/verify/`, not of the rest of MAE.

## Rejected

- **A second, independent evaluator of the rules** (two implementations that must agree on every
  verdict). Checking certificates is simpler than re-deciding everything, and it moves the trusted
  part to the smaller program.
- **Defaulting unknown to false, or open kinds to closed.** Both are the silent decision this ADR
  exists to remove.
- **A case-split rule** for supervaluation precision (`P or not P` with P unknown). Deferred: it needs
  assumptions modelled as constraints on one attribute, which V1 doesn't have.
- **SMT solving inside the kernel.** A solver is large and is exactly what should not be trusted;
  it may be used later as a prover that emits certificates.

## Phases

| Phase | What |
|---|---|
| V1 | `shared/verify`: model and loading, formula parser and type checker, kernel, prover, brute-force oracle and mutation tests |
| V2 | Lean: model, completions, checker, soundness and consistency proofs, the axiom gate, the executable checker; golden fixtures shared with V1 |
| V3 | Differential testing in CI, path-filtered to `shared/verify/` |
| V4 | Catalogue: levels, refinement checked as conjunction, replacement, requirements that are not machine-checkable, definitions (expanded before type checking; parameters are `?name`; a definition uses only earlier ones; an argument a definition's binder would capture is refused; expansions are bounded). Built, with the OSCAL export (D8) |
| V5 | Scheme library, the `mae-verify` command, the MCP tools, and the projection of a KB into a snapshot (D10): built |
| V6 | A worked catalogue for one real measure, run end to end by a team that uses it (outside this repo) |

## Adversarial tests (principle #14)

- A snapshot missing an object must not pass a `forall` over an open kind; closing the kind without a
  basis must be refused.
- A blocked destination with an edge from a source: `no-path` must pass, and must not be provable
  false. A path through an object for which an applicable `unless` selector is unknown must not pass.
- Evidence dated after the instant is not fresh.
- Every certificate the prover produces, mutated, is rejected by both kernels.
- A formula that reads an attribute the schema doesn't declare, or compares a symbol with `<`, is
  refused before evaluation.
