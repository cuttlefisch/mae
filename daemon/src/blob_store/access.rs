//! ADR-115 D2: access to a KB's blobs is access to the KB. A read needs the
//! same `kb_access` read decision as `kb/query.get`; an upload needs `Edit`,
//! or, for a listed approver while a revision is open, ADR-113 D6's exception
//! ([`authorize_caller`]).
//!
//! **No oracle.** Every way of not being admitted to the KB at all (not a
//! member, an unbound subject, no such KB, a malformed KB ID, a KB not shared
//! over the hub, a collection that cannot be read) is ONE answer,
//! [`Denied::Hidden`], decided before any blob is looked up. So a caller who
//! cannot read the KB learns nothing about whether a blob, or the KB, exists.
//! Only a member can be told more: that their role cannot upload, that the
//! KB is end-to-end encrypted (D8), or that the operator made it read-only
//! (`kb set-writers --none`), which no role and no exception overrides.

use mae_sync::kb::{Encryption, Transport};

use crate::collab_handler::{self, AccessDecision, KbOp, RefusalKind};
use crate::doc_store::DocStore;
use crate::oauth_self_issue::ValidatedPrincipal;

/// What the caller asks to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobOp {
    /// `GET`/`HEAD`: the KB's read decision.
    Read,
    /// `POST`: the KB's `Edit` decision.
    Upload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    /// Not admitted to the KB, for whatever reason: one refusal for all.
    Hidden,
    /// A member whose role does not permit uploading.
    RoleForbidden,
    /// D8: attachments are for plaintext KBs only, until client-side
    /// encryption is designed.
    E2eUnsupported,
    /// An upload to a KB the operator made read-only, by a member who could
    /// otherwise upload. Never told to a caller who cannot read the KB.
    ReadOnly,
    /// G3.3: a KB the operator withdrew, to a caller its role admits. Never
    /// told to a caller who cannot read the KB.
    Withdrawn,
}

/// [`authorize`] for a caller the listener has authenticated, with the one
/// exception to the editor rule for uploads: a listed approver while a
/// revision is open ([`crate::review::approver_may_upload`], ADR-113 D6).
/// Only a `RoleForbidden` turns into an admission, so a caller who cannot
/// read the KB, or an end-to-end encrypted KB, is refused exactly as before.
pub async fn authorize_caller(
    doc_store: &DocStore,
    kb_id: &str,
    who: &ValidatedPrincipal,
    op: BlobOp,
) -> Result<(), Denied> {
    match authorize(doc_store, kb_id, &who.principal, op).await {
        Err(Denied::RoleForbidden)
            if op == BlobOp::Upload
                && crate::review::approver_may_upload(doc_store, kb_id, who).await =>
        {
            // The exception widens the role, never the operator's setting;
            // a setting that cannot be read refuses.
            match doc_store.kb_read_only(kb_id).await {
                Ok(false) => Ok(()),
                Ok(true) | Err(_) => Err(Denied::ReadOnly),
            }
        }
        other => other,
    }
}

/// Decide whether `principal` may `op` the blobs of `kb_id`.
pub async fn authorize(
    doc_store: &DocStore,
    kb_id: &str,
    principal: &str,
    op: BlobOp,
) -> Result<(), Denied> {
    if !super::valid_kb_id(kb_id) {
        return Err(Denied::Hidden);
    }
    let coll = collab_handler::load_collection(doc_store, kb_id)
        .await
        .map_err(|_| Denied::Hidden)?;
    // Read first, for both: an upload by someone who cannot read is Hidden,
    // never "role forbidden", which would confirm the KB exists.
    let read = collab_handler::kb_access_with_coll(
        doc_store,
        kb_id,
        Some(principal),
        KbOp::Read,
        Transport::Hub,
        Some(&coll),
    )
    .await;
    match read {
        Ok(AccessDecision::Allow) => {}
        Ok(AccessDecision::Deny(r)) if r.kind == RefusalKind::KbWithdrawn => {
            return Err(Denied::Withdrawn);
        }
        _ => return Err(Denied::Hidden),
    }
    // D8 before the role: no one uploads to, or reads from, an E2E KB here.
    if !matches!(
        crate::kb_query::trusted_encryption(doc_store, kb_id, &coll).await,
        Encryption::None
    ) {
        return Err(Denied::E2eUnsupported);
    }
    if op == BlobOp::Upload {
        let edit = collab_handler::kb_access_with_coll(
            doc_store,
            kb_id,
            Some(principal),
            KbOp::Edit,
            Transport::Hub,
            Some(&coll),
        )
        .await;
        match edit {
            Ok(AccessDecision::Allow) => {}
            Ok(AccessDecision::Deny(r)) if r.kind == RefusalKind::KbReadOnly => {
                return Err(Denied::ReadOnly);
            }
            _ => return Err(Denied::RoleForbidden),
        }
    }
    Ok(())
}
