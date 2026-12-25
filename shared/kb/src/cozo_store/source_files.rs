//! Source-file tracking for the ingestion pipeline: persisting an
//! in-memory `KnowledgeBase` into this store, recording/looking up a
//! file's content hash + produced node ids (with retraction of ids the
//! file no longer produces), and removing/listing tracked files.

use super::util::{btree_params, cozo_err, dv_str};
use super::*;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

impl CozoKbStore {
    /// Persist all nodes from an in-memory `KnowledgeBase` into this CozoDB store.
    ///
    /// Used by `build-manual-kb` to create the pre-built manual KB file.
    /// Returns the number of nodes persisted.
    pub fn persist_nodes(&self, kb: &crate::KnowledgeBase) -> Result<usize, KbStoreError> {
        let mut count = 0;
        for node in kb.nodes_values() {
            self.insert_node(node)?;
            count += 1;
        }
        Ok(count)
    }
    /// Record a source file's metadata for incremental ingestion.
    ///
    /// Retracts any id this file previously produced but no longer does (e.g.
    /// an in-place `:ID:` edit) — without this, a full `:kb-reimport` never
    /// self-heals a renamed id, since re-walking the directory only ever
    /// upserts whatever the file currently contains and this function's
    /// deletion-detection (`federation.rs`) only fires on whole-file removal.
    pub fn record_source_file(
        &self,
        file_path: &str,
        content_hash: &str,
        mtime: i64,
        node_ids: &[String],
    ) -> Result<(), KbStoreError> {
        let dropped = self.record_source_file_deferred(file_path, content_hash, mtime, node_ids)?;
        // An id another tracked file now claims has MOVED, not gone: a node
        // split out into a new file that the walk reached first. Deleting it
        // here removed a node that is still on disk (until the next full pass
        // re-parsed its new file). If that claimant is itself a deleted file,
        // the vanished-file sweep removes the node.
        let mut unclaimed = Vec::new();
        for id in dropped {
            if !self.claimed_by_another_file(&id, file_path)? {
                unclaimed.push(id);
            }
        }
        self.retract_ids(&unclaimed)
    }

    /// [`Self::record_source_file`] without the retraction: records the file
    /// and returns every id it previously produced and no longer does, whether
    /// or not another record lists it. Deletes nothing.
    ///
    /// @ai-caution: [kb-ingest] A record lists what its file declared when it
    /// was written, and records written before duplicates were recorded list
    /// only the ids their file claimed first. So "no other record claims it"
    /// does not mean "no file declares it": a caller retracts these only after
    /// checking the files themselves (`federation::still_declared`). And an
    /// id another record does list still holds this file's old text, so the
    /// caller takes its text from a file that declares it now.
    pub fn record_source_file_deferred(
        &self,
        file_path: &str,
        content_hash: &str,
        mtime: i64,
        node_ids: &[String],
    ) -> Result<Vec<String>, KbStoreError> {
        let dropped: Vec<String> = self
            .get_source_file_node_ids(file_path)?
            .into_iter()
            .filter(|id| !node_ids.contains(id))
            .collect();
        self.put_source_file(file_path, content_hash, mtime, node_ids)?;
        Ok(dropped)
    }

    /// Delete `ids`, nodes no file makes any more (a headline removed, or a
    /// type note's headline now read as an anchor of the note). What each held
    /// stays restorable (ADR-116): node history outlives the node. Seeded
    /// content is regenerable and is not versioned, as on insert.
    pub fn retract_ids(&self, ids: &[String]) -> Result<(), KbStoreError> {
        for old_id in ids {
            if self
                .get_node_light(old_id)?
                .is_some_and(|n| n.source != Some(crate::NodeSource::Seed))
            {
                self.snapshot_version(old_id, "removed: its file no longer makes it a node")?;
            }
            self.delete_node(old_id)?;
        }
        Ok(())
    }

    fn put_source_file(
        &self,
        file_path: &str,
        content_hash: &str,
        mtime: i64,
        node_ids: &[String],
    ) -> Result<(), KbStoreError> {
        let node_ids_json =
            serde_json::to_string(node_ids).map_err(|e| KbStoreError::Storage(e.to_string()))?;
        let now = self.now_epoch();
        self.run_mut_params(
            r#"?[file_path, content_hash, last_mtime, node_ids_json, last_import] <- [[
                $file_path, $content_hash, $last_mtime, $node_ids_json, $now
            ]]
            :put source_files {
                file_path => content_hash, last_mtime, node_ids_json, last_import
            }"#,
            btree_params([
                ("file_path", dv_str(file_path)),
                ("content_hash", dv_str(content_hash)),
                ("last_mtime", DataValue::from(mtime)),
                ("node_ids_json", dv_str(&node_ids_json)),
                ("now", DataValue::from(now)),
            ]),
        )
        .map_err(cozo_err)?;
        Ok(())
    }
    /// For each of `ids`, the tracked files whose record lists it. Reads the
    /// records once, whatever the number of ids.
    pub fn files_recording(
        &self,
        ids: &std::collections::HashSet<String>,
    ) -> Result<HashMap<String, Vec<String>>, KbStoreError> {
        let result = self
            .run_immut_params(
                r#"?[fp, node_ids_json] := *source_files{file_path: fp, node_ids_json}"#,
                btree_params([]),
            )
            .map_err(cozo_err)?;
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for row in result.rows {
            let (Some(fp), Some(json)) = (row[0].get_str(), row[1].get_str()) else {
                continue;
            };
            let listed: Vec<String> = serde_json::from_str(json).unwrap_or_default();
            for id in listed.into_iter().filter(|i| ids.contains(i)) {
                out.entry(id).or_default().push(fp.to_string());
            }
        }
        Ok(out)
    }
    /// Whether a tracked source file other than `except` lists `id` among the
    /// nodes it produced.
    fn claimed_by_another_file(&self, id: &str, except: &str) -> Result<bool, KbStoreError> {
        // `node_ids_json` is a JSON array of strings, so the id's own JSON
        // encoding (quotes included) matches only a whole element.
        let needle = serde_json::to_string(id).map_err(|e| KbStoreError::Storage(e.to_string()))?;
        let result = self
            .run_immut_params(
                r#"?[fp] := *source_files{file_path: fp, node_ids_json},
                            fp != $except, str_includes(node_ids_json, $needle)
                   :limit 1"#,
                btree_params([("except", dv_str(except)), ("needle", dv_str(&needle))]),
            )
            .map_err(cozo_err)?;
        Ok(!result.rows.is_empty())
    }
    /// Get a source file's stored content hash (for change detection).
    pub fn get_source_file_hash(&self, file_path: &str) -> Result<Option<String>, KbStoreError> {
        let result = self
            .run_immut_params(
                r#"?[content_hash] := *source_files{file_path: $fp, content_hash}"#,
                btree_params([("fp", dv_str(file_path))]),
            )
            .map_err(cozo_err)?;
        Ok(result
            .rows
            .first()
            .and_then(|r| r[0].get_str())
            .map(|s| s.to_string()))
    }
    /// Every file's record: the ids it declares, whichever file a pass read
    /// first. An unreadable record is an error, never an empty list.
    pub fn source_file_records(&self) -> Result<Vec<(String, Vec<String>)>, KbStoreError> {
        let result = self
            .run_immut_params(
                r#"?[file_path, node_ids_json] := *source_files{file_path, node_ids_json}"#,
                std::collections::BTreeMap::new(),
            )
            .map_err(cozo_err)?;
        result
            .rows
            .iter()
            .map(|row| {
                let path = row[0].get_str().unwrap_or_default().to_string();
                let json = row[1].get_str().unwrap_or("[]");
                let ids = serde_json::from_str(json).map_err(|e| {
                    KbStoreError::Storage(format!("source file record of {path}: {e}"))
                })?;
                Ok((path, ids))
            })
            .collect()
    }

    /// Get node IDs associated with a source file (for deletion on file removal).
    pub fn get_source_file_node_ids(&self, file_path: &str) -> Result<Vec<String>, KbStoreError> {
        let result = self
            .run_immut_params(
                r#"?[node_ids_json] := *source_files{file_path: $fp, node_ids_json}"#,
                btree_params([("fp", dv_str(file_path))]),
            )
            .map_err(cozo_err)?;
        if let Some(row) = result.rows.first() {
            if let Some(json) = row[0].get_str() {
                let ids: Vec<String> = serde_json::from_str(json).unwrap_or_default();
                return Ok(ids);
            }
        }
        Ok(Vec::new())
    }
    /// Remove a source file record and the nodes it produced — except any in
    /// `still_produced`, which another file (or the same file under another path
    /// spelling) produced in the current pass. Returns the ids actually deleted,
    /// each kept as a version first ([`Self::retract_ids`]).
    ///
    /// @ai-caution: [kb-truth] Never delete without the exception set. A renamed
    /// file, or a directory walked under a new spelling, re-imports the SAME ids
    /// under a new key; deleting by the stale key alone wiped them.
    pub fn remove_source_file(
        &self,
        file_path: &str,
        still_produced: &std::collections::HashSet<String>,
    ) -> Result<Vec<String>, KbStoreError> {
        let node_ids: Vec<String> = self
            .get_source_file_node_ids(file_path)?
            .into_iter()
            .filter(|id| !still_produced.contains(id))
            .collect();
        // Through `retract_ids`, the one removal that keeps a version first
        // (ADR-116): a file gone from the directory takes its notes out of the
        // store, never out of their history. Deleting them here directly
        // dropped any text only the store held, with nothing to restore.
        self.retract_ids(&node_ids)?;
        self.run_mut_params(
            r#"?[file_path] <- [[$fp]]
            :rm source_files {file_path}"#,
            btree_params([("fp", dv_str(file_path))]),
        )
        .map_err(cozo_err)?;
        Ok(node_ids)
    }
    /// Build a reverse index (node id -> source file path) from the
    /// `source_files` relation.
    ///
    /// The `nodes` relation itself has no `source_file` column — only this
    /// file->node_ids mapping persists it, written by `record_source_file`
    /// during ingest. `load_all` uses this to reconstruct each `Node`'s
    /// `source_file` at load time; without it, `source_file` is `None` for
    /// every node loaded from a fresh store open (correct only transiently,
    /// in the same process that just ingested it), and `kb_node_source_file`
    /// reports "No source file" for nodes whose backing file plainly exists
    /// on disk. See #323-adjacent investigation, 2026-07-13.
    pub fn source_file_by_node_id(&self) -> Result<HashMap<String, PathBuf>, KbStoreError> {
        let result = self
            .run_immut(r#"?[file_path, node_ids_json] := *source_files{file_path, node_ids_json}"#)
            .map_err(cozo_err)?;
        let mut map = HashMap::new();
        for row in &result.rows {
            let Some(file_path) = row.first().and_then(|v| v.get_str()) else {
                continue;
            };
            let Some(json) = row.get(1).and_then(|v| v.get_str()) else {
                continue;
            };
            let ids: Vec<String> = serde_json::from_str(json).unwrap_or_default();
            let path = PathBuf::from(file_path);
            for id in ids {
                map.insert(id, path.clone());
            }
        }
        Ok(map)
    }
    /// List all tracked source files with their content hashes.
    /// Every tracked key, by the canonical spelling of its path. Build it ONCE
    /// for an operation that looks up many files (retirement's gate).
    pub fn source_files_by_canonical_path(
        &self,
    ) -> Result<HashMap<std::path::PathBuf, String>, KbStoreError> {
        Ok(self
            .list_source_files()?
            .into_iter()
            .map(|(key, _, _)| {
                (
                    crate::paths::canonical_lenient(std::path::Path::new(&key)),
                    key,
                )
            })
            .collect())
    }

    /// The `source_files` key under which `path` was recorded, whatever
    /// spelling of its directory the key used (#832).
    ///
    /// Ingest keys a file by the path it walked, so a KB imported through a
    /// symlink, a `..` path, or before canonicalisation carries keys an exact
    /// lookup never matches — retirement then called every file
    /// never-imported, and the stale-archive guard failed OPEN. Exact spelling
    /// first (one keyed query, the normal case), then the canonical one; only
    /// when both miss, and only for an `.org` file (the only kind a KB
    /// imports), the canonical index — a scan of the tracked keys.
    pub fn source_file_key(&self, path: &std::path::Path) -> Result<Option<String>, KbStoreError> {
        let raw = path.to_string_lossy().into_owned();
        if self.get_source_file_hash(&raw)?.is_some() {
            return Ok(Some(raw));
        }
        let canon = crate::paths::canonical_lenient(path);
        let canon_key = canon.to_string_lossy().into_owned();
        if canon_key != raw && self.get_source_file_hash(&canon_key)?.is_some() {
            return Ok(Some(canon_key));
        }
        if path.extension().and_then(|e| e.to_str()) != Some("org") {
            return Ok(None);
        }
        Ok(self.source_files_by_canonical_path()?.remove(&canon))
    }

    pub fn list_source_files(&self) -> Result<Vec<(String, String, i64)>, KbStoreError> {
        let result = self
            .run_immut(
                r#"?[file_path, content_hash, last_mtime]
                   := *source_files{file_path, content_hash, last_mtime}
                   :order file_path"#,
            )
            .map_err(cozo_err)?;
        let mut files = Vec::with_capacity(result.rows.len());
        for row in &result.rows {
            let fp = row[0].get_str().unwrap_or("").to_string();
            let hash = row[1].get_str().unwrap_or("").to_string();
            let mtime = row.get(2).and_then(|v| v.get_int()).unwrap_or(0);
            files.push((fp, hash, mtime));
        }
        Ok(files)
    }

    /// Detect tracked source files whose on-disk mtime no longer matches
    /// what was recorded at last import (`kb-reimport`/`kb-register`) — a
    /// still file-tethered node's org file may have been edited since, and
    /// nothing else surfaces this proactively. Intentionally lazy — call
    /// on-demand (e.g. `kb_id_audit`), not on every drain tick, mirroring
    /// `KnowledgeBase::detect_ghost_ids`'s "group by file, stat/read once
    /// per distinct file" shape (that method compares in-memory
    /// `Node.source_file` against re-parsed content; this one compares the
    /// **persisted** `source_files` mtime/hash instead, which is what a
    /// `CozoKbStore`-only signal needs). A deleted file is `federation.rs`'s
    /// `Full`-reimport-mode concern, not this one's — skipped here, not
    /// flagged as changed.
    pub fn detect_reimport_stale_files(&self) -> Result<Vec<ReimportStaleFile>, KbStoreError> {
        let mut out = Vec::new();
        for (file_path, stored_hash, stored_mtime) in self.list_source_files()? {
            let path = PathBuf::from(&file_path);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let current_mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if current_mtime == stored_mtime {
                continue;
            }
            let content_changed = std::fs::read_to_string(&path)
                .map(|c| hex::encode(Sha256::digest(c.as_bytes())) != stored_hash)
                .unwrap_or(true);
            let node_ids = self.get_source_file_node_ids(&file_path)?;
            out.push(ReimportStaleFile {
                file_path: path,
                node_ids,
                stored_mtime,
                current_mtime,
                content_changed,
            });
        }
        Ok(out)
    }
}

/// A type note an earlier ingest split into nodes (ADR-121 D4): its file's
/// row lists the type note and the nodes made of its headlines, which an
/// ingest now keeps whole as anchors. Reported, never rewritten here: a
/// native KB has no file to re-read, and turning its nodes back into one is
/// a repair of its own, with backups, on an owner's word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitTypeNote {
    pub file: String,
    pub type_note: String,
    /// The other nodes made from the same file, sorted.
    pub parts: Vec<String>,
}

impl CozoKbStore {
    /// Every type note an earlier ingest split. Reads only.
    pub fn split_type_notes(&self) -> Result<Vec<SplitTypeNote>, KbStoreError> {
        let types: std::collections::BTreeSet<String> = self
            .ids_of_kind(crate::types::TYPE_KIND)?
            .into_iter()
            .collect();
        let mut out = Vec::new();
        for (file, _, _) in self.list_source_files()? {
            let ids = self.get_source_file_node_ids(&file)?;
            // The file's own node is the first an ingest records; only a
            // FILE whose kind is kb-type is a type note (a headline written
            // `:KIND: kb-type` is split like any other, and is no finding).
            let Some(note) = ids.first().filter(|i| types.contains(*i)) else {
                continue;
            };
            let mut parts = Vec::new();
            for id in ids.iter().filter(|i| *i != note) {
                if self.get_node_light(id)?.is_some() {
                    parts.push(id.clone());
                }
            }
            if parts.is_empty() {
                continue;
            }
            parts.sort();
            out.push(SplitTypeNote {
                file: file.clone(),
                type_note: note.clone(),
                parts,
            });
        }
        out.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(out)
    }
}
