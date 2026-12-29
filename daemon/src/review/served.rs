//! ADR-113 Amendment 9: whether a node is *served* (D1), which decides what
//! a draft reader reads of it. A served node holds a revision in a served
//! state ([`super::SERVED_STATES`]) and is read as published; an unserved node
//! is read as its working copy.
//!
//! Every answer fails closed: a review store that cannot be read makes every
//! node served, so a draft reader is given the published view, never a working
//! copy it might not be entitled to.
//!
//! @ai-caution: [authz] A working copy served to a draft reader is read
//! first and the node decided after the read ([`still_unserved`]): a node that
//! enters into force while the request runs must not hand over the working
//! copy that now holds its next revision.

use std::collections::BTreeSet;

use crate::doc_store::DocStore;

/// Whether `node_id` of `kb_id` is served now. A read that fails: served.
pub(crate) async fn is_served(store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    let (kb, node) = (kb_id.to_string(), node_id.to_string());
    store
        .review_read(move |c| super::store::node_served(c, &kb, &node))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(kb_id, error = %e, "served: review store unreadable; read as served");
            true
        })
}

/// The served nodes of `kb_id` now. `None` when the read fails: the caller
/// serves no working copy at all.
pub(crate) async fn served_set(store: &DocStore, kb_id: &str) -> Option<BTreeSet<String>> {
    let kb = kb_id.to_string();
    match store
        .review_read(move |c| super::store::served_nodes(c, &kb))
        .await
    {
        Ok(set) => Some(set),
        Err(e) => {
            tracing::warn!(kb_id, error = %e, "served: review store unreadable; no working copy");
            None
        }
    }
}

/// Of `ids`, read as unserved before their working copies were read, those
/// still unserved now: the decision made again after the read.
pub(crate) async fn still_unserved(
    store: &DocStore,
    kb_id: &str,
    ids: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    let Some(served) = served_set(store, kb_id).await else {
        return BTreeSet::new();
    };
    ids.into_iter().filter(|id| !served.contains(id)).collect()
}
