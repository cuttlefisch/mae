//! ADR-036 Amendment 1: the hub verifies every content op it accepts (#727).
//!
//! One check for every path that writes a KB node document — `kb/node_update`
//! and `sync/update` from a session, over every transport that reaches them,
//! and the mesh relay (the dialer) — so no path can verify less than another:
//!
//! 1. **Unsigned** (no `sig`): refused `signature_required` when the store's
//!    policy requires signatures on this transport (always on the mesh; on the
//!    hub once `require_signed_content_ops` is on), else accepted and counted
//!    (F6).
//! 2. **Signature** (F1): `author_pubkey` must hash to `author` and the
//!    signature must verify over D1's canonical bytes, re-bound to the KB and
//!    node the daemon will write — before anything else is read.
//! 3. **Authorship** (F4): an op a session originates is authored by that
//!    session's principal (`not_author`). A mesh peer relays others' ops, so
//!    `Transport::P2p` skips this.
//! 4. **Membership** (F2): the author is an Editor+ member at the op's epoch,
//!    read from the source `kb_access` decides on ([`signed_membership_anchor`]):
//!    the signed op-log on a KB whose log is rooted at a genesis its anchor
//!    signed, the local roster otherwise.
//!
//! Collection documents (`kbc:`, F3) are covered by Amendment 2's manifest
//! ops: on the hub by `verify_manifest_op` and the node-list guard, and on the
//! mesh's live push by [`verify_relayed_manifest_op`] and the same guard
//! (#727 part 3). Not covered: the mesh join snapshot (Amendment 3).

use super::*;
use mae_sync::membership::ValidMember;
use std::collections::BTreeMap;

/// Who handed the daemon a content op.
#[derive(Clone, Copy, Debug)]
pub struct OpSender<'a> {
    /// The session's authenticated principal; `None` for a `none`-mode session.
    pub principal: Option<&'a str>,
    pub transport: Transport,
}

impl<'a> OpSender<'a> {
    /// An op arriving on a session (a client, or a mesh peer on the P2P listener).
    pub fn session(principal: Option<&'a str>, transport: Transport) -> Self {
        Self {
            principal,
            transport,
        }
    }

    /// A mesh peer relaying ops it did not author (the dialer's inbound path).
    pub fn mesh_relay() -> Self {
        Self {
            principal: None,
            transport: Transport::P2p,
        }
    }

    /// F4: the principal every op this sender ORIGINATES must be authored by.
    /// A mesh peer's ops are legitimately someone else's, so it has none.
    ///
    /// @ai-caution: [security] A hub session with no principal skips F4. Only a
    /// session with no identity at all has none: `auth.mode = none`
    /// (`handle_client`, and `PeerIdentity::synthetic`). Every identified
    /// session has one — a key or mTLS peer its fingerprint, a `/ws` bearer
    /// its token subject, psk the shared `psk:<keyid>` (so a psk session's
    /// signed ops are always `not_author`: psk clients do not sign). Such a
    /// session is already loopback-trusted for every KB, so F4 would bound
    /// nothing; signature and membership still apply. Should an identified
    /// session ever reach `principal() == None`, it would pass here AND every
    /// `kb_access` gate — fix that at `PeerIdentity::principal`, not here.
    fn originator(&self) -> Option<&'a str> {
        match self.transport {
            Transport::P2p => None,
            Transport::Hub => self.principal,
        }
    }
}

/// Verify the content op `header` carries for `update` to `(kb_id, node_id)`.
/// `Ok(Some)` is a verified signed op, `Ok(None)` an unsigned op this policy
/// accepts (and has counted); any refusal is the caller's to surface.
pub async fn verify_node_op(
    doc_store: &DocStore,
    (kb_id, node_id): (&str, &str),
    update: &[u8],
    header: Option<&serde_json::Value>,
    sender: OpSender<'_>,
    coll: Option<&KbCollectionDoc>,
) -> Result<Option<SignedContentOp>, Refusal> {
    let Some(header) = header.filter(|h| h.get("sig").is_some()) else {
        return accept_unsigned(doc_store, (kb_id, node_id), sender.transport);
    };
    let signed = signed_op(header, (kb_id, node_id), update)?;
    if !signed.verify_signed() {
        return Err(Refusal::new(
            RefusalKind::SignatureInvalid,
            "signed content op rejected: the signature does not verify, or its key is not the author's",
        ));
    }
    refuse_foreign_author("content op", &signed.op.author, sender)?;
    verify_content_op_with_coll(doc_store, kb_id, &signed, coll).await?;
    Ok(Some(signed))
}

/// ADR-036 Amendment 2 (G1, G2): the signed header of a node-list change
/// (`kb/collection_node_add` / `_remove`), checked exactly as a content op's:
/// unsigned is refused or counted under the same switch; a signed one must
/// verify, be authored by the session (F4), and come from a member with
/// `Edit` at its own epoch (F2, ADR-023). `Some(author)` when it was signed.
pub(crate) async fn verify_manifest_op(
    doc_store: &DocStore,
    change: (&str, &str, mae_sync::manifest_op::ManifestAction, &str),
    params: &serde_json::Value,
    sender: OpSender<'_>,
    coll: &KbCollectionDoc,
) -> Result<Option<String>, Refusal> {
    let (kb_id, node_id, action, title) = change;
    if params.get("sig").is_none() {
        return accept_unsigned(doc_store, (kb_id, node_id), sender.transport).map(|_| None);
    }
    let malformed = || {
        Refusal::new(
            RefusalKind::SignatureInvalid,
            "malformed signed manifest op header",
        )
    };
    let (author, pubkey, epoch, issued_at, sig) = manifest_header(params).ok_or_else(malformed)?;
    let op = mae_sync::manifest_op::ManifestOp {
        kb_id: kb_id.to_string(),
        node_id: node_id.to_string(),
        action,
        title: title.to_string(),
        author,
        epoch,
        issued_at,
    };
    if !op.verify(&sig, &pubkey) {
        return Err(Refusal::new(
            RefusalKind::SignatureInvalid,
            "signed manifest op rejected: the signature does not verify, or its key is not the author's",
        ));
    }
    let manifest = SignedAs {
        noun: "manifest op",
        needs: "changing the node list",
    };
    check_signer(
        doc_store,
        (kb_id, coll),
        sender,
        (&op.author, op.epoch),
        manifest,
    )
    .await?;
    Ok(Some(op.author))
}

/// #727 part 3: the header a hub broadcasts with a node-list change whose
/// manifest op it verified: the change as signed (`action`, `node_id`,
/// `title`, empty for a removal) and the request's signature fields, so a
/// mesh joiner can verify the same op ([`verify_relayed_manifest_op`]). One
/// builder, so the hub's header and the joiner's reading cannot drift.
pub fn manifest_relay_header(
    params: &serde_json::Value,
    (action, node_id, title): (mae_sync::manifest_op::ManifestAction, &str, &str),
) -> serde_json::Value {
    let mut h = serde_json::json!({
        "action": action.as_str(), "node_id": node_id, "title": title,
    });
    for k in ["author", "author_pubkey", "epoch", "issued_at", "sig"] {
        if let Some(v) = params.get(k) {
            h[k] = v.clone();
        }
    }
    h
}

/// A node-list change a relayed manifest op vouches for, its signature
/// verified: the author, and the change (`title` `None` for a removal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayedManifest {
    pub author: String,
    pub node_id: String,
    pub title: Option<String>,
}

/// #727 part 3: verify the manifest op a pushed collection update of `kb_id`
/// carries, as the hub verified it (signature, `Edit` at the author's own
/// epoch), with the relay as sender: the owner relays others' ops, so
/// authorship is not the session's. `Ok(None)`: the update carries no signed
/// op, and the node-list guard decides (it may change nothing on the list).
/// A header with a signature whose change cannot be read is malformed.
///
/// @ai-caution: [security] Two limits, both shared with the hub's own
/// `verify_manifest_op`; this function introduces neither:
/// - **Replay.** A manifest op is bound to its change, not to the update's
///   bytes, and carries no freshness. A relay can resend an old signed add
///   or remove with an update that makes exactly that change, reviving a
///   removed node or reverting a retitle. The node-list guard accepts it.
/// - **Roster membership.** On a KB whose op-log is not rooted at an anchored
///   genesis, the author's role is read from the local roster
///   (`author_membership`). The guard judges only the node list, so the
///   roster itself can arrive unsigned, and "a member signed this" means "a
///   key the roster lists signed this". On an anchored KB it is read from the
///   signed op-log.
pub async fn verify_relayed_manifest_op(
    doc_store: &DocStore,
    kb_id: &str,
    header: Option<&serde_json::Value>,
) -> Result<Option<RelayedManifest>, Refusal> {
    use mae_sync::manifest_op::ManifestAction;
    let Some(h) = header.filter(|h| h.get("sig").is_some()) else {
        return Ok(None);
    };
    let malformed = || {
        Refusal::new(
            RefusalKind::SignatureInvalid,
            "malformed relayed manifest op header",
        )
    };
    let field = |k: &str| h.get(k).and_then(serde_json::Value::as_str);
    let action = match field("action") {
        Some("add") => ManifestAction::Add,
        Some("remove") => ManifestAction::Remove,
        _ => return Err(malformed()),
    };
    let node_id = field("node_id").ok_or_else(malformed)?;
    let title = field("title").ok_or_else(malformed)?;
    let coll = load_collection(doc_store, kb_id).await?;
    let change = (kb_id, node_id, action, title);
    let author = verify_manifest_op(doc_store, change, h, OpSender::mesh_relay(), &coll)
        .await?
        .ok_or_else(malformed)?;
    Ok(Some(RelayedManifest {
        author,
        node_id: node_id.to_string(),
        title: (action == ManifestAction::Add).then(|| title.to_string()),
    }))
}

/// ADR-116 Amendment 2 (R2): the member-signed request behind a
/// `kb/history.rollback`, checked as a manifest op is (signature, the session
/// as author, `Edit` at the author's own epoch) except that it is ALWAYS
/// required: there is no unsigned restore, whatever
/// `require_signed_content_ops` says. The time window and `base_seq` are the
/// caller's, which knows the clock and the node's history.
pub(crate) async fn verify_rollback_op(
    doc_store: &DocStore,
    (kb_id, node_id): (&str, &str),
    params: &serde_json::Value,
    sender: OpSender<'_>,
    coll: &KbCollectionDoc,
) -> Result<mae_sync::kb::history::RestoreRequest, Refusal> {
    if params.get("sig").is_none() {
        return Err(Refusal::new(
            RefusalKind::SignatureRequired,
            "a restore is requested with a member-signed op (ADR-116 Amendment 2)",
        ));
    }
    let malformed = || {
        Refusal::new(
            RefusalKind::SignatureInvalid,
            "malformed signed rollback request",
        )
    };
    let (author, pubkey, epoch, issued_at, sig) = manifest_header(params).ok_or_else(malformed)?;
    let seq_of = |k: &str| params.get(k).and_then(serde_json::Value::as_u64);
    let op = mae_sync::rollback_op::RollbackOp {
        kb_id: kb_id.to_string(),
        node_id: node_id.to_string(),
        seq: seq_of("seq").ok_or_else(malformed)?,
        base_seq: seq_of("base_seq").ok_or_else(malformed)?,
        author,
        epoch,
        issued_at,
    };
    if let Err(e) = op.check() {
        // Named for what it is, not as a bad signature (it never verifies).
        return Err(Refusal::new(
            RefusalKind::SignatureInvalid,
            format!("malformed signed rollback request: {e}"),
        ));
    }
    if !op.verify(&sig, &pubkey) {
        return Err(Refusal::new(
            RefusalKind::SignatureInvalid,
            "signed rollback request rejected: the signature does not verify, or its key is not the author's",
        ));
    }
    let rollback = SignedAs {
        noun: "rollback request",
        needs: "restoring a page",
    };
    check_signer(
        doc_store,
        (kb_id, coll),
        sender,
        (&op.author, op.epoch),
        rollback,
    )
    .await?;
    Ok(mae_sync::kb::history::RestoreRequest {
        op,
        sig,
        author_pubkey: pubkey,
    })
}

/// What a signed request is, for its refusals: its noun, and what the
/// editor role lets it do.
pub(crate) struct SignedAs {
    pub noun: &'static str,
    pub needs: &'static str,
}

/// The checks a signed manifest op and a signed rollback request share once
/// the signature verifies: the session is the author (F4), and the author is
/// a member with `Edit` at its own current epoch (F2, ADR-023). One copy, so
/// the two cannot drift apart.
async fn check_signer(
    doc_store: &DocStore,
    (kb_id, coll): (&str, &KbCollectionDoc),
    sender: OpSender<'_>,
    (author, epoch): (&str, u64),
    what: SignedAs,
) -> Result<(), Refusal> {
    refuse_foreign_author(what.noun, author, sender)?;
    let members = author_membership(doc_store, kb_id, coll, author).await;
    let Some(member) = members.get(author) else {
        return Err(Refusal::new(
            RefusalKind::NotMember,
            format!("signed {} rejected: not a member", what.noun),
        ));
    };
    if !member.role.includes(SyncRole::Editor) {
        return Err(Refusal::new(
            RefusalKind::RoleForbidden {
                required: SyncRole::Editor,
            },
            format!(
                "signed {} rejected: {} needs the editor role",
                what.noun, what.needs
            ),
        ));
    }
    if member.epoch != epoch {
        return Err(Refusal::new(
            RefusalKind::EpochFenced {
                current_epoch: member.epoch,
                caller_epoch: Some(epoch),
            },
            format!("signed {} rejected: a stale epoch", what.noun),
        ));
    }
    Ok(())
}

/// A manifest op header: author, key, epoch, issue time, signature.
type ManifestHeader = (String, [u8; 32], u64, u64, Vec<u8>);

fn manifest_header(p: &serde_json::Value) -> Option<ManifestHeader> {
    let b64 = |k: &str| mae_sync::encoding::base64_to_update(p.get(k)?.as_str()?).ok();
    let epoch = match p.get("epoch")? {
        serde_json::Value::String(t) => {
            let canonical = !t.is_empty()
                && t.bytes().all(|b| b.is_ascii_digit())
                && (t == "0" || !t.starts_with('0'));
            canonical.then(|| t.parse::<u64>().ok()).flatten()?
        }
        v => v.as_u64()?,
    };
    Some((
        p.get("author")?.as_str()?.to_string(),
        b64("author_pubkey")?.try_into().ok()?,
        epoch,
        p.get("issued_at")?.as_u64()?,
        b64("sig")?,
    ))
}

/// Step 1: an unsigned op, refused or counted.
fn accept_unsigned(
    doc_store: &DocStore,
    (kb_id, node_id): (&str, &str),
    transport: Transport,
) -> Result<Option<SignedContentOp>, Refusal> {
    let policy = doc_store.content_op_policy();
    if policy.require_signed(transport) {
        return Err(Refusal::new(
            RefusalKind::SignatureRequired,
            format!(
                "unsigned content op for KB '{kb_id}' node '{node_id}' rejected: this daemon \
                 requires signed content ops (ADR-036 require-signed)"
            ),
        ));
    }
    // Counted, not merely permitted: the number that decides when the switch
    // can go on (see `content_op_policy`).
    policy.note_unsigned_accepted();
    Ok(None)
}

/// The signed op, its `kb_id`/`node_id` taken from trusted local context rather
/// than the header, so a header signed for another node fails to verify. A
/// header that has a `sig` but does not parse is invalid, never "unsigned".
fn signed_op(
    header: &serde_json::Value,
    (kb_id, node_id): (&str, &str),
    update: &[u8],
) -> Result<SignedContentOp, Refusal> {
    let mut params = header.clone();
    params["kb_id"] = serde_json::json!(kb_id);
    params["node_id"] = serde_json::json!(node_id);
    SignedContentOp::from_params(&params, update.to_vec()).ok_or_else(|| {
        Refusal::new(
            RefusalKind::SignatureInvalid,
            "malformed signed content op header",
        )
    })
}

/// Step 3 (F4): a session cannot author for another member. Every signed
/// request (content op, manifest op, rollback request) is checked here.
fn refuse_foreign_author(noun: &str, author: &str, sender: OpSender<'_>) -> Result<(), Refusal> {
    match sender.originator() {
        Some(principal) if principal != author => Err(Refusal::new(
            RefusalKind::NotAuthor,
            format!(
                "{noun} signed by {author} sent by session {principal}: a session may send only \
                 what it authored (ADR-036 Amendment 1 F4)"
            ),
        )),
        _ => Ok(()),
    }
}

/// Step 4 (F2): `author`'s entry in the membership `kb_access` reads — at most
/// one entry, since admission looks up only the author.
pub(crate) async fn author_membership(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
    author: &str,
) -> BTreeMap<String, ValidMember> {
    let entry = match signed_membership_anchor(doc_store, kb_id, coll).await {
        Some(anchor) => doc_store
            .derived_membership(kb_id, coll, &anchor, now_unix())
            .await
            .members
            .get(author)
            .cloned(),
        None => coll.role_of(author).map(|role| ValidMember {
            principal: author.to_string(),
            role,
            can_invite: false,
            invited_by: coll.owner(),
            epoch: coll.epoch_of(author),
            replication: ReplicationPolicy::Full,
        }),
    };
    entry.map(|m| (author.to_string(), m)).into_iter().collect()
}

/// F1: anchor `kb_id` to its owner's key, once. Called where an owner shows
/// itself: at `kb/share` (the first share, and an owner re-sharing a KB shared
/// before the amendment) and before a `kb/node_update`/`sync/update` write. A
/// no-op unless the session has a key, the KB has no anchor yet, and the key's
/// fingerprint is the one the collection names as owner — so no other key can
/// anchor a KB. Best-effort: a KB that cannot be loaded or persisted here is
/// anchored at the owner's next try.
///
/// Returns, when this call recorded the anchor and the KB's signed log now
/// governs, the member-list entries that log does not admit — warned about
/// here, so no member is lost silently (the owner's "log wins, made visible").
pub(crate) async fn adopt_owner_anchor(
    doc_store: &DocStore,
    kb_id: &str,
    coll: Option<&KbCollectionDoc>,
    pubkey: Option<&[u8; 32]>,
) -> Vec<String> {
    let Some(pubkey) = pubkey else {
        return Vec::new();
    };
    if doc_store.kb_anchor(kb_id).await.is_some() {
        return Vec::new();
    }
    let loaded;
    let coll = match coll {
        Some(c) => c,
        None => match load_collection(doc_store, kb_id).await {
            Ok(c) => {
                loaded = c;
                &loaded
            }
            Err(_) => return Vec::new(),
        },
    };
    let owner = coll.owner();
    if owner.is_empty() || fingerprint_of(pubkey) != owner {
        return Vec::new();
    }
    match doc_store.record_kb_anchor_if_absent(kb_id, *pubkey).await {
        Ok(true) => {
            info!(kb_id, owner = %owner, "KB content anchor recorded (ADR-036 Amendment 1 F1)");
            let roster_only = membership_source(doc_store, kb_id, coll).await.roster_only;
            warn_roster_only(kb_id, &roster_only);
            roster_only
        }
        Ok(false) => Vec::new(),
        Err(e) => {
            warn!(kb_id, error = %e, "KB content anchor not recorded; retried at the owner's next write");
            Vec::new()
        }
    }
}

/// What `mae-daemon kb anchor` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorAnchor {
    /// Recorded. `roster_only`: member-list entries the KB's signed log, which
    /// now governs, does not admit (empty when the member list still governs).
    Recorded {
        roster_only: Vec<String>,
    },
    AlreadyAnchored,
}

/// `mae-daemon kb anchor` (F1): the operator anchors a KB shared before the
/// amendment whose owner will not reconnect. The same rule as an owner's
/// connection: only the key whose fingerprint the collection names as owner,
/// and only once — a different key than the recorded one is refused.
///
/// @ai-caution: [security] Operator-only, offline, under the store lock, like
/// `kb member`: an anchor decides where a KB's membership is read from. Never
/// an MCP tool or an RPC an agent principal can reach (CLAUDE.md principle #16).
pub async fn operator_anchor_kb(
    doc_store: &DocStore,
    kb_id: &str,
    pubkey: [u8; 32],
) -> Result<OperatorAnchor, String> {
    let coll = load_collection(doc_store, kb_id)
        .await
        .map_err(|e| format!("KB '{kb_id}': {}", McpError::from(e).message))?;
    let (owner, key_fp) = (coll.owner(), fingerprint_of(&pubkey));
    if owner.is_empty() || key_fp != owner {
        return Err(format!(
            "the key's fingerprint {key_fp} is not KB '{kb_id}''s owner ({owner}); only the \
             owner's key anchors a KB"
        ));
    }
    match doc_store.kb_anchor(kb_id).await {
        Some(existing) if existing == pubkey => Ok(OperatorAnchor::AlreadyAnchored),
        Some(_) => Err(format!(
            "KB '{kb_id}' is already anchored to another key; an anchor is recorded once"
        )),
        None => match doc_store.record_kb_anchor_if_absent(kb_id, pubkey).await {
            Ok(true) => {
                let roster_only = membership_source(doc_store, kb_id, &coll).await.roster_only;
                warn_roster_only(kb_id, &roster_only);
                Ok(OperatorAnchor::Recorded { roster_only })
            }
            Ok(false) => Err(format!(
                "KB '{kb_id}' was anchored concurrently; re-run to check"
            )),
            Err(e) => Err(format!("anchor not recorded: {e}")),
        },
    }
}
