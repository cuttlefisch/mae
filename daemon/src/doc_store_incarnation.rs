//! A KB's incarnation, read and replaced through the store.
//!
//! Every member authors a KB's node ops under
//! `derive_kb_client_id_at(principal, epoch, incarnation)`, and the write
//! fence (`collab_handler::enforce_epoch_fence_with_coll`) expects exactly
//! that id. Replacing the incarnation therefore moves every member to a
//! client id it has never used. Every operation that puts a KB's stored
//! documents back to an earlier state replaces it (`checkpoint::import_kb`,
//! `backup install`), so no `(client id, clock)` pair the KB's history held
//! before is ever given to a new operation.
//!
//! @ai-caution: [sync] A KB with no recorded incarnation is at 0, whose
//! client ids equal those derived before incarnations existed. A failed load
//! is an error, never 0: the fence accepts only the current incarnation's
//! client ids, so a value it cannot read refuses the write.

use std::collections::HashMap;

use super::DocStore;
use crate::storage::{IncarnationChange, StorageError};

impl DocStore {
    /// `kb_id`'s incarnation: 0 when it was never set. An error when the
    /// setting cannot be read, which the fence refuses on.
    pub async fn kb_incarnation(&self, kb_id: &str) -> Result<u64, StorageError> {
        if let Some(map) = self.kb_incarnations.read().await.as_ref() {
            return Ok(map.get(kb_id).copied().unwrap_or(0));
        }
        let mut cache = self.kb_incarnations.write().await;
        if cache.is_none() {
            let rows = self.storage.load_kb_incarnations().await?;
            *cache = Some(rows.into_iter().collect::<HashMap<_, _>>());
        }
        Ok(cache
            .as_ref()
            .and_then(|m| m.get(kb_id).copied())
            .unwrap_or(0))
    }

    /// Give `kb_id` a fresh incarnation, durably and logged with `set_by`
    /// and `reason`; the new value, never 0 and never the one it replaces.
    /// Takes effect for the next write the fence checks, when this returns:
    /// the cache changes under the lock the fence reads it through, after
    /// the store committed.
    pub async fn rotate_kb_incarnation(
        &self,
        kb_id: &str,
        set_by: &str,
        reason: &str,
    ) -> Result<u64, StorageError> {
        let current = self.kb_incarnation(kb_id).await?;
        // Held across the storage write: two rotations made at once end with
        // the store and the cache agreeing on whichever wrote last.
        let mut cache = self.kb_incarnations.write().await;
        let value = crate::storage::fresh_incarnation_unlike(current);
        self.storage
            .set_kb_incarnation(kb_id, value, set_by, reason)
            .await?;
        cache
            .get_or_insert_with(Default::default)
            .insert(kb_id.to_string(), value);
        drop(cache);
        // A live session's cached admission is decided again on its next event.
        self.note_access_change(kb_id);
        Ok(value)
    }

    /// Every change of `kb_id`'s incarnation, oldest first.
    pub async fn kb_incarnation_log(
        &self,
        kb_id: &str,
    ) -> Result<Vec<IncarnationChange>, StorageError> {
        self.storage.kb_incarnation_log(kb_id).await
    }

    /// The incarnations `kb_id` had before its current one: 0 first when it
    /// was ever changed, then each value it was given, oldest first.
    pub async fn earlier_kb_incarnations(&self, kb_id: &str) -> Result<Vec<u64>, StorageError> {
        let current = self.kb_incarnation(kb_id).await?;
        let log = self.kb_incarnation_log(kb_id).await?;
        let mut out = Vec::with_capacity(log.len() + 1);
        if current != 0 {
            out.push(0);
        }
        out.extend(
            log.into_iter()
                .map(|c| c.incarnation)
                .filter(|v| *v != current),
        );
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::doc_store::DocStore;
    use crate::storage::SqliteBackend;

    fn open(path: &std::path::Path) -> DocStore {
        DocStore::new(Arc::new(SqliteBackend::open(path).unwrap()), 500)
    }

    /// A KB never restored reads 0; each rotation gives a new non-zero value
    /// that survives a reopen (read from the store, not this process's
    /// cache), and the log keeps who, why and when for each one. Other KBs
    /// are untouched.
    #[tokio::test]
    async fn an_incarnation_is_zero_until_rotated_and_each_rotation_is_durable_and_logged() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("state.db");
        let (a, b) = {
            let store = open(&db);
            assert_eq!(store.kb_incarnation("kb-a").await.unwrap(), 0);
            assert!(store
                .earlier_kb_incarnations("kb-a")
                .await
                .unwrap()
                .is_empty());
            let a = store
                .rotate_kb_incarnation("kb-a", "op-1", "first restore")
                .await
                .unwrap();
            let b = store
                .rotate_kb_incarnation("kb-a", "op-2", "second restore")
                .await
                .unwrap();
            assert!(a != 0 && b != 0 && a != b, "{a} {b}");
            assert_eq!(store.kb_incarnation("kb-a").await.unwrap(), b);
            (a, b)
        };
        let store = open(&db);
        assert_eq!(store.kb_incarnation("kb-a").await.unwrap(), b, "durable");
        assert_eq!(store.kb_incarnation("kb-b").await.unwrap(), 0, "per KB");
        let log = store.kb_incarnation_log("kb-a").await.unwrap();
        let got: Vec<_> = log
            .iter()
            .map(|c| (c.incarnation, c.set_by.as_str(), c.reason.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![(a, "op-1", "first restore"), (b, "op-2", "second restore")]
        );
        assert!(log.iter().all(|c| c.set_at.len() >= 19), "{log:?}");
        assert_eq!(
            store.earlier_kb_incarnations("kb-a").await.unwrap(),
            vec![0, a]
        );
    }
}
