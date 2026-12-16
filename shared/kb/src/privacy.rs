//! Private notes: which nodes may leave the machine, and to whom.
//!
//! A node is private when it carries the reserved property
//! [`VISIBILITY_KEY`]. Ingest stamps it on every node of a private file: one
//! named `*.private.org` ([`path_is_private`]), or one whose `#+filetags:`
//! carry `:private:` (stamped by `org_ingest::parse_file`). A human may also
//! write the property on any node, which is the only way a native KB (no
//! files, ADR-110) marks one.
//!
//! The mark is a property, not a file-name rule, because most of the exits a
//! private note could leave through never see a file: `Node::source_file` is
//! in memory only, the store has no file column, and the CRDT does not carry
//! it.
//!
//! @ai-caution: [security] Principle #16: the rule that makes a note private
//! is a constant, not an option, so an agent cannot change it, and an agent
//! may not clear the mark through MAE's KB write path
//! (`Editor::kb_refuse_agent_unmarking_private`). Any value of the property
//! other than `public` reads as private: a typo fails closed.
//!
//! Design and phasing: `~/.claude/plans/2026-12-15-private-notes-export-guard.md`
//! (P1 marks and stamps; the exits are guarded from P2 on).

use crate::Node;
use std::path::Path;

/// The node property that marks a note private, as stored: property keys
/// are stored lower-case (`org_ingest::stored_properties`). Org keys are
/// caseless, so a drawer writes it `:MAE_VISIBILITY:` and it is matched
/// without case.
pub const VISIBILITY_KEY: &str = "mae_visibility";
/// The value ingest stamps.
pub const PRIVATE: &str = "private";
/// The only value that does not make a node private.
const PUBLIC: &str = "public";
/// A file whose name ends with this (without case) is private.
pub const PRIVATE_FILE_SUFFIX: &str = ".private.org";
/// A file tag that makes every node of its file private.
pub const PRIVATE_TAG: &str = "private";
/// `instance_meta` key recording which version of the stamp a store has had.
pub const STAMP_META_KEY: &str = "privacy_stamp";
/// Bumped whenever the rule changes, so every store is stamped again.
pub const STAMP_VERSION: &str = "1";

/// Who a node's text would reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// The person at this machine, in the editor.
    LocalHuman,
    /// A model running on this machine.
    LocalModel,
    /// A model reached over the network, or an external MCP client.
    RemoteModel,
    /// Another MAE, a daemon, or a peer.
    Peer,
    /// A page served by the daemon's site.
    Site,
    /// A file written for someone else (an export).
    ExportFile,
}

impl Audience {
    /// Whether text reaching this audience stays on the machine.
    pub fn is_local(self) -> bool {
        matches!(self, Audience::LocalHuman | Audience::LocalModel)
    }
}

/// Whether `node` is private: by its mark, or by a `private` tag of its own
/// or of its file (a node's tags are its file's tags, then its own). The tag
/// counts by itself so that a reader holding only the node, the daemon
/// among them, needs no stamp to agree.
pub fn is_private(node: &Node) -> bool {
    fields_private(&node.properties, &node.tags)
}

/// [`is_private`] for a reader that has a node's fields without the node (a
/// store row, a CRDT document): the one rule.
pub fn fields_private(
    properties: &std::collections::HashMap<String, String>,
    tags: &[String],
) -> bool {
    properties_private(properties) || tags_make_private(tags)
}

/// Whether a node with these properties is private: the one rule, for a
/// reader that has the properties without the node (a store row).
pub fn properties_private(properties: &std::collections::HashMap<String, String>) -> bool {
    properties.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case(VISIBILITY_KEY) && !v.trim().eq_ignore_ascii_case(PUBLIC)
    })
}

/// Whether `node`'s text may reach `audience`.
pub fn visible_to(node: &Node, audience: Audience) -> bool {
    audience.is_local() || !is_private(node)
}

/// Mark `node` private, replacing any value the property had under any
/// spelling of its key, so a `public` written into a private file loses.
pub fn mark(node: &mut Node) {
    node.properties
        .retain(|k, _| !k.eq_ignore_ascii_case(VISIBILITY_KEY));
    node.properties
        .insert(VISIBILITY_KEY.to_string(), PRIVATE.to_string());
}

/// Whether a file is private by its name.
pub fn path_is_private(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(PRIVATE_FILE_SUFFIX))
}

/// Whether a file's tags make it private.
pub fn tags_make_private(file_tags: &[String]) -> bool {
    file_tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case(PRIVATE_TAG))
}

/// Record that `node` was read from `path`: its source file, and the mark
/// when the file's name makes it private. Every ingest site goes through
/// this, so none can set the file and forget the mark.
pub fn from_file(node: &mut Node, path: &Path) {
    node.source_file = Some(path.to_path_buf());
    if path_is_private(path) {
        mark(node);
    }
}

/// Whether a file may hold private notes: its name says so, or its text
/// names the tag somewhere (whether as a file tag only the parser can say).
/// A superset, used only to decide which files an unstamped store re-reads.
pub fn may_be_private(path: &Path, text: &str) -> bool {
    path_is_private(path) || text.to_ascii_lowercase().contains(PRIVATE_TAG)
}

/// The ids of a KB's private notes.
pub fn private_ids(kb: &crate::KnowledgeBase) -> Vec<String> {
    kb.iter()
        .filter(|(_, n)| is_private(n))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Whether a document's text holds a private note, as a buffer about to
/// leave this editor whole (a shared document, a sync state) is judged: its
/// file's name says so, a `#+filetags:` line carries the tag, or any note in
/// it is private. A text that never names the tag is judged without parsing.
pub fn text_holds_private(path: Option<&Path>, text: &str) -> bool {
    if path.is_some_and(path_is_private) {
        return true;
    }
    if !text.to_ascii_lowercase().contains(PRIVATE_TAG) {
        return false;
    }
    let file_tag = text.lines().any(|l| {
        let l = l.trim_start();
        l.get(..11)
            .is_some_and(|k| k.eq_ignore_ascii_case("#+filetags:"))
            && l[11..]
                .split(':')
                .any(|t| t.trim().eq_ignore_ascii_case(PRIVATE_TAG))
    });
    file_tag || crate::org_ingest::parse_nodes(text).iter().any(is_private)
}

/// Whether `store` has been stamped by this version of the rule: every
/// private note an org directory declares carries its mark. A store that is
/// not may hold private notes unmarked, so an exit must treat all of its
/// text as private (design gap 1).
pub fn is_stamped(store: &crate::CozoKbStore) -> Result<bool, crate::store::KbStoreError> {
    Ok(store.get_meta(STAMP_META_KEY)?.as_deref() == Some(STAMP_VERSION))
}

/// Record that `store` is stamped. Only a pass that read every file of its
/// directory may call this.
pub fn record_stamp(store: &crate::CozoKbStore) -> Result<(), crate::store::KbStoreError> {
    store.set_meta(STAMP_META_KEY, STAMP_VERSION)
}

#[cfg(test)]
#[path = "privacy_tests.rs"]
mod tests;
