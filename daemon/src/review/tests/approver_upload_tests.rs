//! ADR-115 Amendment 2 (ADR-113 D6): a listed approver uploads to a KB's
//! blobs without the editor role, but only while one of its revisions is
//! open, and only as a person. Driven through `authorize_caller`, the gate
//! the blob route calls, against a real KB and real review state.

use serde_json::json;

use super::act_tests::{approver, as_, policy, requested, signed_in, NOW};
use super::*;
use crate::blob_store::access::{authorize_caller, BlobOp, Denied};
use crate::oauth_self_issue::{Credential, PrincipalKind, ValidatedPrincipal};

async fn upload(env: &Env, who: &ValidatedPrincipal) -> Result<(), Denied> {
    authorize_caller(&env.store, KB, who, BlobOp::Upload).await
}

/// The window, in order: closed before any request, open while the revision
/// is in review and once it is approved, closed again once it is in force.
/// The editor uploads throughout and a read never changes. Kills the
/// exception missing, and the open-revision check missing or reading the
/// wrong states.
#[tokio::test]
async fn a_listed_approver_uploads_only_while_a_revision_is_open() {
    let env = env().await;
    policy(&env, json!({})).await;
    let a = approver(&env);
    let editor = person(&env.editor);
    assert_eq!(
        upload(&env, &a).await,
        Err(Denied::RoleForbidden),
        "nothing open yet"
    );
    let (rq, revs) = requested(&env, &["n1"]).await;
    assert_eq!(upload(&env, &a).await, Ok(()), "in review");
    as_(
        &env,
        &a,
        "kb/review.approve",
        json!({"kb_id": KB, "revision_id": revs[0]}),
    )
    .await
    .unwrap();
    assert_eq!(upload(&env, &a).await, Ok(()), "approved, not yet in force");
    as_(
        &env,
        &a,
        "kb/review.enter_into_force",
        json!({"kb_id": KB, "request_id": rq, "effective_at": NOW}),
    )
    .await
    .unwrap();
    assert_eq!(
        upload(&env, &a).await,
        Err(Denied::RoleForbidden),
        "in force: closed"
    );
    assert_eq!(
        upload(&env, &editor).await,
        Ok(()),
        "the editor rule is untouched"
    );
    let read = authorize_caller(&env.store, KB, &a, BlobOp::Read).await;
    assert_eq!(read, Ok(()));
}

/// While a revision is open, only a listed person gets the exception: a
/// viewer outside the list, and an agent in the approvers' group, keep the
/// editor rule's refusal; a non-member in the approvers' group stays hidden,
/// so the exception never confirms that the KB exists. Kills the list check,
/// the person check, and an exception consulted before the read gate.
#[tokio::test]
async fn only_a_listed_person_who_reads_the_kb_gets_the_exception() {
    let env = env().await;
    policy(&env, json!({})).await;
    requested(&env, &["n1"]).await;
    assert_eq!(upload(&env, &approver(&env)).await, Ok(()));
    let unlisted = signed_in(&env.viewer, &["reviewers"], PrincipalKind::Person);
    assert_eq!(upload(&env, &unlisted).await, Err(Denied::RoleForbidden));
    let agent = signed_in(&env.viewer, &["approvers"], PrincipalKind::Agent);
    assert_eq!(upload(&env, &agent).await, Err(Denied::RoleForbidden));
    let stranger = signed_in(&env.stranger, &["approvers"], PrincipalKind::Person);
    assert_eq!(upload(&env, &stranger).await, Err(Denied::Hidden));
}

/// A KB whose review is switched off gives no approver anything, even with a
/// revision still open. Kills the review switch check.
#[tokio::test]
async fn a_kb_with_review_off_keeps_the_editor_rule() {
    let env = env().await;
    policy(&env, json!({})).await;
    requested(&env, &["n1"]).await;
    let a = approver(&env);
    assert_eq!(upload(&env, &a).await, Ok(()));
    call(
        &env,
        &env.owner,
        "kb/review.set_policy",
        json!({"kb_id": KB, "review_enabled": false}),
    )
    .await
    .unwrap();
    assert_eq!(upload(&env, &a).await, Err(Denied::RoleForbidden));
}

/// The decision itself never admits a subject the binding table does not
/// know, whatever groups its token claims. The read gate refuses one first
/// today; this holds if a new path calls the decision directly. Kills the
/// credential check.
#[tokio::test]
async fn an_unbound_subject_is_never_an_approver_whatever_its_groups() {
    let env = env().await;
    policy(&env, json!({})).await;
    requested(&env, &["n1"]).await;
    let bound = approver(&env);
    assert!(crate::review::approver_may_upload(&env.store, KB, &bound).await);
    let mut unbound = bound.clone();
    unbound.credential = Credential::IdpUnbound;
    assert!(!crate::review::approver_may_upload(&env.store, KB, &unbound).await);
}

/// G1.2: the approver's exception widens the role, never the operator's
/// setting. While a revision is open, a listed approver uploads to a writable
/// KB; made read-only, the KB takes no upload from the approver or the editor
/// (`ReadOnly`, the route's 403 `kb_read_only`), and a read goes on; made
/// writable again, the approver uploads. Kills the exception overriding
/// read-only (`approver-bypasses-read-only`).
#[tokio::test]
async fn a_read_only_kb_takes_no_upload_from_an_approver() {
    let env = env().await;
    policy(&env, json!({})).await;
    requested(&env, &["n1"]).await;
    let a = approver(&env);
    assert_eq!(upload(&env, &a).await, Ok(()), "in review, writable");
    env.store.set_kb_read_only(KB, true, "op").await.unwrap();
    assert_eq!(upload(&env, &a).await, Err(Denied::ReadOnly));
    assert_eq!(
        upload(&env, &person(&env.editor)).await,
        Err(Denied::ReadOnly)
    );
    let read = authorize_caller(&env.store, KB, &a, BlobOp::Read).await;
    assert_eq!(read, Ok(()));
    env.store.set_kb_read_only(KB, false, "op").await.unwrap();
    assert_eq!(upload(&env, &a).await, Ok(()), "writable again");
}
