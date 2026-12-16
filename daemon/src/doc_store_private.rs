//! A private note is written only by the writer of its latest update, on
//! every write path (`DocStore::apply_locked`): a client's `kb/node_update`
//! or `sync/update`, a `kb/share` re-share, a mesh relay and a rollback alike.
//!
//! Decided under the document's lock (`private` is read by the caller from
//! the document it holds in memory: one document, never the KB), so a write that passed a handler's check
//! while the note was public and lands after it was made private is refused
//! here. The writer test is `crate::private_view::wrote_last`, which reads
//! only storage and takes no document lock.
//!
//! @ai-caution: [security] The daemon's own writes (`Attribution::Internal`)
//! pass: they are run by the operator or the daemon, for no session. The one
//! a member can ask for, a history rollback, does not. Every
//! other writer of a private note that did not alone write its latest update
//! is refused, which is what keeps another member from untagging it.

use super::DocStore;
use crate::doc_editors::{Attribution, InternalWriter, Writer};
use crate::storage::StorageError;

impl DocStore {
    pub(super) async fn refuse_private_edit(
        &self,
        doc_name: &str,
        private: bool,
        by: &Writer<'_>,
    ) -> Result<(), StorageError> {
        // The daemon's own writers pass, except a rollback: a member asks
        // for it, and its target was judged before this lock, so a note made
        // private since is refused here like any member's write.
        if matches!(by.by, Attribution::Internal(w) if w != InternalWriter::HistoryRollback) {
            return Ok(());
        }
        let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
            mae_sync::DocAddress::parse(doc_name)
        else {
            return Ok(());
        };
        if !private {
            return Ok(());
        }
        if crate::private_view::wrote_last(self, doc_name, by).await {
            return Ok(());
        }
        tracing::warn!(kb_id = %kb_id, node_id = %node_id, "refused a write to a private note");
        Err(StorageError::PrivateNote { kb_id, node_id })
    }
}
