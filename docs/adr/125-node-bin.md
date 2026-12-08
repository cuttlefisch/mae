# ADR-125: The node bin: delete keeps the node, restore brings it back, purge is the owner's

**Status:** Proposed (design), 2026-12-07. Phases B1–B3 below are built; Amendments 1–3 record
where each differs from the text.
**Answers:** ADR-113 O5 ("the bin, and purge": a design was needed) and ADR-115 D5's "nodes in the
bin".
**Relates to:** ADR-036 Amendment 2 (signed list changes), ADR-113 Amendment 4 E7 (a node holding a
revision is never deleted), ADR-116 (version history, and its purge), ADR-117 D1 (who sees whose
key), ADR-120 (the activity record), ADR-115 (attachments a purge releases), and the mae-org
resolver (ADR-112, ADR-119 D5). The browser client's requirements D1–D6 (its ADR-0007) are the
input.

## Context

Deleting a node today is `kb/collection_node_remove`: it takes the node out of the KB's collection
document (`kbc:<kb_id>`) as a signed list change, and nothing else. The node's own document stays in
storage, unlisted, and no one can find it again. No record says it was there, the links that
pointed at it look broken, and nothing can bring it back except someone who still knows its id and
re-adds it, which any editor can do. ADR-113 and ADR-115 both refer to a bin and a purge that do not
exist.

The browser client needs, for its first lab deployment:
- **D1.** A delete sends the node to the bin, and the confirmation shows how many links reach it.
  A node holding any review revision is never deleted (already enforced, ADR-113 A4 E7).
- **D2.** The bin lists what was deleted, by whom, when, and the last version.
- **D3.** Restore brings the node back with its links and its id.
- **D4.** Purge is the owner's only, after 30 days, recorded with who, what, when and a content hash.
- **D5.** The person who deleted a node can undo it for 10 minutes.
- **D6.** A link to a deleted node shows as deleted, not broken.

**Prior art.** The common shape across document products is a bin that keeps the item with its
identity, a retention period, restore to the original place, and a permanent delete reserved to an
administrator or owner: Google Drive's trash (30 days), Notion's trash (30 days), Confluence's
space trash (admins restore and purge, the page keeps its id), and SharePoint's two-stage recycle
bin (a user's bin, then a site collection administrator's). None of them auto-purges records under
legal hold, and none lets the bin's own entries be edited by the people using it. An "undo" toast
within seconds or minutes (Gmail's undo send) is a separate, shorter grant to the actor alone.

## Decision

### D1. The bin is a daemon table written in the delete's own transaction

A node is in the bin when it is not listed in its KB's collection and a **bin row** exists for it.
The row lives in a side table on the collection document's storage shard, beside the editor record
(ADR-113 D3), and is written **in the same transaction as the WAL append that removes the node from
the list**. So a node is never unlisted without a bin row, or the reverse, whatever crashes.

Every delete path writes it, because the hook is in `DocStore`'s apply path, where the revision
guard already sees every write that changes a KB's node list: the hub's `kb/collection_node_remove`,
a client's raw sync of the collection, a mesh relay, and the editor's own delete.

**A bin row is not a CRDT field.** Who deleted, and when, is decided by the daemon from the verified
writer (the signer of the list change, ADR-036 Amendment 2, else the session's principal) and its
own clock. Written into the collection CRDT, any editor could rewrite them by a raw sync. The
deletion itself stays the signed list change it already is. A mesh peer applying a relayed removal
writes its own row, from the relayed signer and its own clock. Bins are local to each daemon, as
the activity record is (ADR-120).

A bin row holds:
- `kb_id`, `node_id`;
- `title`, as the node's document held it at deletion (empty on an E2E KB: the daemon cannot read it);
- `version`, the node's version (`KbNodeDoc::version`) at deletion;
- `deleted_by`, the principal, and `deleted_kind`, `person` or `agent` (ADR-098 A1);
- `deleted_at`, unix seconds, daemon clock;
- `incoming_links`, the number of other nodes linking to it at deletion (null on an E2E KB).

### D2. Delete

`kb/collection_node_remove` keeps its parameters and its signing. Its result gains:
`binned: true`, `incoming_links` and `undo_until` (`deleted_at` plus the undo window).

The count a confirmation shows *before* deleting is `kb/query.links` with `direction: "to"`, which
exists today. (Amendment 1 corrects an earlier `"in"`, which the method refuses as `invalid_params`
and, on an E2E KB, used to answer with empty lists.)

A node holding any revision is refused as now (`invalid_transition`, `reason: "has_revisions"`),
and a binned node cannot be given one: `kb/review.request` on a node that is not listed answers
`node_not_in_kb`, as it does today for an id the KB does not hold.

### D3. While in the bin

The node's document is kept as it was. It is not edited, not projected and not served:
- `kb/node_update` on a binned node is refused, `in_bin`. A client keeps its unsent changes and
  sends them after a restore (requirement D3).
- `kb/query.get` and every other read answer it as a node the KB does not list (`node_not_in_kb`).
- The projection drops it, as a delete does today.

### D4. Restore and undo

A restore is the list change that re-lists the node: `kb/collection_node_add` with the binned
node's own id, signed like any add (`maemanifest/v1`). A binned id is accepted only from:
- **the owner**, at any time before a purge (the curator role, which the owner holds in v1);
- **the principal that deleted it**, until `undo_until` (D5, an undo).

Anyone else is refused `in_bin`, with `data: {deleted_at, undo_until}`. That includes another
editor, and the deleter after the window. The same rule holds on every path that re-lists the node,
including a raw sync of the collection, in the same hook as D1. Without it, any editor could undo
any delete by re-adding the id.

A restore deletes the bin row in the same transaction. The node comes back with its id, its document
and its text unchanged, so its outgoing links are as they were, and links pointing at it resolve
again: nothing else was ever changed.

### D5. Purge

`kb/bin.purge {kb_id, node_id, confirm}`:
- **The owner only**, a person (not an agent), with a fresh sign-in (`reauthentication_required`,
  the check approval uses, ADR-113). `confirm` must repeat `node_id`: the second confirmation is the
  client's, the daemon refuses a request that did not make it.
- **Only after the retention period**: before `deleted_at + purge_after`, refused
  `retention_not_elapsed` with `data: {purgeable_after}`.
- It deletes the node's document (snapshot and WAL) and every ADR-116 history version's content for
  it, and releases its attachment references, which ADR-115's sweep then collects after its grace
  period. Revisions are never touched: a node holding one never reaches the bin (D2).
- It records, append-only, in the same transaction: `kb_id`, `node_id`, `title`, `deleted_by`,
  `deleted_at`, `purged_by`, `purged_at`, `version`, and `content_sha256`. That is the sha256 of the
  node's last state in ADR-116's canonical `maenode/v1` encoding, the encoding a revision's
  `source_sha256` uses, so an export or a revision can be matched against it. On an E2E KB it is the
  sha256 of the stored document state, and the record says so (`content_hash_of: "ciphertext"`).
- Nothing is purged automatically. A bin entry stays until the owner purges it.

### D6. Reads

- `kb/bin.list {kb_id, after?, limit?}`. The owner sees every entry. Any other editor sees only the
  entries it deleted, so that it can find what it may undo. A viewer is refused `role_forbidden`,
  and a non-member or an unknown KB gets the one `not_member` refusal. Each entry carries `node_id`,
  `title`, `version`, `deleted_at`, `incoming_links` and `purgeable_after`. `deleted_by` is
  `{label, kind}` for anyone, and `principal` only for the owner (ADR-117 D1's rule). An entry still
  inside the caller's own undo window also carries `undo_until`. `you: {may_restore, may_purge}`
  is decided by the same tests as D4 and D5.
- `kb/bin.purges {kb_id, after?, limit?}`: the purge records, for the owner and ADR-117 D9's auditor.
- **Links to a deleted node (requirement D6).** `kb/query.titles` gains `deleted: [[node_id,
  title]]`: the binned nodes matching its prefix, which a link resolver tells apart from a missing
  id. mae-org's resolver gains a `deleted` state for an `id:` link, rendered as an unresolved link
  marked `data-state="deleted"` with the title it had. A reader in the published view (ADR-113
  Amendment 5) sees no `deleted` list: its view holds published nodes only.

### D7. Settings

`[bin]` in `daemon.toml`: `undo_minutes` (default 10) and `purge_after_days` (default 30, never
below 1). Both are the operator's, not a member's: a member able to shorten the retention period
could purge at once.

## Consequences

- A delete becomes reversible by the owner. Storage holds deleted nodes until a purge, so a KB's
  bin grows until its owner empties it; `kb/bin.list` and `daemon/status` show the count.
- Every delete path keeps one rule. A raw sync can neither delete without a bin row nor restore
  without the right.
- The bin is per daemon. A mesh peer's bin may list a node another peer has already purged, and
  purge stays a local act, as ADR-116's history is.
- Agents may delete, as editors may (native MAE sessions are agents, ADR-113 O9). The browser
  client's rule that its structure agent never deletes (its G2) is the client's to keep. A
  daemon-enforced rule would also stop every native session.

## Phases

- **B1 (target 12/12):** the bin row on every delete path (D1); the delete result (D2); `in_bin` on
  edits (D3); restore and undo (D4); `kb/bin.list` (D6). Tests: the row commits or rolls back with
  the WAL append (a fault injected between); a raw-sync delete is binned and a raw-sync re-add by
  another editor is refused; the deleter's undo passes inside the window and is refused one second
  after it (an injected clock); restore keeps the id and links resolve again.
- **B2 (target 16/12):** purge and its record (D5), `kb/bin.purges`, and the purge of history
  content. Tests: a purge before 30 days, by a non-owner, by an agent, without `confirm`, or without
  a fresh sign-in is refused; after one, the document, its WAL and its history content are gone and
  the record's `content_sha256` equals the canonical encoding's hash.
- **B3 (target 16/12):** `deleted` in `kb/query.titles` and the mae-org `deleted` link state (D6).

Fixtures: `docs/verification/fixtures/bin-api/`.

## Amendment 1 (2026-12-08): what B1 built, where it differs

B1 is built. Nine points differ from the text above, or settle what it left open.

1. **`deleted_kind` is not stored.** The write path that makes the bin row cannot read ADR-098's
   binding table without taking a lock the delete does not hold. `kb/bin.list` reads the kind from
   the bindings when it answers, as `kb/members.list` does (ADR-117 D1). A row records
   `deleted_by`, the principal, which is the record; the kind shown follows the principal's current
   binding.
2. **`incoming_links` is counted on the hub delete only.** `kb/collection_node_remove` counts the
   links before it writes, under the same scan limit as `kb/query.links`. A delete that arrives as a
   raw sync of the collection, or from a mesh peer, stores `null`: counting there would read other
   nodes' documents while the collection is locked. So does an E2E KB, and a scan the limit cut
   short.
3. **Who D3 refuses.** The refusal covers every write to a binned node's document made for a
   member: `kb/node_update`, a raw `sync/update`, a replaced document, and `kb/history.rollback`.
   The daemon writes a rollback, but a member asks for it. It does not cover the operator's or the
   daemon's own maintenance (migrations, checkpoint restore, seed, the control socket, the
   scheduler, the operator CLI), which moves or reinstalls documents whatever their state. The list
   is an exhaustive match, so every new daemon writer is decided rather than exempt by default.
   The refusal's `data` carries `deleted_at` and never `undo_until`: an edit is not an undo.

   The check runs under the node document's lock, and the bin row is written under the
   collection's. An edit already past the check when the delete lands still completes. That is
   the same outcome as an edit landing just before the delete. The row's `version` may then name
   the state before that edit.
4. **`kb/query.links` checks `direction` first.** An unknown value is refused `invalid_params`
   before the KB is read, so an E2E KB refuses it too instead of answering with empty lists.
5. **`kb/bin.list` pages newest first.** Entries are ordered by `deleted_at`, newest first, ties
   by `node_id` descending. `next` is an opaque cursor (`<deleted_at>:<node_id>`); clients hand it
   back as `after` and never build one. A cursor stays valid when the entry it names is restored,
   and `after` that no page handed out is `invalid_params`.
6. **`you.may_purge` is `false` until B2** builds the purge.
7. **A seed update's removal is a delete like any other.** It bins the node (`deleted_by` names
   the daemon's own writer), so members cannot edit it while it is gone. A later release that
   returns the node restores it, since the daemon is trusted. A store edited before B1 can still
   hold a removed node with outside edits, and the seed's returning-node check still refuses
   those. B2 decides how a purge meets the seed's own removal record.
8. **Two consequences D4 already implies, kept.** A raw sync of the collection that re-lists a
   binned id it may not restore is refused whole, as every refused list change is. A client
   holding a stale replica rebases before its next write. The re-list refusal's `data` gives the
   node's `deleted_at` to the editor who sent the id, which `kb/bin.list` would not show it.
9. **`deleted_at` is the write's own time**, the time its WAL record carries. The undo test and the
   restore rule read the same time, so one write never reads the clock twice.

## Amendment 2 (2026-12-08): what B2 built, where it differs

B2 is built: `kb/bin.purge`, its record, and `kb/bin.purges`. Nine points differ from the text
above, or settle what it left open.

1. **Purge is served on the OAuth listener only.** Its check reads the sign-in claims (`amr`,
   `auth_time`) of a bearer token the listener verified, as `kb/review.*` does, and a collab
   session carries none. On `/ws` the method is unknown. `kb/bin.list` and `kb/bin.purges` are
   served on both. The fixtures' shared comment is corrected to say so.
2. **The check is ADR-113 E8's whole check**, in its order: a person with an identity-provider
   sign-in, a daemon that accepts at least one `amr` value (`second_factor_unconfigured`), a
   token holding one (`mfa_required`), and an `auth_time` inside the window
   (`reauthentication_required`). The window is the operator's `max_age_secs`, narrowed by the
   KB's review policy when it sets `reauth_max_age_secs`. A daemon with no `second_factor_amr`
   purges nothing. A non-owner, and an owner token that is not a person's, are refused
   `role_forbidden` before the factor is looked at, as the fixture has it. The whole order is:
   `confirm`, membership and role, the second factor, the bin row (`not_in_bin`), the retention
   period (`retention_not_elapsed`).
3. **A purged id stays closed.** Once the bin row is gone, D3 and D4 no longer refuse anything,
   and a client still holding the document (another of the owner's own devices included) would
   write it back and undo the purge. So a member's edit of a purged node's document, and every
   re-listing of its id, is refused with a new kind, `purged`, carrying `purged_at`. The refusal
   covers the paths D3 and D4 cover, a mesh relay included, where the session ends as for any
   refused write. It is decided by the purge record, never by whether the document exists. The
   daemon's own maintenance (Amendment 1, point 3) is not refused.

   Unlike `in_bin`, nothing follows a `purged` refusal: the client drops what it holds for the
   node.

   A purge reaches the daemon's store only. A restore of a backup or of a checkpoint, which is
   that maintenance, brings back what it holds, purged nodes included, with no refusal and no
   new record. The operator's backups are where a purge does not reach.
4. **A purge never meets the seed's removal record** (Amendment 1, point 7). A seed update needs a
   daemon-owned collection, and a purge needs an owner who is a person, so no node a seed manages
   can be purged.
5. **Compaction never stores a KB document storage does not hold.** Writes reach the WAL first,
   so such a document was never written, or was deleted after its copy was loaded. A refused first
   write used to leave an empty entry behind for the next compaction (at shutdown, at the latest)
   to store. And a reader may load a node between the purge dropping it from memory and the commit,
   since the gate holds writers and compaction, not readers. So the purge drops the node from
   memory again after it commits, and compaction skips such a document. Without both, a purged
   node's document came back at the next restart.
6. **What a purge keeps.** Each history version keeps its row, with `content_hash`, `summary` and
   `name`, because the chain hashes them; only `content` goes, and the version reads as pruned.
   The chain still verifies. The node's anchors and seed rows stay. ADR-037's scrub runs after a
   purge, so the WAL's copies of the deleted pages are cleared too. Attachments need no step:
   ADR-115's sweep derives what a KB references from its documents and the history content left.
7. **Retention is inclusive.** The owner may purge from `purgeable_after` itself.
   `you.may_purge` in `kb/bin.list` is `owner && now >= purgeable_after`. The second factor is the
   request's own, so `may_purge` does not show it. A bin row that changes between the check and
   the purge's transaction (a restore, then a new delete) is judged again from the start, three
   times at most. The other order is closed too: an owner's restore judged before a purge of the
   same node commits after it finds no row and the purge record, and fails whole, so no node is
   listed without its document.
8. **`kb/bin.purges` is the owner's until ADR-117 D9's auditor is built,** as `kb/review.events`
   is. Pages are newest first, with an opaque `next` (`p<seq>`). The record is append-only, by
   triggers on its table. A purge is an `Admin` event in the activity record (ADR-120).
9. **Two fixture corrections.** The `confirm` refusal is `invalid_params` with `param:
   "confirm"` (code `-32602`), the one shape the daemon gives that kind. And
   `content_hash_of: "ciphertext"` is used whenever the stored state does not read as the node:
   on an E2E KB, and for a node that was never written, whose hash is that of the empty state.

## Amendment 3 (2026-12-08): what B3 built, where it differs

B3 is built: `deleted` in `kb/query.titles`, and mae-org's `deleted` link state (mae-org 0.15.0).
Six points differ from the text above, or settle what it left open.

1. **A bin row's title is the one the node's document held, as D1 says.** B1 took the listing's
   title, which is written once, when a node is added, and which no rename refreshes. So a node
   renamed after it was added went to the bin, and would have been shown as deleted, under its
   first name. The row now takes the title from the stored document it already reads for the
   version. The listing's title is the fallback, used only for a node with no readable document.
   On an E2E KB the title is always empty, whatever the listing holds. Rows written before this
   change keep the title they have.
2. **`deleted` is read from the bin rows, never from the binned documents.** It holds the KB's
   rows whose id matches `prefix`, newest first, and never an id the collection lists, whatever a
   row says. At most `max_scan_nodes` rows are read. A bin holding more sets the answer's one
   `truncated`, as a longer listing does: either way, a resolver built from the answer may show a
   deleted node as missing. Rows the prefix leaves out count toward the cap too, so a prefixed
   query over a large bin can say `truncated` early; it never says complete when it is not. An E2E KB's titles are blanked when the answer is built too.
3. **Any member reads `deleted`, viewers included**, as they read `pairs`. It says which ids are
   in the bin and the titles they had, which a viewer could read before the deletion. It does not
   say who deleted them, or when: that stays `kb/bin.list`'s, which refuses a viewer. A reader in
   the published view is refused `kb/query.titles` outright (`published_view_only`), so no
   `deleted` list reaches it.
4. **mae-org: `Resolver::deleted`**, a node id → the title it had. Only an `id:` link is looked
   up, and only when it resolves nowhere else: an id in `targets` is live and a node on the page
   is not deleted. It renders `<span class="org-unresolved" data-state="deleted">` showing its
   description, else the title, else the placeholder (an empty title, as on an E2E KB).
   `deleted` joins `DATA_STATES`, which mae-site's sanitiser reads, so the marker survives
   sanitising. The WASM facade takes `resolver.deleted` as an object of strings and refuses any
   other shape.
5. **A purged node is missing, not deleted.** Its bin row is gone, so it is in neither list. The
   purge record says when it was purged. That record is the owner's (`kb/bin.purges`), so
   `titles` does not read it.
6. **A switch to E2E is refused while the bin or the purge record holds a title** (new kind
   `bin_holds_plaintext`). Both hold the title the node's document had, and `kb/bin.list` and
   `kb/bin.purges` serve it, so a switch over them would leave plaintext readable, the case the
   switch already refuses for history and revisions. Restoring the nodes clears the bin, and the
   switch then covers their documents. The purge record is never deleted, as revisions are not, so
   a KB that purged a titled node cannot switch. The owner who means to switch restores, rather
   than purges, what is in the bin first.
