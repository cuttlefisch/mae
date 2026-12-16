//! CozoKbStore — graph-native KB persistence using CozoDB (Datalog).
//!
//! Sole KB backend since v0.12.0. Storage engine selected by feature flag:
//! - `storage-sled` (default): sled embedded storage
//! - `storage-sqlite`: CozoDB's native SQLite engine (used by mae-daemon)
//!
//! CozoDB provides:
//! - Datalog query engine with recursive queries
//! - ACID + MVCC transactions
//! - Multiple storage backends (sled, SQLite, RocksDB)
//!
//! Graph algorithms (PageRank, community detection) require the `graph-algo`
//! feature, currently disabled due to upstream `graph_builder` rayon compat
//! issue. Will be re-enabled when upstream fixes land.
//!
//! Split by query domain (schema/db/graph/links/blocks/agenda/health/
//! versioning/vector/suggestions/source_files/util + the `KbStore` trait
//! impl) — formerly a single 4,229-line file, resolved 2026-07. Re-measure
//! before adding substantial new query surface here.

use crate::store::{
    AgendaFilter, Block, HealthReport, KbStore, KbStoreError, Link, MetaMember, NodeVersion,
    PendingUpdate, ReimportStaleFile, SearchHit, SubGraph, VectorHit,
};
use crate::{Node, NodeKind};
use cozo::{DataValue, DbInstance, NamedRows, ScriptMutability, Vector};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) use health::in_degree;
pub use rederive::{RederiveReport, DERIVATION_VERSION};
pub use typed_repair::{TypedRepairReport, TYPED_REPAIR_SUMMARY};

mod agenda;
mod anchors;
pub use anchors::{AnchorLookup, AnchorReport};
mod attachments;
mod blocks;
mod continuations;
pub use continuations::{FoldReport, CONTINUATION_FOLD_SUMMARY};
mod db;
mod drawer_pass;
mod graph;
mod health;
mod kb_store_impl;
mod kind_index;
mod links;
mod private_text;
pub use private_text::PrivateText;
mod rederive;
mod schema;
mod source_files;
pub use source_files::SplitTypeNote;
mod suggestions;
mod typed_edges;
mod typed_repair;
pub use drawer_pass::{DrawerRepairReport, DRAWER_REPAIR_SUMMARY};
mod util;
mod vector;
mod versioning;
#[cfg(feature = "storage-sqlite")]
mod wal;

/// CozoDB-backed KbStore using SQLite embedded storage.
pub struct CozoKbStore {
    db: DbInstance,
    path: PathBuf,
    /// Checkpoints the WAL of a sqlite store, which cozo never does (see
    /// `wal::Checkpointer`). `None` for an in-memory or sled store.
    #[cfg(feature = "storage-sqlite")]
    checkpointer: Option<wal::Checkpointer>,
    /// Mutating scripts run through this handle (`after_write`). A reader
    /// that derives something from the store (the privacy guard's index)
    /// compares it to know whether to derive again. It does not see writes
    /// by another process to the same file.
    generation: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for CozoKbStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CozoKbStore")
            .field("path", &self.path)
            .finish()
    }
}

#[cfg(test)]
pub(crate) mod test_hooks;
#[cfg(test)]
mod tests;
