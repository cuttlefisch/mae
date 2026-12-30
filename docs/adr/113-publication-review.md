# ADR-113: Publication review — readers see approved revisions, writers keep a live draft

**Status:** Proposed (design). Nothing here is built. Amendment 2 (2026-11-15): attachments are
write-once and retained; deletion only under a retention policy; an approval can require the
rendered PDF's hash and a second factor. Amendment 3 (2026-11-15): approval policy per document
type, separate approve and publish acts, and what the record shows. Amendment 4 (2026-11-25): seven
states with `superseded` and `derogated` in place of `historical`; a rejection or withdrawal ends the
whole request; a per-KB policy makes the signed PDF the interim record of approval; signed originals enter through
`mae-daemon kb import` under a required manifest; browser and native sign-in from the start; review
acts before #727; revisions never deleted; the second-factor check, the method shapes, the event-log
export and every refusal kind pinned, with fixtures. Built so far (2026-11-25): PR-4 of the build
sequence, the revision record, the request and the event chain; everything else is still proposed. Amendment 5 (2026-11-28, proposed): a reader of a review-enabled KB has the
published view only, on every surface, deny-by-default per read method. Amendment 6 (2026-12-07): the owner
names on a KB's `draft_readers` list who reads drafts without the editor role: directory groups, read
from the caller's sign-in, and on an organisation's KB groups only, on every list. Amendment 7 (2026-12-22): a
classification value per node, a property the KB names, checked at request and at approval against
an ordered list in the KB's approved vocabulary node; lowering it can require extra acts.
Amendment 10 (2026-12-30, proposed): personhood for a person-gated act may be proven by an ADR-124
attestation (a local WebAuthn gesture), not only by an IdP sign-in, so review works on a `key`-mode
daemon with no identity provider (local-first, principle #12); an off-by-default operator config of
local person fingerprints is the interim. (Amendments 8 and 9 are tracked separately.)
**Relates to:** ADR-106 (node version history is a local audit trail — revisions follow the same
placement), ADR-101 / ADR-103 (agent-made links held for human review — becomes a case of this
ADR), ADR-098 (durable identity; its service-account binding is where an agent principal is
marked), ADR-111 (remote clients over HTTPS; member-signed ops, #727), ADR-053 (the `kb/query.*`
read surface this extends), ADR-109 (resource budget; attachments get their own cap), ADR-018
(KB roles).

## Context

A hosted KB edited through a browser is about to carry controlled documents: procedures and work
instructions that a team must follow, where a reader has to see the version that was approved and
put into force, not whatever is being typed into it now. The same KB is co-edited live (ADR-099,
ADR-100), and agents write to it (ADR-103). Today a reader of `kb/query.get` sees the working copy,
which is the only copy.

The requirements, as the browser client's project states them (V1–V9):

- **V1** A document moves draft → in review → approved → in force → historical. Approval and entry
  into force are distinct, each a recorded act. Some sets of documents go into force on approval.
- **V2** A reader is served the in-force revision (or the approved one, for a set that goes into
  force on approval). Earlier revisions stay readable, marked historical, with their dates.
- **V3** The approver is never an author of the revision, and an agent never approves. The server
  enforces both.
- **V4** The approval unit is one document or a named set, which is published atomically: a set of
  three with one unapproved publishes nothing.
- **V5** Each approved revision carries a document code, a revision number, its frozen source, a
  rendered and optionally a signed PDF, and its approval record (who, when, in which role). All
  are reachable from the published page.
- **V6** Before entry into force, an approval can be withdrawn. After it, only a new revision
  supersedes it. Nothing published is edited in place.
- **V7** The PDF is rendered from the frozen revision; the signed PDF is stored on the revision.
- **V8** A writer sees, per document, where it is in the flow.
- **V9** A reader's structure (folders, kinds, tags) comes from published revisions only.

### Prior art

This is document control, and its rules are long settled:

- **ISO 9001:2015 §7.5.3** requires documented information to be approved for adequacy before
  issue, its changes controlled, and obsolete versions kept from unintended use while retained.
  That is V1, V2 and V6.
- **21 CFR Part 11** (US FDA, electronic records) requires computer-generated, time-stamped audit
  trails that do not obscure earlier entries (§11.10(e)), and that each signature show the
  signer's name, the date and time, and its *meaning* — review, approval, responsibility,
  authorship (§11.50). That is V5's "in which role", and the reason the event log below is
  append-only and hash-chained.
- **Separation of duties** (NIST SP 800-53 AC-5, the "four-eyes" rule) is V3.
- **SharePoint's content approval** (major/minor versions, drafts visible to authors and approvers
  only, readers see the last major version) is the editing model the client wants: the working
  copy is a minor version, an approved revision a major one.

## Decision

### D1. The working copy stays the CRDT; revisions live outside it

Co-editing does not change. The node's CRDT document is the working copy, and it is always the
draft. Revisions, the published pointer, review requests and their events are **daemon tables in
the daemon's SQLite database**, outside the CRDT — the same placement ADR-106 gives node history,
for the same reason: they record what happened on this hub, not shared state to converge. The
existing backup (`VACUUM INTO`) covers them with no change.

Not signed CRDT ops, for now, because the inputs to the decision are not peer-verifiable yet:
approvers authenticate by OIDC rather than by member keys (member-signed ops over HTTPS wait on
#727 and ADR-111 D3), and whether a principal is an agent is daemon state (ADR-098's
service-account binding). D3 below is enforceable by the daemon today and by no one else.

**v1 is hub-local**: mesh peers do not replicate revisions or the pointer. **v1 serves plaintext
KBs only**: for an E2E KB (ADR-037) the daemon cannot freeze readable source, so every method here
refuses with `e2e_unsupported`.

### D2. A revision is frozen when review is requested

`kb/review.request` captures each node's source at the `version` the requester names: an
immutable, content-addressed blob (sha256) of the normalized org text plus the materialized
fields — exactly the fields `KbNodeDoc::version` digests. If the working copy no longer has that
version, the request is refused (`stale_version`, with `data.current`), so a requester freezes
what they saw. The approver approves exactly what was submitted; the working copy keeps moving.

A revision is `(kb, node, rev_no, doc_code, source_sha256, version, state, created_by,
created_at)`, never edited. Its states are in_review → approved → in_force → superseded |
derogated, or rejected | withdrawn, which end the whole request *(Amendment 4, E1–E2)*. **Editing an in-force document only changes the working copy**,
which is the next draft (V6).

The **document code** (PRO-n, IT-n, REG…) belongs to the node, not the revision, and is stable
across revisions. Each KB has a list of permitted prefixes; the number is unique per prefix
(`doc_code_taken`). Revision numbers (Rev00, Rev01…) count the node's approved revisions.

### D3. Who may act — enforced by the daemon

- **Authors.** A revision's author set is the requester plus every principal who edited the node
  since its **last revision that reached approved or in force** — not since the previous revision,
  or an editor whose work went into a rejected request would drop out of the next one built on the
  same text. This needs the daemon to record who applied each update, which it does not today
  (`DocStore::apply_update` takes no principal): v1 adds a per-document editor record written in
  `apply_update`. The same record is D's working-copy history (D7).
- **Review is a per-KB switch**, owner-only, and every change to it is an event in the same chain
  (D7). With it off (the default, and what a personal KB wants), the reader
  is served the working copy as today and `kb/review.*` refuses (`review_not_enabled`). With it on,
  everything below applies.
- **Reviewers and approvers** are explicit per-KB lists set by the owner, **fail-closed**: a
  principal not on the list cannot review, approve, put into force or withdraw an approval
  (`not_reviewer`, `not_approver`).
- **No author acts on their own revision**: `approve`, `act` and `enter_into_force` by anyone in the
  author set → `author_cannot_approve`. *(Owner decision, 2026-11-25: a **soft** block. The refusal
  stands unless the call acknowledges it, `acknowledge_self_approval: true` with an
  `override_reason`; the act then goes ahead and its signed event and act row record the override,
  the revisions it covers and the reason. The reason: an official document must never be stuck at an
  important moment because the only available person wrote it; the record shows every exception.
  Segregation of duties is then evidenced by the record, not guaranteed. Withdrawal by an author keeps
  the requester's path. Agents and the performer lists stay hard.)*
- **No agent acts at all**: a principal marked as an agent is refused even when listed
  (`agent_forbidden`).
- **Policy cannot be loosened by a requester.** `in_force_on_approval` defaults from the KB policy.
  A request may override it only toward the stricter setting (false); loosening it is owner-only
  (`role_forbidden`).
- `required_acts` is per-KB policy and defaults to `approved` alone: one approver who is not an
  author is enough. An owner may require more acts (e.g. a separate `reviewed`), each by a
  principal who is not an author.

### D4. Sets publish atomically

A review request is the approval unit: one or more revisions, a name, and its
`in_force_on_approval` mode. The published pointer, `published[(kb, node)] = rev_id`, moves for
**every** member of a request in **one SQLite transaction**, and only when the whole set
qualifies: under publish-on-approval, when the last member is approved; otherwise when the set's
entry into force is recorded, which requires every member approved (`set_incomplete`). The
previous in-force revision of each node becomes `superseded`, keeping its dates *(Amendment 4, E1)*.

**Entry into force** is its own act (principal, time, `effective_at`), by an approver who is not
an author. **Derogation** ends a document's force without a replacement — an obsolete procedure:
an approver who is not an author records it as an act, the in-force revision becomes `derogated`,
and the node leaves `view: "published"`. **Withdrawal** ends the whole request: every member becomes
`withdrawn`. The requester, or any listed approver who is not an author, may withdraw until entry
into force; a withdrawn approval no longer returns a revision to `in_review` *(Amendment 4, E2)*.
After entry into force only a new revision supersedes (`invalid_transition`).

### D5. The read path

- `kb/query.get` gains `view`: `"working"` (the default — today's behaviour, unchanged) or
  `"published"` (the in-force revision, or the approved one under publish-on-approval); or
  `revision: "<revision_id>"` for any revision, superseded and derogated included. A revision
  response adds `revision: {revision_id, doc_code, rev, state, approved_at, in_force_at, superseded_at,
  acts: [{act, principal, at}], attachments: [{kind, sha256, size, content_type, url}]}` — V5's
  five items from one call. *(Amendment 4: the revision also carries `approval_record`, and each
  attachment `annulled`: `null` for a current one, else `{at, by, reason}` (B1). Annulled attachments
  stay listed in upload order, and the current attachment of a kind is the newest one not annulled.
  Fixture: `docs/verification/fixtures/review-api/query_get_revision.json`.)*
- `version` keeps its meaning: a digest of the fields returned. For a revision it is the frozen
  digest and never changes.
- `kb/query.list` gains `view: "published"`: only nodes with a published revision, each with the
  same summary fields as the working view (title, kind, tags, properties, …) taken from that
  revision, its `version`, and its revision summary, with the same paging, byte order and parameter
  rules. A reader builds its structure from published revisions alone.

  *(As built, PR-5: published is the node's `in_force` revision; publish-on-approval puts a set in
  force at its last approval, so an approved revision waiting for entry into force is not
  published. A node with none answers `node_not_in_kb` in this view. With review off, and on an E2E
  KB, the published view is the working copy. Any other `view` is `invalid_params`. A list entry
  carries the working view's summary fields from the frozen source, `version`, and
  `revision: {revision_id, doc_code, rev, state, approved_at, in_force_at}`; the page also says
  `view: "published"`.)*
- `kb/query.revisions {kb_id, node_id}` lists a node's revisions with their dates.
- **Deleting** a node that holds any revision, in any state, is refused on every delete path with
  `invalid_transition` (`data.act: "delete"`, `reason: "has_revisions"`), and such a node is never
  purged: a document leaves force only by derogation or a successor, and its revisions, attachments
  and events stay the document-control record *(Amendment 4, E7; this replaces the earlier rule
  that let a node with only ended revisions be deleted or purged)*. A node with no revision is
  deleted as usual.

### D6. Attachments

A revision holds content-addressed attachments: `rendered_pdf` and `signed_pdf`. They are uploaded
and downloaded over HTTPS on the OAuth listener (`PUT`/`GET
/kb/<kb>/revisions/<rev_id>/attachments/<kind>` *(superseded by O3's decision of 2026-11-16 and
Amendment 4, E9: the bytes are uploaded through ADR-115's `POST /kb/<kb>/blobs` and bound to the
revision by hash)*), not as base64 in JSON-RPC, under their own cap,
`max_attachment_bytes`, separate from ADR-109 D6's node cap (`quota_exceeded`). The client renders
the PDF from the frozen source and uploads it with the `source_sha256` it declares it rendered; the
daemon refuses a declared source that is not the revision's, records the declaration for audit, and
does not inspect the PDF's content. Only an approver may upload the
signed PDF, including after entry into force (the signature often comes later). The daemon records
who uploaded each attachment and when, and does not verify PDF signatures in v1.

### D7. The record is append-only and tamper-evident

Every request, act, transition and upload is a row in an append-only event log, hash-chained
(`prev_hash`) and signed with the daemon's identity key, so the trail can be exported and checked
offline (21 CFR Part 11 §11.10(e)). A reserved `member_sig` column takes the actor's own signature
once members sign their own operations (#727).

Together with the per-document editor record (D3), this **is** the version-record work the browser
client calls D: revisions and events for published versions, the editor record for the working
copy. ADR-106's local node history is unchanged.

**Agent edits held for review (ADR-101/103's "applied, pending review") become a case of this
ADR.** An agent's edit changes only the working copy; readers never see it until a human approves
a revision containing it. "The change-maker cannot clear the flag" is D3's author rule; "an agent
never clears it" is `agent_forbidden`.

### D8. Methods and errors

Writer methods, on the OAuth listener: `kb/review.request`, `kb/review.act`
(`act: "reviewed"`), `kb/review.approve`, `kb/review.reject`, `kb/review.withdraw`,
`kb/review.enter_into_force`, `kb/review.derogate`, `kb/review.status`, `kb/review.pending`, and the owner-only
`kb/review.set_policy` and `kb/review.set_code`.

`kb/review.status` reports per document: **draft** — defined exactly as *the working copy's
`version` differs from the latest revision's frozen `version`* — in review (waiting for whom),
approved, in force (since when). `kb/review.pending` lists open requests; the client diffs the
frozen source against the published one.

Refusals carry `error.data.kind`: `invalid_params`, `role_forbidden`, `not_reviewer`, `authors_unknown`,
`not_approver`, `author_cannot_approve`, `agent_forbidden`, `stale_version` (+`current`),
`invalid_transition` (+`from`, `act`), `set_incomplete`, `doc_code_taken`, `unknown_request`,
`node_not_in_kb`, `quota_exceeded` (+`size`, `limit`), `e2e_unsupported`, `review_not_enabled`.

## Tests that must exist

Each fails without the rule it guards:

- X edits; Y requests; it is rejected; Y requests again; X approves → `author_cannot_approve`.
- A listed approver marked as an agent approves → `agent_forbidden`; an unlisted human →
  `not_approver`.
- A set of three with one unapproved: no pointer moves, and `view: "published"` is unchanged for
  all three.
- Editing an in-force document: `view: "published"` returns the same body and `version` before and
  after; `status` turns to draft.
- A requester sets `in_force_on_approval: true` against a KB default of false → `role_forbidden`.
- A rendered PDF whose `source_sha256` is another revision's → refused.
- Withdraw after entry into force → `invalid_transition`; a withdrawal before it, by a different
  listed approver, ends the request with every member `withdrawn` *(Amendment 4, E2)*.
- Turning review on or off by a non-owner → `role_forbidden`; by the owner, an event in the chain.
- Derogation: the node leaves `view: "published"` and its revision stays readable by `revision_id`.
- Deleting a node with any revision → `invalid_transition` with `act: "delete"`, before and after
  derogation, and it stays readable by `revision_id` *(Amendment 4, E7)*.
- The event chain stays verifiable after a derogation.
- With review off, `view: "published"` is the working copy and `kb/review.request` →
  `review_not_enabled`.
- The event chain verifies end to end, and fails to verify after any row is altered.
- (A1) Text submitted ahead of another member's edit, and integrated by it, is credited to both
  submitters, whether it integrates through an edit or through a share.
- (A3) Approval is refused with `authors_unknown` for a document whose record starts after the
  cutoff, for a cutoff past the document's high-water mark, and when an unsigned relay or the daemon
  wrote in the window.
- (A2) A share, a restore or an edit racing the freeze never yields content and cutoff that disagree.
- (A4) The imported act is unreachable from `kb/review.*` and from an agent principal.

## Policy decisions

1. Approvers are an explicit per-KB list set by the owner, fail-closed.
2. An approver who is not an author is enough; three distinct people are not required. Review
   itself is a per-KB switch, because a personal KB needs none of this.
3. The first KB to use this is plaintext, so v1's `e2e_unsupported` costs nothing yet.

## Amendment 1 (2026-11-09): authorship as built, and seeding

Building the editor record (D3's prerequisite) and the native-KB seeder, and three rounds of
independent review against them, settled details D3 left open. They are recorded here so the review
methods are built against what exists.

### A1. Who counts as an author

The daemon records, per document, every party that applied a change to it (`DocStore`'s editor
record), atomically with the write. Every content write path must say who it is; there is no default.

- **A submitter is an author** of everything in its update. The record names who *submitted* an
  update, not who wrote each piece of content it carries: an update can bring another client's text
  the daemon never saw. Until the hub verifies content-op signatures on every write (#727), the
  submitter is accountable for all of it. This is a stated limit, not a guarantee.
- **A relay is recorded as a relay.** An edit forwarded by another daemon is recorded as that daemon
  (a mesh peer), and, when the edit carries a content-op signature the daemon verified, the signer
  is recorded as an author too. Recording a replayed old signature can only add an author, which
  blocks an approval rather than permitting one; that is the safe direction.
- **Content held back is credited when it appears.** A CRDT update that depends on content not yet
  received is stored pending and becomes visible later, when the missing content arrives. Its
  submitter is recorded again at that moment, including when a share or restore installs it, so text
  planted ahead of someone else's edit cannot appear under only their name.
- **Unauthenticated sessions** share one record per document, since they have no stable identity.

### A2. The review cutoff is a WAL position, not a time

A revision's author window is everything after the moment it was frozen. That moment is the
document's WAL high-water mark, read together with the content under the same lock as every write
and every share or restore (`state_with_high_water`). A wall-clock cutoff was rejected: a clock that
steps back, or two edits in the same millisecond, would hide an author. Timestamps on the record are
for display only.

### A3. When authors are unknown, approval is refused

`authors_since(revision cutoff)` answers either the set of authors or **unknown**. Unknown when:

- the record for the document is incomplete before the cutoff (documents that existed before the
  record did, or whose content was replaced by a restore or migration, start a new record there);
- the cutoff lies beyond the document's high-water mark (a cutoff from another document or another
  store);
- any change in the window came from a writer that is not an identified person: the daemon itself,
  an unsigned relay, or an unauthenticated session.

`approve`, `act` and `enter_into_force` refuse with `author_cannot_approve` when the approver is a
known author, and with **`authors_unknown`** when the set is unknown. Approval is never decided on
an incomplete record. *(Owner decision, 2026-11-25: both are soft blocks, D3. Unknown authors are
acknowledged with `acknowledge_unknown_authors: true` and an `override_reason`, recorded alike.)*

*(As built, PR-5: under `in_force_on_approval`, the approval that completes a set puts every member
in force, so its author check covers every member, as `enter_into_force` does, and an acknowledged
override is recorded on the entry into force too. A set completed by a concurrent approval after
that check stays `approved` and waits for an explicit `enter_into_force`.)*

**Attested seed authorship** *(owner decision, 2026-11-25: new documents enter either through the
browser or through a seed, and both must record who wrote them)*. A seed writes as the daemon, so on
its own seeded content has unknown authors. `kb seed --author <fingerprint>` lets the operator
attest who wrote it. Every seed write to a node is logged (outside the CRDT and the editor record,
which keep their formats) with its WAL id and the attested author, or none, and an attested write
appends an `authorship_attested` event (actor `{principal: "operator:local", kind: "operator",
os_user}`, as E4's `import`; payload `node_id, author, commit, wal_id`) to the KB's signed chain. `authors_since` then counts the seed's writes
in the window as the attested members', on three conditions, each failing to **unknown**:

- the log accounts for every seed write: as many entries as the editor record's seed row counts
  updates. The log is written after the document, so a crash between the two leaves a write
  unlogged, and a seed's re-run skips the node it already wrote; a seed from before the log fails
  the same way;
- every seed write in the window is attested;
- when the seed's first write (a whole-document restore) reset the record's origin, the logged,
  attested write at the origin stands for the content before it, which it replaced.

An `--update` therefore adds its author to the window since the last approval; it never restarts
the window, and an unattested update makes the authors unknown again.

### A4. Seeded content enters as an imported, in-force revision

A KB created by seeding from org files (the operator's `mae-daemon kb seed`) is published at seed:
each seeded page becomes its first revision, **in force**, through an **imported** act. The act is
distinct from approval, because no approver acts. It is recorded in the chain with:

- the operator who ran it and when;
- the source repository, revision, commit and tree, and the seed plan's hash;
- per page, its content hash, its creation date (the first commit in which a file carrying its
  `:ID:` appeared) and its last modification at the source revision;
- `effective_at` = the source revision's commit time.

Only an operator can perform it, through the CLI; it is not a `kb/review.*` method, and no agent
principal can reach it. *(Amendment 4, E4: for a page whose approved, signed original exists, the
revision enters through `mae-daemon kb import` with its signed PDF instead.)* Every change after the seed goes through review. The source files are input
only: the server's KB is the truth from then on.

## Amendment 2 (2026-11-15): a revision's attachments are its record

A deployment keeps the signed original of an approved revision in MAE as the official copy of a
controlled document: the exact bytes, never regenerated. D6 stores attachments, but leaves open
whether one can be replaced, how long it is kept and who may remove it. This amendment closes
those, and builds on ADR-115 for storage and on ADR-098 Amendment 1 C3 for who counts as a person.

### B1. An attachment is written once

A revision holds at most one attachment of each kind. A `PUT` for a kind the revision already holds
is refused with `attachment_exists` and changes nothing, whoever sends it and whatever the revision's
state. The one exception is a retry: the same bytes (same sha256) answer success, so an interrupted
upload can be repeated safely. A new signed copy is a new revision (D2), never a replacement.

**A wrong file is annulled, not replaced** (decided 2026-11-15). The owner, or the principal who
uploaded it, records an `annul_attachment` event with a mandatory reason. The annulled bytes stay
stored and readable, marked annulled with the reason, and the kind takes one new upload, under the
same rules as the first. The read path lists both, in order, so the record shows the mistake and its
correction; nothing is ever overwritten. An annulled attachment counts as referenced for retention
(B5), exactly as a current one.

Every `PUT` carries the sha256 the client computed (`expected_sha256`). The daemon hashes what it
received and refuses a mismatch with `upload_digest_mismatch`, storing nothing. *(Superseded by O3's
decision and Amendment 4, E9 and E11: the upload is ADR-115's, with `Content-Digest` and
`blob_hash_mismatch`; the attach call binds the hash. B1's write-once rule applies to the binding.)* That is an integrity
check on the transfer, separate from `attachment_exists`.

### B2. Two kinds, and the daemon stores bytes

- `rendered_pdf` — the client's rendering of the frozen source, unsigned, kept for the record,
  with its declared `source_sha256` checked as D6 already requires.
- `signed_pdf` — the signed original.

The list is closed: another kind is another amendment. Both kinds are PDFs: the content type must be
`application/pdf` and the bytes must begin with `%PDF-`, or the upload is refused
(`attachment_type`). That keeps the store to what it says it holds; it is not a judgement of the
document. Both kinds share one cap, `max_attachment_bytes` (D6), set high enough for a scanned
signed original.

The daemon assumes no signing method, handwritten-and-scanned or a digital signature embedded in the
PDF alike, and verifies no signature (as D6). It records what was uploaded and by whom; it does not
judge it.

*Future work, not in this amendment:* a digital signature embedded in a PDF is appended as an
incremental update, so the signed PDF begins with the exact bytes it signed. When a `signed_pdf`
begins with the revision's `rendered_pdf` byte for byte, the daemon could record that link; when it
does not (a scan never will), it records nothing.

### B3. Who may attach

- `signed_pdf`: a principal on the KB's approver list (D3) who counts as a **person** under
  ADR-098 Amendment 1 C3 (an IdP sign-in on a binding flagged `person`). Every other principal is
  refused: `not_approver` off the list, `agent_forbidden` for an agent even when listed. Browser
  and native IdP sign-in both qualify from the start *(Amendment 4, E5)*.
- `rendered_pdf`: as D6 (the requester's client renders and uploads it), in any state except
  `rejected` and `withdrawn`.
- `signed_pdf` only to a revision that is approved, in force, superseded or derogated (an imported
  revision is in one of these; `imported` is a property, *Amendment 4, E1*):
  never to one still pending, so no revision rejected later can carry a "signed original" of
  something never approved. A signature often comes after entry into force, which this allows.

### B4. What is recorded

Each attachment's sha256, size, content type, uploader principal, the uploader's kind, the IdP
identity bound to that principal at the time (`iss`, `sub`), and time go into the revision record
(returned by D5's read path) and into the event chain (D7) as an `attach` event. An exported trail
shows which bytes were attached and by which person, even if the binding changes later.

### B5. Retention, and the only deletion

- **A superseded revision keeps its attachments.** ADR-115's sweep never collects a blob a revision
  references (its D5), and purging a node leaves its revisions (D5 above). Nothing in this ADR or
  ADR-115 removes them as a side effect.
- **Deletion happens only under a retention policy**, a minimum period after a revision is
  superseded or derogated (decided 2026-11-15):
  - the operator sets a deployment-wide floor in the daemon's local configuration, never over the
    network;
  - an owner may set a KB's period longer than the floor, never shorter;
  - with no policy set, nothing is ever deletable;
  - every policy change is an event in the chain (D7);
  - a shorter period applies only to revisions superseded after the change, never retroactively.

  Until the period has passed, nothing deletes the attachment.
- **After it, deletion is an owner act**, one attachment at a time, recorded as a `delete_attachment`
  event carrying the deleted sha256 and size. The revision record stays, with the attachment marked
  deleted, so the trail still says what existed. An approved revision that is in force cannot lose
  its attachments by any means.
- **The evidence outlives nothing it proves.** The event chain (D7), and any validation data kept
  with an attachment, is never pruned or compacted while any revision it proves is retained, so a
  retained document can always be verified against its record.
- **The daemon offers no other path.** An operator with access to the disk can still remove files;
  the event chain then shows a referenced blob missing, which the read path reports rather than
  hides (ADR-115 D6's resolver states).

### B6. Existing signed originals come in with their history

A deployment that already keeps signed originals elsewhere must not start with an empty record.
An import creates past revisions in the `superseded` (or `derogated`) state, each with its frozen
source, its dates, its `signed_pdf` and, where one exists, its `rendered_pdf`, plus an `import`
event naming who imported it and from where. It extends A4, which seeds only the in-force revision.
It is an owner act, and it is refused for a node whose history already holds revisions past the
imported dates, so an import can fill the past but never rewrite it. *(Amendment 4, E4: it is an
operator act through `mae-daemon kb import`, under a required manifest.)*

### B7. The approval is the signature

*(Amendment 4, E3 keeps this paragraph as the default and adds a per-KB policy,
`approval_record: signed_pdf`, under which the signed PDF is the interim record of approval. The two
switches below stay; E8 pins the second-factor check and drops the `acr` alternative.)*

For a controlled document, the evidence that it was approved is the approval record itself, not an
image on the PDF (decided 2026-11-15). The record holds who approved, when, and the exact bytes they
approved, and the approver signed in with a second factor. Two per-KB switches, owner-set, off by
default (a personal KB wants neither):

- **`approval_requires_rendered_pdf`.** `approve` carries `rendered_pdf_sha256`, which must equal the
  revision's current `rendered_pdf` attachment (B1). The act records it, so the approval binds to
  bytes, not only to a source revision. With no rendered PDF attached, or a different hash, the act
  is refused (`rendered_pdf_required`, `rendered_pdf_mismatch`). Annulling that `rendered_pdf` after
  approval is refused: an approval's bytes stay what was approved.
- **`approval_requires_mfa`.** The approver's request must come from an IdP session whose sign-in
  used a second factor, as ADR-098 reports it (the token's `amr`, or an `acr` level). The accepted
  values are the operator's configuration, with no built-in default, because they differ by IdP and
  are measured, not assumed; with the switch on and nothing configured, every approval is refused
  (fail closed). The act records which claim and value satisfied it. Otherwise it is refused
  (`mfa_required`). A self-issued token or an editor session never
  approves anyway: it is not a person (B3).

`signed_pdf` stays as designed (B1–B6): the record of a signature collected by other means, and the
form imported history takes. The approval record is what proves approval.

ADR-098 owns reading the claims: the validator exposes how the person signed in (`amr`, `acr`, and
whether that meets the configured second-factor rule), and this ADR owns requiring it for `approve`.

### B8. Reading

An attachment is read under the KB's own access (`kb_access` Read, ADR-115 D2), as D6.

### B9. Tests this amendment adds

- A second `PUT` of different bytes for a kind the revision holds is refused and the stored
  attachment is unchanged; the same bytes again succeed.
- A `PUT` whose bytes do not match `expected_sha256` is refused and stores nothing.
- A non-PDF (wrong content type, or bytes not starting `%PDF-`) is refused for both kinds.
- `signed_pdf` on a pending revision is refused; on approved, in force, superseded and derogated
  (imported or not) it is accepted.
- An import creates superseded revisions with their signed originals and an `import` event, and
  is refused when it would land before revisions the node already has.
- With `approval_requires_rendered_pdf`: approve without a rendered PDF, or with another hash, is
  refused; with the matching hash it records it; annulling that rendered PDF afterwards is refused.
- With `approval_requires_mfa` and no accepted values configured, every approval is refused.
- With `approval_requires_mfa`: an IdP token without a qualifying `amr`/`acr` is refused; one with
  it is accepted and the act records the claim and value; switching the requirement off restores
  the plain approval.
- `signed_pdf` from: an approver who is a person (accepted); an approver whose binding is
  unflagged, or a self-issued or editor session (agent, refused); a non-approver (refused);
  a rejected or withdrawn revision (refused).
- A sweep and a node purge leave every revision's attachments readable.
- Annulling needs a reason and the owner or the uploader; it leaves the annulled bytes readable and
  marked, takes exactly one new upload, and appends an `annul_attachment` event.
- A KB period below the operator's floor is refused; with no policy, no deletion succeeds; a
  shortened period does not apply to a revision superseded before the change.
- Deletion before the retention period, by a non-owner, or of an in-force revision's attachment
  is refused; an owner's deletion after it leaves the revision record, marks the attachment deleted
  and appends a verifiable `delete_attachment` event.

## Amendment 3 (2026-11-15): approval policy per document type, and what the record shows

Amendment 2 settled a revision's attachments. This one settles who must act on a controlled document
before it is approved and in force, and what its record shows afterwards. The owner decided each
point on 2026-11-15 with the deployment's document-control review; this amendment records them as
design. It needs ADR-098's follow-up that exposes how a person signed in (`amr`, `acr`,
`auth_time`) and which IdP groups their token carried.

### C1. The policy is per document type

A KB's review policy maps each **document type** to the acts a revision of that type needs. Each
KB picks **one** source for its types, named in its settings, never both: the node's kind
(ADR-114), matched by its match key, or a node property whose allowed values the KB declares
(`<KEY>_ALL`, C11), for KBs that already classify documents that way. A
type with no entry uses the KB-wide policy D3 already defines (`required_acts`, reviewer and
approver lists).

**The type cannot be a way around the policy.** The type is frozen into the revision when review
is requested, as the template is (C7). If a node's type changed since its last approved revision,
the revision is judged against the **stricter** of the old and the new type's policies: every act
either requires.

Each act names:
- its **capacity**: `review`, `approve`, `publish` (entry into force) or `accept` (C5);
- its **performer**: an IdP group, satisfied by a person whose token carries it, or a named member;
- optionally, its **order** relative to the others. With none given, every `review` precedes every
  `approve`, which precedes `publish`.

A type also sets `in_force_on_approval` (C2) and whether one person may perform two of a
revision's acts (C3). A single document may **add** acts to its type's policy, never remove one, and
a requester can only make the policy stricter (D3's rule, extended to types).

### C2. Approving and putting into force are separate acts

`approve` and `enter_into_force` stay two acts, each recorded as its own event. By default the
principal who approved may also perform `enter_into_force`: it is still a second, recorded act. A
type, or the KB, may instead require a distinct publisher (an IdP group or a named member); that is
the practical need where approval itself happens outside MAE, for instance on paper.

`in_force_on_approval` can be set per type as well as per KB. For a type that has it, the approval
is the entry into force: the daemon records both events at the same moment, the second naming the
first.

### C3. Distinct people

By default no principal performs two acts on the same revision, so a reviewer does not also
approve. A type may allow it (C1), and C2's default lets the approver also publish. D3's rules hold
whatever the type says: no author acts on their own revision, and an agent never acts.

**An agent's edit is its person's authorship.** An edit made by an agent session on a person's key
puts that person in the revision's author set (D3), so they cannot approve, accept or put into force
what their own agent wrote, even when they are on the approver list.

### C4. A fresh second factor at the moment of acting

*(Amendment 4, E8: the window is the per-KB `reauth_max_age_secs` under an operator ceiling, and
the exact check is pinned there.)* B7's `approval_requires_mfa` gains a freshness window, and it covers every controlled act, not only
`approve`: `enter_into_force`, `accept`, attaching `signed_pdf` or `controlled_copy`, and the
owner's administrative acts on a review-enabled KB (membership, reviewer and approver lists, the
review policy). Each requires the actor's sign-in time (the token's `auth_time`) to fall within an
operator-set number of seconds before the act, so the client re-authenticates at the moment of approving rather than relying on a session
signed in hours earlier. The act records `auth_time` beside the `amr`/`acr` that satisfied B7. An
old sign-in is refused `reauthentication_required`, and its message tells the person to sign in
again.

### C5. Accepting an uploaded external document

A revision whose content is an uploaded PDF rather than a frozen source (an external document) has
no source for D6's check to compare. Its type requires one or more `accept` acts instead. The
principal who uploaded the PDF never counts towards them, whatever the type allows: an author may
upload, and the acceptance acts are the control.

### C6. The controlled copy

A third attachment kind, `controlled_copy`: the approved `rendered_pdf` with an approval sheet
appended as an incremental PDF update. At upload the daemon verifies that the revision's
`rendered_pdf` is, byte for byte, the beginning of the controlled copy, and refuses it otherwise
(`controlled_copy_mismatch`). It records both hashes. The copy follows Amendment 2's rules (B1 write
once, B2 a PDF, B5 retention). It can be attached only once the revision is **in force**, so the
approval sheet can show who put it into force and the effective date; for a type with
`in_force_on_approval` that is the moment of approval.

### C7. The template is part of the frozen source

A revision records the template its rendering was composed with (an identifier and its sha256),
frozen beside its source (D2). Two revisions with the same text but different templates are
different revisions.

### C8. What the record shows

For each revision, the record, built from its events (D7), shows:
- **authored by**: every editor (D3), each with their kind; an edit made by an agent session using
  a person's key shows as an agent edit on that person's behalf;
- **reviewed by**: each reviewer, when, and the role or group that satisfied the act;
- **approved by**: who, when, the role or group, and the sign-in details (C4). With several
  approvals, which act is the one the type's `approve` requires;
- **put into force by**: who and when, and the effective date;
- **what was approved**: the frozen source's hash, the template's (C7) and the rendered PDF's (B7);
- **what it replaced**: the revision it supersedes (`replaces`), and on that revision `superseded_by`;
- **why**: the reason given with the request.

Each act is an event in the chain, with its performer, time, capacity and the group that satisfied
it.

### C9. Agents are enabled once, after a recorded assessment

Before any review-enabled KB on a deployment accepts an agent's edits at all, the deployment
records a one-time act: a person the operator designates in local configuration records that the
agent feature was assessed, with a reference to the assessment. The act is chained like every
other (D7). Until it exists, agent sessions are refused writes to review-enabled KBs
(`agents_not_assessed`). It is recorded through the local operator CLI, never over the network,
because it governs what the agent may do (principle #16).

**Per KB, agents act within two owners' limits** (decided 2026-11-15). Under the deployment gate
above, two different people decide, and the text names them so they are not confused:

- **The KB owner** sets the KB's agent ceiling: `none`, `read_only` or `read_write`. A
  review-enabled KB starts at `none` until its owner raises it. Anything beyond read-only for an
  agent needs the KB owner's authorisation.
- **P, the person an agent acts for**, creates and renews their own agent's grant on a KB, up to
  read-only on their own authority, each time with a fresh second factor (C4). A grant lasts 7 days
  by default; the operator caps it, at most 30.
- **An agent never exceeds P.** Its rights are checked against P's current rights on that KB on
  every request, and all of P's agents lose access when P does.

Each ceiling change and each grant is an event in the chain (D7).

### C10. The list of documents in force

`kb/review.in_force {kb_id}` answers, under the KB's own read access (`kb_access` Read), one entry
per document with a revision in force: its code, title, revision number, state, in force since,
approved by and put into force by, its document type, and its classification marking (a property
the KB names; Amendment 7 pins it). A deployment builds its master list of controlled documents from it. It is paged with
`kb/query.list`'s limits but an opaque `cursor` *(Amendment 4, E9)*.

### C11. Values come from the KB's vocabularies

Field values on a controlled document are chosen from the KB's vocabularies, never invented
(decided 2026-11-15).

- **Where the vocabularies live.** A **vocabulary node**, named by id in the KB's settings, declares
  them with Org's own mechanisms: `#+TAGS:`, `#+TODO:`, `#+PRIORITIES:`, and the `<KEY>_ALL`
  property convention for a property's allowed values (document type when C1's source is a
  property, classification, and the like). mae-org already reads all of these.
- **The vocabulary node is itself reviewed.** It is a document type whose policy (C1) makes the KB
  owner its approver. Anyone, an agent included, may draft a change to it in the working copy; the
  change takes effect only when the owner approves that revision, with C4's fresh second factor.
  There is no separate per-node write gate, and an agent's proposal is simply its draft awaiting the
  owner's approval.
- **The gate is review.** Org text and MCP can write any value, so the working copy may hold an
  undeclared one meanwhile. `kb/review.request`, and again `approve`, check every tag, TODO
  keyword, priority and declared property of the revision against the vocabularies of the KB's
  **approved** vocabulary revision. An undeclared value is refused `vocabulary_violation`, with the
  node, the field and the value.
- When C1's type source is ADR-114 kinds, the KB's declared kinds are that vocabulary, and no
  `<KEY>_ALL` declares types.

### C12. Tests this amendment adds

- A type requiring review then approve refuses an approve before the review; a document adds an act
  and cannot remove one; a requester cannot loosen the type.
- Changing a node's type to a lighter one does not drop an act: the revision is judged against the
  stricter policy, and the type it was judged against is frozen in it.
- An edit by an agent session on P's key, then P's approve → `author_cannot_approve`, also when P
  is on the approver list.
- A performer named by group is satisfied only by a token carrying that group, and the act records
  it; a named member by that principal only.
- Distinct people: the reviewer's approve is refused by default and accepted where the type allows;
  the approver may publish by default and is refused where the type requires a distinct publisher.
- `in_force_on_approval` per type records both events at once; per KB still works.
- A stale `auth_time` is refused `reauthentication_required` for approve, enter into force, accept,
  attaching a signed original or controlled copy, and an owner's administrative act; a fresh one is
  accepted and recorded.
- An external PDF's uploader never counts as an accept act.
- A controlled copy whose prefix is not the rendered PDF is refused; one attached before the
  revision is in force is refused; a matching one records both hashes and cannot be replaced.
- The record of a superseded revision names its successor, and the successor names it.
- Agent writes to a review-enabled KB are refused until the assessment act exists; that act is
  unreachable from the network.
- On a review-enabled KB with policy `none`, an agent's read and write are refused; with
  `read_only`, a write is refused; an expired grant is refused; renewing without a fresh second
  factor is refused; a grant longer than the operator cap is refused; P granting beyond read-only
  without the KB owner is refused; an agent of P is refused once P loses access to the KB.
- `kb/review.in_force` lists only documents in force, only to readers of the KB.
- A revision with an undeclared tag, TODO keyword, priority or property value is refused
  `vocabulary_violation` at request and at approve, naming node, field and value; declaring it in
  a vocabulary revision the owner approves lets the same revision through; a declared but
  unapproved vocabulary change does not.
- A KB's settings accept one type source; naming both is refused.

## Amendment 4 (2026-11-25): the open decisions settled, and the review API pinned

The owner settled seven open points on 2026-11-25 (E1 to E7), and they are recorded here as decided.
This amendment also pins the second-factor check (E8), the method shapes D8 left without results
(E9), the event-log export (E10) and every refusal kind (E11), and commits fixtures a client can build
against (E12). Its sections are lettered E, because D already numbers the Decision. Where it changes
earlier text, the earlier words are edited in place and marked *(Amendment 4)*, and E14 lists every
place.

### E1. The state vocabulary

A revision is in exactly one of seven states: `in_review`, `approved`, `in_force`, `superseded`,
`derogated`, `rejected`, `withdrawn`.

- `superseded`: a later revision of the same node entered into force.
- `derogated`: its force ended with no successor (D4's derogation).

These are two distinct states, and together they replace `historical` everywhere (D2, D4, D5, the
tests). V1 and V2 quote the browser client's requirements as stated, so they keep the word; in this
ADR it means `superseded` or `derogated`.

**`imported` is a property, not a state.** A revision entered by the operator's import (E4) carries
`imported: {import_event_id, approved_by_name}` and is in one of `in_force`, `superseded` or
`derogated` like any other. B3's and B9's lists that named `imported` beside the states are corrected.

The transitions are these, and no others (`invalid_transition`, with `from` and `act`, otherwise):

| From | Act | To | Performed by |
|---|---|---|---|
| (none) | `request` | `in_review`, every member | a member with Edit |
| `in_review` | `act` (`reviewed`) | unchanged | a listed reviewer, not an author |
| `in_review` | `approve` | `approved`; `in_force` for every member when it completes a set that goes into force on approval | a listed approver, not an author |
| `in_review` | `reject` (one member) | `rejected`, **every** member of the request, approved ones included | a listed reviewer or approver of that member, not an author |
| `in_review`, `approved` | `withdraw` | `withdrawn`, every member | the requester, or a listed approver who is not an author |
| `approved` (all members) | `enter_into_force` | `in_force`, every member | as C2 |
| `in_force` | a later revision of the node enters into force | `superseded` | (follows from that act) |
| `in_force` | `derogate` | `derogated` | a listed approver, not an author |
| (none) | the operator's import (E4) | `in_force`, `superseded` or `derogated`, with `imported` set | the operator, through the CLI |

`rejected`, `withdrawn`, `superseded` and `derogated` are final. A revision never returns to an
earlier state. That removes D4's "the revision returns to `in_review`" on withdrawing an approval:
under E2 a withdrawal ends the request.

### E2. Rejected and withdrawn are outcomes of the request

A request is the approval unit (D4), so its ending is recorded on each member revision, as its state.

- **Reject.** Rejecting any member of a request ends the whole request. Every member becomes
  `rejected`. The member named in `kb/review.reject` carries the reason; each other member records
  `rejected_with`, the revision whose rejection ended it. A set can only publish whole (D4), so a set
  with one rejected member has nothing left to wait for.
- **Withdraw.** `kb/review.withdraw` ends the whole request, and every member becomes `withdrawn`,
  approved members included. It is allowed until the request's entry into force, and refused after it
  (only a successor or a derogation ends a revision in force, V6).
- A new attempt is a new request, which freezes the working copy again (D2). Nothing is reopened.

This point was proposed by the build lead and confirmed by the owner on 2026-11-25.

### E3. The signed PDF as the interim record of approval

B7 stands: the evidence that a revision was approved is the approval record itself. This amendment
adds a per-KB policy that, until an in-system approval is accepted as equivalent to a signature,
makes the signed PDF the record of approval instead.

- **The policy.** `approval_record`, set through `kb/review.set_policy`, is `act` (B7; the default)
  or `signed_pdf`.
  - Under `act`, the in-system approve act is the record, and a signed PDF, when attached, is
    supporting evidence (B3).
  - Under `signed_pdf`, the record of approval is the revision's `signed_pdf` attachment, stored byte
    for byte, and the in-system act is the gated step that leads to it.
- **Why the interim policy exists.** A deployment may answer to an assessor who has not yet accepted
  an in-system approval as equivalent to a signature. The owner has asked for a written criterion.
  Until it exists, the signed PDF is the approval of record, held with its revision. If the criterion
  accepts in-system approval, the KB switches to `act`.
- **A switch is an owner act.** It is recorded as an event (D7) with its reason. It never rewrites a
  revision approved before it: each revision's record states the policy in force when it was
  approved.
- **The bytes.** ADR-115 stores a PDF exactly as it arrives: the image processing of its D3a does not
  apply to it, as built on the ADR-115 P1 branch (`daemon/src/blob_store/process.rs`, "a PDF
  (`%PDF-` at offset 0) is stored exactly as it arrived"). So the blob's address is the sha256 of the
  signed file itself, and the `attach` event (B4) puts that sha256 into the signed, hash-chained log
  (D7).
- **The in-system approve act stays, and stays gated, under either policy.** It is still recorded
  (who, when, which revision, the sign-in details of E8) and still refused to an author (D3, A3) and
  to anyone who is not a person (B3). B7's two switches stay as they are.
  `approval_requires_rendered_pdf` binds the act to the bytes that were rendered.
  `approval_requires_mfa` is pinned by E8.
- **What the daemon does not verify, and why that is acceptable.** The daemon does not validate the
  PDF's signatures: not their cryptography, certificate chains, revocation or timestamps, not who
  signed, and not whether the signed content matches the revision's source. A scanned handwritten
  signature cannot be verified by software at all. What the daemon guarantees is narrower, and it is
  what it can prove: these exact bytes were attached to this revision, by this person, at this time,
  and the log that says so is chained and signed. That is the signature-to-record linking 21 CFR
  11.70 requires: electronic and handwritten signatures executed to electronic records "shall be
  linked to their respective electronic records to ensure that the signatures cannot be excised,
  copied, or otherwise transferred to falsify an electronic record by ordinary means". The legal
  effect lies in the signature, not in the store: under the EU's eIDAS Regulation (No 910/2014),
  Art. 25(1) an electronic signature is not denied legal effect solely for being electronic, and
  Art. 25(2) gives a qualified electronic signature the effect of a handwritten one. Whether a given
  signature is valid is a question for a validator built for it. Such a validator can answer it at
  any later time, against the same bytes, because the daemon kept them unchanged. A daemon that
  half-validated would only give false assurance.
- **Until a signed PDF is attached** under `signed_pdf`, the revision has no record of approval yet.
  `kb/review.status` and `kb/review.in_force` return `approval_record: "signed_pdf"` and
  `signed_pdf_sha256: null`, so the gap is visible. Whether entry into force must wait for the signed
  PDF was O19, decided by the owner on 2026-11-25: **under `signed_pdf`, no revision is in force
  without its record of approval.**
  - `kb/review.enter_into_force` is refused `signed_pdf_required` (+`missing`: the members with no
    `signed_pdf`) unless every member of the request holds one.
  - Under `in_force_on_approval`, the approval that completes a set is recorded, and its answer's
    `in_force_since` is null. The set enters into force in the transaction of the
    `kb/review.attach_signed_pdf` that gives its last member a signed PDF, with that attach's time
    as `in_force_since`, and that answer carries it. Every member moves at once, as D4 requires.
  - B3's "the signature may come after entry into force" does not apply under `signed_pdf`; it still
    applies under `act`.
  - An import (E4) always carries the signed PDF, so imported revisions are unaffected.
  - Switching a KB from `act` to `signed_pdf` leaves revisions already in force as they are (each
    records the policy it was approved under); approved revisions not yet in force then wait for
    their PDFs.

### E4. Importing documents already approved and signed

This rewrites A4 and B6 for documents that already have an approved, signed original, and it answers
O10 for import.

**The command is `mae-daemon kb import`**, a new sub-command beside `kb seed`, not a flag of it. The
reasons:

- `kb seed`'s input is one commit of an org repository. Its `plan_hash` covers org text, and its
  contract (`org-literal-v1`) is about working copies.
- An import's input is revisions: signed PDFs that do not live in the org repository, attested
  facts, and dates.
- An import must also add past revisions to a KB that already exists (B6), which seeding does not
  do.
- A separate command leaves the meaning of seed's `plan_hash` unchanged, and gives the import its
  own all-or-nothing gate.

It keeps seed's discipline:
- `--dry-run` verifies everything and prints an `import_hash`;
- the apply requires `--import-hash`, and recomputes it before writing;
- it runs under the same store lock as the other `kb` operator commands.

**Its input** is a directory holding:
- `import.json` (`format: "mae-import/1"`): per page, the `node_id`, the `doc_code`, and the page's
  revisions in order. Each revision has:
  - `rev` and `state` (`in_force`, `superseded` or `derogated`);
  - the org `source` file;
  - the `signed_pdf` file, required;
  - an optional `rendered_pdf`;
  - `effective_at`, and `ended_at` for an ended revision;
  - `approved_by_name`, required and non-empty;
  - optionally the attested `approved_on` date.

  At most one revision per page is `in_force`, and it is the last.
- a manifest, `SHA256SUMS`, in the format `sha256sum` writes: one `<64 lowercase hex>  <path>` per
  line (two spaces, or space and `*`), LF line endings, paths relative to the directory, with no
  `..`, no absolute path and no duplicate.
- the files themselves.

**The manifest is required and exact.** The import refuses the whole import, `manifest_mismatch`
(with `path` and a `reason`), unless every one of these holds:
- every file `import.json` names, org source and PDF alike, has a line;
- the sha256 of its bytes equals that line;
- every line is used;
- every line is well formed.

Nothing is written on a refusal. The brief's minimum was the PDFs; the org sources are covered too,
because the attested approval is of that text as much as of the PDF. Every PDF must also be a PDF
(B2, `attachment_type`).

**The record.** The approver is recorded **by name**, as an attested fact in the import record. It is
not an act by that person: no principal approved anything in MAE, and the revision's record says
"approved by (attested at import)". The source is split by seed's own `split()`, so the frozen
source is what seeding that file would produce, and `source_sha256` is computed as D2 computes it.
One `import` event (D7) records:
- the operator (OS user, as ADR-117 D7's operator log does);
- the `import_hash` and the manifest's sha256;
- per revision, its id, node, `rev`, state, `source_sha256`, the signed PDF's sha256 (and the
  rendered PDF's, if any), `effective_at`, `ended_at`, and the attested name and date.

**All or nothing.** Every file is verified before anything is written. The PDFs go to ADR-115's store,
then the revision rows and the event are written in one SQLite transaction. A failure between the two
leaves only unreferenced blobs, which the sweep collects after its grace period (ADR-115 D5). It
never leaves part of a record.

**Past revisions (B6) use the same path**: `superseded` and `derogated` entries in the same file. B6's
"owner act" becomes an operator act. The overlap rule stands: an import that would place a revision
at or before one the node already holds is refused, `import_overlap`.

**Relation to A4.** A4's imported revision is the same mechanism, with a different kind of evidence:
for a page with no signed original, it rests on the source repository's history. For a page whose
approved, signed original exists, `kb import` is the only path. A page gets its first revision from
exactly one of the two, which the overlap rule enforces.

*(As built: the import needs each page's node to exist in the KB already (`node_not_in_kb` otherwise);
A4 is not built, so `kb import` is the only way a revision enters other than a review. `import_hash` is
the sha256 of `mae-import-hash/1`, the KB id, the sha256 of `import.json`'s bytes and the manifest's
sha256, each on its own line; the apply refuses `import_hash_mismatch` when it differs. A file named but
absent is `manifest_mismatch` with `reason: "missing_file"`. One request record per import
(`set_name: "import"`, ended) carries its revisions, chained by `replaces`; each is `approval_record:
"signed_pdf"`, `approved_at` the attested date (else `effective_at`), `in_force_since` its
`effective_at`, `history_seq` 0 (no working-copy version is cut: the source is the file's, not the live
node's), and `cutoff_wal` 0: nothing of the live node was approved in MAE, so the next review's author
window covers the node's whole record, and unattributed content in it reads as unknown authors (A3). The
live node is not changed. An import lands after every revision the node holds, ended windows included,
with revision numbers above the node's highest, and no two of its pages name one code. An imported source carries no attachments map; its images
resolve only through the working copy. The read path's `imported` is `{approved_by_name, approved_on,
event_id}`.)*

**Agents can never reach it** (principle #16). It is a local CLI only: no network method, MCP tool or
Scheme call reaches it, and a test scans for one.

### E5. Browser and native sign-in are both in from the start

This re-decides O9. A person may perform review acts from the browser client or from native MAE. The
native editor obtains a person token by signing in through the IdP (ADR-111 P4). `kb/review.*` is
served on the OAuth listener to any bound, person-flagged IdP token, whichever client obtained it.

- PR-4 no longer waits on a decision about one surface. Both are supported by design. The owner
  has scheduled the browser first (2026-11-25): native sign-in is built after the first production
  signing, and nothing in PR-4 may assume a browser-only session.
- B3's "until native clients sign in through the IdP, this means a browser session" no longer
  applies.
- A native session over mutual TLS, or with a self-issued token, is still an agent (C3).
- Owner administration of a review-enabled KB goes over HTTPS with a fresh second factor (ADR-117
  D6, E8). C4 refuses the mutual-TLS path for it, because that path carries no `auth_time`. This
  answers O9's last question.

### E6. Review acts and uploads go ahead before #727

This decides O11.
- Review acts, and blob uploads (ADR-115), are accepted over IdP sessions before the hub verifies
  member signatures on content ops (#727). Neither is a CRDT content write.
- CRDT content writes over HTTPS keep ADR-098 C0's rule.
- During the pilot, the hub keeps accepting unsigned content ops and counting them: the existing
  `auth.require_signed_content_ops = false` and its accepted-unsigned counter, which the running
  daemon reports at shutdown.
- Enforcement (`require_signed_content_ops = true`) is switched on after the first production
  signing. That counter is the evidence for the switch.
- A3 already refuses approval when an unsigned relay wrote in the window, so an unsigned op can block
  an approval but never permit one.

### E7. Controlled revisions are never deleted, only derogated

A revision is never deleted, in any state. A document leaves force only by derogation (D4) or by a
successor.

- **The guard.** Every delete path refuses a node that holds **any** revision, whatever its state:
  - `kb/collection_node_remove` on the collab handler;
  - the editor's delete command;
  - seed removal (`kb seed --update` dropping a page whose file left the source refuses the update,
    naming the node).

  The refusal is `invalid_transition` with `act: "delete"` and `reason: "has_revisions"`.

  *(As built, PR-5: deleting a node is removing it from the KB's collection, and every write to a
  collection passes the document store, so the guard sits there, on the state a write would
  leave, beside the E2E-switch guard and under the same gate as a review request. It therefore
  also covers a client's raw collection update, `sync/update` and `sync/share`, a mesh peer's
  update (whose session then ends, as at a refused switch) and a replace. A write that removes a
  guarded node is refused whole. Seed removal is checked again before the update records its
  intent, so it writes nothing. There is no node purge to guard: the one purge, an E2E reseal's
  replace, needs a switch to E2E, which O17 refuses while any revision is held.)*
- **What it supersedes.** D5's rule allowed deleting a node with only ended revisions, and purging a
  node while keeping its revisions. Both are superseded: such a node is neither deleted nor purged.
- **Out of scope.** Deleting drafts and mistakes (a node with no revision, or a revision made in
  error) gets its own ADR, not this one.
- **Attachments.** B5's retention deletion removes an attachment's bytes, never the revision, and
  stays as designed.

### E8. A recent second factor, pinned

The browser client's server performs a step-up and then relays the act. The daemon and the client
must check the same thing, so this section fixes exactly what the daemon checks. It applies to every
controlled act: approve, enter into force, accept, and attaching `signed_pdf` or `controlled_copy`.
It applies on a KB with `approval_requires_mfa` (B7, C4), and always to the administrative acts of
ADR-117 D6.

**The token it reads.** The daemon decides from claims in a token it verified itself, and from
nothing else.
- **The token.** It is the person's IdP access token, presented as the bearer of the request that
  carries the act, and bound to a member flagged `person` (ADR-098 Amendment 1, C3).
- **How it is verified.** `validate_bearer_token` checks the RS256 signature against the IdP's JWKS,
  that `aud` is the daemon's resource URI, `exp`, and `iss`. `amr`, `acr` and `auth_time` are read
  from that token's verified claims (`daemon/src/sign_in.rs`, `SignIn::from_claims`).
- **What is ignored.** No header, assertion or parameter that a relaying server adds is ever read.
- **Self-issued tokens.** A self-issued token (`kid: "self"`) has no sign-in
  (`ValidatedPrincipal.sign_in` is `None`) and is never a person. It is refused `agent_forbidden`
  before any second-factor question, and so is an ADR-118 agent token.
- **No exchange is added.** No exchange turns an IdP sign-in into a self-issued token. One that
  copied `auth_time` and `amr` would be the daemon signing a sign-in it never saw, and would make a
  self-issued token a person, which C3 forbids.
- **ID tokens are not accepted.** Their audience is the client, not the daemon.

**What has to change, and where.** The daemon already reads the claims. What may be missing is on
the IdP side.
- OIDC Core §2 defines `auth_time` and `amr` for the ID token. An access token carries them only if
  the IdP puts them there. RFC 9068 §2.2.1 lists both as optional access-token claims, with OIDC
  Core's meanings.
- The deployment configures its IdP to put `auth_time` and `amr` into the access tokens it issues
  for the daemon's audience.
- Where it does not, every controlled act fails closed, as below. The listener's bare probe
  (`sign_in` in its answer) shows exactly the claims the daemon read.
- Checking the IdP's real output against a staging instance is open (O21). Nothing should rely on
  this rule before that check.

**The step-up.** The relaying client asks for a new authorization with `max_age` (OIDC Core
§3.1.2.1, where `max_age=0` forces re-authentication) or `prompt=login`, with whatever its IdP needs
to demand a second factor. It then sends the act with the access token that authorization returned.
- A refreshed token will not do. OIDC Core §12.2 keeps a refreshed ID token's `auth_time` at the
  original authentication, and nothing obliges an IdP to give a refreshed access token a newer one.
- The shape is RFC 9470's step-up: the resource server refuses with the age it requires, and the
  client re-authenticates. MAE states it as `error.data` on a JSON-RPC answer, not as an HTTP
  challenge.

**The rule.** These checks are evaluated in this order, so a client sees the missing factor before
the stale time:

| # | Check | Refusal |
|---|---|---|
| 1 | The caller is a bound IdP token flagged `person`. | `agent_forbidden` |
| 2 | The operator has configured at least one `oauth.second_factor_amr` value. | `second_factor_unconfigured` |
| 3 | `amr` is a JSON array of strings (RFC 8176) holding at least one configured value. Absent, malformed (a string, mixed types) or no match fails. | `mfa_required` (+`accepted_amr`) |
| 4 | `auth_time` is present and an integer, `auth_time ≤ now + 60`, and `now − auth_time ≤ W`. | `reauthentication_required` (+`max_age`: W, and `auth_time` when present) |

- **Which `amr` values count.** The operator's list counts. The recommended starting value is
  `["mfa"]` (RFC 8176 §2: multiple-factor authentication). A value naming a single method (`otp`,
  `hwk`, `swk`, `sms`, `fpt`, …) proves a second factor only if the IdP never accepts that method on
  its own. It is listed only after the staging check (O21). `pwd` never counts, and configuration
  refuses it.
- **`acr` is not consulted** for these acts. That supersedes B7's "or an `acr` level". Its values are
  IdP-defined, and some IdPs emit a constant `acr` that says nothing about the factors used (as
  `oauth_config.rs` notes). `acr` stays in the probe's report.
- **The window, `W`.** The per-KB policy key is `reauth_max_age_secs`, set through
  `kb/review.set_policy`.
  - It defaults to the operator's `oauth.second_factor_max_age_secs`, which defaults to 300.
  - An owner may only shorten it, never below 60. Below 60 the window would be shorter than the
    clock leeway, and the two hosts' clocks would decide the outcome.
  - Five minutes is the default because the window only has to cover the time between the person's
    step-up and the act arriving. A client controls that time by stepping up immediately before the
    act, and five minutes allows for a slow second-factor push and one retry.
  - A longer window would let a sign-in made earlier act without the person being present at the
    moment of acting, which is what C4 exists to rule out.
  - A test pins the boundary (`now − W` accepted, `now − W − 1` refused) and this reasoning.
  - Administrative acts that belong to no review-enabled KB use the operator's value.
  - This replaces C4's single operator-set number. ADR-117 D6's and ADR-118's
    `oauth.second_factor.{accepted_amr, accepted_acr, max_age_secs}` name these same settings: the
    built `oauth.second_factor_amr` and `oauth.second_factor_acr`, and the new
    `oauth.second_factor_max_age_secs`.
- **Clock skew is 60 seconds**: `JWT_CLOCK_LEEWAY_SECS`, the leeway the validator gives `exp` and
  `nbf`.
  - It applies only to an `auth_time` in the future (`SignIn::fresh_within`, as built).
  - It is not added to the old end of the window, so the pinned boundary is exact whatever the
    clocks.
- **What the act records**: `sign_in: {amr, auth_time, second_factor}` with the token's `iss` and
  `sub` (B4, C4), in its event.

### E9. The API

**Transport and conventions.**
- **Transport.** JSON-RPC 2.0, POSTed to the OAuth listener with a bearer token, as `kb/query.*` is
  (`route_authenticated_request`).
- **Errors.** Refusals are JSON-RPC errors carrying `error.data.kind`, and clients branch on the kind
  only. `error.code` is `-32602` for `invalid_params` and otherwise informative.
- **Gate order.** Every method takes `kb_id` and passes the KB's gate first:
  - a caller the KB does not admit gets one `not_member`, also for a KB that does not exist;
  - then an E2E KB gets `e2e_unsupported`;
  - then, with review off, every method except `set_policy` gets `review_not_enabled`.
- **Identifiers.** `revision_id`, `request_id` and `event_id` are opaque strings.
- **Times.** RFC 3339 UTC with milliseconds and `Z`.
- **Hashes.** Lowercase hex.
- **Paging.** Paged methods take `cursor?` and `limit?`, with `limit` clamped as `kb/query.list`
  clamps it. They return `next_cursor`, which is `null` on the last page. An unknown cursor is
  `invalid_params` (`param: "cursor"`). This supersedes C10's "paged like `kb/query.list`" on the
  parameter's name: a cursor is used, not an `after` node id, because these lists are not in node-id
  order.

**Naming.** This amendment adopts the field names already proposed to the browser client. On the
wire (storage column names are the build's to choose):
- `revision_id` replaces D5's `rev_id`, also in `kb/query.get`'s `revision` parameter and answer.
- `rev` replaces `rev_no`.
- `rev` is `null` until the revision is approved (D2 counts approved revisions only), so the
  `request` answer carries `rev: null`.

**Methods.** Every method listed below is a writer method unless it is marked as a read:

| Method | Params | Result | Who |
|---|---|---|---|
| `kb/review.request` | `kb_id, nodes:[{node_id, version}], set_name?, in_force_on_approval?, reason` | `{request_id, event_id, state:"in_review", revisions:[{revision_id, node_id, rev, source_sha256}]}` (`event_id`: the `request` event, D7) | a member with Edit |
| `kb/review.act` | `kb_id, revision_id, act:"reviewed", comment?` | `{event_id, at}` | a listed reviewer |
| `kb/review.approve` | `kb_id, revision_id, rendered_pdf_sha256?`; and on every act (`act`, `approve`, `reject`, `enter_into_force`, `derogate`), the soft block's `acknowledge_self_approval?, acknowledge_unknown_authors?, override_reason?` (D3, A3) | `{event_id, revision_state, in_force_since}` (`in_force_since` set only when this approval completed an `in_force_on_approval` set) | a listed approver |
| `kb/review.reject` | `kb_id, request_id, revision_id, reason` | `{event_id}` | a listed reviewer or approver |
| `kb/review.withdraw` | `kb_id, request_id, reason` | `{event_id}` | the requester, or a listed approver |
| `kb/review.enter_into_force` | `kb_id, request_id, effective_at` | `{event_id}` | C2's publisher |
| `kb/review.derogate` | `kb_id, node_id, effective_at, reason` | `{event_id}` | a listed approver |
| `kb/review.attach_signed_pdf` | `kb_id, revision_id, blob_sha256` | `{event_id, in_force_since}` (`in_force_since` set only when, under `signed_pdf` and `in_force_on_approval`, this attach completed the set; E3) | a listed approver (B3) |
| `kb/review.attach_rendered_pdf` | `kb_id, revision_id, blob_sha256, source_sha256` | `{event_id}` | the requester (O13) |
| `kb/review.attach_controlled_copy` | `kb_id, revision_id, blob_sha256` | `{event_id}` | a listed approver (C6) |
| `kb/review.annul_attachment` | `kb_id, revision_id, kind, reason` | `{event_id}` | the owner or the uploader (B1) |
| `kb/review.delete_attachment` | `kb_id, revision_id, kind, reason` | `{event_id}` | the owner, after the period (B5) |
| `kb/review.status` (read) | `kb_id, node_id` | `{kb_id, node_id, doc_code, approval_record, draft, working_version, in_review, approved, in_force, revisions}`. `approved` is `null`, or the revision approved and not yet in force: `{request_id, revision_id, rev, approved_at, waiting_for}`, where `waiting_for` is `"set"` (other members of its request are not approved yet), `"signed_pdf"` (E3, O19) or `"enter_into_force"`. `in_force` is `null` or `{revision_id, rev, since, approval_record, signed_pdf_sha256}` | a reader of the KB |
| `kb/review.pending` (read) | `kb_id, cursor?, limit?` | `{kb_id, requests, next_cursor}` | a reader of the KB |
| `kb/review.in_force` (read) | `kb_id, cursor?, limit?` | `{kb_id, rows:[{code, title, rev, state, since, approver, publisher, type, marking, node_id, revision_id, imported}], next_cursor}` | a reader of the KB |
| `kb/review.events` (read) | `kb_id, cursor?, limit?` | `{kb_id, header, events, head, next_cursor}` (E10) | the owner and ADR-117 D9's auditor |
| `kb/review.set_policy` | `kb_id` and any of `review_enabled, in_force_on_approval, required_acts, reviewers, approvers, draft_readers` (Amendment 6), `group_labels` (a group id's display name; the whole map), `approval_requires_mfa, forbid_self_approval` (ADR-124 D5: an author, or a revision whose authors are unknown, is refused `author_cannot_approve` even with the acknowledgement; read live at the act, off by default), `approval_requires_rendered_pdf, approval_record, reauth_max_age_secs, attachment_retention_days, code_prefixes`, `classification_key, classification_required, classification_lowering_acts, vocabulary_node` (Amendment 7), and `reason`, required when `approval_record` changes (`invalid_params` without it; E3) (types: C1, PR-9) | `{event_id, policy}` (the whole policy after the change) | the owner |
| `kb/review.policy` (read) | `kb_id` | `{kb_id, owner_kind, policy, you:{owner, may_set_policy, capacities}}`: the policy as `set_policy` answers it, except that a member who is not the owner reads each entry's `label` with `group: null` / `member: null` and no `group_labels` (ADR-117 D1); an entry with no label the daemon holds has no `label`, for the client to word. `owner_kind` is `daemon` or `person`; `capacities` (`reviewer`, `approver`, `draft_reader`, `document_control`) are decided by the gates' own tests. Served with review off; records nothing. Clients ignore keys they do not know | any member |
| `kb/review.set_code` | `kb_id, node_id, doc_code` | `{event_id, doc_code}` | the owner |

Field notes:
- **Who.** In this table, "listed" means on the KB's list and not an author (D3, A3), and a person
  (B3) whose sign-in meets E8 where the act is controlled.
- **Uploading bytes.** Bytes always go first through `POST /kb/<kb_id>/blobs` with `Content-Digest`
  (ADR-115 D3, O3). The attach methods then bind the returned sha256; a hash the KB does not hold is
  refused `blob_missing`.
- **`status`.** Its `revisions` entries carry: `revision_id, rev, state, request_id, set_name,
  source_sha256, version, created_at, approved_at, in_force_since, ended_at, reason, rejected_with,
  replaces, superseded_by, imported, signed_pdf_sha256`. Its `in_review.waiting_for` names
  capacities and a group or a label, never the members of a group (ADR-117 D1). *(PR-5: each entry
  is a required act not yet performed; `performers` is the whole list that may perform it, and
  `performer` its first entry, what a one-entry list shows.)*
- **`pending`.** It is per KB. The proposal sent to the client had `kb_id` optional and "the caller's
  open requests". That is ADR-117 D1's `kb/review.my_pending`, which spans KBs; this method stays
  the KB's own list, as ADR-117 states.
- **`in_force`.** `approver` and `publisher` are labels (ADR-117 D8). For an imported revision,
  `approver` is the attested name and `imported` is true.
- **`effective_at`.** It may not be later than the act plus the clock leeway. Scheduled entry into
  force is open (O20).
- **`set_policy`.** It is an administrative act (E8). It refuses a named performer who is not a
  person (`performer_not_person`, ADR-117 D8) and a retention period below the floor
  (`retention_below_floor`).
- **Caps** *(PR-4's review)*. Every member of a request is frozen for good: a history version no
  retention prunes (ADR-116 D5), a source copy that is never deleted (O8, E7) and an entry in the
  request's event. So one call is bounded by more than the scan limit:
  - a request names at most **50** members (never more than `[kb_query] max_scan_nodes`): a
    procedure family revised together, while a larger set is several requests;
  - `reason`, on every method that takes one, is at most **2,048** bytes of UTF-8, and `set_name`
    at most **200** (a title, as long as a version name);
  - `set_policy`'s `code_prefixes` holds at most **32** prefixes.

  These are constants, not operator settings: no setting exists for a cap of this kind. Over a cap
  is `invalid_params` with the cap in `data.limit`, and nothing is written. A request/withdraw loop
  is otherwise bounded only by the per-tenant cost class (both are `Mutation`, #456): each round
  leaves its frozen sources, history versions and two events for good.

### E10. The event chain, and its export

D7's chain, made precise enough that a third party can verify it without MAE.

**The event.** Each event is the JSON object
`{v: 1, kb_id, seq, prev_hash, kind, at, actor, payload, member_sig}`, where:
- `seq` counts from 1 per KB;
- `actor` is `{principal, kind, iss?, sub?, sign_in?}`;
- `member_sig` is `null` until #727.

**Kinds.** `import`, `policy_changed`, `code_set`, `request`, `act`, `approve`, `reject`, `withdraw`,
`enter_into_force`, `derogate`, `attach`, `annul_attachment`, `delete_attachment`,
`authorship_attested` (A3). C9's agent kinds
are ADR-118's. A verifier needs no payload semantics, and carries an unknown kind through.

**Canonical bytes** are the event's RFC 8785 (JSON Canonicalization Scheme) serialization. The values
are restricted so that JCS has one obvious answer:
- object keys are ASCII;
- there are no floating-point numbers, and every integer is within ±(2^53 − 1);
- times are RFC 3339 strings as in E9, hashes lowercase hex, keys and signatures standard base64
  with padding;
- absent optional values are written `null`, never omitted.

**Hashes and signatures.**
- **Entry hash.** `entry_hash = SHA-256("maereview/v1\n" ‖ canonical)`.
- **Chain.** `prev_hash` is the previous event's `entry_hash`, and 64 zeros for `seq` 1.
- **Event signature.** `sig = Ed25519(daemon identity key, "maereview-sig/v1\n" ‖ entry_hash)`, with
  RFC 8032 pure Ed25519 over the 32 raw bytes of the hash.
- **Head.** The head is the JCS of `{format: "maereview-head/v1", kb_id, seq, entry_hash, signed_at}`,
  signed as `Ed25519(key, "maereview-head-sig/v1\n" ‖ head canonical)`.

**The export is JSON Lines**, one object per line:
- first a header `{type: "header", format: "maereview-export/v1", kb_id, daemon_key}`;
- then one `{type: "event", seq, prev_hash, canonical, entry_hash, sig}` per event, where
  `canonical` is the base64 of the canonical bytes;
- last the signed head `{type: "head", canonical, sig}`.

`kb/review.events` returns the same objects, paged, with the current head on every page.

**Verifying needs no canonicalizer**, because it hashes the bytes it is given:
1. Decode each `canonical` and parse it.
2. Check `seq` is consecutive from 1.
3. Check `prev_hash` equals both the line's value and the previous `entry_hash`.
4. Recompute `entry_hash`.
5. Verify `sig`.
6. Verify the head's signature, and that it names the last `seq` and `entry_hash`.

A producer must use JCS so that the same event always exports to the same bytes.

**The commands.** `mae-daemon kb review export --kb-id <id> [--out <file>]` writes the export, from a
running daemon through its operator socket, or from the stopped store. `mae-daemon
kb review verify --in <file> --key <base64> [--against <head-file>]` checks it offline, with no daemon
configuration or database.

**What it proves.** The `daemon_key` in the header is only a claim. As ADR-116 D4 states for history,
tamper evidence is only as strong as a key or head kept outside the daemon (`kb anchor`, a head file
kept elsewhere). `--key` and `--against` take those, never the header's.

### E11. Every refusal kind

This closes O12, except a ceiling or grant refusal, which ADR-118 names. It covers `kb/review.*`,
the blob route as the attach flow meets it, the import CLI, and the two other surfaces this ADR adds
guards to. `upload_digest_mismatch` (B1) is retired in favour of `blob_hash_mismatch` (O3). ADR-115's
other route kinds (`attachment_unsupported`, `attachment_too_many_pixels`, `attachment_undecodable`,
`upload_timeout`, `attachment_busy`) are not repeated here.

| Kind | Extra `data` | Raised by | Defined in |
|---|---|---|---|
| `invalid_params` | `param`, and `limit` when over a cap (E9) | any method | D8 |
| `not_member` | — | any method, the blob route; also for an unknown KB | D8, ADR-115 B5 |
| `role_forbidden` | — | `set_policy`/`set_code` by a non-owner, `events` by a non-auditor, loosening `in_force_on_approval` | D3 |
| `review_not_enabled` | — | every method but `set_policy`, with review off | D3 |
| `e2e_unsupported` | — | every method, the blob route | D1 |
| `node_not_in_kb` | — | `request`, `status`, `set_code`, `derogate` | D8 |
| `unknown_request` | — | `reject`, `withdraw`, `enter_into_force` | D8 |
| `unknown_revision` | — | every method naming a `revision_id` | E9 (new) |
| `stale_version` | `node_id`, `current` | `request` | D2 |
| `invalid_transition` | `from`, `act`, or `act: "delete"` with `reason` | any act against E1's table; the delete paths (E7) | D4, E1, E7 |
| `set_incomplete` | `missing` | `enter_into_force` | D4 |
| `doc_code_taken` | `holder` | `set_code` | D2 |
| `not_reviewer` | — | `act`, `reject` | D3 |
| `not_approver` | — | `approve`, `reject`, `withdraw`, `derogate`, attach methods | D3, B3 |
| `author_cannot_approve` | `acknowledgeable`, and `policy` when false | every act by an author; under `forbid_self_approval`, also unknown authors | D3, ADR-124 D5 |
| `authors_unknown` | `acknowledgeable` (always `true`) | every act, when the author record is incomplete | A3 |
| `agent_forbidden` | — | every act, by an agent | D3, C3 |
| `performer_not_person` | `member` | `set_policy` | ADR-117 D8 |
| `performer_not_satisfied` | `capacity`, `performer` | an act whose performer (C1) the caller does not satisfy | E11 (new, O12) |
| `act_out_of_order` | `capacity`, `awaiting` | an act before the acts C1 orders before it | E11 (new, O12) |
| `vocabulary_violation` | `node_id`, `field`, `value` | `request`, `approve` | C11, Amendment 7 |
| `classification_missing` | `node_id` | `request`, `approve`, with `classification_required` on | Amendment 7 (new) |
| `mfa_required` | `accepted_amr` | controlled acts | B7, E8 |
| `reauthentication_required` | `max_age`, `auth_time` | controlled acts | C4, E8 |
| `second_factor_unconfigured` | — | controlled acts | ADR-117 D6, E8 |
| `rendered_pdf_required` | — | `approve` | B7 |
| `signed_pdf_required` | `missing` | `enter_into_force`, under `approval_record: signed_pdf` | E3 (O19) |
| `rendered_pdf_mismatch` | `current` | `approve` | B7 |
| `source_mismatch` | `expected` | `attach_rendered_pdf` | D6 (unnamed until now) |
| `attachment_exists` | `current` | attach methods | B1 |
| `attachment_type` | — | attach methods, import | B2 |
| `blob_missing` | — | attach methods | ADR-115 B5 |
| `controlled_copy_mismatch` | — | `attach_controlled_copy` | C6 |
| `retention_below_floor` | `floor_days` | `set_policy` | E11 (new, O12) |
| `retention_not_elapsed` | `deletable_from` | `delete_attachment` | E11 (new, O12) |
| `agents_not_assessed` | — | agent write paths (`sync/update`, `/ws`, `kb/node_update`, the relay) | C9 |
| `quota_exceeded` | `size`, `limit` | blob upload | D6, ADR-115 D3 |
| `tenant_quota_exceeded` | — | blob upload | ADR-115 D3a |
| `blob_hash_mismatch` | — | blob upload | ADR-115 D3, O3 |
| `import_overlap` | `node_id`, `latest_existing` | `kb import` | B6, E4 (new, O12) |
| `manifest_mismatch` | `path`, `reason` (`hash`, `missing_line`, `unused_line`, `malformed_line`, `duplicate`) | `kb import` | E4 (new) |

`acknowledgeable` is `true` when the same call with the matching acknowledgement and an
`override_reason` passes that check, and `false` when the KB's policy forbids it (`policy:
"forbid_self_approval"`, ADR-124 D5). A client reads the field, never the message; a daemon that
predates it sends neither.

That is 41 kinds *(Amendment 7 added `classification_missing`)*. **Grammar:** every refusal kind, and every event kind (E10), matches
`^[a-z][a-z0-9_]{0,63}$`; a client must accept digits (`e2e_unsupported`) and must carry an unknown
kind through as a refusal it does not specialise. The import CLI prints its refusals as `{ok: false, error: {kind, …}}` with `--json`.

### E12. Fixtures

`docs/verification/fixtures/review-api/` holds one JSON file per method, so a client can build against
them before the daemon exists. Each file has a request, its success response, and at least one
refusal. Beside them are:
- `blob_upload.json`: the ADR-115 route as built, with its headers, its success body and
  `blob_hash_mismatch`;
- `cli_import.json`: the import file, the manifest and the CLI's output;
- `other_surface_refusals.json`: E7's delete guard and C9's gate.

Every kind in E11 appears in at least one file. The request fixture is a named set of three, and
`reject.json` shows its rejection ending the set. `events.json` is a real chain, signed with a fixed
**test** key, and verifies under E10's steps; a changed byte fails them. The fixtures are examples of
shape. Where they disagree with this text, the text governs.

### E13. Tests this amendment adds

- Every transition outside E1's table is refused `invalid_transition`, and no final state ever
  changes (a property test over random act sequences).
- Rejecting one member of three leaves all three `rejected`, with one reason and two `rejected_with`.
  Withdrawing a request with an approved member leaves every member `withdrawn`.
- An import with one PDF byte changed, a missing line, an unused line or a malformed line writes
  nothing: no blob row, no revision, no event. A clean import records each PDF's sha256 and the
  manifest's in its event. Imported revisions name the attested approver and no principal.
- `kb import` is unreachable from every network method, MCP tool and Scheme call (a scan).
- Each delete path (`kb/collection_node_remove`, the editor's delete, seed removal) refuses a node
  with a revision in each of the seven states.
- E8, each against a real validated token:
  - `auth_time = now − W` is accepted, and `now − W − 1` is refused;
  - `now + 60` is accepted, and `now + 61` is refused;
  - an absent `auth_time` is refused;
  - an `amr` that is absent, a string, `["pwd"]`, or `["mfa"]` with nothing configured is refused,
    each with its own kind;
  - an `acr` that alone would satisfy is refused;
  - a relayed header or parameter claiming a recent sign-in changes nothing;
  - a self-issued token is refused `agent_forbidden`;
  - an owner cannot set `reauth_max_age_secs` above the operator's value or below 60.
- The fixtures' event chain verifies under E10's steps, and fails after any byte of any line is
  changed.
- `attach_signed_pdf` stores the sha256 of the uploaded file unchanged, and the `attach` event
  carries it.

### E14. What this amendment supersedes

Edited in place and marked *(Amendment 4)*:
- D2's state list;
- D4's "becomes historical" (twice) and its withdrawal of an approval returning to `in_review`;
- D5's "historical", its delete rule and its purge rule;
- the tests that named them;
- B3's `imported` state and its browser-only note;
- B7's first paragraph and its `acr` alternative;
- B9's `imported` state;
- C4's single operator window;
- C10's paging parameter;
- A4 and B6 as E4 rewrites them;
- O9, O10, O11 and O12.

## Amendment 5 (proposed, 2026-11-28): a reader has the published view only, on every surface

**The owner's ruling (2026-11-28):** readers of a review-enabled KB see only the published view;
editors see drafts. **Enforce it properly, not as a patch.** D5 made the published view something
a client *asks for* (`view: "published"`). On every other surface a reader still gets the working
copy, drafts included:

- `/ws` and mTLS sync replicate the whole node and collection CRDTs to any member;
- `kb/node_fetch` and `kb/query.*` default to the working view;
- `kb/history.*` serves every version.

A client that routes readers away from drafts controls nothing: any other client reads them.
There is one enforcement point, the daemon. The browser client keeps no guard of its own.

### P1. Who is a reader

**The rule.** A *reader* is a principal whose role on a KB with `review_enabled` is below
`editor`: a viewer, or an agent acting for one (ADR-118). It is decided per request from the role
as it stands.

**When the rule doesn't apply.** Nothing changes for:
- an editor or owner;
- any member of a KB with review off;
- an E2E KB, which review never serves (D5 as built).

**Reviewers and approvers who are viewers.** They act on the *frozen* revisions they are asked to
act on, through `kb/review.*` and `kb/query.get {revision}`. They still never receive the working
copy.

### P2. The rule

A reader receives only content derived from **published revisions**, and nothing from which it
could tell that a draft exists. Published means a revision's state is `in_force`, `superseded` or
`derogated`: it was in force once.

- **No counts or ordinals.** A reader sees no sequence number, count, length, hash or timestamp
  that moves with the working copy.
- **No existence oracle.** A node with no published revision answers exactly as a node that does
  not exist.

### P3. Deny by default

Every read surface declares, in code, how it honours the published view, as one of:

- **`Published`:** it serves a reader the published derivation;
- **`Refused`:** a reader gets `published_view_only`, `data: {required: "editor"}`, the same answer
  whatever the address;
- **`NoContent`:** it carries no node content: membership, policy, the caller's own key or token.

How the declarations are enforced:
- **Collab methods.** The declaration for the collab dispatcher's methods is an exhaustive match
  beside `DocScope::of` (`method_authz.rs`), with no `_` arm. A new method cannot compile without
  one.
- **The other registries.** A test lists `kb_query::METHODS`, `review::METHODS` and every HTTPS
  route, and fails on any entry without a declaration.
- **Enforced where it is served.** The check runs at each surface's existing gate. It is not a
  wrapper around them: a gate that serves a reader content must consult the declaration.

### P4. Every read path, and what a reader gets

| Surface | Path | Declaration | A reader gets |
|---|---|---|---|
| collab | `kb/join` | `Published` | Admitted, with its epoch. **No** `kbc:` or node-doc subscription, and the collection is not sent, because it lists every node's id and title, unapproved ones included. The answer says `published_view_only: true` and `review_enabled: true`; every other member's join says `published_view_only: false` and whether review is on, so a client with a stale KB list still learns it at join. |
| collab | `sync/state_vector`, `full_state`, `diff`, `resync`, `awareness` on a `kbc:` or node doc | `Refused` | `published_view_only` |
| collab | deliveries of `kbc:` and node-doc updates | `Refused` | Nothing. A session already subscribed (a demotion, or review switched on) gets `session/doc_closed` with reason `published_view_only` at the next delivery. The session stays open (M3's rule). |
| collab | `kb/node_fetch` | `Published` | The in-force revision as `kb/query.get` gives it (no CRDT state, no subscription), with `published_view_only: true`; else `node_not_in_kb`. |
| collab | `kb/history.*` | `Refused` | `published_view_only` |
| collab | `kb/fetch_artifact` | `Refused` | `published_view_only`. An artifact is keyed by a content hash, and the working copy's hash is an oracle. A request is judged on every KB it names (its `doc`'s and its `kb_id`), so naming a second KB beside the one a handler serves changes nothing. |
| collab | writes (`sync/update`, `kb/node_update`, node add/remove, …) | already `role_forbidden` | unchanged |
| collab | `kb/list`, membership and policy methods | `NoContent` | unchanged, except that `kb/list` gives a reader no `node_count` (it counts unapproved nodes). `kb/register`/`kb/unregister` carry no node content; they have no access check of their own (#1082), and the collection subscription `kb/register` makes is closed to a reader by the delivery gate. |
| HTTPS / collab | `kb/query.my_kbs`, `capabilities`, `my_wrapped_key` | `NoContent` | unchanged; `my_kbs` reports `review_enabled`, and `capabilities` tells a reader `searchable: true` on a plaintext KB, its search being the published view's |
| HTTPS / collab | `kb/query.get` | `Published` | Published by default. `view: "working"` gets `published_view_only`. `revision: <id>` works for a published revision only; any other id answers as an unknown one. |
| HTTPS / collab | `kb/query.list` | `Published` | The published revisions only, with the same paging. |
| HTTPS / collab | `kb/query.search` | `Published` | The in-force revisions only, by their frozen title and body, under the working search's matching rules and caps. A node with no in-force revision never matches and is not counted: `total` is the published view's size, so no answer says whether drafts exist. `view: "working"` gets `published_view_only`. A member may ask for `view: "published"`. Opened 2026-12-08 as its own change, with its own tests (`review::tests::published_search_tests`) and fixture (`query_search_published.json`). |
| HTTPS / collab | `links`, `titles`, `graph`, `neighborhood`, `agenda`, `health` | `Refused` (first phase) | `published_view_only`. Each is derived from the working copy; refused until a published derivation exists (the owner, 2026-11-28: refused in the first phase; opening them is its own change, with its own tests). |
| HTTPS / collab | `kb/query.revisions` | `Published` | Published revisions only. A revision in review, rejected or withdrawn is not listed. |
| HTTPS | `kb/review.status` | `Refused` (reader not a performer) | Its `draft` flag is the oracle P2 forbids. A performer on an open request for the node gets the status without `draft`. |
| HTTPS | `kb/review.pending` | `Published` | Only the requests the reader acts on. |
| HTTPS | `kb/review.events`, policy, acts | unchanged | Owner-only or role-gated already. |
| HTTPS | `kb/history.list/get/diff/verify` | `Refused` | `published_view_only` |
| HTTPS | `GET /kb/<kb>/blobs/<hash>` | `Published` | A blob that a published revision references, else the same answer as an absent blob. |
| HTTPS | the live site (ADR-119 L1) | unchanged | It already serves no review-enabled KB. Serving the published view there is ADR-119's L3. |
| P2P mesh | replication to a peer daemon | `Refused` | A peer whose principal is a reader is not replicated a review-enabled KB's documents, and is told why. |
| future | `/mcp` (ADR-118), the change feed (ADR-074 A1), exports | must declare | Refused until declared (P3). |

**A reader is a member the KB admits.** A member the KB refuses (blocked, expired, a transport the KB
does not allow) is no reader: it gets that refusal's own kind, never `published_view_only`, which would
tell it review is on. A non-member is never a reader for the same reason.

### P5. Mid-session and policy changes

The role and `review_enabled` are read per request and per delivery, never memoised at join (M3's
test pins this for writes). When a member is demoted to viewer, or review is switched on:

- the next delivery to that session closes its KB documents (`doc_closed`, `published_view_only`);
- its next read is answered per P4.

**Stated honestly.** Content already replicated to a client before the change stays on that
client. A daemon cannot unsend it, any more than a removed member's earlier copy (ADR-018).

### P6. Proven by

- **The declaration test (P3).** Every registered read method and route has a declaration.
  Declared mutant: a method added without one.
- **One test per path in P4.** Each runs a reader against an editor on the same review-enabled KB
  holding a draft newer than its published revision, a node never approved, and a published node.
  It checks:
  - the editor gets the draft;
  - the reader gets only the published content, or the refusal;
  - a node never approved answers exactly as a missing one, byte for byte apart from the request id.
- **Each path again on a KB with review off.** Nothing changes.
- **A demotion while connected**, and review switched on while connected: drafts stop at the next
  delivery.
- **A declared mutant per path**, and one independent review before merge.
- **A fixture for clients**, `docs/verification/fixtures/review-api/reader_view.json`: the reader's
  answer on each surface.

## Amendment 6 (2026-12-07): the draft-read grant

**The case.** A documentation KB holds procedures the approving committee has not approved yet. The
people who carry out those procedures follow them from their task links, and must read them while
they are drafts. Amendment 5 gives them two options, and both are wrong:
- leave them viewers, so every link answers "not yet published";
- make them editors, so they can change what they only need to read.

The owner (2026-12-07) decided a third: **a grant to read drafts, without the right to edit them.** Two
alternatives were rejected:
- Counting a page as in force because it is published on today's site would record unapproved
  procedures as in force, against the record of approval.
- A "published for consultation" state would show unapproved text to every reader.

**What changes.**

- **G1. The list.** The review policy gains `draft_readers`: who reads this KB's drafts. It is set
  through `kb/review.set_policy` like `reviewers` and `approvers`:
  - by the owner only, under E8's second factor;
  - each change is a `policy_changed` event in the chain;
  - empty by default.
- **G2. Who the list names (owner, 2026-12-07).** An entry is a directory group, `{"group": id}`, or
  on a KB a person owns, a named member, `{"member": fingerprint}`, bound as a person
  (`performer_not_person` otherwise). The grant is per KB: it reaches every draft of that KB and
  nothing in another.
  - **A group is read from the caller's sign-in at each request,** as `listed` already reads
    reviewer and approver groups: the IdP sign-in's groups travel with the request (`Caller`), never
    stored by the daemon. A caller with no IdP sign-in (mTLS, the Unix socket, a daemon-issued
    token) holds no groups, so a group grant gives it the published view: fail closed. Removal from
    the group in the directory takes effect within one access-token lifetime, and on a sync session
    at its next renewal, when the delivery gate decides again.
  - **A KB the daemon owns is an organisation's, and names groups only,** on every list: reviewers,
    approvers and draft readers. A named member is refused `group_performer_required`, naming the
    list. The directory is then the one record of who may act or read drafts, with nothing kept in
    MAE to drift from it or to review twice (ENS op.acc.1). A group may hold a single
    person.
  - The first build (G2 as first written) accepted members only, because the read paths did not
    carry sign-in groups. They now do, on every surface that serves a signed-in request.
- **G3. The rule** (*replaced by Amendment 9*: the grant is decided per document). P1's reader became: a principal whose role is below `editor` on a KB with review
  on, **and who is not on `draft_readers`.** Someone on the list is therefore served exactly as a
  viewer on a KB with review off: the working copy on every read path, drafts included, and the
  review status with its `draft` flag. A client can mark a draft «Borrador». Nothing else changes:
  - writes stay role-gated, so the list gives no edit;
  - the gates before P1 (membership, block, expiry, transport, E2E) still decide first, so the list
    gives no access to a KB the person cannot already read;
  - the list is read per request, like the role (P5). Removing someone takes effect at their next
    read and their next delivery.
- **G4. People and service accounts (owner, 2026-12-07).** Reading a draft is not an act, so the
  list does not ask for a person. Any account the directory puts in a listed group reads drafts,
  service accounts included (an IdP account not flagged a person: a preview renderer, a link
  checker, an enrichment job), so the tools that help build documents see the work in progress. A
  service account is given drafts through a group of its own (for example `mae-svc-draft-readers`),
  never through a people group, so each such grant is a decision the directory records and the
  quarterly review sees; the activity record (ADR-120) names the account and its kind on every read.
  - **Acts still need a person.** Review and approval refuse anything but a person
    (`agent_forbidden`), whatever groups it holds: an approval needs an accountable human.
  - **A service that serves on what it reads must not read drafts**: a search index or export that
    readers query would show them drafts. A publication or sync account, which copies a KB to a
    site every reader sees, is never in a draft-reader group: if it were, drafts would publish. The
    static export takes approved revisions only (ADR-119).
  - **An AI agent acting for a person** (ADR-118, `agent:<id>`) holds no sign-in groups and is on no
    list; it reads what that person may, through ADR-118's grant, and nothing more.
- **G5. One place.** The rule is decided where P1 already is: `published_view::is_reader` for collab,
  `kb/query.*`, the floor model and blobs, and `Gated::reader` for `kb/review.*`. No surface gains a
  check of its own.

**Proven by.** A reader and a draft reader on the same review-enabled KB, holding a draft newer than
its published revision and a node never approved:
- the draft reader gets the draft on `kb/query.get`, on the review status and on a draft-only blob;
- the reader gets the published content or the refusal;
- the draft reader's write is still refused;
- a group grant follows the caller's sign-in on every surface, the sync session included, and grants
  nothing in another KB;
- a service account in a listed group reads drafts, and still cannot review or approve;
- on a KB the daemon owns, a named member on any list is refused `group_performer_required`;
- removing the draft reader returns them to the published view on their next read.

Each test is shown to fail with the list ignored (a declared mutant). The change gets one independent
review before merge.

## Amendment 7 (2026-12-22): the classification field

**The case.** C10 already lists each document's "classification marking (a property the KB
names)" on `kb/review.in_force`, and E9's row carries a `marking` column, but nothing says which
property it is, which values it may take, or how review treats a change to it. C11 already says
that values come from the KB's vocabularies, and names classification as an example. This
amendment pins down what C10 and C11 left implicit. It adds no second mechanism. The owner approved
it on 2026-12-22.

### K1. What it is

Each node carries at most one classification value: the node property the KB names in
`classification_key` (matched without regard to ASCII case, as Org reads property names). The
permitted values are a per-KB **ordered** list, from least to most restricted, for example
`public internal restricted`. The order is declared, so a consumer can say "at or below
`internal`". A node holding the key twice (two spellings of its case) is refused
`vocabulary_violation`, even when both spellings hold the same value. A value matches a listed one
exactly, case-sensitively, after trimming surrounding whitespace: `Internal` is not `internal`.

### K2. Validation

`kb/review.request` and `kb/review.approve` check the value against the KB's **last approved**
list, as C11 checks any declared property:
- a value outside the list, or any value while no list is approved, is refused
  `vocabulary_violation` (C11's kind) with `node_id`, `field` (the key) and `value`;
- a node with no value is refused `classification_missing` (new, with `node_id`) when the KB's
  `classification_required` is on. With it off, a missing value passes.

`request` checks the working copy at the version named before it freezes anything, so a refused
request leaves no frozen version behind (a freeze version no retention prunes, ADR-116 D5), and
checks the frozen content again in the request's own transaction, so a list approved or replaced in
between is the one applied; only that race leaves its freeze versions, as plain history, as a
request that loses a race to another request does. `approve` checks the
frozen content against the list approved at the moment of approval.

The vocabulary node is requested on its own: a set holding it and any other node is refused
`invalid_params` naming `nodes`, before anything is frozen, so no page is judged against the list
its own set replaces.

**Entry into force checks it again.** `enter_into_force`, the signed PDF that completes a set (O19)
and the approval that completes a set entering into force on approval each check every member's
frozen value against the list approved at that moment, before anything is written. A value removed
from the list after its approval cannot enter force: it is refused `vocabulary_violation` (or
`classification_missing`, with `classification_required` turned on since), and the request is
withdrawn and its node requested again. So is a revision that has become a lowering since its
approval (the list reordered, lowering acts newly set) and lacks an act in
`classification_lowering_acts`: it is refused `invalid_transition` as `approve` refuses a missing
act, since an approved revision takes no further act.

**The vocabulary node is not checked against its own list:** it holds the list, and checking it
would deadlock a KB whose list is not yet approved. It records no value. K1 still applies to it:
a vocabulary node holding `<KEY>_ALL` twice is refused `vocabulary_violation` with `field`
`<key>_all`, and such a revision's list counts for nothing. `set_policy` refuses turning
`classification_required` on, or keeping it on while the key or `vocabulary_node` changes, while
the vocabulary node has no approved list: `invalid_params` naming `classification_required`.

With `classification_key` unset, classification is off: nothing is checked and `marking` is
`null`.

### K3. Where it lives

The value is a **node property**, in the CRDT working copy (ADR-093's per-key `properties` map).
A revision's frozen source and its `version` therefore cover it with no change to D2, and a restore
from history or an export carries it as any other property.

The list lives in the **vocabulary node** C11 already describes: the `<KEY>_ALL` property of the
node named by the policy's `vocabulary_node`, whitespace-separated, in order (Org's own
convention). Only that node's latest revision in state `approved` or `in_force` counts. Its working
copy counts for nothing, so a list change takes effect only when its revision is approved.

**A daemon table was rejected.** D1 and ADR-106 place a record outside the CRDT when it records
what happened on this hub. A classification is content that travels with the page, and a table
would make an export or a restore from history lose it.

### K4. How review treats it

- A change to the value is a change to the node, so it already needs a new revision: nothing is
  reviewed more lightly than the text it labels.
- A revision records the value when review is requested, and again at approval, beside the record
  of approval (as E3 stamps `approval_record`). `kb/review.in_force` reports that recorded value as
  `marking`; a later change to the working copy, the key or the list does not rewrite it.
- **Lowering** the value (a revision whose value sits lower in the approved list than the old value,
  or that drops the value, or whose old value is no longer in the list) is judged against the
  stricter policy, as C1 judges a changed type: the revision needs every act in `required_acts` and
  every act in `classification_lowering_acts`. That list is empty by default, so a mislabelled page
  stays correctable by the ordinary acts; an owner who wants a lowering reviewed sets it. Raising the
  value needs nothing extra. Only `reviewed` can be named today, since `approved` is always required.
  `kb/review.status`, `kb/review.pending` and `kb/review.my_pending` show those acts as waited for.
- `set_policy` refuses changing `vocabulary_node` or `classification_key` while any revision is in
  review, or approved and not yet in force (`invalid_params` naming the field), so re-pointing them
  never exempts a pending node from the list.
- **The old value** is that of the node's revision most recently in force: in force now, or since
  superseded or derogated, so a derogation followed by a lower value is still a lowering. It is the
  value recorded for that revision; when none was recorded (it was approved with classification off,
  or imported), it is the value that revision's frozen source holds under the current key; when that
  cannot be told (the source does not verify, or holds the key twice), the change counts as a
  lowering. A node never in force has no old value, so its first revision lowers nothing.

### K5. Who sets the list and the policy

- **The list** changes only through an approved revision of the vocabulary node (C11). Page
  editors and agents may draft a change in its working copy; it takes effect only when its revision
  is approved. It is approved by the KB's **vocabulary approver** (K5). Per-type policies (C1, PR-9)
  are not built, so until they are that is the KB-wide approver list, under D3's rules: a listed
  approver who is not an author of the revision, a person, never an agent. On a KB the daemon owns
  (no person is its owner; ADR-117, Amendment 6 G2) the list therefore names groups only, as every
  performer list there does. PR-9 gives the vocabulary node its own approvers.
- **The policy fields** are set through `kb/review.set_policy`, by the owner only, under E8's
  second factor where the KB requires one, never by an agent: a call naming any of them from a
  principal that is not a person is refused `agent_forbidden`, the owner's own agent included
  (principle #16, C9, ADR-118 D8). Each change is a `policy_changed` event in the chain (E10). On a
  KB the daemon owns, the operator command sets them.

**New fields on `kb/review.set_policy`**, read back by `kb/review.policy` (any member) and answered
in the whole policy:

| Field | Type | Default | Meaning |
|---|---|---|---|
| `classification_key` | string or `null` | `null` (off) | the property that holds the value; a letter, then letters, digits, `_` or `-`, at most 64; stored in lower case |
| `classification_required` | bool | `false` | a node with no value is refused `classification_missing` |
| `classification_lowering_acts` | array of acts | `[]` | the acts a lowering adds to `required_acts` (K4) |
| `vocabulary_node` | node id or `null` | `null` | C11's vocabulary node, a node of this KB |

`vocabulary_node` is C11's "named by id in the KB's settings" (PR-10's data), built here for the
classification key only. The other values C11 covers (tags, TODO keywords, priorities, other
declared properties) are still PR-10's.

**Refusal kinds.** `vocabulary_violation` (C11, E11) is now raised for the classification value;
`classification_missing` is new. E11 lists both.

**Not built yet.** The reader filter, `classification_max` on `kb/review.in_force` and
`kb/query.list` (it only narrows, never widens what the KB's gate allows), comes after the field and
its display. An imported revision (E4) has no recorded value until its node is next approved.

### K6. Tests this amendment adds

Each is shown to fail with its check disabled (a declared mutant, `mutants/review-classification.toml`).
1. An undeclared value is refused at `request` and again at `approve`, naming the field, also when
   a peer wrote it directly into the CRDT; a missing value is refused only with
   `classification_required` on.
2. A list change drafted in the vocabulary node's working copy grants nothing; two editors adding
   different values concurrently each stay unusable until a revision carrying it is approved.
3. An editor, a reviewer who is not the owner, and an agent (the owner's own included) each try
   `set_policy` for the classification fields: all refused; the owner's change is read back.
4. A lowering after approval is judged under the stricter policy; raising and lowering are both new
   revisions, and the old revision keeps its recorded value.
5. With the filter: `classification_max` never returns a node the caller's gate refuses, and a
   reader without draft access never sees a draft's value.
6. A restore from history returns that version's value, and the frozen source round-trips byte for
   byte with the value in it.
7. Property test: random sequences of value changes, list changes and approvals never leave a
   revision in force holding a value outside the list approved at its approval.
8. The old value: a predecessor approved with classification off is read from its frozen source,
   and one whose value cannot be told counts as a lowering; a derogation followed by a lower value
   is a lowering; so are dropping the value and leaving a value the list no longer holds.
9. A lowering's extra act shows in `status`, `pending` and `my_pending`.
10. A value removed from the list after approval cannot enter force, by any of the three paths.
11. The vocabulary node is exempt, and `classification_required` is refused before a list is
    approved; a key, or the vocabulary node's list, written twice is refused.
12. A listed approver who is not the owner approves the vocabulary node, and an agent never does;
    an agent naming any classification field is
    refused whatever the value (`null`, `false`, `[]`); a list replaced while a request is being
    frozen is the one the request applies.

A store from an earlier release opens with the new columns at their defaults: classification off.

## Amendment 9 (2026-12-29): the draft-read grant is decided per document

**The case.** Amendment 6 G3 made someone on `draft_readers` a full member for reading: the working
copy on every read path, of every node. A KB's working copy also holds the next revision of a
document that is already in force. A draft reader therefore read that in-progress revision, which
only its editors and the people asked to review it should see, in place of the version in force,
and could follow it from the link meant for the version in force.

The owner (2026-12-29) decided that the grant is for documents that have no version in force yet,
and that a document that has one is read in that version by everyone who is not its editor.

**Prior art.** ISO 9001:2015, 7.5.3 (control of documented information): the relevant version of a
document is available at the point of use, and unintended use of any other version is prevented.
A controlled document's draft of the next issue is not distributed to its users; a new document is
circulated in draft only while there is no issue to use instead.

**What changes.**

- **D1. Served.** A node is *served* while it holds a revision in a served state: `in_force` (and,
  once Amendment 8 is built, `unreviewed`). A node with none is *unserved*: never approved,
  derogated, or withdrawn before it entered into force. The set of served states is one constant
  (`review::SERVED_STATES`), the one the published view reads.
- **D2. Who is a reader.** Amendment 6 G3 is replaced. A reader is again P1's: a principal whose
  role is below `editor` on a KB with review on, whatever `draft_readers` says. Someone on the
  list is a *draft reader*, a reader with one addition:
  - for an **unserved** node, the working copy, read-only;
  - for a **served** node, exactly what any reader gets: its published revision, or
    `published_view_only`.

  `draft_readers` keeps its name and its shape; what it grants narrows. A surface that does not
  decide per node therefore serves a draft reader as a reader: the grant fails safe.
- **D3. The mark.** Every reply that carries a node's content says which copy it is:
  `served: "published"` (a published revision) or `served: "working"` (the working copy, or a
  revision never in force).
  It is on `kb/query.get`, `kb/query.resolve`, every `kb/query.list` entry, every
  `kb/query.search` result, `kb/query.get {revision}` and `kb/node_fetch`, for every caller, so a
  client marks a draft from the reply it renders rather than from a second call. On a revision
  read it is "published" for a revision in force, superseded or derogated, whose `state` says which,
  and "working" for any other.
- **D4. Per surface, for a draft reader.**

  | Surface | A served node | An unserved node |
  |---|---|---|
  | `kb/query.get`, `resolve`, `kb/node_fetch` | published (`view: "working"` refused) | the working copy; no headline-anchor lookup through other nodes; `kb/node_fetch` sends no document state |
  | `kb/query.list` | its published entry | its working entry; one node-id order, paged as before |
  | `kb/query.search` | matched on its published revision | matched on its working copy; `total` counts both |
  | `kb/history.*` | `published_view_only` | its history; `verify` of the whole KB is refused |
  | blobs | a blob a published revision references | also a blob its working copy, any of its revisions or a version of its history references |
  | `kb/review.status` | `published_view_only` | its status, `draft` flag included |
  | `kb/query.revisions`, `get {revision}`, `kb/review.by_code` | published revisions only | every revision |
  | `kb/review.pending`, `my_pending` | not listed | a request whose every member is unserved |

  A reply that carries working content for a draft reader decides the node after its last read of
  working content, and everything in the reply, counts included, follows that decision: a node
  that enters into force during the request is answered as served. Should nodes enter into force
  throughout a list or a search, its reply is the published view's alone and says
  `view: "published"`. Asked for `view: "published"`, `get`, `resolve`, `list` and `search` answer
  a draft reader exactly as any reader, and a link target on a page is decided by the target's own
  node.
- **D5. What a draft reader is never sent.** Any CRDT: the collection document lists every node's
  working title, and a node document is the working copy of a node that may enter into force at any
  time. The join, `sync/*` and deliveries treat a draft reader as a reader (P4). The derived reads
  (`graph`, `links`, `titles`, `neighborhood`, `agenda`, `health`, the floor model),
  `kb/fetch_artifact` and `kb/list`'s `node_count` read every node's working copy, so they stay
  closed to a draft reader as to a reader, until a per-node derivation exists.
- **D6. Unchanged.** G1 (the list, its owner, its events), G2 (groups read from the sign-in), G4
  (service accounts, and acts needing a person), G5 (one place: `published_view::reader` for collab,
  `kb/query.*`, history and blobs, `Gated` for `kb/review.*`), and every write staying role-gated.

**Release note.** A draft reader stops reading the working copy of a document in force (it reads
the version in force), loses live sync of the KB, and loses the derived reads. A client that
showed drafts to them reads unserved nodes through `kb/query.*` and marks them from `served`.
`kb/query.capabilities` answers a reader, draft readers included, with `seed: null`. For a draft
reader, a headline id inside an unserved node does not resolve: an unserved node is read by its
own id.

**Proven by** (`review::tests::draft_reader_node_tests`). One draft reader, one plain reader and one
editor on a KB holding a node in force with an approved successor and a draft-only attachment, a
node never approved, and a node never requested:
- no method on any surface gives the draft reader the successor's text or attachment;
- the draft reader reads the unserved nodes on every surface in D4, each reply marked;
- the plain reader still sees no unserved node; the editor still sees every working copy;
- the draft reader is sent no document and its deliveries close;
- a node entering into force during a request is answered as served on every surface that reads a
  working copy (`review::tests::draft_reader_race_tests`).

Each guard has a declared mutant (`mutants/daemon-review-draft-readers.toml`).

## Amendment 10 (2026-12-30, proposed): personhood without an identity provider

**The problem.** D3 requires `PrincipalKind::Person` for every act, and for enabling review itself
(`set_policy` calls `person(who)?`). Today a principal is a `Person` in exactly one way: an
IdP-bound token whose sign-in groups contain a configured person-group (`person_by_groups`,
ADR-117 D8). A self-issued / mTLS `key`-mode token is always `Agent` and is *never resolved through
the binding table*. So on a daemon running in `key` mode with no identity provider — a personal,
local-first deployment — review is entirely unreachable: the owner cannot even turn the switch on.
That contradicts principle #12 (local-first): versioning and reviewing your own documents must not
require standing up an external IdP. (Surfaced 2026-12-30 while onboarding a local browser user
against a `key`-mode demo daemon; Floors failed the same way and was gated client-side, but review
is a daemon-auth question, recorded here per principle #17.)

**Why it is not simply "self-issued = person".** The classification is deliberate (ADR-124's
premise): a device signing key is a software seed any process on the account can read, so it cannot
by itself prove that a *person* — rather than an agent on the same account — performed an act.
Reclassifying self-issued tokens as persons would hand `agent_forbidden`'s guarantee to any agent
holding the key (principle #16). The fix must supply a proof of *personhood* that does not depend on
an IdP and that an agent cannot forge.

### L1. Target: an ADR-124 attestation is a personhood proof for review, IdP or not

A person-gated act (including `set_policy` enabling review) is performed by a person if **either**
the caller is an IdP-bound principal resolved to `Person` (today's path, unchanged) **or** the act
carries an ADR-124 `attested` proof — a WebAuthn assertion (user-present + user-verified) over the
act's attestation payload, from an authenticator the KB owner registered.

- This decouples personhood from any IdP: a local Touch ID / security-key gesture proves a person
  acted on a `key`-mode daemon with no OIDC. An agent cannot produce the gesture, so
  `agent_forbidden`, the author rule and `forbid_self_approval` (ADR-124) stand unchanged.
- The payload binds the act (the KB, the revision(s), the predecessor state, the act kind), reusing
  ADR-124's `maeattest/v1`, so an attested approval proves "this person confirmed exactly this
  revision, present," and cannot be replayed onto another act.
- E8's second-factor/step-up freshness is a property of an IdP sign-in; an attested act satisfies
  "a person acted, deliberately, now" by construction (UV + a fresh challenge), so it needs no
  separate IdP second factor.
- **Open to pin at build:** an act whose transport principal is an ADR-098 agent binding stays
  `agent_forbidden` even when an attestation is presented — the attestation is a person's, but the
  acting principal must itself be a person (or an attested person), never an agent acting "on behalf."

### L2. Interim: operator-declared local persons (off by default, single-operator only)

Until L1 is built, an operator running a single-operator local daemon may declare in `daemon.toml`
the member fingerprints that count as persons on this deployment (shape TBD, e.g.
`[oauth] local_person_fingerprints`). A self-issued or mTLS principal whose fingerprint is listed
resolves to `Person` for D3.

- This is a deliberate trust assertion, safe **only** where the operator controls every process
  that can read those keys — a personal box with no autonomous agent holding a listed key. It is
  **off by default**; empty, behaviour is exactly as today (self-issued = `Agent`). The daemon logs
  at startup that local-person trust is on, and the count, so it is never silently assumed.
- It does not touch the hub / multi-tenant case: an organisation's daemon leaves it empty and keeps
  IdP-group personhood. `forbid_self_approval` and `agent_forbidden` for ADR-098 service-account
  bindings are unchanged; the interim only reclassifies listed *unbound* self-issued/mTLS identities.

### L3. What this is not

- **Not #727.** Member-signed, peer-verifiable ops are a separate axis — key-based *authentication*
  and replication — and do not by themselves prove personhood. L1 is orthogonal and does not wait on
  #727.
- **Not a change to D3's who-may-act or to D7's record.** Only the *proof that the caller is a
  person* gains a second, IdP-free source.

### L4. Tests this amendment adds

- On a `key`-mode daemon with no IdP: enabling review and approving a revision with a valid
  `attested` proof succeeds; the same act with neither an attestation nor an IdP person →
  `agent_forbidden` (or a new `attestation_required`), never a silent pass.
- An ADR-098 agent-bound principal presenting an attestation still → `agent_forbidden` (L1's open
  point, pinned here as a must-fail test).
- Interim L2: a listed fingerprint resolves to `Person`; an unlisted one stays `Agent`; an empty
  list reproduces today's behaviour exactly; `forbid_self_approval` and the agent-bound guarantees
  hold regardless of the list.

## Build sequence (2026-11-16)

This section orders the work of this ADR and of ADR-115 into pull requests that implementation can
start one at a time. It decides nothing new: where the ADRs leave a question open or disagree, the
question is listed under **Open before building** below, and the PR that depends on it says so.

### What exists to build on

Measured on `main` at the date above:

- **Built:** the per-document editor record (`daemon/src/doc_editors.rs`,
  `storage_editor_record.rs`), with the `Authors::Known | Unknown` verdict A1 and A3 require;
  `DocStore::state_with_high_water`, the A2 cutoff; ADR-116 P1 to P3 (`mae_sync::kb::history`,
  `storage_history.rs`, `kb/history.list | get | diff | verify | checkpoint` on the collab handler,
  signed heads with the daemon's Ed25519 key); the seed record that A4 reads (`kb_seed`,
  `kb_seed_nodes`); the identity binding table with the `person | agent` flag and the typed
  principal (`identity_binding.rs`, `oauth_self_issue.rs`: `ValidatedPrincipal.kind`); the
  maintenance tick; `mae-daemon backup` (a tar archive of `VACUUM INTO` snapshots).
- **Not built:** anything in this ADR's D1 to D8 or its amendments; anything in ADR-115; ADR-116 P4
  (rollback) and P5 (retention, holds); ADR-114's kind vocabulary and match key; a node bin or
  purge in the daemon (deletion is `KbCollectionDoc::remove_node`); a per-KB lock; streaming
  request or response bodies on the OAuth listener (every response is `Full<Bytes>`, every request
  body is read whole under `max_request_body_bytes`); dispatch of any namespace other than
  `kb/query.*` on that listener.
- **Assumed from the sign-in claims follow-up to ADR-098** (in progress): the validated principal
  carries `SignIn { amr, acr, auth_time, groups }`, with `second_factor()` and `fresh_within()`.
  PR-8 and PR-9 need it; nothing before them does.

### Rules every PR in this sequence follows

- **Mergeable and green alone.** Each PR leaves `main` releasable. New behaviour is off by default
  or unreachable until its switch is set: review stays off per KB (D3), `view` defaults to
  `"working"` (D5), and a route that is not configured falls through as an unknown path, as the
  binding routes do today.
- **Data is additive.** New tables are created with `CREATE TABLE IF NOT EXISTS` in the daemon's
  `state.db`, beside the editor record and history, so the existing backup covers them. No PR
  rewrites an existing row. A PR that needs a backfill says so and makes it a single-writer pass,
  never a read-triggered side effect (ADR-093).
- **Every test fails without its code.** Adversarial cases first: the refusal, the race, the forged
  or replayed input. Each PR commits mutant entries for the mechanisms it adds (file, exact text,
  replacement, the test that must fail), and runs only its own mutants between review rounds; the
  full list runs once before the PR merges. Where the list lives is open (see O14).
- **One independent review per PR at the end**, for each PR marked so below. Every PR in this
  sequence touches authorization, identity, retention or deletion, so every one is marked.
- **Benchmarks** are `#[ignore]`d tests that report numbers, as ADR-109's are. A PR that introduces
  a limit sets its default from its benchmark's first run and pins it there.

### PR-1. Blob store core

**Builds:** ADR-115 P1 without image processing: D1 (files and `kb_blob`), D2 (access), D3 (the
three routes, the cap, the transfer digest, response headers, `ETag`), D3a's typing by sniffing
only, the per-tenant storage quota, the blob directory in `mae-daemon backup`, and D8's E2E
refusal.

**Does not build:** image processing (PR-2). Until PR-2, an upload sniffed as an image is refused
`attachment_unsupported`, so no unprocessed image is ever given an address that processing would
later change. Also not: the `attachments` map, `blob_ref`, the sweep (PR-3; until then nothing
deletes a blob, and the quota bounds growth), revision attachments (PR-6).

**Prerequisites:** none beyond `main`. Settles O3 and O4 first, because the upload contract and the
stored media types are fixed here.

**Data:** `kb_blob(kb_id, sha256, size, media_type, width, height, stored_at)`, primary key
`(kb_id, sha256)`. Files at `blobs/<kb_id>/<first two hex>/<sha256>`, written to a temporary file in
the same filesystem, `fsync`ed, then renamed; leftover temporary files are removed at startup. Usage
per tenant is the sum of `kb_blob.size` over its KBs. New configuration: `max_attachment_bytes`,
the tenant storage quota, the blob directory. No migration: all tables are new.

**Routes and errors:** `POST /kb/<kb_id>/blobs`, `GET` and `HEAD /kb/<kb_id>/blobs/<sha256>`,
routed before the JSON-RPC body read. The listener gains a streaming request path and a streaming
response body for these routes only; the JSON-RPC path keeps its whole-body read and its limit. Each
route gets a `RequestCost` in `tenant.rs`. Refusals: `403 not_member` (identical for every
non-member case, including an unknown KB), `404 blob_missing` (members only), `413
quota_exceeded`, `507 tenant_quota_exceeded`, `400` with the transfer-digest refusal kind (O3),
`attachment_unsupported`, `e2e_unsupported`.

**Tests:**
- A non-member's `GET` and `HEAD` receive byte-identical status, headers and body for a blob this
  KB holds, one another KB holds, one nobody holds, and an unknown KB.
- A member of KB A cannot read KB B's blob by its hash. A viewer cannot upload.
- A transfer-digest mismatch leaves no file and no row. The answer's sha256 is that of the stored
  bytes, whatever the client sent.
- An upload over the cap stops reading at the cap (bytes read are counted); peak memory for a body
  ten times the cap is constant (benchmark).
- An upload interrupted mid-stream, or by a restart, leaves no file and no row; concurrent identical
  uploads both succeed and leave one file.
- The quota refuses the upload that would exceed it and accepts the one before it.
- The same bytes uploaded to two KBs give two files; deleting one KB leaves the other's file.
- Responses carry `nosniff`, the sandbox policy, and `Content-Disposition: attachment` off the
  allowlist; `If-None-Match` answers `304` without opening the file (instrumented).
- An E2E KB refuses; an image upload refuses until PR-2; a JSON-RPC request still hits its body
  limit.
- A backup contains the blob tree and a restore serves the same bytes.

**Mutants:** upload checked at `Read` instead of `Edit`; the non-member branch split by existence;
the cap compared with `>` for `>=`; the digest comparison skipped; rename before `fsync`; the KB
dropped from the file path (cross-KB sharing); the quota off by one; each security header removed;
the `304` path reading the file.

**Size:** L. **Independent review:** yes (new unauthenticated-reachable routes, a no-oracle rule,
streaming on the listener).

### PR-2. Image processing

**Builds:** ADR-115 D3a for images: dimensions read from the header and refused over
`max_attachment_pixels`; decoding in a bounded worker with memory, time and frame limits, never on
the request task; metadata stripped; orientation applied to the pixels; colour profile kept; SVG
sanitised by an element and attribute allowlist; processing idempotent. Enables the image
allowlist that PR-1 refused.

**Does not build:** thumbnails, client-side processing, anything for E2E KBs.

**Prerequisites:** PR-1. New decoder and sanitiser dependencies pass `deny.toml`.

**Data:** fills `kb_blob.width` and `height`. No migration: PR-1 stored no image.

**Errors:** `413 attachment_too_many_pixels`, `422 attachment_undecodable`,
`attachment_unsupported`.

**Tests:**
- A header declaring more than the pixel limit is refused without the decoder being called
  (instrumented).
- A malformed image, a decompression bomb and an animation over the frame limit each fail within
  the limits and are refused.
- The stored image has no EXIF, XMP or location data; a rotated photograph is stored upright
  (pixel comparison); a colour profile survives.
- An SVG with a script, an external reference or an event handler is stored without it.
- For every allowed format, processing a processed file returns identical bytes.
- Decoding saturating its worker pool queues or refuses further uploads; it never runs on the
  request task.
- Benchmark: decode, strip and rotate time and peak memory per format at 1, 12 and 40 megapixels;
  the limits' defaults come from it.

**Mutants:** the pixel check moved after decoding; stripping skipped; orientation ignored; one
dangerous element added to the SVG allowlist; a re-encoding parameter changed so processing is no
longer idempotent.

**Size:** L. **Independent review:** yes (untrusted input to parsers, new dependencies).

### PR-3. Attachments in the node, and collection

**Builds:** ADR-115 D4 on the node side and D5 (its P2): the `attachments` map in the node CRDT
(`NAME` to `{sha256, size, media_type}`), `MaterializedNode::attachments`, its entry in
`MaterializedNode::digest` and in the history content encoding (both per O1), its field-type check
(`invalid_field`); `blob_ref` derived from every holder that exists at this point (working nodes,
history versions, holds); a per-KB lock taken by every node-write path whose update changes
`attachments`, and by the sweep; the sweep on the maintenance tick, bounded per pass, with the grace
period; operator holds (O6).

**Does not build:** revision holders (PR-4 and PR-6 add theirs, each in the same PR that creates
the holder); the mae-org resolver, seeding and export, display in MAE's editor (the parallel track
below); fetching blobs from a hub for mesh peers.

**Prerequisites:** PR-1. O1, O5 and O6 settled.

**Data:** CRDT key `attachments`, additive, tolerant reader, never written on read. Tables
`blob_ref(kb_id, sha256, holder)` and the hold table of O6. `blob_ref` is an index derived from the
documents and the history, rebuildable at any time; the sweep computes its live set from the
holders under the lock, never from a stale index. New configuration: the grace period (default 24
hours) and the per-pass bound. Migration: none for documents. The first sweep after upgrade builds
`blob_ref` from scratch.

**Errors:** `invalid_field` for a mistyped entry (the existing kind). Whether binding a hash this KB
does not hold is refused is O15.

**Tests:**
- A node written before this PR keeps its `version`, and every existing history entry still
  verifies (fixtures captured before the change).
- Replacing an image under the same name changes the node's `version`.
- A blob referenced only by an old history version survives a sweep; so does one under a hold, and
  one in the bin as defined by O5.
- A blob uploaded but unreferenced survives within the grace period and is collected after it
  (injected clock).
- A bind racing a sweep never loses a blob, over deterministic interleavings at each pause point of
  both, as in the existing race suite.
- Every node-write path (`sync/update`, `/ws`, `kb/node_update`, the dialer relay) takes the lock
  when it changes `attachments`: one test per path, run with the sweep paused inside its critical
  section.
- Opening a document without the map writes nothing to it.
- Benchmark: sweep time per pass for 1,000 and 10,000 nodes with three attachments each.

**Mutants:** one holder kind removed from the live set; the lock skipped on one write path; the
grace comparison reversed; `attachments` dropped from the digest or the encoding.

**Size:** L. **Independent review:** yes (deletion, and a lock on the write path).

**Parallel track, after PR-3 and outside this sequence:** ADR-115 P3 (the mae-org resolver and
placeholder states, released as a mae-org tag), P4 (seeding and export carrying attachments; needs
PR-2, because the dry run runs the same processing), and P5 (display in MAE's editor). None of
PR-4 to PR-10 depends on them.

### PR-4. The revision record, the request, and the event chain

**Builds:** D1 (tables, hub-local, plaintext only); D2 (the freeze at the requester's `version`,
with A2's cutoff from `state_with_high_water`; document codes with per-KB prefixes); D3's per-KB
switch (owner-only, an event) and its tighten-only rule for `in_force_on_approval`; D7's chain
(append-only, `prev_hash`, signed with the daemon's Ed25519 key, reserved `member_sig`, export and
offline verify through the CLI); the request side of D8; ADR-116 D2.3's version cut on freeze and
its D5 exemption for versions a revision references. Columns for the frozen document type (C1) and
template (C7) exist from here, nullable, so later PRs do not change the revision's identity. The
sweep's live set gains every revision's frozen `attachments` map, in every state.

**Does not build:** any act (approve, act, reject, enter into force, derogate), the reviewer and
approver lists, `view: "published"`, revision attachments. With the switch on, readers are served
exactly what they are today.

**Prerequisites:** PR-3 (a frozen map must hold its blobs). O7 and O8 settled (O11 is, by
Amendment 4 E6). Native IdP sign-in (ADR-111 P4) is built alongside, not first (E5).

**Data:** per-KB review settings (switch, `in_force_on_approval`, `required_acts`, code prefixes);
review requests (name, mode, reason, requester, state); revisions (`rev_id`, KB, node, request,
`doc_code`, `rev_no` null until approved, `source_sha256`, `version`, cutoff WAL id, state,
document type, template id and sha256, creator, time, `replaces`); frozen sources, where O8 decides;
document codes, unique per `(kb, prefix, number)`; the event log (per KB: sequence, kind, actor and
kind of actor, time, payload, `prev_hash`, `entry_hash`, daemon signature, `member_sig`). No
migration. *(As built.)* Each revision's `approval_record` is stamped at the freeze with the policy
in force when it was requested (E3), and PR-5 re-stamps it at approval. The column is NOT NULL, and
a reader never substitutes the live policy, so a later `set_policy` cannot rewrite what an existing
revision says.

**Methods and errors:** `kb/review.request`, `kb/review.withdraw` (by the requester, before
approval), `kb/review.status`, `kb/review.pending`, `kb/review.set_policy` (switch, mode,
`required_acts`), `kb/review.set_code`; `kb/query.revisions`; `kb/query.get` with `revision`.
Dispatched on the OAuth listener, to browser and native person tokens alike (Amendment 4, E5). Refusals: `invalid_params`,
`role_forbidden`, `review_not_enabled`, `stale_version` (+`current`), `unknown_request`,
`node_not_in_kb`, `doc_code_taken`, `invalid_transition`, `e2e_unsupported`.

**Tests:**
- A request naming a superseded `version` is refused with the current one.
- A revision's body and `version` are unchanged after the working copy is edited.
- A share, a restore or an edit racing the freeze never yields content and cutoff that disagree
  (A2), over deterministic interleavings.
- A requester setting `in_force_on_approval: true` against a KB default of false is refused
  `role_forbidden`.
- A non-owner turning review on or off is refused; the owner's change is an event.
- With review off, `kb/review.request` is refused `review_not_enabled` and `kb/query.get` is
  unchanged.
- The chain verifies end to end and fails after any single column of any row is altered, a row is
  removed, or two rows are swapped; a forged signature fails.
- Two concurrent `set_code` calls for the same number: one wins, one is refused `doc_code_taken`;
  an unlisted prefix is refused.
- A blob held only by a withdrawn revision's frozen map survives a sweep.
- The history version cut at the freeze is not pruned by any retention evaluation.
- Every method refuses an E2E KB.

**Mutants:** the stale-version check removed; `prev_hash` left out of `entry_hash`; the signature
skipped; the owner check removed; the tighten-only check reversed; the revision holder left out of
the sweep.

**Size:** L. **Independent review:** yes (authorization, the daemon's signing key, an append-only
record).

### PR-5. Acts and publication

**Builds:** D3's reviewer and approver lists (owner-set, fail-closed), the author rule as A1 and A3
define it (`author_cannot_approve`, `authors_unknown`), and the agent rule from the principal's kind
(ADR-098 Amendment 1, C3); `required_acts`; D4's atomic publication of a set in one SQLite
transaction, entry into force with `effective_at`, derogation, withdrawal of an approval; D5's
`view: "published"` for `get` and `list` (summary fields from the revision), and its delete and
purge guards (as O5 defines delete and purge); `rev_no` assigned at approval; A4's imported,
in-force revision from the seed record, through the operator CLI only.

**Does not build:** revision attachments, sign-in requirements, per-type policy.

**Prerequisites:** PR-4. O5 settled.

**Data:** reviewer and approver lists per KB; the published pointer `(kb, node) -> rev_id`; acts
(revision, act, principal, kind of principal, time, `effective_at`). No migration.

**Methods and errors:** `kb/review.approve`, `kb/review.act` (`reviewed`), `kb/review.reject`,
`kb/review.withdraw` (extended to approvals), `kb/review.enter_into_force`, `kb/review.derogate`;
`kb/review.set_policy` gains the lists. Refusals add `not_reviewer`, `not_approver`,
`author_cannot_approve`, `authors_unknown`, `agent_forbidden`, `set_incomplete`,
`invalid_transition` (+`from`, `act`).

**Tests:** every case in "Tests that must exist" above, and in particular:
- X edits; Y requests; it is rejected; Y requests again; X approves: `author_cannot_approve`.
- A listed approver whose request counts as an agent (a self-issued token for a `person`-flagged
  fingerprint, or an IdP session on an unflagged binding) is refused `agent_forbidden`; an unlisted
  person `not_approver`.
- A set of three with one unapproved moves no pointer; a fault injected between the pointer writes
  leaves all three unmoved.
- Withdrawal after entry into force is refused; before it, a different listed approver returns the
  revision to `in_review`.
- Deleting a node with any revision is refused (`act: "delete"`), also after derogation
  (Amendment 4, E7); the chain stays verifiable after a derogation.
- A1's credit cases and A3's three unknown cases, driven through real `sync/update` traffic.
- The imported act is unreachable from every `kb/review.*` method and from an agent principal: a
  scan of the method table and of every refusal.

**Mutants:** the author check removed; `Unknown` treated as an empty author set; the kind check
removed; an empty list treated as "anyone"; the pointer moved per member outside the transaction;
the delete guard removed.

**Size:** L. **Independent review:** yes (the authorization core of this ADR).

### PR-6. Revision attachments

**Builds:** D6, B1 to B4 and B8: `rendered_pdf` and `signed_pdf` stored in the blob store as
revision holders; write-once with the same-bytes retry; annulment with a reason by the owner or the
uploader, and exactly one new upload after it; the PDF check; `signed_pdf` only from a listed
approver who counts as a person, only in the states B3 lists; the declared `source_sha256` check
for `rendered_pdf`; the uploader, its kind, its bound `iss` and `sub` and the time, in the revision
record and as `attach` and `annul_attachment` events; D5's `attachments` list on a revision. B7's
`approval_requires_rendered_pdf` switch, with annulment of the approved rendered PDF refused.

**Does not build:** deletion and retention (PR-7), `controlled_copy` (PR-9), the second factor
(PR-8), signature verification.

*(As built: a blob reaches the KB through ADR-115's upload route and is bound by hash (O3), with
the KB's binding lock held from the check that the KB holds it to the commit. Write-once is held by
the database itself: a partial unique index allows one current attachment per revision and kind,
deletes are refused, and the only update allowed is annulment. A retry of the same bytes answers the
first attach and records nothing. Annulling a kind with nothing current is `invalid_transition` with
`reason: "no_attachment"`. Under `signed_pdf` and `in_force_on_approval`, the attach that completes a
set checks every member's authors, as an entry into force does. `approval_record` joins the revision
read, and `signed_pdf_sha256`, `waiting_for: "signed_pdf"` and `signed_pdf_required`'s `missing` are
read from the attachments, no longer assumed.)*

**Prerequisites:** PR-1 and PR-5. O2, O3, O4 and O13 settled.

**Data:** revision attachments (revision, kind, sequence within the kind, sha256, size, content
type, declared source, uploader, uploader kind, `iss`, `sub`, time, state `current | annulled |
deleted`, reason). The sweep's live set gains them. No migration.

**Routes and errors:** the revision attachment routes as O3 decides. Refusals:
`attachment_exists`, the transfer-digest kind (O3), `attachment_type`, `not_approver`,
`agent_forbidden`, `invalid_transition`, `quota_exceeded`, `rendered_pdf_required`,
`rendered_pdf_mismatch`.

**Tests:** B9's attachment, annulment and `signed_pdf` cases, and:
- A rendered PDF declaring another revision's source is refused, and the declaration of an accepted
  one is recorded.
- A sweep and a node purge leave every revision's attachments readable.
- A concurrent second `PUT` of different bytes for the same kind: exactly one is stored.

**Mutants:** the write-once check removed; the `%PDF-` check removed; the person check removed from
`signed_pdf`; a pending state added to `signed_pdf`'s allowed states; the annulled-after-approval
check removed.

**Size:** M. **Independent review:** yes (who counts as a person, a write-once record).

### PR-7. Retention, deletion, and imported history

**Builds:** B5: the operator's floor in local configuration only; a KB period no shorter than the
floor; nothing deletable with no policy; non-retroactive shortening (each revision keeps the period
in force when it was superseded or derogated); owner deletion of one attachment after the period,
leaving the record marked and appending `delete_attachment`; no path that prunes the event chain.
B6: import of past revisions in `superseded` or `derogated` state with their attachments, refused
when it would land before revisions the node already has.

**Does not build:** any other deletion path. ADR-116 P5 (history retention) is separate.

**Prerequisites:** PR-6. O2, O10 and O12 settled.

**Data:** the KB's attachment retention period and its history of changes (also in the chain); the
period stamped on a revision at supersession or derogation. No migration.

**Methods and errors:** the period on `kb/review.set_policy`; deletion and import as O10 names them.
Refusal kinds as O12 names them.

**Tests:** B9's retention and import cases, and:
- No network method, MCP tool or Scheme call can set the operator's floor (a scan).
- Deleting an attachment whose bytes another holder references removes the revision's holder only;
  the file stays.

**Mutants:** the floor comparison reversed; the shortened period applied retroactively; the
in-force check removed; the owner check removed; the overlap check on import removed.

**Size:** M. **Independent review:** yes (retention and deletion).

### PR-8. Sign-in strength at the moment of acting

**Builds:** B7's `approval_requires_mfa` (accepted `amr` and `acr` values from operator
configuration, no built-in default, fail-closed when the switch is on and nothing is configured)
and C4's freshness window over every controlled act this sequence has built: approve, enter into
force, attaching `signed_pdf`, and the owner's administrative acts on a review-enabled KB (as O9
scopes them). Each act records the claim and value that satisfied it and the `auth_time`.

**Does not build:** group performers (PR-9). `accept` and `controlled_copy` take the check in PR-9,
where they are built.

**Prerequisites:** PR-6 and the sign-in claims follow-up to ADR-098 (built: `sign_in.rs`). The
check is Amendment 4 E8's.

**Data:** the switch and the operator's accepted values and window; the recorded claims on acts.
No migration.

**Errors:** `mfa_required`, `reauthentication_required`.

**Tests:** B9's second-factor cases and C12's stale `auth_time` cases for each act above; a
self-issued token never satisfies either rule; turning the switch off restores the plain approval.

**Mutants:** the empty-configuration case allowed; the freshness comparison reversed; each covered
act's check removed, one mutant per act.

**Size:** M. **Independent review:** yes (authentication strength).

### PR-9. Policy per document type, and the controlled record

**Builds:** C1 (one type source per KB; the type frozen at request; the stricter of the old and new
type's policies; acts with capacity, performer and order; a document may add acts, never remove
them); C2 (separate publish act, optional distinct publisher, `in_force_on_approval` per type with
both events recorded at once); C3 (distinct people by default); C5 (an external document revision
and its `accept` acts, the uploader never counting); C6 (`controlled_copy`, with the prefix check,
only once in force); C8 (the record assembled from events, `replaces` and `superseded_by`); C10
(`kb/review.in_force`). C4's freshness extends to `accept` and `controlled_copy`.

**Does not build:** vocabularies and the agent policy (PR-10).

**Prerequisites:** PR-8, groups in the sign-in claims, and ADR-114's match key if a KB takes its
types from kinds (a KB taking them from a property does not need it). O11 and O12 settled.

**Data:** per-KB type source and per-type policies; per-document added acts; the revision's source
kind (`frozen | external`). The type and template columns from PR-4 are filled. No migration.

**Methods and errors:** `kb/review.set_policy` gains type policies; `kb/review.accept`;
`kb/review.in_force`. Refusals add `controlled_copy_mismatch` and the kinds O12 names for an unmet
performer or order.

**Tests:** C12's type, distinct-people, performer, `in_force_on_approval`, external document,
controlled copy, record and `in_force` cases, and: an edit by an agent session on P's key puts P in
the author set, so P's approval is refused even when P is listed.

**Mutants:** the stricter-of-two rule replaced by the new type alone; a per-document act removable;
the group performer satisfied by a named member; the uploader counted towards `accept`; the
controlled copy accepted before entry into force.

**Size:** L. **Independent review:** yes (the approval policy).

### PR-10. Vocabularies and the agent policy

**Builds:** C11 (the vocabulary node named in settings, read with mae-org; its approved revision as
the source of allowed values; the check at request and at approve; the vocabulary node's type with
the owner as approver) and C9 (the deployment's assessment act, recorded through the local operator
CLI by the person local configuration designates, and chained; `agents_not_assessed` on every agent
write path to a review-enabled KB; the KB owner's ceiling `none | read_only | read_write`, starting
at `none`; P's grants with a fresh second factor, 7 days by default, capped by the operator at most
30; every agent request checked against P's current rights).

**Does not build:** anything for E2E KBs.

**Prerequisites:** PR-9 (the vocabulary node is a reviewed type) and PR-8 (grants need freshness).
O9 and O16 settled.

**Data:** the vocabulary node id; the assessment act; ceilings and grants with their expiry. No
migration.

**Errors:** `vocabulary_violation` (+node, field, value), `agents_not_assessed`, and the kinds O12
names for a ceiling or grant refusal.

**Tests:** C12's vocabulary and agent cases, and: the assessment act is unreachable from every
network method, MCP tool and Scheme call (a scan); every agent write path (`sync/update`, `/ws`,
`kb/node_update`, the dialer relay) is refused before the act, one test per path.

**Mutants:** the vocabulary check skipped at approve; an unapproved vocabulary revision used; one
agent write path left ungated; the ceiling or the grant expiry not checked; P's current rights not
re-read.

**Size:** M. **Independent review:** yes (the agent's own authority, principle #16).

### Open before building

Each item is a gap or a disagreement between ADRs. It is not resolved here; the PR it blocks is
named.

- **O1. The `attachments` map and existing digests (PR-3).** ADR-115 D4 adds the map to
  `MaterializedNode::digest`, to the history content and to the seed `plan_hash`. The history
  content encoding (`maenode/v1`) writes a presence flag for every optional field, so it cannot take
  a new field without changing every encoding, and stored content is accepted only in its one
  encoding (ADR-116 D3). Decide whether an empty map leaves the digest unchanged (as `org_header`
  does) and how the history encoding is versioned so existing entries still verify.
- **Decided 2026-11-16 (O2):** ADR-113 B5 governs. A revision's attachments are held until B5's
  owner-only, audited deletion after the retention floor, and that deletion releases the revision's
  hold on the bytes; nothing else releases it. ADR-115 D5 is amended to say so in PR-6.
- **O2. Revision attachments: kept for ever, or deletable (PR-6, PR-7).** ADR-115 D5 says a
  revision's references are never released because a revision record is never deleted. ADR-113 B5
  lets an owner delete a revision's attachment after a retention period. Decide which governs, and
  that B5 deletion releases the revision's hold on the bytes rather than the file itself.
- **Decided 2026-11-16 (O3):** one upload path. Every file streams through ADR-115's blob route
  (`POST /kb/<kb>/blobs`, its digest check, quota and sniffing); attaching it to a revision is a
  separate call naming the hash and the kind, where ADR-113's rules apply (write-once, approver,
  person, state). One digest carrier and one refusal kind: ADR-115's. A node can hold any number of
  attachments by name and a revision up to its kinds; both attach by hash.
- **O3. Two upload contracts (PR-1, PR-6).** ADR-115: `POST /kb/<kb>/blobs`, a `Content-Digest`
  header, refusal `blob_hash_mismatch`. ADR-113: `PUT /kb/<kb>/revisions/<rev>/attachments/<kind>`,
  an `expected_sha256` field, refusal `upload_digest_mismatch`. Decide one digest carrier and one
  refusal kind, and whether a revision attachment is uploaded as a blob and then bound, or streamed
  to the revision route.
- **O4. The PDF media type (PR-1, PR-6).** ADR-115 stores and serves anything off its image
  allowlist as `application/octet-stream`; B2 requires `application/pdf`. Decide whether
  `application/pdf` becomes a stored type, served only as a download.
- **O5. The bin, and purge (PR-3, PR-5).** D5 (delete to the trash, purge) and ADR-115 D5 (nodes in
  the bin) refer to a node bin and a purge the daemon does not have; deletion today is
  `remove_node` on the collection. A design, or a mapping onto what exists, is needed.
- **O6. Holds (PR-3).** ADR-115 D5 and ADR-116 D5 each name operator holds; neither is built.
  Decide that they are one table and one CLI, and which PR builds it (this sequence assumes PR-3).
- **Decided 2026-11-25 by the build lead (O7):** dropped. ADR-115 P1 deduplicates per KB only, so
  there is no cross-KB binding path for the test to exercise.
- **O7. The ADR-115 test on cross-KB bytes (PR-1).** "An upload of bytes another KB holds is read
  and verified in full before binding" describes a cross-KB deduplication path that ADR-115 D1
  rejects. Restate or drop it.
- **Decided 2026-11-25 by the build lead (O8):** both. A revision holds its own copy of the frozen
  source (hub-local, plaintext; review refuses E2E), with D2's unkeyed `source_sha256`, and it
  references the ADR-116 history version cut at the freeze, `(node, seq)`. That version has a new
  kind, `review_freeze`, which is always written (even when its content repeats the previous
  version's) and never pruned (ADR-116 D5). Reason: revisions survive purge and are the
  document-control record, while history may be pruned and its content hash is keyed. As built
  (PR-4): the frozen source is ADR-116's canonical `maenode/v1` encoding of the materialized node,
  the fields `KbNodeDoc::version` digests, stored once per KB under its sha256 in
  `kb_review_sources`; the freeze reads the content, checks the version, reads the WAL high-water
  mark and cuts the history version under the document's replace gate and entry lock, so all four
  describe one state (A2).
- **O8. Where the frozen source lives, and its hash (PR-4).** ADR-116 D2.3 cuts a history version at
  a freeze but defines no version kind for it, and its content hash is keyed while D2's
  `source_sha256` is not. Decide whether a revision references the history entry `(node, seq)` or
  holds its own copy, and the kind of that version.
- **Decided 2026-11-16 (O9):** native MAE sessions stay agents; native IdP sign-in (ADR-111 P4)
  is built **before** PR-4, so a person reaches their review-enabled KBs from native MAE as a person.
- **Closed by Amendment 4, E5 (O9):** browser and native IdP sign-in are both in from the start; the
  earlier "native first, before PR-4" decision is replaced, and owner administration goes over HTTPS.
- **O9. Native sessions are agents (PR-4, PR-8, PR-10).** Under ADR-098 Amendment 1 C3, a person
  using native MAE counts as an agent. With C9, a review-enabled KB at the default ceiling `none`
  then refuses that person's reads and writes from native MAE. C4 requires a fresh `auth_time` for
  an owner's membership and list changes, which today go over the mutual-TLS collab path, which
  has no `auth_time`. D8 places `kb/review.*` on the OAuth listener, while `kb/history.*` is on the
  collab handler only. Confirm these consequences, and name the path for owner administration of
  a review-enabled KB.
- **Closed by Amendment 4, E4 and E9 (O10):** `kb/review.delete_attachment`,
  `kb/review.annul_attachment`, and the period as `attachment_retention_days` on `set_policy`; the
  import is the operator CLI `mae-daemon kb import`, never a network method.
- **O10. Unnamed methods (PR-7).** B5's attachment deletion and retention period, and B6's import,
  have no method in D8. B6 is "an owner act", while A4's import is operator-only, through the CLI.
  Name them, and say whether B6 is a network method (then C4 applies) or a CLI one.
- **Closed by Amendment 4, E6 (O11):** review acts and uploads go ahead before #727; unsigned content
  ops are counted during the pilot and `require_signed_content_ops` is switched on after the first
  production signing.
- **O11. Writes over IdP sessions (PR-1, PR-4).** ADR-098 Amendment 1 C0 says HTTPS writes wait for
  hub signature verification (#727). This ADR needs IdP sessions to act (B3, B7, C4), and ADR-115
  uploads need `Edit` on the same listener. State that review acts and blob uploads, which are not
  CRDT content writes, are allowed before #727, or that they wait.
- **Closed by Amendment 4, E11 (O12):** every kind is in E11's table; a ceiling or grant refusal is
  ADR-118's.
- **O12. Unnamed refusal kinds (PR-7, PR-9, PR-10).** None is defined for: a KB retention period
  below the floor, deletion before the period, an import overlapping existing revisions, an unmet
  performer or order on `publish` or `accept`, a ceiling or a grant refusal.
- **Decided 2026-11-25 (O13):** only the requester uploads `rendered_pdf`, as D6 says. Anyone
  else is refused `role_forbidden`. It is a recorded act, not a controlled one (no second factor, E8).
- **Decided 2026-11-16 (O14):** mutant lists move into the repository only after a confidentiality
  review of each list, and after a review of whether the harness should become proper tooling (a
  Rust runner over declared lists, or an existing tool) rather than the provisional scripts. That
  review is its own item before PR-1. The review is done: no list leaks anything, after small edits.
  The harness becomes `tools/mutate`, a standalone Rust crate in the style of `tools/audit-metrics`,
  reading declared lists from `mutants/<area>.toml`. Each entry carries an id, a runner, the test
  filter that must fail, and one or more exact find/replace edits. `--since <ref>` selects by
  files touched. The tool restores files left mutated by a killed run, and counts a killed build as
  no result. CI runs `--check` (anchors still match) on every PR, and the full run nightly or
  on a label. Each PR commits its own entries. Cost is a design requirement, not a tuning detail:
  the provisional runners spent about 3.5 minutes per mutant on work no verdict needed. So the tool
  prints and records each result the moment it is known, and resumes from that record. Each mutant
  names only the test targets and the filter that hold its guarding tests. The first failing test
  ends that mutant's run. Compile errors and killed builds are reported apart from survivors. Each
  run reports its time per mutant, so a slow list is visible.
- **O14. Where mutants are listed.** The repository has no committed mutant list or runner. One is
  needed before PR-1, so each PR can add its entries.
- **O15. Binding an unknown hash (PR-3).** ADR-115 D5 says binding takes the per-KB lock, and
  binding happens inside ordinary CRDT updates on several paths. Decide whether an update that binds
  a hash this KB does not hold is refused or accepted and rendered `Missing`, and whether a
  hub-local check on a CRDT update is acceptable for a map mesh peers also replicate (ADR-115 D8).
- **O16. One agent or all of P's agents (PR-10).** An agent signs with P's key, so the daemon cannot
  tell one of P's agents from another: a C9 grant can only be per `(KB, P)`. Confirm.
- **Decided by the owner 2026-11-25 (O17): the switch stays refused.** A KB that holds any
  publication-review revision, in any state, cannot be switched to E2E (`revisions_hold_plaintext`);
  ADR-116 Amendment 1's history refusal (`history_holds_plaintext`) stands beside it. Revisions are
  never deleted (E7), so for such a KB the refusal is permanent. A KB that needs E2E is created
  encrypted from the start. Re-encrypting revisions at the switch is not designed.
  - **Where it is enforced.** In the write itself: `DocStore::apply_update` and `replace_doc`
    (`share_doc`, `restore_doc`) check every write to a `kbc:` document on the state it would leave,
    under the document's locks (`daemon/src/doc_store_e2e_switch.rs`). Every path that writes a
    collection goes through them: `kb/collection_op` and the other methods that persist a
    collection, `sync/update`, `sync/share`, `kb/share`, a mesh peer's update (the dialer), the
    legacy-collection migration, seeding, a checkpoint import, the control socket and `anchor_cli`.
    PR-4 first built it on `kb/collection_op` alone; its review found the dialer applying a peer's
    flip with no check. A write is checked in full only when it changes what the reading depends on
    (the op-log, the display flag, the owner), which a deep observer on the collection reports,
    including blocks a later update integrates from pending; any other collection write cannot switch
    the KB and is not decoded.
  - **The anchor.** The signed op-log reads as E2E only under the KB's content anchor, which is
    stored outside the collection. While it is unknown, an owner-signed `SetEncryption` without the
    display flag reads as plaintext and is admitted; recording the anchor afterwards would switch the
    KB at no write. So both registrations, a mesh join's (`set_kb_anchor`) and an owner's or the
    operator's (`record_kb_anchor_if_absent`), meet the same check under the same switch gate: an
    anchor that would make a KB holding revisions or history read as E2E is refused, and the KB
    stays unanchored and plaintext until its plaintext is dealt with.
  - **A refused peer update.** A mesh peer's update that would switch the KB is refused whole: none
    of it is logged or applied, including any other change it carries, and the refusal is logged and
    counted (`DocStore::e2e_switches_refused`; the warning is rate-limited to one a minute per KB).
    The replica's collection then stops converging with that peer's until the KB is dealt with. That
    is the price of not leaving plaintext readable on a daemon that must hold none (ADR-037);
    half-applying the update would break the CRDT instead. E2E latches in the signed log, so the peer
    never offers anything else: the dialer ends that session terminally at the first refusal, on a
    live push or a join's pull, rather than re-pulling and re-refusing it on every reconnect.
  - **A request racing a switch.** `kb/review.request` takes the KB's switch gate, the one every
    collection write takes, from a re-check that the KB is still plaintext through its freezes and its
    commit. A switch therefore either lands first, and the request is refused `e2e_unsupported`, or
    waits and then sees the request's revisions and is refused.
- **O17. A review-enabled KB switched to E2E.** *Decided above (2026-11-25).*
- **Decided 2026-11-25 (O19):** under `approval_record: signed_pdf`, entry into force waits for the
  signed PDF of every member (Amendment 4, E3; refusal `signed_pdf_required`).
- **O20. Scheduled entry into force (Amendment 4, E9).** `effective_at` may not be in the future.
  Decide whether a future date is accepted, and what moves the published pointer at that time.
- **O21. The IdP's real `amr` and `auth_time` (Amendment 4, E8).** Check, against a staging instance
  of the deployment's IdP, that its access tokens for the daemon's audience carry `auth_time` and an
  `amr` array, which values a password-plus-second-factor sign-in and a password-only sign-in each
  produce, and that a `max_age` or `prompt=login` authorization moves `auth_time`. E8's rule is not
  relied on before this check.
  - Measured so far, in a rehearsal of the deployment's IdP: a refresh does not re-evaluate the
    application's policies or the second factor; refreshed tokens are re-issued with recomputed
    group claims, so removing a person from a group takes effect within one refresh; and a refreshed
    ID token comes back without `amr`. So the step-up proof can come only from a fresh
    authorization, as E8 requires, and a refreshed token fails check 3 (`mfa_required`), which is
    the intended outcome. Whether that IdP's *access* tokens carry `amr` and `auth_time` at all is
    still to be measured.
  - **Answered (2026-11-26, PR-8).** Measured against authentik 2026.8.5 in a rehearsal of the
    deployment's IdP:
    - **The access token for the daemon's audience carries the claims.** After a password and
      TOTP sign-in it holds `amr: ["pwd", "mfa"]` (an array) and an integer `auth_time`, as does
      the ID token.
    - **`acr` is useless here.** It is a fixed provider default, the same whatever the factors,
      which confirms E8's decision not to consult it.
    - **A password-only sign-in never reaches the daemon.** The flow stops at the second-factor
      stage, so no token is minted without it.
    - **A refresh keeps the original `amr` and `auth_time`.** So the window refuses a refreshed
      token once it is older than `W`, as E8 intends.
    - **`max_age=0` is ignored.** That IdP treats 0 as absent, so a client must send `max_age=1`,
      never 0.
    - **`prompt=login` re-authenticates only once per IdP session.** A client must not rely on it.
    - **With the provider's authentication flow allowing a signed-in user, `max_age=1` past its
      age re-runs password and TOTP, and `auth_time` moves.** Under a flow that admits only
      signed-out users, the same request answered 404, so step-up needs the provider's flow set to
      allow it.
    - **A failed step-up (a wrong TOTP) issues no code and leaves the old session signed in.**

    So E8's rule stands as written, with `accepted_amr = ["mfa"]` and no `acr`, and PR-8 builds it.

    The browser client's server, relaying an act:
    - steps up with `max_age=1` immediately before the act;
    - checks that the new token's `auth_time` moved and that its `sub` is the user it started with;
    - treats "no code" as "still not fresh", never as a sign-out;
    - on `reauthentication_required`, steps up again.

    The daemon never trusts the step-up itself. It judges only the verified token's `amr` and
    `auth_time`, and its principal is that token's own `(iss, sub)` binding. So a different
    account that re-authenticates is a different principal.

    **What PR-8 covers, as built.**
    - **The acts.** The controlled acts are `approve`, `enter_into_force` and `attach_signed_pdf`
      (`accept` and `controlled_copy` come with PR-9). The owner's review administration is
      `set_policy` and `set_code`. Each is covered on a KB whose policy has
      `approval_requires_mfa`.
    - **The switch.** Switching that requirement on or off is itself covered. Switching it on
      makes the owner show the factor first, so it cannot be switched on while the operator
      accepts none.
    - **ADR-117 D6.** Its "always" for administrative acts applies to the methods it adds
      (`kb/membership.submit` and the rest), none of which exists yet.
    - **When a change binds.** A policy change binds the acts that reach their own check after it
      commits. An act whose check ran on the policy before the change completes under that policy,
      the same rule the approver lists already follow.
    - **O24, decided** *(owner, 2026-11-27)*: `derogate`, which ends a document's force, and
      `annul_attachment`, which can undo a signed PDF, need the factor too, on the same terms.
- **O24. `derogate` and `annul_attachment` under E8 (PR-8).** *Closed (owner, 2026-11-27):* both
  require a recent second factor on a KB with `approval_requires_mfa`, and record it.
- **O22. Deleting drafts and mistakes (Amendment 4, E7).** Its own ADR, not this one.
- **O23. A session with no absolute lifetime (Amendment 4, E8).** The same rehearsal measured that
  each refresh resets the IdP session's idle lifetime, with no absolute cap, so a session refreshed
  often enough never ends. E8 is unaffected, since controlled acts need a fresh authorization. The
  general question, whether the daemon or the browser client's server enforces an absolute session
  lifetime, belongs to ADR-111's session rules.
- **O18. Incremental backup.** ADR-115 D1 says an incremental copy of the immutable blob files is
  exact; `mae-daemon backup` writes one archive each run. Either extend the format or narrow the
  claim (PR-1).

## Consequences

- A reader's view of a controlled KB stops being the live working copy. A KB with no review policy
  is unaffected: `view` defaults to `"working"`.
- The daemon gains durable state that mesh peers do not have. Replicating it waits on
  member-signed operations; until then a published revision exists on the hub that approved it.
- `apply_update` gains a principal, which every caller must supply. That is a change to the write
  path, reviewed as one.
- Attachments add a binary store with its own cap to the resource budget (ADR-109).

## Rejected

- **Revisions as CRDT state.** A revision would converge like any other edit, which is the opposite
  of frozen, and V3's checks would rest on data a peer cannot verify yet.
- **Approval at the moment of approve, not at request.** The approver would sign off on text that
  can change between reading it and approving it.
- **"Author" as the requester only.** A co-author who did not file the request could approve their
  own work, which V3 forbids.
- **A wall-clock author window** (Amendment 1, A2). A clock stepping back, or an edit in the same
  millisecond as the freeze, would drop an author.
- **Seeded pages as unreviewed drafts** (Amendment 1, A4). The reader would serve nothing until
  every page of an already-reviewed source was approved again.
