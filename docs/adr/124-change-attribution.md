# ADR-124: Who made a change: an agent, an attested person, or unattested

**Status:** Accepted (design), 2026-12-07; proposed 2026-12-05. The owner decided its three open
questions on 2026-12-07. Nothing here is built; every rule below, including each test it names,
describes what the phases (A1–A5) will build.
**Amends:** ADR-036 (signed content ops: a v2 header), ADR-118 (an agent's key reaches every agent
surface, not only the HTTPS listener), ADR-120 (the activity record's `agent` principal is filled
from a verified class), ADR-113 (per-kind `require-attested` and a hard `forbid-self-approval`).
**Relates to:** ADR-116 (checkpoints are what a person attests, and its hash chain carries the
class), ADR-098 (the member key, and who counts as a person), ADR-105 (signature-bound KB ids),
ADR-023 (the epoch fence), ADR-107 and ADR-115 (rebirth and attachments are write paths), ADR-123
(evidence carries the class, so requirements can read it), CLAUDE.md principles #14 and #16.
**Depends on:** #727 (the hub verifies every op signature) for any class recorded from a peer.

## Context

A team that must show who wrote and who approved a controlled document now works beside AI agents.
It has to tell an agent's change from a person's, and a missing answer must not read as "a person
did it".

**The fact that settles the design.** MAE's signing identity is a software Ed25519 seed in a 0600
file under the user's account (`~/.local/share/mae/collab/id_ed25519`). Any process running as that
user can read it: an agent harness, a shell-tier tool, a script. So no attribution built on that key
alone can tell the person from an agent on the same account. Adding an "actor" field to an op signed
by that key would be a label the agent can sign as easily as the person.

**What published practice does** (sources under *Prior art*). The products surveyed either ask the
agent to report itself or make it impossible for the agent to act as the person. None of them infers
authorship from content.
- **Declared** schemes (Agent Trace, git-ai notes, the Linux kernel's `Assisted-by:` trailer, Tiptap
  tracked changes) are as honest as the least honest agent, and default an unreported change to
  human.
- **Structural** schemes come in two forms:
  - **(A) A separate credential.** The agent signs with its own key, under a delegation from the
    person. Examples: GitHub's cloud agent signing its own commits, Entra Agent ID, and RFC 8693
    `act`, where effective permission is the agent's grant intersected with the person's role.
  - **(B) A presence proof bound to the payload.** "A person approved *this*" is a signature an agent
    cannot produce. Examples: AP2 human-present mandates, and a WebAuthn assertion whose challenge
    is the data.
- Entra's own known issues show the remaining trap: a structural identity still leaks at the audit
  layer when the log is not typed end to end.

## Decision

### D1. Three classes, typed end to end, defaulting to the weakest

Every content op, and every revision built from ops, carries one **attribution class**:

| Class | Proof | Says |
|---|---|---|
| `agent` | Signed by an **agent key** under a valid delegation from a member (D2) | An agent made this, for that person |
| `attested` | A **presence-bound signature** over the revision's attestation payload, from an authenticator registered to the person (D3) | That person saw exactly this revision, and the change from the last attested one, and confirmed it, present |
| `unattested` | A device-key signature only | Accountable to the key's member, but **possibly an agent** |

- `unattested` is the default and the floor. An op signed under `maecontent/v1` is `unattested`
  forever: nothing can relabel it.
- The class is computed by verification, never read from a field the signer chose.
- The class lives in signed or hash-chained records only: the op itself, the ADR-116 version chain,
  the ADR-113 review chain. It is never a mutable column that a later write could carry forward.
- It is carried, unchanged, through every record that holds the change: the editor record, version
  history, the review chain, the activity record (ADR-120) and exports. A record that cannot say the
  class says `unattested`.

### D2. `agent`: an agent key under a person-signed delegation

- **One key per agent surface.** Each agent surface has its own Ed25519 key, never the person's:
  MAE's MCP server per connected client, `mae-agent`, and the embedded agent.
- **The agent's identifier is ADR-118's `agent:<id>`.** The daemon's agent table binds each id to
  its key fingerprint. One identifier format serves both the HTTPS tokens of ADR-118 and the signed
  content ops of this ADR, so the activity record never has to reconcile two.
- **A delegation** (`maedelegation/v1`, its own domain tag) is signed once by the person's member
  key (ADR-098). Its signed bytes, NUL-framed like `maecontent/v1`, carry:
  - the agent key's fingerprint and the person's member fingerprint;
  - the hub id and the KBs it covers, as ADR-105 `kb_id`s named one by one (never names), so it
    cannot replay onto another daemon or a same-named KB;
  - `not_after`, no later than the deployment's maximum lifetime after `issued_at` (D2's settings);
  - a nonce and `issued_at`.
- **Delegations are bounded and visible.** A member may hold at most the deployment's cap of live
  delegations. Every live delegation is listed, and revocable, on a person-session surface.
- **The bounds are the operator's, set per deployment** in `daemon.toml`:
  - `[attribution] delegation_default_days`, the lifetime a client proposes when it asks the person
    to sign one (default 30);
  - `delegation_max_days`, the longest `not_after` the daemon accepts (default 90);
  - `max_live_delegations` (default 8).

  The daemon enforces the maximum and the cap; the default is what a client offers. These bound the
  agent's authority, so, by principle #16, they live in the operator's file and have no option,
  command or tool an agent can reach. The daemon refuses to start with a default above the maximum,
  or with a zero cap or lifetime.
- **Revocation.** A signed `RevokeDelegation` op revokes a delegation.
- **Validity is judged when the daemon accepts the op**, against the daemon's own clock for
  `not_after` and against the revocations the daemon has already seen. An agent op received after
  the daemon has seen its delegation revoked is refused, whatever its `base_sv` or `issued_at` says.
  `issued_at` is not a security boundary, exactly as `content_op.rs` already states for content ops.
  A peer that relays an op judges it by when it first received it, and records that time.
- **The agent op carries the delegator's epoch** (ADR-023), and is fenced exactly as the
  delegator's own op would be.
- **`maecontent/v2`** is v1's fields plus the SHA-256 of a delegation, a fixed 32-byte field. It is
  a new domain tag, verified beside v1, never an edit of v1's canonical bytes (`content_op.rs`'s
  `@ai-caution`). Stripping a v2 op to v1 changes the signed bytes, so the result does not verify.
- **Authorization** is the delegation intersected with the person's role at the op's causal
  position. A delegation never grants more than its person holds, and dies with the person's
  membership. An op is refused as a non-member op when:
  - it is signed by an agent key without a valid delegation;
  - its delegation was not signed by a member;
  - its delegation has expired or been revoked;
  - its delegation does not name the op's KB;
  - its delegation hash matches no delegation. Such an op is refused, not downgraded.

### D3. `attested`: a presence-bound signature over a revision

**What is attested** is a revision, not a keystroke: an ADR-116 checkpoint or an ADR-113 review
request.

**The payload** is `maeattest/v1`, NUL-framed, fixed-length fields where a field is a hash:
- the domain tag `maeattest/v1`;
- the hub id, the KB's `kb_id` (ADR-105) and the node id;
- the revision id;
- the hash of the previous revision in the ADR-116 chain;
- `prev_attested`, the hash of the last attested revision of this node (zero if none);
- the hash of the **whole materialized node**: title, kind, TODO state, priority, aliases,
  properties, body, links, and the attachment name-to-hash map;
- `agent_share`: the number of ops since `prev_attested` that are `agent`, and the total number.

The WebAuthn challenge is the SHA-256 of the payload. A test vector pins the encoding.

A challenge derived from the payload, rather than a fresh nonce, is safe only because the payload is
unique to the revision: it names the node, the revision and both predecessors. An assertion for one
revision therefore cannot be replayed onto another node, another KB, or the same text re-proposed
later. Replaying it onto the same revision changes nothing.

**Who computes the hash.** The daemon computes the payload itself, from its own store. The client
recomputes it from the content it displays, and refuses to start the ceremony if the two differ. The
daemon never accepts a hash supplied by the client.

**The verifier checks, and refuses on any failure:**
- `clientDataJSON` parsed strictly: duplicate keys refused; `type` is `webauthn.get`; the challenge
  equals the base64url of the expected hash exactly, with no padding; `crossOrigin` is false or
  absent; `topOrigin` is absent;
- the origin is on the deployment's allowlist;
- `rpIdHash` is the SHA-256 of the RP id;
- the flags have **both UP and UV** set; BE and BS are recorded with the assertion;
- the credential id is in the daemon's credential table, which maps it to a member fingerprint;
  that member is the person, is still a member, and the `userHandle` matches;
- the signature is over `authenticatorData ‖ SHA-256(clientDataJSON)`, by the COSE public key stored
  at registration, with the algorithm pinned there; the allowlist is ES256 and EdDSA only;
- the signature counter: a credential registered as hardware must report a counter greater than the
  last one seen. Equal or lower is refused and raises an alert, since it suggests a cloned
  authenticator. A counter of 0 is accepted only from a credential that is backup-eligible (synced).

**The method is the deployment's: a fresh second-factor sign-in at the identity provider, or
WebAuthn.** Attesting is an approval act (publishing, a review request), never a per-edit step:
ordinary ops keep their device-key signature (D1). `[attribution] attestation_methods` in
`daemon.toml` names the methods that make a revision `attested`; it is the operator's, out of the
agent's reach (principle #16). Every attestation records its method, so a reader, a verifier or a
later, stricter deployment can tell them apart.

*IdP step-up (`idp-step-up`).* The person signs in again at the deployment's OIDC provider with
their second factor (for example TOTP), and the provider's **signed ID token** is the attestation:
- the daemon issues a single-use challenge bound to the payload hash, the person's principal and the
  session, and the client sends the person to the provider with `prompt=login`, `max_age=0` and
  `nonce` = base64url(SHA-256(`maeattest-nonce/v1` ‖ payload hash ‖ challenge id));
- the provider echoes the nonce inside the ID token it signs, so the provider's own signature binds
  the person, a fresh sign-in and this exact revision. Anyone holding the provider's public key can
  check it later; it does not rest on the daemon's word;
- the verifier refuses unless:
  - the token's signature verifies under the provider's key, which is recorded with the attestation
    because providers rotate keys;
  - `iss` and `aud` are the deployment's;
  - `nonce` equals the expected value exactly;
  - `sub` is bound to the attesting member (ADR-098's binding);
  - `amr` contains every value of `[oauth] second_factor_amr`, which must be set for this method:
    the daemon refuses to start with the method enabled and the list empty or holding only `pwd`;
  - `auth_time` is at or after the challenge's issue time and not after now. A sign-in from before
    the request, however recent, is refused;
  - the challenge is unexpired and unused.

What it gives up against hardware WebAuthn, stated so nobody reads more into it:
- **The provider is trusted.** It could mint such a token. That is the same trust every sign-in
  already places in it.
- **A TOTP code can be relayed or phished, and the provider cannot say where its seed lives.** A
  seed kept in a password manager on the same workstation as an agent is as weak as a synced
  passkey (D6). Keeping the seed on a separate device is a policy, recorded, not enforced.
- **The provider's page does not show the change.** The person sees it only in MAE's page, as with
  WebAuthn, whose authenticator does not show it either.

Before relying on it, a deployment confirms with a test account that its provider's sign-in flow
runs the second-factor stage on a forced re-login, and that `amr` then carries the required value.
For authentik, the source shows `nonce` copied into the ID token, `prompt=login` and `max_age=0`
forcing a new login event, and `amr` taking `mfa` from that event's validated device.

*WebAuthn (`webauthn`, `webauthn-hardware`).* As specified above. `webauthn-hardware` admits only
authenticators that registration established as hardware.

**Registration** happens under a fresh second-factor session (ADR-113's checker). That proves the
person's second factor was present at the session, not that the person drove the page. For kinds
that require attestation, the authenticator must be **hardware**, which registration can only
establish from a verified attestation statement:
- the `none` and self-attestation formats are refused;
- the chain is verified to a vendor root, with revocation checked;
- the AAGUID is on the deployment's allowlist;
- a virtual authenticator, or any authenticator without a verifiable attestation, fails.

Under `webauthn-hardware`, a synced platform passkey can attest only for kinds that do not require
attestation.

**A revision's class** is the weakest class among the ops since `prev_attested`, computed over the
signed ADR-116 chain. Attesting a revision raises it to `attested`; its ops keep their own class in
history, so an `agent` op stays `agent`. The prompt shows the exact change since `prev_attested` and
the agents' share, because the signature says "I saw this", not "I typed this". The share is in the
signed payload, so a reader of an `attested` revision can see how much of it an agent wrote.

**Restored content is new content.** Rollback, `kb_restore`, rebirth (ADR-107), reimport and any
other path that writes content without signed ops produce a new revision whose class is `unattested`
until a fresh assertion over its own payload. A restored revision never inherits the class of the
revision it was copied from.

### D4. The class is recorded wherever the change is

- The editor record (`doc_editors`) stores the class per op.
- Each version-history entry stores the class of its revision, inside its hash chain.
- The review chain stores the class of the revision under review and of each approval.
- The activity record's `agent` principal is filled from a verified D2 class: `id` is
  `agent:<id>` (D2), and `on_behalf_of` is the person.
- Every write path gets a typed class. A test enumerates them: rollback, manifest, `kb_restore`,
  rebirth and compaction (ADR-107), daemon-side writers, reimport, and attachments (ADR-115). A path
  the test does not know fails it, and the default for an untyped path is `unattested`.

### D5. Policy reads the class, never a label

- **Per kind, opt-in, in ADR-113's review policy:**
  - `require-attested`: a revision of that kind is publishable only when its class is `attested`.
    Agents may still propose to such a kind, as suggestions a person accepts and then attests.
  - `forbid-self-approval`, a hard rule. An approver's **resolved person** must differ from every
    author's resolved person since the last approved revision. This reverses the existing soft
    block only for kinds that set it.
    *(As built, KB-wide first: the review policy's `forbid_self_approval`, set through
    `kb/review.set_policy` by the owner only. It refuses an author, and a revision whose authors
    are unknown, with `author_cannot_approve` whatever is acknowledged, and `data` says so
    (`acknowledgeable: false`, `policy: "forbid_self_approval"`). It is read live at the act.
    Resolved persons, and per-kind scope, wait for A4.)*
- **The resolved person** is the ADR-098 member, never the device key:
  - an `unattested` op resolves to the member that owns its device key, so every device key of one
    member is the same person;
  - an `agent` op resolves to its delegator, so an agent acting for P cannot make P eligible to
    approve P's own change;
  - an `attested` revision resolves to the attesting member.
- **The author set** is the union of every resolved person since the last approved revision:
  - a revision with agent ops for P and for Q bars both P and Q;
  - a member removed since stays in the set;
  - a rollback or restore carries the authors of the restored content into the set, so restoring an
    earlier revision cannot reset the window.
- ADR-113 already refuses an agent principal as an approver (`agent_forbidden`). An approval of a
  `require-attested` kind must itself be attested.

### D6. What this does not prove (stated, so nobody reads more into it)

- **`agent` is honest-agent attribution.** An agent that can read the person's device key can sign
  as `unattested` instead, and has no reason to forge `agent`. So the presence of `agent` proves an
  agent, and its absence proves nothing. That is why `unattested` means "possibly an agent".
- **A delegation signed with a stolen key is accepted by design.** Today the member key is the
  software key on the person's account (ADR-098 has not landed), so an agent that reads it can sign
  itself a delegation. That yields only `agent`, bounded by the person's role, by the live-delegation
  cap, and by its visibility on the person's surface. Revoking it still needs the member key.
- **What stops an agent reaching `attested`** is the authenticator's user verification and the
  physical gesture, and nothing else. An agent able to drive the person's browser can open the page
  and request the ceremony. A synced passkey reachable from an unlocked password manager weakens that
  barrier, which is the case for requiring hardware (open question 1).
- **Making `agent` structural on a workstation** needs the agent to run where it cannot read the
  person's key: a container (SECURITY.md already recommends one), another OS user, or a person key
  held in an OS keystore or hardware token.
- **Rubber-stamping.** A person who attests whatever an agent produced, unread, is not caught by any
  signature. The bounds are:
  - the payload-bound prompt, which shows the change and the agents' share;
  - separation of author and approver;
  - sampling by the reviewing team.
- **Collusion between two people is out of scope.** If P's agent writes and Q approves, the rule is
  satisfied: Q is a different person. Two accounts acting together, or one person holding two, are
  what the two-person rule assumes away, here as everywhere.
- **Peers.** Until the hub verifies every op signature (#727), a class is recorded only where the
  signature was verified. An op relayed unverified is `unattested`.

### D7. Requirements can read it (ADR-123)

A snapshot assembler projects each revision's class, authors and approvals into evidence objects. A
requirement is then a formula, decided with a certificate. For example: every approved revision of
a gating kind is `attested`, by a person who is none of its authors.

## Prior art

Read 2026-12-05. The product descriptions are as their vendors publish them; this ADR did not test
them.

- Declared: Agent Trace (github.com/cursor/agent-trace), git-ai authorship notes, the Linux kernel's
  coding-assistant policy (`Assisted-by:`; an assistant may never add `Signed-off-by`), and Tiptap
  tracked changes and its AI toolkit. Google Docs' Gemini suggestions lose provenance on accept.
- Structural, separate credential:
  - GitHub's cloud agent: commits authored by the agent and signed by GitHub (changelog
    2026-04-03), each linked to its session log;
  - Microsoft Entra Agent ID and its on-behalf-of flow (effective permission is the grant
    intersected with the user's roles). Its known-issues page reports audit logs not yet
    separating agents;
  - RFC 8693 `act`.
- Structural, presence bound to payload: AP2 and Verifiable Intent (FIDO), WebAuthn assertions over
  application data, and hardware keys signing a payload on touch.
- C2PA content credentials: a signed declaration by the generating tool, aimed at media.

## Consequences

- An agent's work is visible as such wherever it is made honestly, and a person's confirmation is a
  proof rather than a claim.
- A kind that requires attestation slows publication to the pace of a person's authenticator
  gesture per revision. That is the point, and the cost.
- Two content-op formats are verified side by side indefinitely.
- Every agent surface needs key management: generating the key, the person signing the delegation,
  rotation and revocation.
- The daemon holds two new tables: agent id to key fingerprint, and credential id to member and COSE
  key.

## Rejected

- **Detecting AI authorship from content.** No product surveyed does it, and it is unfalsifiable.
- **An actor field on the device-key-signed op.** A label the agent can sign.
- **Defaulting an unreported change to "human".** A missing report would become a silent pass.
- **Attesting each op.** Too frequent to be read; attestation is per revision, over its payload.
- **Trusting a login touch as presence.** An agent driving the page can ask for a touch. Only a
  touch bound to the payload counts.
- **A challenge that is the content hash alone.** It replays onto any node or KB holding the same
  text, and onto the same text re-proposed later.

## Phases

| Phase | What |
|---|---|
| A1 | mae-crypto: `Delegation`, `RevokeDelegation`, `maecontent/v2`, `maeattest/v1` and its test vector, `attribution(op, delegations, attestations)`, WebAuthn assertion verification |
| A2 | Editor: a key per agent surface, its delegation, AI- and MCP-originated KB edits signed with it |
| A3 | Daemon: verify v2, the agent and credential tables, record the class in the editor record, history and activity record, enforce delegation ∩ role and the accept-time validity rule |
| A4 | Review: per-kind `require-attested` and hard `forbid-self-approval` |
| A5 | Authenticator registration (verified attestation, AAGUID allowlist) and its routes; the browser ceremony belongs to the web client |

## Adversarial tests (principle #14)

- **Delegations.** Forged, expired, revoked and out-of-scope delegations are refused, and so is a
  delegation signed by a non-member or by a member since removed. A delegation for another hub, or
  for a KB with the same name but another `kb_id`, is refused. An agent op with a valid delegation
  from a person whose role is reader is refused. An op received after its delegation's revocation is
  refused even with a `base_sv` or `issued_at` from before it. With the default settings a member's
  ninth live delegation is refused, and one whose `not_after` is more than 90 days after `issued_at`
  is refused. Under other settings both bounds move with them: the cap and the lifetime are read from
  the configuration, never from a constant.
- **Formats.** A v1 op is never `agent` or `attested`. A v2 op whose delegation hash matches no
  delegation is refused, not downgraded. A v2 op re-tagged as v1 does not verify.
- **Assertions.** Refused: an assertion over another revision's payload; one replayed onto the same
  text in another node, another KB, or a later revision; one whose `prev_attested` is not the last
  attested revision; one with UV clear; one from an unregistered credential; one whose credential's
  member has since been removed; one from a disallowed origin; one of the wrong type; one with
  `crossOrigin` true; a `clientDataJSON` with a duplicate key; one whose algorithm differs from the
  one pinned at registration; a hardware credential whose counter does not increase.
- **IdP step-up.** Refused: a token whose nonce was derived for another revision, node or KB; a
  token signed by a key the provider never published, or with another `iss` or `aud`; a token for
  another `sub`, or for a member since removed; a token whose `amr` lacks a required value, including
  one that carries only `pwd`; a token whose `auth_time` precedes the challenge (a session reused
  rather than a fresh sign-in); a challenge used twice, or after it expires. A revision attested by
  step-up records its method, and a deployment whose `attestation_methods` omits `idp-step-up`
  refuses it. The daemon refuses to start with `idp-step-up` enabled and no second-factor `amr`.
- **Registration.** For a `require-attested` kind, a `none` or self attestation, and a virtual
  authenticator, are refused.
- **The hash.** A client-supplied hash that differs from the daemon's own is refused.
- **Classes.** A revision mixing agent and person ops is `agent` until attested. After attestation
  it is `attested`, its payload carries the agent share, and the agent ops stay `agent` in history.
  Content restored from an attested revision is `unattested`.
- **Self-approval.** Under `forbid-self-approval`, each of these approvers is refused:
  - the delegator of any agent op since the last approval;
  - the member behind a second device key that wrote an op;
  - both delegators of a revision with agent ops for two people;
  - the author of content brought back by a rollback.
- **Write paths.** The enumeration test fails on a new path that has no class.

## Open questions for the owner

1. *Decided 2026-12-07:* attestation uses the IdP step-up (a fresh TOTP sign-in at the provider);
   WebAuthn, hardware-only or not, stays available per deployment (D3).
2. *Decided 2026-12-07:* a delegation lasts 30 days by default and at most 90, both set per
   deployment (D2).
3. *Decided 2026-12-07:* a member may hold 8 live delegations, set per deployment (D2).
