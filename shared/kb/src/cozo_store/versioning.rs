//! Node versioning (Phase H): append-only snapshots with content-hash
//! integrity checks, version history, and checksum-verified restore.

use super::util::{btree_params, cozo_err, dv_str};
use super::*;

impl CozoKbStore {
    /// Insert a node, first snapshotting the row it is about to replace **if
    /// that row exists and its content actually differs**.
    ///
    /// This is the write path for text→store ingest, which is a destructive
    /// whole-row `:put` (`update_node` IS `insert_node`, with no merge anywhere).
    /// Until this existed, `snapshot_version` had no production caller at all —
    /// only `restore_version` called it, to snapshot before its own overwrite —
    /// so `kb_history` was always empty and `kb_restore` could not undo a
    /// clobber, which is the single thing it exists to do.
    ///
    /// **Bounded by construction.** The common case by far is re-ingesting an
    /// unchanged file, and that writes no version: the content hash is compared
    /// first. A version is appended only when bytes that a user could care about
    /// are genuinely about to be replaced by different bytes.
    ///
    /// @ai-caution: [kb-truth] Deliberately NOT wired into `insert_node`
    /// itself. The projector also writes through `insert_node`, and projection
    /// is *derived* state — snapshotting it would append a version per node on
    /// every full rebuild while recording nothing a user could want restored.
    /// History belongs to authored writes, not to re-derivation.
    pub fn insert_node_with_history(
        &self,
        node: &Node,
        change_summary: &str,
    ) -> Result<bool, KbStoreError> {
        let snapshotted = match self.get_node(&node.id)? {
            // Seeded content is code-generated and regenerable from the binary
            // (ADR-104), so an ingest overwriting it is not a data-loss event and
            // there is nothing a user could want restored. Skipping it is also
            // what makes the "bounded" claim above true: MAE seeds nodes and THEN
            // ingests a corpus over them, so without this the very first ingest
            // would snapshot every seeded node it touches. `kb_snapshot_primary_to_store`
            // already skips Seed nodes for the same reason.
            Some(existing) if existing.source == Some(crate::NodeSource::Seed) => false,
            Some(existing) if !Self::same_versioned_content(&existing, node) => {
                self.snapshot_version(&node.id, change_summary)?;
                true
            }
            _ => false,
        };
        self.insert_node(node)?;
        Ok(snapshotted)
    }

    /// Whether two nodes agree on every field a version snapshot records.
    ///
    /// Compares exactly what [`NodeVersion::compute_hash_v2`] covers, so a
    /// change this reports is a change the snapshot would actually capture, and
    /// a restore bring back — anything broader would append versions that
    /// restore to an identical state. The properties are part of it (ADR-116:
    /// a version records the whole node); until they were, a change to them
    /// alone, by an edit or a reread, kept no version.
    fn same_versioned_content(a: &Node, b: &Node) -> bool {
        a.title == b.title
            && a.body == b.body
            && a.tags == b.tags
            && a.todo_state == b.todo_state
            && a.priority == b.priority
            && a.properties == b.properties
    }

    /// Snapshot the current state of a node into node_versions.
    /// Computes a content checksum for tamper detection (SOC II audit trail).
    pub fn snapshot_version(&self, id: &str, change_summary: &str) -> Result<i64, KbStoreError> {
        // Get current max version for this node
        let ver_result = self
            .run_immut_params(
                "?[v] := id = $id, *node_versions{id, version: v} :order -v :limit 1",
                btree_params([("id", dv_str(id))]),
            )
            .map_err(cozo_err)?;
        let next_version = ver_result
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.get_int())
            .unwrap_or(0)
            + 1;

        // Read current node state
        let node = self
            .get_node(id)?
            .ok_or_else(|| KbStoreError::NotFound(id.to_string()))?;

        let tags_json = serde_json::to_string(&node.tags).unwrap_or_else(|_| "[]".to_string());
        let properties_json = NodeVersion::canonical_properties(&node.properties);
        let todo_state_str = node.todo_state.as_deref().unwrap_or("");
        let priority_str = node.priority.map(|c| c.to_string()).unwrap_or_default();
        let content_hash = NodeVersion::compute_hash_v2(
            &node.title,
            &node.body,
            &tags_json,
            todo_state_str,
            &priority_str,
            &properties_json,
        );
        let now = self.now_epoch();

        self.run_mut_params(
            r#"?[id, version, title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at] <- [[
                $id, $version, $title, $body, $tags_json, $todo_state, $priority, $properties_json, "", $summary, "local", $hash, $now
            ]]
            :put node_versions {id, version => title, body, tags_json, todo_state, priority, properties_json, assignee, change_summary, author, content_hash, created_at}"#,
            btree_params([
                ("id", dv_str(id)),
                ("version", DataValue::from(next_version)),
                ("title", dv_str(&node.title)),
                ("body", dv_str(&node.body)),
                ("tags_json", dv_str(&tags_json)),
                ("todo_state", dv_str(todo_state_str)),
                ("priority", dv_str(&priority_str)),
                ("properties_json", dv_str(&properties_json)),
                ("summary", dv_str(change_summary)),
                ("hash", dv_str(&content_hash)),
                ("now", DataValue::from(now)),
            ]),
        ).map_err(cozo_err)?;

        Ok(next_version)
    }
    /// Get version history for a node (newest first).
    pub fn node_history(&self, id: &str, limit: usize) -> Result<Vec<NodeVersion>, KbStoreError> {
        let result = self.run_immut_params(
            &format!(
                "?[version, title, body, tags_json, todo_state, priority, properties_json, change_summary, author, content_hash, created_at] := id = $id, *node_versions{{id, version, title, body, tags_json, todo_state, priority, properties_json, change_summary, author, content_hash, created_at}} :order -version :limit {limit}"
            ),
            btree_params([("id", dv_str(id))]),
        ).map_err(cozo_err)?;

        Ok(result
            .rows
            .iter()
            .filter_map(|row| {
                Some(NodeVersion {
                    version: row.first()?.get_int()?,
                    title: row.get(1)?.get_str()?.to_string(),
                    body: row.get(2)?.get_str()?.to_string(),
                    tags_json: row.get(3)?.get_str()?.to_string(),
                    todo_state: row.get(4)?.get_str()?.to_string(),
                    priority: row.get(5)?.get_str()?.to_string(),
                    properties_json: row.get(6)?.get_str()?.to_string(),
                    change_summary: row.get(7)?.get_str()?.to_string(),
                    author: row.get(8)?.get_str()?.to_string(),
                    content_hash: row.get(9)?.get_str()?.to_string(),
                    created_at: row.get(10)?.get_int()?,
                })
            })
            .collect())
    }
    /// Restore a node to a specific version.
    ///
    /// Verifies the content hash before applying to detect tampered versions.
    /// Returns `KbStoreError::Storage` if integrity check fails.
    pub fn restore_version(&self, id: &str, version: i64) -> Result<(), KbStoreError> {
        // Read and checked before anything is written.
        let kept = self.verified_version(id, version)?;
        let restored_properties = kept.properties;

        // Snapshot current state before restore
        self.snapshot_version(id, &format!("pre-restore to v{version}"))?;

        // Get current node to preserve non-versioned fields
        let mut node = self
            .get_node(id)?
            .ok_or_else(|| KbStoreError::NotFound(id.to_string()))?;
        node.title = kept.title;
        node.body = kept.body;
        node.tags = kept.tags;
        node.todo_state = kept.todo_state;
        node.priority = kept.priority;
        if let Some(props) = restored_properties {
            node.properties = props;
        }

        self.update_node(&node)?;

        // Snapshot the restored state
        self.snapshot_version(id, &format!("restored to v{version}"))?;

        Ok(())
    }

    /// Version `version` of node `id`, its hash checked and its fields parsed,
    /// or why it must not be restored. Writes nothing.
    fn verified_version(&self, id: &str, version: i64) -> Result<KeptVersion, KbStoreError> {
        let result = self.run_immut_params(
            "?[title, body, tags_json, todo_state, priority, content_hash, properties_json] := id = $id, version = $version, *node_versions{id, version, title, body, tags_json, todo_state, priority, content_hash, properties_json}",
            btree_params([
                ("id", dv_str(id)),
                ("version", DataValue::from(version)),
            ]),
        ).map_err(cozo_err)?;
        let row = result
            .rows
            .first()
            .ok_or_else(|| KbStoreError::NotFound(format!("{id}@v{version}")))?;
        let field = |i: usize, default: &'static str| {
            row.get(i)
                .and_then(|v| v.get_str())
                .unwrap_or(default)
                .to_string()
        };
        let (title, body, tags_json) = (field(0, ""), field(1, ""), field(2, "[]"));
        let (todo_state_str, priority_str) = (field(3, ""), field(4, ""));
        let (stored_hash, properties_json) = (field(5, ""), field(6, "{}"));
        let stored_hash = stored_hash.as_str();

        // Integrity check: verify content hash before restoring. A `v2:` hash
        // covers the properties, so only then are they restored; an older
        // version's properties are stored but unverified, and stay as they are.
        let covers_properties = stored_hash.starts_with(NodeVersion::HASH_V2);
        let computed_hash = if covers_properties {
            NodeVersion::compute_hash_v2(
                &title,
                &body,
                &tags_json,
                &todo_state_str,
                &priority_str,
                &properties_json,
            )
        } else {
            NodeVersion::compute_hash(&title, &body, &tags_json, &todo_state_str, &priority_str)
        };
        if !stored_hash.is_empty() && stored_hash != computed_hash {
            return Err(KbStoreError::Storage(format!(
                "integrity check failed for {id}@v{version}: stored hash {stored_hash} != computed {computed_hash}"
            )));
        }
        // A version whose properties do not parse is refused whole.
        let properties =
            if covers_properties {
                Some(serde_json::from_str(&properties_json).map_err(|e| {
                    KbStoreError::Storage(format!("{id}@v{version}: properties: {e}"))
                })?)
            } else {
                None
            };
        Ok(KeptVersion {
            title,
            body,
            tags: serde_json::from_str(&tags_json).unwrap_or_default(),
            todo_state: (!todo_state_str.is_empty()).then_some(todo_state_str),
            priority: priority_str.chars().next(),
            properties,
        })
    }
}

/// A version ready to restore: its fields, and its properties when its hash
/// covers them (`None` for a version kept before properties were versioned).
struct KeptVersion {
    title: String,
    body: String,
    tags: Vec<String>,
    todo_state: Option<String>,
    priority: Option<char>,
    properties: Option<std::collections::HashMap<String, String>>,
}
