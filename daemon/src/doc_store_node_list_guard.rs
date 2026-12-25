//! ADR-036 Amendment 2, G3: once the hub requires signed ops, a session's
//! write to a KB's collection may not change its node list. The node list then
//! changes only through `kb/collection_node_add`/`_remove` with a signed
//! manifest op, whose update the daemon applies as [`Writer::manifest_op`],
//! and then by exactly the change signed: a held-back raw change that the
//! daemon's update happens to release is refused with it.
//!
//! **Where it runs.** Inside `DocStore::apply_update` and `replace_doc`, under
//! the document's lock, beside the E7 delete guard (`doc_store_delete_guard`):
//! one guard covers every session path into a collection (`kb/collection_op`,
//! `sync/update`, and any route added later), and it reads the live document
//! after the write, so an update whose list change yrs held back as pending is
//! seen in whichever later write integrates it.
//!
//! **What it covers** ([`Writer::guards_node_list`]): a session's writes, once
//! the hub requires signed ops, and always a collection update an owner pushed
//! live to this daemon's mesh dialer (#727 part 3), which the dialer applies
//! with the verified manifest op the hub broadcast with it, or with none. Not
//! the mesh join snapshot (ADR-036 Amendment 3's owner-signed checkpoint), and
//! not the daemon acting for no session (seed, migration, the operator's
//! control socket).
//!
//! @ai-caution: [security] Compare the document the write leaves, never a copy
//! rebuilt from `encode_state` with the update applied: a rebuilt copy can
//! differ from what the real apply integrates (pending structs), and a check
//! outside the document's lock races the write it judges. The independent
//! review of #727 part 2 found exactly that in the first version.

use std::collections::BTreeMap;

use mae_sync::kb::KbCollectionDoc;
use mae_sync::text::TextSync;
use tracing::warn;

use super::DocStore;
use crate::doc_editors::Writer;
use crate::storage::StorageError;
use mae_sync::kb::Transport;

/// The node list KB `kb`'s collection must hold after a guarded write: the
/// list before it (`before`), with the write's verified manifest change, if
/// any (`nodes`).
pub(super) struct ListBaseline {
    kb: String,
    before: BTreeMap<String, String>,
    nodes: BTreeMap<String, String>,
}

impl DocStore {
    /// Before a write by `by` to KB `kb`'s collection (`None`: not a
    /// collection), held in `sync`: the node list it must leave, if guarded.
    pub(super) fn list_baseline(
        &self,
        kb: Option<&str>,
        by: &Writer<'_>,
        sync: &TextSync,
    ) -> Option<ListBaseline> {
        let kb = kb?;
        if !by.guards_node_list(self.content_op_policy().require_signed(Transport::Hub)) {
            return None;
        }
        let before = KbCollectionDoc::nodes_in(sync.doc());
        let nodes = match by.manifest_op {
            Some(change) => change.applied_to(before.clone()),
            None => before.clone(),
        };
        Some(ListBaseline {
            kb: kb.to_string(),
            before,
            nodes,
        })
    }

    /// The refusal for a write that left the collection as `after`, if its
    /// node list is neither the one `base` expects nor unchanged. Unchanged is
    /// accepted whatever op came with it: an update already integrated,
    /// delivered again (a mesh push racing the join snapshot), changes nothing.
    pub(super) fn list_refusal(
        base: Option<ListBaseline>,
        after: &TextSync,
    ) -> Option<StorageError> {
        let base = base?;
        let now = KbCollectionDoc::nodes_in(after.doc());
        if now == base.nodes || now == base.before {
            return None;
        }
        Some(Self::refused(base.kb))
    }

    /// [`Self::list_refusal`] for an applied update, which may also blank
    /// titles when the collection it leaves is E2E by the owner's signed
    /// op-log: an E2E KB's manifest carries no cleartext title, so the owner's
    /// switch blanks every one (`KbCollectionDoc::blank_node_titles_delta`),
    /// unsigned. Blanking adds, removes and revives nothing.
    ///
    /// @ai-caution: [security] The signed log only ([`DocStore::signed_e2e`]),
    /// never the unsigned flag, which any writer of the collection can set
    /// (#1111): with the flag counted, a writer could flip a KB holding no
    /// plaintext to E2E and blank every title. The switch guard also refuses
    /// a flag the signed log does not hold wherever the anchor is known; this
    /// covers the rest (no anchor, a flag written before that check).
    pub(super) async fn applied_list_refusal(
        &self,
        base: Option<ListBaseline>,
        after: &TextSync,
    ) -> Option<StorageError> {
        let base = base?;
        let now = KbCollectionDoc::nodes_in(after.doc());
        if now == base.nodes || now == base.before {
            return None;
        }
        if only_blanks_titles(&base.before, &now)
            && self
                .state_is_signed_e2e(&base.kb, &after.encode_state())
                .await
        {
            return None;
        }
        Some(Self::refused(base.kb))
    }

    fn refused(kb_id: String) -> StorageError {
        warn!(kb_id = %kb_id, "refused an unsigned change to a KB's node list");
        StorageError::UnsignedNodeListChange { kb_id }
    }

    /// For a replace by `by` of KB `kb`'s collection (`None`: not a collection)
    /// holding `before` (`None`: no document yet, a KB's creation) by `probe`.
    pub(super) fn refuse_replacing_list(
        &self,
        kb: Option<&str>,
        by: &Writer<'_>,
        before: Option<&[u8]>,
        probe: &TextSync,
    ) -> Result<(), StorageError> {
        let Some(before) = before else { return Ok(()) };
        let mut old = TextSync::empty_relay();
        old.apply_update(before)
            .map_err(|e| StorageError::Sqlite(format!("node-list guard: stored state: {e}")))?;
        match Self::list_refusal(self.list_baseline(kb, by, &old), probe) {
            Some(refused) => Err(refused),
            None => Ok(()),
        }
    }
}

/// `after` is `before` with some titles blanked and nothing else: the same
/// nodes, each title as it was or empty.
fn only_blanks_titles(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> bool {
    before.len() == after.len()
        && after
            .iter()
            .all(|(id, t)| before.get(id).is_some_and(|b| b == t || t.is_empty()))
}

#[cfg(test)]
#[path = "doc_store_node_list_guard_tests.rs"]
mod tests;
