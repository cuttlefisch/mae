//! ADR-113 Amendment 9: whether a node is *served* (D1), which decides what
//! a draft reader reads of it. A served node holds a revision in a served
//! state ([`super::SERVED_STATES`]) and is read as published; an unserved node
//! is read as its working copy.
//!
//! Every answer fails closed: a review store that cannot be read makes every
//! node served, so a draft reader is given the published view, never a working
//! copy it might not be entitled to.
//!
//! @ai-caution: [authz] A reply that carries working content for a draft
//! reader decides the node after its last read of working content, through
//! [`still_unserved`], and everything in the reply, counts included, follows
//! that decision: a node that entered into force while the request ran is
//! answered as served.

use std::collections::BTreeSet;

use crate::doc_store::DocStore;

/// A reply built from working copies, once its nodes are decided again.
pub(crate) enum Decided<T> {
    /// Every node it read is still unserved.
    Stands(T),
    /// A node entered into force while it was built: build it again.
    Entered,
}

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

/// Whether `node_id`, read as unserved before its working content was read,
/// is still unserved: [`still_unserved`] for one node.
pub(crate) async fn stays_unserved(store: &DocStore, kb_id: &str, node_id: &str) -> bool {
    !still_unserved(store, kb_id, [node_id.to_string()])
        .await
        .is_empty()
}

/// Of `ids`, read as unserved before their working copies were read, those
/// still unserved now: the decision made again after the read.
pub(crate) async fn still_unserved(
    store: &DocStore,
    kb_id: &str,
    ids: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    #[cfg(test)]
    store.after_working_read().await;
    let Some(served) = served_set(store, kb_id).await else {
        return BTreeSet::new();
    };
    ids.into_iter().filter(|id| !served.contains(id)).collect()
}
