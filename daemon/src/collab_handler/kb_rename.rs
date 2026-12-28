//! Renaming a KB (#1118): `kb/rename {kb_id, title}` over collab, and
//! `mae-daemon kb rename` for the operator of a KB this daemon owns.
//!
//! The name is a record the daemon signs as the KB's owner, kept in the
//! collection outside the membership op-log (`mae_sync::kb::collection_name`).
//! `kb/query.my_kbs` lists the newest owner-signed name. The KB's id never
//! changes, and neither does the name it was created with, which is what a
//! peer that predates renames keeps showing.

use mae_sync::kb::{check_kb_name, KbNameRecord};

use super::*;

pub(super) async fn handle_kb_rename(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    session_id: u64,
    auth_principal: Option<&str>,
    transport: Transport,
    id: serde_json::Value,
    params: &serde_json::Value,
) -> JsonRpcResponse {
    let who = (session_id, Attribution::session(auth_principal, transport));
    let Some(kb_id) = params["kb_id"].as_str().map(str::to_string) else {
        return JsonRpcResponse::error(
            id,
            McpError::invalid_params("kb_id", "missing 'kb_id' field".to_string()),
        );
    };
    let Some(title) = params["title"].as_str() else {
        return JsonRpcResponse::error(
            id,
            McpError::invalid_params("title", "missing 'title' field".to_string()),
        );
    };
    if let Err(e) = check_kb_name(title) {
        return JsonRpcResponse::error(id, McpError::invalid_params("title", e.to_string()));
    }
    let decision = kb_access(doc_store, &kb_id, auth_principal, KbOp::Manage, transport).await;
    if let Err(r) = require_allow(decision, || {
        format!("not authorized to manage KB '{kb_id}'")
    }) {
        return JsonRpcResponse::error(id, r.into());
    }
    let mut coll = match load_collection(doc_store, &kb_id).await {
        Ok(c) => c,
        Err(e) => return JsonRpcResponse::error(id, e.into()),
    };
    // Only a name the owner signed is ever listed, and the daemon signs only
    // for a KB it owns: refuse up front rather than report a rename no one sees.
    let Some(signer) = owning_signer(doc_store, &coll) else {
        return JsonRpcResponse::error(
            id,
            McpError::signer_unavailable(format!("only the owner of KB '{kb_id}' may rename it")),
        );
    };
    let renamed = sign_rename(
        doc_store,
        broadcaster,
        who,
        &kb_id,
        &mut coll,
        &signer,
        title,
    );
    if let Err(e) = renamed.await {
        return JsonRpcResponse::error(
            id,
            McpError::internal_fault(format!("KB '{kb_id}' was NOT renamed: {e}")),
        );
    }
    info!(session = session_id, kb_id = %kb_id, "kb/rename");
    JsonRpcResponse::success(id, serde_json::json!({ "kb_id": kb_id, "title": title }))
}

/// `mae-daemon kb rename` on a running daemon: the operator renames a KB this
/// daemon owns, and connected sessions receive the change at once.
pub async fn operator_rename_live(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    operator: &mae_mcp::identity::Identity,
    kb_id: &str,
    title: &str,
) -> Result<serde_json::Value, String> {
    check_kb_name(title).map_err(|e| e.to_string())?;
    let mut coll = load_collection(doc_store, kb_id)
        .await
        .map_err(|e| format!("KB '{kb_id}': {}", McpError::from(e).message))?;
    let owner = coll.owner();
    let signer = owning_signer(doc_store, &coll)
        .filter(|s| s.fingerprint() == operator.fingerprint())
        .ok_or_else(|| {
            format!(
                "KB '{kb_id}' is owned by {owner}, not this daemon ({}); its owner renames it",
                operator.fingerprint()
            )
        })?;
    let who = (0, Attribution::Internal(InternalWriter::OperatorRename));
    sign_rename(
        doc_store,
        broadcaster,
        who,
        kb_id,
        &mut coll,
        &signer,
        title,
    )
    .await?;
    Ok(serde_json::json!({ "kb_id": kb_id, "title": title }))
}

/// [`operator_rename_live`] on a stopped daemon's store.
pub async fn operator_rename(
    doc_store: &DocStore,
    operator: &mae_mcp::identity::Identity,
    kb_id: &str,
    title: &str,
) -> Result<serde_json::Value, String> {
    let nobody: SharedBroadcaster = Default::default();
    operator_rename_live(doc_store, &nobody, operator, kb_id, title).await
}

/// This daemon's signer when it is the KB's owner.
fn owning_signer(
    doc_store: &DocStore,
    coll: &KbCollectionDoc,
) -> Option<Arc<mae_mcp::identity::Identity>> {
    let owner = coll.owner();
    doc_store
        .signer()
        .filter(|s| !owner.is_empty() && s.fingerprint() == owner)
        .cloned()
}

/// The name `kb/query.my_kbs` lists for a KB: the newest name its owner
/// signed, else the name it was created with. The owner is read from the
/// same anchor as the KB's content signatures.
pub async fn listed_kb_name(doc_store: &DocStore, kb_id: &str, coll: &KbCollectionDoc) -> String {
    listed_name_record(doc_store, kb_id, coll)
        .await
        .map_or_else(|| coll.name(), |s| s.record.name)
}

async fn listed_name_record(
    doc_store: &DocStore,
    kb_id: &str,
    coll: &KbCollectionDoc,
) -> Option<mae_sync::kb::SignedKbName> {
    let anchor = resolve_content_anchor_with_coll(doc_store, kb_id, Some(coll)).await?;
    coll.owner_signed_name_record(kb_id, &anchor)
}

/// Sign `title` as the KB's name and persist it. `signer` is the owner.
/// Nothing is written unless the listing will show this record, so a rename
/// never reports success for a name no one sees (a signer whose key the
/// KB's anchored genesis does not speak for, after an owner change).
async fn sign_rename(
    doc_store: &DocStore,
    broadcaster: &SharedBroadcaster,
    who: (u64, Attribution<'_>),
    kb_id: &str,
    coll: &mut KbCollectionDoc,
    signer: &mae_mcp::identity::Identity,
    title: &str,
) -> Result<(), String> {
    // Without the anchored genesis no peer could tell the signer is the owner.
    // Only on an unrooted log: a rename never adds a genesis beside another
    // key's, it is refused below with nothing written.
    if !mae_sync::membership::has_genesis(&coll.oplog_ops(kb_id)) {
        seed_genesis(doc_store, broadcaster, who, kb_id, coll, signer).await?;
    }
    // Later than every name that counts, so this one wins even within a
    // millisecond of the last.
    let after = match listed_name_record(doc_store, kb_id, coll).await {
        None => 0,
        Some(s) => s.record.issued_at.checked_add(1).ok_or_else(|| {
            "the KB's newest name is dated at the latest possible time; \
             no later rename can win"
                .to_string()
        })?,
    };
    let signed = KbNameRecord {
        kb_id: kb_id.to_string(),
        name: title.to_string(),
        author: signer.fingerprint(),
        issued_at: now_millis().max(after),
    }
    .sign(&signer.secret_bytes());
    let update = coll.put_signed_name(&signed);
    let listed = listed_name_record(doc_store, kb_id, coll).await;
    if listed.map(|s| s.key()) != Some(signed.key()) {
        return Err(format!(
            "this daemon's key ({}) does not sign for the owner the KB's \
             membership log is anchored to; nothing was written",
            signer.fingerprint()
        ));
    }
    persist_and_broadcast_collection(doc_store, broadcaster, who, kb_id, &update)
        .await
        .map(|_| ())
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
