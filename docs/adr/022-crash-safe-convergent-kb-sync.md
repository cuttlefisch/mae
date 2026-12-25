# ADR-022: Crash-safe, convergent KB sync (state-vector reconcile, N peers)

**Status:** Accepted (design). Supersedes the "kb/join SV-diff = deferred bandwidth optimization"
framing in ADR-020 §Future Work D2 — it is not a bandwidth nicety, it is the **correctness +
crash-safety** mechanism.
**Amended:** Amendment 1 (2026-11-15) pages whole-KB transfers (`kb/share`, `kb/join`). Amendment 2
(2026-12-25) sends a paged join's collection state once, in parts, to a client that asks.
**Extends:** ADR-020 (replicated KB CRDT artifact; B-14 adopt-on-join, B-16 lineage/client_id, the
durable pending queue).

## Context

Live T3/T3b/T3c testing proved bidirectional KB sync works and that a *graceful* offline edit or
editor restart converges. But T3c (non-graceful `kill -9`) exposed that today's crash-safety is
**conditional, not guaranteed**:

- **Recovery depends on the durable pending queue.** An offline edit is replayed on reconnect only if
  its `pending_updates` row survived the crash. The node *content* (`crdt_doc`) and the pending-sync
  queue are persisted **separately** (sled, ~500 ms async flush), so a crash can leave content durable
  but the sync-intent row lost.
- **The adopt-on-join is a blind replace.** `kb/join` sends a **full snapshot**; the member
  `adopt_remote_node` **replaces** its local node. So a local edit whose sync-intent was lost (content
  durable) is **silently clobbered** by the daemon's older snapshot on rejoin = lost work.
- **The no-clobber guarantee that *does* hold today is narrow.** The reconnect drains the pending queue
  *before* the re-join (FIFO command channel, main-thread-driven) — a real guarantee, but only for
  edits *still in the queue*. It cannot protect an edit whose row was lost.

For a production system where machines die mid-edit and **N** peers collaborate, sync must converge
**regardless of when a crash lands**, without relying on a separate intent queue surviving.

## Decision

**1. (Re)join/reconnect uses bidirectional CRDT state-vector reconcile — never blind replace.**
Mirror the text-buffer handshake (`sync/state_vector` → daemon `encode_diff_and_sv`), per shared node:

- Member sends each node's **state vector** (`KbNodeDoc::state_vector()`) to the daemon.
- Daemon replies with **only the ops the member lacks** (`DocStore::encode_diff_and_sv`) — the member
  `apply_update`s it (**merge**, preserving local-ahead ops).
- Member computes **its** local-ahead diff against the daemon's returned SV (`KbNodeDoc::encode_diff`)
  and sends it to the daemon → daemon merges → the member's durable-but-unsynced edits re-sync.
- Both sides converge by CRDT merge. **No clobber; no dependence on the pending queue for recovery.**

The durable **`crdt_doc` (content) is the source of truth**; what needs syncing is *re-derived* from
the SV exchange on every (re)connect — so an edit is recovered iff its **content** is durable,
independent of whether any pending-queue row survived. (B-14 adoption is kept only for a *brand-new*
node the member has never seen; an existing node always reconciles.)

**2. `crdt_doc` write durability — shrink the lossy window.**
Persist node content with flush-on-write (or fsync-batched) semantics so the last edit before a hard
power-loss is durable, not buffered for ~500 ms. (Tune the sled/Cozo flush, or WAL the crdt_doc write.)
This narrows the only remaining loss case — "content itself never flushed" — which §1 cannot recover
because there is nothing durable to reconcile.

**3. The pending queue becomes a live-latency optimization, not the recovery mechanism.**
It still gives low-latency propagation of live edits while connected (and its durability + the
drain-before-adopt ordering remain useful), but **correctness no longer depends on it surviving a
crash** — the SV reconcile is the safety net.

### N peers

Each peer↔daemon SV reconcile is independent; the daemon is the convergence hub holding the
authoritative per-node `crdt_doc`, and broadcasts live updates to all subscribers. Any peer's
(re)connect SV-syncs both directions with the daemon, so **K crashed/returning peers each converge with
the hub** and, transitively, with each other — no pairwise coordination, no full-snapshot stampede.
This is the same hub-and-spoke CRDT model text buffers already scale with.

## Consequences

- **Crash-safe by construction:** any non-graceful shutdown (kill, power loss) at any moment → on
  reconnect, the SV exchange re-derives and merges exactly the missing ops both ways → converge, no
  loss of durable content, no clobber. Independent of the sled flush timing for the *intent*.
- **Bandwidth:** reconcile sends diffs, not full snapshots (the ADR-020 D2 win, now a side effect).
- **Migration:** existing nodes already carry `crdt_doc`; the join path switches from
  snapshot-adopt to SV-reconcile. B-16's stable per-peer client_id is a prerequisite (distinct
  lineages must merge, not collide).
- **Reviewer guardrail:** a KB (re)join that *replaces* an existing local node (instead of
  reconciling) is a crash-safety regression — reject it.

## Verification

Unit: SV reconcile preserves local-ahead ops (construct local-ahead + daemon-ahead divergence, reconcile,
assert both converge with neither side's edits lost) — the two-independent-peers harness extended with a
"local-ahead, no pending row" case (simulates the lost-intent crash). E2E (`daemon/tests/collab_e2e.rs`):
member edits offline, its pending queue is dropped, reconnect → SV reconcile still propagates the edit +
does not clobber. Live: **T3c-stress** — edit-then-instant-`kill -9` (sub-flush-window), relaunch,
assert no loss + no clobber across both peers; repeat for a 3rd peer.

## Implementation (as built)

**Reconcile primitive** — `KnowledgeBase::reconcile_remote_node(node_id, remote_diff, remote_sv)`
(`shared/kb/src/lib.rs`): merges `remote_diff` (creating the node if absent; **never** replaces an
existing one), returns a `ReconcileOutcome { action, content_changed, local_ahead }`. `local_ahead` is the
ops the remote lacks (`encode_diff(remote_sv)`), gated on a format-independent state-vector comparison
(`KbNodeDoc::has_ops_beyond` / `kb::sv_has_ops_beyond`) — **not** `diff.is_empty()`, since a yrs v1 update
against a fully-covering SV is still a non-empty `[0,0]`. Divergence is detected **pre-merge** and
**order-independently**: the node pre-existed, the remote genuinely held ops we lacked, AND the two
lineages share no client (`kb::sv_clients_disjoint`). A healthy collab pair always shares the owner's
lineage client (adopted on first join), so a disjoint client set is the exact B-14 signal — and it does
not depend on which side wins the YMap last-writer-wins. On divergence we leave the node untouched and
report `DivergentLineage`; the caller adopts the owner's full state (its diff against our disjoint SV *is*
its full lineage) to establish a shared lineage.

**Wire / daemon** — `kb_join_request` gains optional `node_svs` (omitted when empty → exact pre-ADR-022
shape). The daemon `kb/join` handler replies per node with an incremental `diff` (`encode_diff_and_sv`)
when the member sent an SV, else full `state`; it always includes the daemon's `sv`.

**Editor** — `kb_join_node_svs` gathers per-node SVs from the durable `crdt_docs` (independent of the
pending queue) and threads them through `CollabIntent::JoinKb → CollabCommand::JoinKb → kb_join_request` at
every join site. `kb_register_joined_instance` reconciles each node and re-queues any recovered local-ahead
through the existing durable pending queue (single emit source); the post-(re)connect drain ships it.

**B-17 (found while building the N-peer harness on the real CRDT path):** `derive_kb_client_id` returned a
full `u64`, but a yrs `ClientID` is **53-bit** — `ClientID::new` debug-panics and, in release, force-sets
then strips the top 11 bits, silently truncating a >53-bit id to its low 53 bits. Two fingerprints
differing only above bit 53 would collide on one yrs lineage (a B-16-class collision, release-only). Fixed
at the source (xor-fold into 53 bits, retaining entropy) and defensively at the boundary
(`mae_sync::text::clamp_client_id_to_yrs` in `new_doc_with_client_id`, exact release-parity so debug ==
release). This is the payoff of driving production code paths in tests rather than parallel stand-ins.

Tests: `crates/core/tests/kb_sync_n_peer_e2e.rs` (N∈{2,3,5}: share/join/bidirectional/concurrent/
offline/restart, and the crash crux as `lost_row_adopt_clobbers_documents_the_bug` vs
`lost_row_reconcile_converges`); `reconcile_remote_node_*` units; the real-daemon
`kb_join_with_svs_returns_reconcile_diff_else_full_state` e2e; `client_id_clamped_to_yrs_53_bits`.

## Amendment 1 (2026-11-15): a whole-KB transfer is paged, both ways

### Why

`kb/share` sends every node's state in one request, and `kb/join` returns every node's state in one
reply. Each side reads a message against a cap: the daemon reads requests at 10 MiB, and a socket's
replies are bounded by `max_outbound_bytes` (15,029,592 at the stock document limit). A message
carries document state as base64, so the size of a share or a join grows with the whole KB, while the
per-document limit (ADR-109 D6) bounds only one node. Two consequences:

- **A KB whose node states sum past 10 MiB cannot be shared** from native MAE: about 7.5 MB of node
  content, in nodes of any size. The daemon's session reader refuses the request and the session
  ends with no reply (read from the code).
- **A KB whose node states sum past the reply bound cannot be joined.** Measured over the socket:
  before the reply bound existed, one 8 MB node made a KB unjoinable with no close code; now the
  join closes `1011 response_too_large`. The bound holds one node at the document limit, not two.

No cap fixes this, because no cap bounds a whole KB. The transfer is paged instead, and every page
is bounded by the same rule as every other message.

### E1. A share is the manifest, then node batches

The first `kb/share` carries the collection state (the manifest of every node) and as many node
states as fit under the request cap. Each later `kb/share` for the same KB carries the next batch.
This needs no new method: since B-12, a repeat share of a KB the caller owns preserves the daemon's
collection and merges each node state onto the stored one. The client packs batches against the cap
it is given (E4), never against a constant of its own.

### E2. A join is paged by the daemon

`kb/join` gains `paged: true` and an optional `after` (a node id). With `paged`, the daemon answers
the collection state, the caller's epoch and principal, and node entries in manifest order after
`after`, stopping before the reply would pass the session's reply bound, and adds
`"next_after": <last node id>` when nodes remain. The client repeats `kb/join` with `after` until a
reply has no `next_after`.

- **ADR-022 reconcile is unchanged.** Each page takes `node_svs` as today and answers each node with
  `diff` or `state`, plus the daemon's `sv`. The client sends the SVs it has; the daemon uses the
  ones for the nodes it serves.
- **Subscription follows the page.** A node's live feed starts when its page is served, which is
  when its state is read, so no edit between the two is lost. The collection is subscribed on the
  first page, so nodes added later reach the client as collection updates, as now.
- **Pages are not a snapshot.** A node deleted between pages is skipped; one added after the first
  page arrives through the collection. This is the same convergence a live session already relies on.
- **Cost.** Each page is one `kb/join` against the tenant budget. Fetching nodes one at a time with
  `kb/node_fetch` was considered and rejected: a 2,000-node KB would spend twice the default
  per-minute budget (1,000) to join once.
- **Old clients** send no `paged` and get today's single reply, which still works for a KB under the
  bound and fails with a code above it.

### E3. One node always fits

Paging bounds a KB; it does not split a node. A node at the document limit must therefore fit one
message in each direction:

- **Replies** already hold it: the reply bound is derived from the document limit
  (`4 * ceil(limit / 3) + 1 MiB`).
- **Requests** on a collab session are read with the same derived bound instead of the fixed 10 MiB,
  so a node at the limit can be shared or written in one message. The WebSocket's inbound frame cap
  (`ws_max_frame_bytes`) is unchanged: a browser client already splits a large write into parts.
- A node stored above the limit before the limit existed goes alone in its page; if it is over the
  bound it fails with the same `1011`, never silently.

### E4. Each side learns the other's bound

The socket's `session/hello` already carries `max_outbound_bytes` (the reply bound) and
`max_frame_bytes` (the inbound frame cap). A collab session answers `initialize` with the same two
limits, so a native client packs share batches against the daemon's real request cap and an old
daemon (no limits in its answer) is treated as 10 MiB.

### E5. A message over a cap is answered, never dropped

A request over the session's cap gets a JSON-RPC error, `request_too_large` with the cap in `data`,
before the session ends, instead of the reader stopping without a word. The framing cannot resume
past an unread body, so the session still ends; the error is what lets the client say why.

### Verification

- Share: a KB whose node states sum past three times the request cap is shared in batches, and a
  fresh member joins it and reads every node.
- Join: the same KB joins in pages over the socket and over mTLS; each reply stays under the bound;
  `next_after` is absent exactly on the last page; with `node_svs`, a node with local-ahead ops
  reconciles (ADR-022's crash case) on a page other than the first.
- Concurrency: a node edited between its page being served and the next page, and a node added and
  one deleted between pages, all converge.
- One node: a node at the document limit is shared and joined in one message each way; a request one
  byte over the derived bound is answered `request_too_large`.
- Compatibility: a join without `paged` answers exactly today's shape.
- Cost: a 2,000-node join stays within the default tenant budget.

## Amendment 2 (2026-12-25): a paged join sends the collection state once, in parts

### Why

E2 has every page carry the whole collection state, and E3 covers one node but not the collection.
A page's node budget is the reply bound less the collection state, so once the collection state alone
is near or over the session's reply bound (a WebSocket with a low `ws_max_outbound_bytes`), every
page is over the bound and the socket closes `1011 response_too_large` on the first one: the KB cannot
be joined over that socket at any page size (#1010).

Sending the collection only on the first page would not be enough, and would break deployed editors:
they adopt the collection state of the **last** page, so a multi-page join would end with none, and
a collection over the bound still fits no page. The collection is therefore cut into byte ranges, and
a client asks for that.

### F1. The client opts in

A client adds `"collection_paged": true` to a `paged` join. A daemon that predates this ignores the
field and answers as in E2, with `collection_state` on every page; a client that does not send it
gets E2's replies unchanged, field for field. `collection_paged` without `paged` is ignored: a
one-reply join always carries `collection_state`.

### F2. The wire shape

Request `params`, beside E2's `kb_id`, `paged`, `after` and `node_svs`:

- `collection_paged: true`
- `collection_from: {"digest": <hex>, "offset": <n>}`: what the client holds, the first `offset`
  bytes of the state whose SHA-256 is `digest`. Absent until the client holds a part.

Reply `result` (a full join, the opt-in honoured):

- `collection_paged: true`, and no `collection_state`.
- `nodes` and `next_after` as in E2: nodes first, in id order.
- `collection_part: {"digest", "total", "offset", "data"}`: bytes `offset ..` of the encoded
  collection state as read on this page, `data` in base64, `total` its whole length and `digest` its
  lower-case hex SHA-256. It is present only once the nodes are done: on the page whose nodes end
  (unless no room is left on it) and on every page after.
- `collection_more: true` when more of the collection follows. On such a page `next_after` is the
  node cursor still (the last node served, else the request's `after`), so no node is served twice.

The client repeats `kb/join` while a reply has `next_after` or `collection_more`, with `after` the
latest `next_after` received and `collection_from` its cursor. A part at offset 0 starts the state
over; any other part must follow on from the bytes held, with the same `digest` and `total`. The join
ends on a reply with neither field; the bytes held must then be `total` long and hash to `digest`,
and they are the collection state, as `collection_state` was. The node-page budget no longer counts
the collection.

### F3. The daemon keeps nothing between pages

Each page reads the collection afresh. A part follows on from `collection_from` only when its digest
names the state just read and its offset is within it; otherwise it starts at 0, whether the
collection changed between pages or the cursor is malformed. The join ends only on a page whose part
completes the state as read on that page, so the client adopts the collection as of its last page,
which is what E2's last page gave; a change after that read reaches it through the collection
subscription, as with E2. This relies on an unchanged collection
encoding to the same bytes on every read, which a test pins; a reload that re-encodes it differently
costs one restart, not correctness.

A change between pages restarts the collection, so a collection changed more often than the client
can fetch it (`total` over the page room, in round trips) does not finish while the changes go on.
The tenant budget bounds what that costs. A diff against the client's partial state was considered
and rejected: yrs cannot bound a diff's size, and a diff alone cannot carry a replaced collection.

### F4. Progress

A page that carries no node carries at least 1 KiB of the collection, so the join progresses however
small the bound. A page that already carries nodes and has less room than that leaves the
collection to the next page. A single node over the bound is still E3's case.

### Verification

- A collection several times the bound joins in pages that each fit it, over the socket and the
  session loop, and the parts reassemble exactly the stored state, sent once when it does not change.
- Three members join while the owner adds members and lists and unlists nodes between their pages:
  each ends with exactly the stored collection, no node is served twice, and a restart happened.
- A cursor naming another state, an offset past the end, or a malformed cursor starts over at 0.
- Parts reassemble the state at any room, and edits between pages end on the last page's state
  (property tests); a gap, a foreign digest, an overrun or altered bytes are refused.
- Compatibility: without `collection_paged`, every page is E2's shape with none of the new fields; an
  editor against a daemon that predates this adopts the last page's `collection_state`.
