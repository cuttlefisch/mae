//! Library interface for mae-daemon integration tests.
//!
//! The primary entry point is the binary (`main.rs`). This lib re-exports
//! modules needed by integration tests.
//!
//! @stability: stable

pub mod activity;
pub mod artifact_store;
pub mod blob_store;
pub mod checkpoint;
pub mod collab_handler;
pub mod content_op_policy;
pub mod directory;
pub mod doc_editors;
pub mod doc_store;
pub mod history_verify;
pub mod https_rpc;
pub mod identity_binding;
pub mod kb_doc_migration;
pub mod kb_floor_model;
pub mod kb_query;
pub mod lease_fence;
pub mod member_label;
pub mod message_limits;
pub mod node_anchors;
pub mod node_bin;
pub mod node_bin_purge;
pub mod node_bin_reads;
pub mod oauth_self_issue;
pub mod operator_socket;
pub mod operator_user;
pub mod private_view;
pub mod projector;
pub mod quota;
pub mod review;
pub mod rfc3339;
pub mod search_index;
pub mod seed;
pub mod sign_in;
pub mod site;
pub mod site_cache;
pub mod site_components;
pub mod site_highlight;
pub mod storage;
pub mod store_lock;
pub mod verify_checks;

/// Short git SHA of this build (`-dirty` if the tree had uncommitted changes,
/// "unknown" if built outside a git checkout). Set by `build.rs`. Reported in
/// the startup log, `--version`, and the `$/debug` response so an editor's
/// `collab-doctor` can detect an editor↔daemon build mismatch across machines.
pub const BUILD_SHA: &str = match option_env!("MAE_BUILD_SHA") {
    Some(s) => s,
    None => "unknown",
};

#[cfg(test)]
mod private_writers_tests;
