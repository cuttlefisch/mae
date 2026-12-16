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
        if daemons_own(by) {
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

    /// After an apply: a write to a private note that integrated content
    /// held back from earlier submitters (`integrated`) is refused, whoever
    /// writes it, since that content is not the writer's (it was submitted
    /// while the note was open). The daemon's own writers pass, as above.
    pub(super) fn refuse_held_into_private(
        &self,
        doc_name: &str,
        private: bool,
        integrated: bool,
        by: &Writer<'_>,
    ) -> Result<(), StorageError> {
        if !(private && integrated) {
            return Ok(());
        }
        if daemons_own(by) {
            return Ok(());
        }
        let Some(mae_sync::DocAddress::KbNode { kb_id, node_id }) =
            mae_sync::DocAddress::parse(doc_name)
        else {
            return Ok(());
        };
        tracing::warn!(kb_id = %kb_id, node_id = %node_id, "refused held content into a private note");
        Err(StorageError::PrivateNote { kb_id, node_id })
    }
}

/// The daemon's own writers pass both checks, except a rollback: a member
/// asks for it, and its target was judged before the document's lock, so a
/// note made private since is refused like any member's write.
fn daemons_own(by: &Writer<'_>) -> bool {
    matches!(by.by, Attribution::Internal(w) if w != InternalWriter::HistoryRollback)
}
