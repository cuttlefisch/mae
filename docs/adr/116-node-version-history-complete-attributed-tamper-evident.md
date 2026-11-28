# ADR-116: Node version history is complete, attributed, tamper-evident, retained by policy, and rolled back through the write path

**Status:** Proposed (design). *Built (2026-11-28 correction; this line said "nothing here is built"):* P1 (the shared module), P2 (daemon recording: handoff, destructive-act and named checkpoints), P3 (`kb/history.list|get|diff|verify`, signed heads) and P4 (`kb/history.rollback` at a member-signed request, per Amendment 2). Not built: P5 (retention: nothing is pruned), P6 (editor-local KBs).
**Amends:** ADR-106. Its D2 (versions are written only when an authored ingest destroys content) is
superseded by D2 here. Its D1 (a local, non-synced audit trail) stands, and D1 here says where that
trail lives for a hosted KB. Its "no pruning" stance gives way to D5's explicit, audited retention
policy, which is the form ADR-106 itself said pruning would have to take.
**Relates to:** ADR-113 (publication review: revisions are frozen copies, kept separate from this
history, and they reference it), ADR-092 (the single node mutator), ADR-093 (what a node's content
is), ADR-107 (rebirth), ADR-110 (native KBs: the store is truth), ADR-105 (addressing), ADR-098 and
ADR-111 (principals).
**Evidence:** `docs/research/116-version-history-prior-art.md`.

## Context

Four properties are required of node history: versions are saved under an applied retention
policy, their content is checksum-verified so tampering is evident, there is a record of who
changed what and when, and a node can be rolled back. Measured against the code at `058b363b`, none
holds fully:

| Required | What exists |
|---|---|
| Versions saved | `node_versions` (Cozo) is written only by org ingest (`insert_node_with_history`). Edits from the editor, MCP, collab and the daemon record nothing. A hosted KB, where the daemon holds the truth (ADR-110), has no history at all. |
| Retention | None. History grows without bound, and ADR-106 deferred any policy. |
| Checksum against tampering | The hash covers title, body, tags, todo state and priority. It omits kind, properties, aliases, links and the header shape. It joins fields with `\|`, so two different contents can share a hash. And anyone who can write the store can recompute it, so it does not show tampering. |
| Who, what, when | `author` is the constant `"local"`. A time is recorded; the principal is not. |
| Rollback | `restore_version` writes the Cozo row directly. For a KB whose truth is the CRDT, peers never see that write and the next projection overwrites it. |

The daemon already knows who edits each document. The editor record (`doc_editors`, ADR-113 A1)
records each principal, how it was attributed, and the WAL range of its edits. History should be
built on that record, not on a second one.

## Decision

### D1. History lives with the writer of record, in one format

- **A hosted KB** (the daemon holds the truth) keeps its history in daemon tables in `state.db`,
  beside the editor record, the seed record and ADR-113's revisions. It is therefore in every
  backup, which closes ADR-106 D5's open requirement for this case.
- **An editor-local KB** keeps the existing Cozo `node_versions`, upgraded to the same record format.
- **One shared module** (`mae_sync::kb::history`) defines the record, its canonical encoding, the
  hash chain, verification and the retention evaluation (principle #8). Each store is only an
  adapter.

History never enters the CRDT (ADR-106 D4 stands).

### D2. When a version is cut

A version is a checkpoint of the node's whole materialized content. It is not one entry per CRDT
update, and it is not cut on a timer. The daemon cuts one when any of these happens:
1. **Handoff:** a different principal starts editing the node. The version records the state the
   previous principal left, attributed to the principals who edited since the last version.
2. **Before a destructive act:** rollback, ingest, a seed overwrite, rebirth, delete or purge. The
   state is always captured before it is replaced.
3. **On request:** a named version (`kb/history.checkpoint {name}`), or an ADR-113 revision freeze.

This grouping is deliberately coarse (decided 2026-11-11). A long session by one principal is one
version until someone else edits, the principal names a version, or a destructive act intervenes.
Finer rollback points within such a session are therefore not kept. The WAL still holds every
update for as long as compaction keeps it, but that is not a history surface.

Each version records the content AFTER the edits it covers, and the principals who made them. A
checkpoint whose content equals the previous version's is not written, so watcher ticks and no-op
saves add nothing (ADR-106's bound, kept).

### D3. The record: who changed what, and when

Each version carries:
- `kb_id`, `node_id`, and `seq` (per node, gapless, starting at 1);
- `kind`: one of `edit`, `named`, `rollback`, `import`, `seed`, `rebirth`, `delete`,
  `review_freeze` or `pruned` (D5). `review_freeze` is the version an ADR-113 review request cuts
  (D2.3; ADR-113 O8, decided 2026-11-25): like a named version it is written even when its content
  repeats the previous version's;
- `created_at`, from the daemon clock: the record holds unix seconds (UTC), which have one
  encoding; surfaces render it as RFC 3339;
- `editors`: each principal with its attribution kind (Principal, SignedRelay, MeshPeer,
  Unauthenticated, Internal; ADR-113 A1), taken from the editor record over the WAL range;
- `wal_from` and `wal_to`, the edits the version covers;
- `summary` and `name`, both optional; for a rollback, `restored_from` (a `seq`);
- `content`: the canonical encoding of the whole `MaterializedNode`, including `kind`,
  `properties`, `aliases`, `links` and `org_header`;
- `content_hash`: HMAC-SHA256 of that content's canonical encoding under the KB's **history key**
  (decided 2026-11-12). The encoding destructures the node without `..`, so a new field cannot be
  left out of it. An unkeyed hash would let anyone holding the store confirm a guess at a version's
  whole content, which brute-forces a small secret in a templated record in moments. Keyed, it
  confirms nothing without the key. The daemon holds the key while the KB is plaintext, which
  exposes nothing new because it holds the plaintext. It makes the key inside a version's own
  transaction (`INSERT OR IGNORE`, then read back), so concurrent first versions on different
  nodes share one key. A released key leaves a marker, so it is never re-created, and a version
  that would need it is skipped rather than failing its update (Amendment 1 hands the key over at
  the switch to E2E);
- `prev_hash` and `entry_hash`, where
  `entry_hash = SHA-256("maehistory/v1" ‖ prev_hash ‖ canonical(entry without entry_hash))`.
  Every field is length-prefixed, so no two different entries encode alike. The content enters
  only through `content_hash`, which is what lets pruning drop it and keep the chain verifying
  (D5). Stored content is accepted only in its one canonical encoding.

The "what" of a version is a diff between two versions, computed when asked for (`kb/history.diff`),
not stored.

### D4. Tamper evidence: a chain, a signed head, and a head kept elsewhere

- **The chain.** Each node's versions form a hash chain. Verification recomputes every
  `content_hash` from its content, and every `entry_hash` from its fields and its predecessor's
  hash. An edited byte, a reordered entry, a removed entry or a forged content all fail.
- **The signed head.** On each maintenance tick and on every backup or export, the daemon signs the
  KB's history head with its own Ed25519 identity. The head is a digest over every node's
  `(node_id, seq, entry_hash)` in node order, and the signed heads are appended to a head log.
- **Verification** (`mae-daemon kb history verify`, and `kb/history.verify`) checks every chain
  against the latest signed head. It reports the first failing entry by node and `seq`.
- **The honest limit** (CT's lesson). Someone holding both the daemon's key and its database can
  rewrite history and re-sign it. That is detected only by comparison with a head observed
  elsewhere. So the head is included in every backup and export, `verify --against <head-file>`
  checks history against a head kept outside, and the head is printed for an operator to keep. A
  hash the attacker can recompute is never presented as tamper-proof.
- **Rollback re-verifies** its target (D6), and refuses an entry that fails.

### D5. Retention: an explicit, audited policy, overridden by holds and records

Each KB has a policy, set by its owner or the daemon operator, and never by an agent principal
(principle #16; see below). The fields:
- **`min_days`**: content younger than this is never pruned. Floor 30.
- **`keep`**: either `all`, or a rule of `max_versions` per node (floor 100) with an optional
  `max_days`.

**Exempt from pruning, whatever the policy:**
- named versions, and `review_freeze` versions (ADR-113 O8);
- versions that an ADR-113 revision references;
- versions under a hold. An operator places a hold on a KB or a node, and the hold is recorded;
- the latest version of each node.

**Pruning keeps the record and drops the content.** A pruned version's `content` is deleted, and
the entry keeps its header and hashes, now marked `pruned`. The chain therefore still verifies, and
who changed what and when is never lost. A `pruned` audit entry records the policy, the operator or
job, and the time.

Every policy change and every hold is itself a recorded event. Pruning runs on the maintenance tick
and is bounded per pass.

**Default** (decided 2026-11-11): `keep: all`, with `min_days: 30`. Nothing is pruned until a
policy is set. A deployment sets its policy explicitly, and `mae-daemon kb history policy` shows each
KB's current policy, so an unset one is visible.

**Who may set it** (decided 2026-11-11): the KB's Owner role, or the daemon operator. Never an agent
principal.

### D6. Rollback goes through the write path, and adds history

`kb/history.rollback {kb_id, node_id, seq}`:
- needs `Edit` on the KB;
- verifies the target entry;
- refuses a pruned target.

It then cuts a version of the current state (D2.4) and applies the target's content to the node
document as an ordinary write. The write is a character-level diff of every field (ADR-092), made
through the daemon's own mutation path, so the epoch fence and every peer see it like any edit. It
is attributed to the requesting principal.

The result is a new version of kind `rollback`, with `restored_from`. Nothing after the target is
deleted or rewritten. A rollback is undone by rolling back again.

A rollback restores the version's content as it was recorded. The field-type check on client
writes (`kb/node_update` and `sync/update` refuse an update that introduces a mistyped field,
error `invalid_field`) guards what a client sends, not the daemon's own writes, so it does not
apply here: a version recorded before that check existed, holding a field of the wrong type, is
still restorable. The node stays writable afterwards, because the check refuses only a violation
an update introduces, never one already present. An implementation must not route rollback
through the client handlers to reuse their authorization, or such a version becomes
unrestorable.

An editor-local KB does the same through `kb_update_node_with` (ADR-092's single mutator), not
through the direct store write that `restore_version` makes today.

**Until hub signature verification lands (#727):** the daemon applies the rollback as its own
authored write, signed with its identity and attributed to the requester. This is the same footing
as the seed's writes.

### D7. Surfaces and access

| Method | Needs | What it does |
|---|---|---|
| `kb/history.list` | Read | The versions' metadata, without content, newest first, a page at a time (`limit`, `before_seq`, `next`) |
| `kb/history.get` | Read | One version's content and its verification status |
| `kb/history.diff` | Read | The difference between two versions |
| `kb/history.verify` | Read | Verifies a node or the whole KB |
| `kb/history.checkpoint` | Edit | Cuts a named version |
| `kb/history.rollback` | Edit | Rolls back, per D6 |
| `kb/history.set_policy`, `kb/history.hold` | Owner or operator | Retention, per D5 |

MCP's `kb_history` and `kb_restore`, Scheme, and the ex commands all route to these for a hosted
KB. For an E2E KB the daemon cannot read the content, so these methods refuse (`e2e_unsupported`)
until client-side history is designed.

## Implementation plan, and how each property is proven

- **P1 — the shared module.** Record, canonical encoding, chain, verify, retention evaluation.
  *Built:* `mae_sync::kb::history`, with no store yet writing it.
  Property tests:
  - flipping any byte of any field of any entry fails verification;
  - reordering or removing an entry fails;
  - pruning content still verifies, and a pruned entry's metadata is intact;
  - two different contents never share an `entry_hash` (length-prefix collision cases).
- **P2 — daemon recording.**
  - The three checkpoint triggers, each with a test driven by real `sync/update` traffic: handoff
    between two principals, before each destructive act, and named.
  - A long single-principal session cuts no version until one of them happens.
  - The editors and WAL range of every version match the editor record.
  - A no-op save writes nothing.
- **P3 — reads and verification.** `list`, `get`, `diff` and `verify`; signed heads and the head log;
  `verify --against`; tampering with the state.db rows directly is detected, and so is a forged head.
- **P4 — rollback.** It lands through the write path (a second, joined session receives it); it is
  attributed; it cuts its two versions; it refuses a pruned or corrupted target; it is fenced by the
  epoch like any write; and it round-trips an `org-literal-v1` node byte for byte.
- **P5 — retention.**
  - The policy floors are enforced.
  - Holds, named versions, revision-referenced versions and the latest version survive pruning.
  - Pruned entries still verify.
  - Policy changes and pruning appear in the log.
  - An agent principal is refused when it tries to set a policy.
- **P6 — editor-local KBs.** `node_versions` moves to the record format: entries written before the
  change are marked `legacy` and verified under their old, weaker hash, with that weakness reported.
  Editor and MCP edits record versions, and restore goes through the mutator.

**Performance, measured rather than assumed** (`#[ignore]` benchmarks, with budgets set from the
first run):
- the cost of a checkpoint at 1 KB, 100 KB and 1 MB of content;
- history growth for 1,000 nodes after 30 simulated days of edits, under `keep: all` and under a
  `max_versions` policy;
- `verify` time for a KB with 10,000 versions;
- the pruning pass's time per thousand entries.

## Consequences

- Every authored change to a hosted KB has a durable, attributed, verifiable record. ADR-113's
  "who approved what" and this "who changed what" share one identity model.
- History costs storage, because checkpoints hold full snapshots. D2's grouping and D5's policy
  bound it, and the benchmarks measure it.
- Tamper evidence is real only to the extent that heads are kept outside the daemon. The ADR says
  so, rather than implying more.

## Rejected

- **A version per CRDT update.** It is unreadable as history and its size is unbounded. The WAL and
  the editor record already hold that granularity.
- **History in the CRDT.** It is lossy under GC and rebirth, and it would replicate to every peer
  (ADR-106).
- **Deleting a pruned version outright.** That breaks the chain and erases who changed what. SharePoint
  audits its deletions for the same reason.
- **Rollback as a direct store write.** Peers never see it, and the next projection silently
  reverses it.
- **A per-row hash alone, as tamper evidence.** Anyone with write access recomputes it (CT).

## Amendment 1 (proposed, 2026-11-12): history across a switch to E2E

### Context

D1 records each version's content in the clear, because the daemon reads it to cut versions,
diff them and roll back. ADR-037 requires that a daemon serving an E2E KB hold no recoverable
plaintext: that is why a reseal replaces node documents and `secure_delete` zeroes the freed
pages (#171). A KB switched to E2E would therefore keep, in its history, exactly the plaintext
the switch exists to remove.

Until this amendment is built, the switch is refused while any version of the KB still holds
content (`history_holds_plaintext`, shipped with P2 in #893). That is safe, but it makes a KB
with history unable to go E2E at all. This amendment carries the history across instead, so it
survives the switch encrypted.

The failure it avoids has known prior art: `git-crypt` documents that files committed before
encryption was enabled stay readable in the repository's history. Enabling encryption protects
only what comes after, unless history is rewritten. MAE's chain cannot be rewritten without
losing tamper evidence (D4), so it must be re-encrypted in place.

### A1. The owner's client re-encrypts the history as part of the switch

The daemon cannot encrypt: it never holds the content key. The client that performs the switch
already reseals every node; it reseals every version too.

1. It fetches the KB's history key (`kb/history.key`, owner only) and distributes it to the
   members with the content key (ADR-037 D2), so a member can check a decrypted version against
   its `content_hash`. Then it flips the collection to E2E with `carries_history: true` on
   `kb/collection_op`. Without that flag, the interim refusal stands. With it, the KB enters
   `history_migrating`.
2. For each version that holds plaintext, it reads the content (`kb/history.get`, P3), encrypts
   it under the KB's current content key exactly as node content is encrypted (ADR-037 D1), and
   uploads it with `kb/history.reseal {kb_id, node_id, seq, entry_hash, key_epoch, ciphertext}`.
3. The daemon replaces the content only when `entry_hash` names the stored entry and that entry
   still holds plaintext. It records the key epoch, so a member holding that key can decrypt the
   version after later rotations (ADR-037 D3). The entry's other fields and hashes are unchanged,
   so the chain still verifies.
4. When no version holds plaintext, the KB leaves `history_migrating`, and in the same
   transaction the daemon releases its history key: the key's bytes are cleared and a "released"
   marker stays, so no later version re-creates a key. The plaintext's and the key's pages are
   zeroed (`secure_delete`), and the WAL sidecar is TRUNCATE-checkpointed, as for a node reseal.
   The key is released only here, after every version is re-encrypted, so a client that crashed
   before keeping the key can fetch it again; nothing depends on timing.

The upload is idempotent per entry, so an interrupted switch resumes. Its progress (versions
left) is reported. The ciphertext needs no associated data to stay in place: `content_hash`
binds it. A member who decrypts a ciphertext moved to another entry gets content whose keyed
hash is not that entry's `content_hash`, and verification on the member's side fails. The daemon
cannot see that, just as it cannot see a bad node reseal. The owner's client is trusted for the
switch either way.

While the KB is `history_migrating`, and after:
- the daemon cuts no new versions of its nodes. The handoff check (P2) also skips a node of a KB
  flagged E2E, not only one that does not read as a node;
- named versions are refused (`e2e_unsupported`), as today.

### A2. What the daemon still does with an E2E KB's history

It can still list versions with their metadata, verify the chain (entry hashes cover
`content_hash`, never the content), apply retention, and honour holds. Pruning drops ciphertext
as it drops plaintext.

It can no longer cut versions, diff them, check a version's content against its hash, or roll
back. Those become client-side, with ADR-116's "client-side history" still to be designed. Until
then, an E2E KB's history ends at the switch. Clients that hold the history key verify each
decrypted version against its `content_hash`.

### A3. No guess-confirming hash after the switch

`content_hash` is keyed (D3, as amended 2026-11-12): an HMAC of the content under the KB's
history key. An unkeyed hash would have stayed on the daemon after the switch and let anyone
holding its store confirm a guess at a version's whole content, which brute-forces a small secret
in a templated record in moments. Removing such a hash at the switch would have meant rewriting
every entry hash, the tamper the chain exists to expose.

Keyed, the hashes stay exactly as they are and confirm nothing once the daemon has released the
key (A1 step 4). The chain is never rewritten, and every signed head stays valid. What remains is
trust that the daemon released the key, the same trust as that it zeroed the plaintext.

### A4. A switch relayed from a mesh peer

A daemon that receives a flip it did not author, from a peer, cannot carry the history across:
it has no key, and the owner's client is elsewhere. On receipt it prunes the content of every
version of that KB: it zeroes the plaintext and keeps the metadata (D5). It records a `pruned`
audit entry naming the relayed switch. The record of who changed what and when survives; the
content does not.

**A hold wins** (decided 2026-11-12). A hold on that KB promises the content stays, and ADR-037
promises it does not. The hold is a deliberate operator act, so its versions keep their content.
The daemon reports the conflict to the operator, naming the KB and the held versions, until the
hold is released, and the plaintext is then pruned as above.

### A5. Destructive acts on an E2E KB

D2.2's version before a destructive act applies to plaintext KBs only. A reseal is not versioned
(A1 carries the existing history). Nor is any destructive act on an E2E KB: the daemon cannot
read its content.

### Rejected

- **Prune all content at the switch.** It keeps who changed what and loses every past content.
  The owner asked to keep the history, and A1 can.
- **Delete the history.** D5 already rejects losing the record of who changed what.
- **Encrypt on the daemon.** The daemon would need the content key, which ends key-blindness.
- **Re-hash the chain under a keyed digest at the switch.** It rewrites every entry hash, which
  is exactly the tamper D4 detects, and invalidates every head kept outside. Keying the hash from
  the first version (D3) gets the same result with no rewrite.
- **Start a new chain at the switch.** It loses the link between history before and after it.

### Implementation

- **H-E1:** `kb/history.key`, `kb/history.reseal`, the `history_migrating` state,
  `carries_history` on the flip, the key's release when migration ends, and the handoff skip for
  an E2E-flagged KB. Tested by a switch interrupted and resumed, a
  ciphertext refused for another entry's hash, and a chain that still verifies afterwards.
- **H-E2:** the editor's switch flow, which re-encrypts every version.
- **H-E3:** the relayed switch (A4), with a hold keeping its content and reported.

## Amendment 2 (proposed, 2026-11-28): a restore is requested with a member-signed op

**The owner's decision (2026-11-28):** the member who restores a page signs the request with their own
key. D6 has the daemon write the restored content with its own key and record the requester as an
editor. That leaves "X asked to restore v12" attested only by the daemon. A reviewer of an
official record must be able to verify it from X's key.

### R1. The request

`maerollback/v1` is canonical bytes over the domain tag, `kb_id`, `node_id`, `seq` (the version to
restore), `base_seq` (the latest version the requester saw, so a restore cannot land on a state the
requester never saw), `author`, `epoch` and `issued_at`, each NUL-terminated. It is built the way
`maemanifest/v1` is: `author` is the signing key's fingerprint, and a signature verifies only when
`author_pubkey`'s fingerprint is `author`. A request with `seq` 0, or `seq` not before `base_seq`,
cannot be encoded. It is signed with the member key: in the browser through
mae-crypto 0.5.0's `sign_rollback_op` / `rollback_op_canonical_bytes`, with the same held-key and
WebCrypto paths as the manifest ops; in the editor with its identity key.

### R2. The method

`kb/history.rollback {kb_id, node_id, seq, base_seq, author, author_pubkey, epoch, issued_at, sig}`
replaces D6's `{kb_id, node_id, seq}`. The fields are flat, as a manifest op's are, and are exactly
what `sign_rollback_op` returns. The daemon refuses, each with its own error kind, unless all of
these hold, checked in this order:
- the session holds Edit on the KB (`kb_access`);
- the request is signed (`signature_required`) and the signature verifies (`signature_invalid`);
- the author is the session's principal (`not_author`), a member (`not_member`) with the editor role
  (`role_forbidden`), at its current epoch (`epoch_fenced`). These are the same checks, in one
  helper, as a signed manifest op's;
- `issued_at` is within ±5 minutes of the daemon clock (`invalid_transition`, reason
  `request_expired`);
- `base_seq` is still the node's latest version (`stale_version`);
- the target's chain verifies (`invalid_transition`, reason `target_unverified`) and it is not
  pruned (reason `target_pruned`).

There is no table of applied requests. The rollback cuts a new version, so a replayed request names a
`base_seq` that is no longer the latest and is refused as `stale_version`. That holds for every
request the window admits.

A signed request is required on every surface, whether or not `require_signed_content_ops` is set.
There is one rule, and no unsigned restore.

### R3. The record

The restored content is written as D6 says: by the daemon's own mutation path, as a character diff,
fenced, and seen by every session. If the latest version does not already cover the current state,
an edit version is cut first. The rollback version's entry carries the request. Entries stay
`maehistory/v1`, with one optional section:
- the `restore-request` section (the request's fields, the signature and the public key) is appended
  to an entry's hashed encoding only when the entry has a request, so every existing entry keeps its
  encoding and its hash (pinned by a test against a hash recorded before the change);
- a sealed entry with a request must be a rollback, and a rollback must carry one;
- verification checks the request's signature inside the chain.

An edit that lands while the restore is applied merges with it, as any concurrent edit does. The
rollback version records the content as it then stands.

The record shows the two acts apart:
- `editors` holds `{kind: internal}`: the daemon applied the content;
- `requested_by` holds the author's fingerprint, with `request_verified`.

A reviewer reads "applied by the daemon at X's verified request", never "edited by X".

### R4. Proven by

- **Attacker cases.** Each is refused and writes nothing:
  - a forged or re-signed request;
  - an author who is not the session principal;
  - a removed member;
  - a viewer;
  - a stale epoch;
  - a replayed request, and one outside the window;
  - a `base_seq` behind the latest version;
  - a pruned or tampered target.
- **Write path.** A second, joined session receives the restore.
- **Chains.**
  - An entry without a request keeps its pinned hash.
  - A chain with and without requests verifies.
  - Altering any byte of a request fails verification.
- **Fixture.** A fixture pins the request bytes and the reply for mae-web.
- **Mutants.** One declared mutant per refusal.
