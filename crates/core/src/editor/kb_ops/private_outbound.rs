//! A private note never leaves this editor for a daemon (design C1).
//!
//! Every queued `kb/node_update` passes one consumer, the collab drain, so
//! the decision is made there, per note, from this editor's own copy:
//! - a private note's updates stay in their queue, unsent (nothing is
//!   dropped: the durable rows are kept, not acked);
//! - the first time a shared note is seen private, its id is taken out of
//!   the KB's daemon manifest, so the daemon stops listing the last public
//!   copy it holds, and readers are no longer served it;
//! - a note public again is listed again first, then its held updates go in
//!   order.
//!
//! A note this editor does not hold (a thin primary not yet hydrated) came
//! from the daemon, so it is not judged private here.

use crate::editor::Editor;

/// What the drain does with a queued update to one shared note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivateOutbound {
    /// Public, and listed: send.
    Send,
    /// Public again after being taken out: list it (with this title), then send.
    Relist { title: String },
    /// Private: keep the update unsent. `unlist`: take the note out of the
    /// daemon's manifest now (the first time only).
    Hold { unlist: bool },
}

impl Editor {
    /// Whether buffer `idx` holds a private note, so its text must not leave
    /// this editor whole: shared as a document, or given out as a sync state.
    pub fn buffer_holds_private(&self, idx: usize) -> bool {
        let buf = &self.buffers[idx];
        mae_kb::privacy::text_holds_private(buf.file_path(), &buf.text())
    }

    /// The drain's decision for an update to `node_id` of the KB shared as
    /// `kb_id` (its collab id).
    pub fn kb_private_outbound(&mut self, kb_id: &str, node_id: &str) -> PrivateOutbound {
        let key = (kb_id.to_string(), node_id.to_string());
        match self.kb_shared_note(kb_id, node_id) {
            Some(n) if mae_kb::privacy::is_private(&n) => PrivateOutbound::Hold {
                unlist: self.collab.kb_unlisted_private.insert(key),
            },
            n if self.collab.kb_unlisted_private.remove(&key) => PrivateOutbound::Relist {
                title: n.map(|n| n.title).unwrap_or_default(),
            },
            _ => PrivateOutbound::Send,
        }
    }

    /// Whether a manifest `add` for `node_id` must not be sent because the note
    /// is private. It is recorded as taken out, so making it public lists it.
    pub fn kb_manifest_add_withheld(&mut self, kb_id: &str, node_id: &str) -> bool {
        let private = self
            .kb_shared_note(kb_id, node_id)
            .is_some_and(|n| mae_kb::privacy::is_private(&n));
        if private {
            self.collab
                .kb_unlisted_private
                .insert((kb_id.to_string(), node_id.to_string()));
        }
        private
    }

    /// This editor's copy of a note of the KB shared as `kb_id`: in memory,
    /// else in the KB's durable store.
    fn kb_shared_note(&self, kb_id: &str, node_id: &str) -> Option<mae_kb::Node> {
        use mae_kb::KbStore as _;
        let target = self.kb.registry.target_of_collab_id(kb_id)?;
        match &target {
            mae_kb::KbTarget::Primary => self.kb.primary.get(node_id).cloned().or_else(|| {
                self.kb
                    .store
                    .as_ref()
                    .and_then(|s| s.get_node(node_id).ok().flatten())
            }),
            mae_kb::KbTarget::Instance(uuid) => self
                .kb
                .instances
                .get(uuid)
                .and_then(|kb| kb.get(node_id).cloned())
                .or_else(|| {
                    self.kb
                        .instance_stores
                        .get(uuid)
                        .and_then(|s| s.get_node(node_id).ok().flatten())
                }),
        }
    }
}
