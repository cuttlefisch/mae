//! KB watcher changes taken from a watcher and not yet applied (#1283).

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

use mae_kb::watch::OrgChange;

/// One instance's changes waiting for a tick, oldest first.
///
/// An upsert reads the file as it is when applied, so a path waits once
/// however often it changed. A removal comes only from a path whose ids an
/// applied upsert recorded, so removals are bounded by the KB's files. What it
/// retracts is decided against the files then on disk, so a path that keeps its
/// earlier place in the queue cannot bring back or lose a node.
#[derive(Debug, Default)]
pub struct WatchBacklog {
    queue: VecDeque<OrgChange>,
    upserts: HashSet<PathBuf>,
}

impl WatchBacklog {
    pub(crate) fn extend(&mut self, changes: impl IntoIterator<Item = OrgChange>) {
        for change in changes {
            if let OrgChange::Upserted(path) = &change {
                if !self.upserts.insert(path.clone()) {
                    continue;
                }
            }
            self.queue.push_back(change);
        }
    }

    pub(crate) fn pop(&mut self) -> Option<OrgChange> {
        let change = self.queue.pop_front()?;
        if let OrgChange::Upserted(path) = &change {
            self.upserts.remove(path);
        }
        Some(change)
    }

    pub(crate) fn len(&self) -> usize {
        self.queue.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}
