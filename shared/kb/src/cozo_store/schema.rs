//! Schema DDL + one-time setup: relation creation (`ensure_schema`),
//! opening a store (sled/sqlite/mem engines), instance-id bootstrap, the
//! FTS index, and seeding the node/rel-type + view metadata relations.

use super::db::retry_on_transient_sqlite_busy;
use super::util::{btree_params, cozo_err, dv_str, generate_uuid_v4};
use super::*;

/// DDL for the `nodes:fts` full-text index — the SINGLE source of truth, shared
/// by initial schema creation and [`CozoKbStore::rebuild_fts`]. Previously these
/// two sites each carried their own copy of the script, so a fix applied to one
/// silently left the other building a differently-shaped index (principle #8).
///
/// @ai-caution: [kb-search] The `'.'` separator between `title` and `body` is
/// load-bearing and MUST NOT be "tidied" back to a space (`' '`), which is what
/// it used to be and what silently broke KB search for every node.
///
/// CozoDB does not persist the extractor as written. `parse/sys.rs` parses it,
/// partial-evaluates it, and stores `expr.to_string()` — and `Display for
/// DataValue` renders a string constant with Rust's `{:?}`, i.e. always DOUBLE
/// quotes. The stored text is re-parsed by `cozoscript.pest` on every indexed
/// row, where `quoted_string_inner = { char* }` is a NON-atomic rule: pest skips
/// implicit `WHITESPACE` between `char` repetitions, so a double-quoted,
/// ALL-whitespace literal matches zero chars and parses back as the EMPTY
/// string. `title ++ ' ' ++ body` therefore persisted as
/// `concat(concat(title, " "), body)` and evaluated as `title ++ body`, welding
/// the last title token onto the first body token: a node titled
/// `"Quantum Physics"` with body `"Entanglement is spooky."` indexed the tokens
/// `quantum`, `physicsentanglement`, `is`, `spooky` — so `quantum` and `spooky`
/// found it while `physics` and `entanglement` returned nothing at all.
///
/// Any non-whitespace separator survives the round trip. `.` is used because the
/// `Simple` tokenizer splits on `!c.is_alphanumeric()`, making it a hard token
/// boundary, and because it needs no escaping in `{:?}` (an escape would NOT
/// survive: cozoscript does not unescape `\n`, so `'\n'` would come back as a
/// literal backslash + `n`, and `n` IS alphanumeric — it would just glue a
/// stray `n` onto the body's first token instead).
///
/// **`properties_json` and `aliases_json` are indexed deliberately, and #655 is
/// why.** Until then, `body` was the whole org file *including* its
/// `:PROPERTIES:` drawer, so property values were full-text searchable purely as
/// a side effect of being duplicated into the body text. #655 moved the drawer
/// out of `body` (properties are canonical, the drawer is a rendering) — which
/// would have silently deleted that search capability had the extractor not
/// grown to cover the structured fields directly. Aliases join for the same
/// reason: an alias is a name a user searches by.
///
/// Indexing the JSON encoding rather than a flattened string is deliberate: the
/// `Simple` tokenizer splits on `!is_alphanumeric()`, so `{"role":"reference"}`
/// tokenizes to `role`, `reference` — the punctuation falls out on its own, and
/// no second serialization has to be kept in sync with the column (principle #8).
///
/// [`FTS_EXTRACTOR_VERSION`] must be bumped whenever this DDL changes, so that
/// stores carrying an index built by the previous definition are rebuilt on open.
const NODES_FTS_DDL: &str = r#"::fts create nodes:fts {
                extractor: title ++ '.' ++ body ++ '.' ++ properties_json ++ '.' ++ aliases_json,
                tokenizer: Simple,
                filters: [Lowercase]
            }"#;

/// Each node's continuation text (`Node::continuation`), keyed by node id.
/// Only a node with a non-empty continuation has a row.
pub(super) const NODE_CONTINUATIONS_DDL: &str = r#":create node_continuations {
                id: String
                =>
                text: String,
                body_sha: String
            }"#;

/// The search index over [`NODE_CONTINUATIONS_DDL`]: a continuation is text
/// the node's search must find, as its body is. Same tokenizer and filters as
/// [`NODES_FTS_DDL`].
const NODE_CONTINUATIONS_FTS_DDL: &str = r#"::fts create node_continuations:fts {
                extractor: text,
                tokenizer: Simple,
                filters: [Lowercase]
            }"#;

/// Version stamp for [`NODES_FTS_DDL`], persisted in `instance_meta`.
///
/// Bump on any change to the FTS index definition. On open, a store whose stamp
/// differs (or is absent, i.e. predates this mechanism) has its FTS index
/// rebuilt exactly once. Version-stamping rather than comparing the stored
/// manifest text keeps the migration bounded: matching against CozoDB's
/// `Display` output would silently re-trigger a full reindex on every open if a
/// CozoDB upgrade ever changed that formatting.
const FTS_EXTRACTOR_VERSION: &str = "3";

/// `instance_meta` key holding the [`FTS_EXTRACTOR_VERSION`] the on-disk index
/// was built with.
const FTS_VERSION_KEY: &str = "fts_extractor_version";

/// `instance_meta` key holding the KB collection's `body_format` as last learned
/// by the editor. See [`CozoKbStore::collection_body_format`].
const COLLECTION_BODY_FORMAT_KEY: &str = "collection_body_format";

/// Attempts at 200 ms for the derivation lock: 30 minutes, far above any
/// measured pass.
const DERIVATION_LOCK_ATTEMPTS: u32 = 9_000;

/// The file whose OS lock serializes opens of the store at `path` while its
/// derivation pass may run: a hidden sibling, never the store or the creation
/// lock's file.
fn derivation_lock_target(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.derive.lock"))
}

/// Take the derivation lock for the store at `path`, waiting up to
/// [`DERIVATION_LOCK_ATTEMPTS`]. The lock lives as long as the returned handle.
/// Where a lock cannot be taken at all (an unwritable directory, a filesystem
/// without file locks) the open proceeds without one, as the creation lock
/// does.
fn lock_for_derivation(path: &Path) -> Result<Option<std::fs::File>, KbStoreError> {
    let target = derivation_lock_target(path);
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&target)
    else {
        return Ok(None);
    };
    for _ in 0..DERIVATION_LOCK_ATTEMPTS {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(200))
            }
            Err(std::fs::TryLockError::Error(_)) => return Ok(None),
        }
    }
    Err(KbStoreError::Storage(format!(
        "timed out waiting for the derivation lock on {} (another process held it for over \
         30 minutes)",
        path.display()
    )))
}

impl CozoKbStore {
    /// Open (or create) a CozoDB at the given path using the default backend.
    ///
    /// @ai-caution: [storage] sqlite, per ADR-108 -- this used to open **sled**,
    /// which silently disagreed with `kb_storage_engine`'s own sqlite default and
    /// was the reachable path by which new sled stores could still appear. sled
    /// remains compiled ONLY so `migrate_sled_to_sqlite` can read an old store;
    /// no code path may create one.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, KbStoreError> {
        Self::open_with_engine(path, "sqlite")
    }
    /// Open (or create) a CozoDB at the given path with a specific storage engine.
    ///
    /// Supported engines: `"sled"`, `"sqlite"`, `"mem"`.
    /// The caller must ensure the appropriate CozoDB storage feature is enabled.
    pub fn open_with_engine(path: impl Into<PathBuf>, engine: &str) -> Result<Self, KbStoreError> {
        let path = path.into();
        let path_str = path.to_str().unwrap_or("").to_string();
        let engine_owned = engine.to_string();

        // Serialize the whole "create from scratch" window (DB-file/directory
        // creation + schema DDL) across concurrent first-time opens of the SAME
        // path -- a real, reproduced panic (issue #447: "index out of bounds"
        // reading `source_files` mid-schema-creation) when 3+ processes race to
        // open/import into an identical not-yet-existing store. Reuses the
        // existing, already-adversarially-tested (ADR-058 Phase B's 3-way-race
        // test) atomic-exclusive-create advisory lock rather than a new
        // mechanism (principle #8) -- `acquire_lock`'s own doc comment names
        // exactly this scenario: "the very first write on a fresh machine...
        // multiple simultaneously-starting processes racing to create that same
        // [path]". Held only across store creation, not the store's whole
        // lifetime -- once schema exists, ordinary concurrent read/write is
        // safe under CozoDB's per-instance write lock for callers sharing one
        // `Db`/`CozoKbStore`. **Correction, found via a real CI failure, not
        // assumed:** this ADR-004/ADR-054 "WAL + busy-retry" framing does NOT
        // hold across *separate* `Db` instances opened against the same file
        // (as this function's own concurrent-open callers are, by
        // definition) -- direct inspection of `cozo-0.7.6/src/storage/
        // sqlite.rs` confirms `new_cozo_sqlite` never sets `journal_mode=WAL`
        // or `busy_timeout`, and each `open_with_engine` call constructs a
        // wholly separate `SqliteStorage` with its own private
        // `Arc<ShardedLock<()>>` -- cozo's own write-serialization is
        // per-instance, not per-file, and its own internal bootstrap
        // statement (`create table if not exists cozo`) `.unwrap()`s the
        // result rather than retrying `SQLITE_BUSY`/"database is locked",
        // so a *new* connection opening while a *different*, already-open
        // connection from an earlier opener is mid-write-transaction can
        // panic instead of waiting. See the retry loop immediately below,
        // which exists specifically to absorb that gap -- this ADR-004 claim
        // is corrected directly in `docs/adr/004-kb-scaling.md`'s own Tier 1
        // section (a real, disproven claim gets the doc fixed, not a second
        // unverified repetition of it here).
        //
        // The retry budget here is deliberately much wider than
        // `with_locked_update`'s (30 x 20ms = 600ms, sized for a small TOML
        // save): schema creation is a one-time, bounded event where N-1
        // waiting openers may each need to wait out a full turn of the
        // relation-creation sequence ahead of them, not a hot path where
        // latency matters. A real 5-way adversarial test caught the original
        // 600ms budget as too tight under genuine contention. Acquisition is
        // also load-bearing here, unlike `with_locked_update`'s "proceed
        // anyway" best-effort semantics -- proceeding unlocked after a
        // failed acquisition would silently reintroduce the exact race this
        // fix exists to close, so a still-unacquired guard after the full
        // budget is a hard error, not a warning.
        // @ai-caution: [kb-links] The derivation lock, held for the WHOLE open
        // including the one-time edge-derivation pass (and the body repair in
        // it), which can take many seconds on a large store (tens of seconds
        // measured on a large store). It serializes passes across processes (the editor and
        // mae-daemon open the same stores), so two never run at once, and a
        // second opener waits here, with a long budget, and then loads the
        // repaired store: it never holds pre-repair bodies in memory, and never
        // trips the creation lock's 5 s limit below. Acquired BEFORE that lock
        // and before the database is opened, so no other opener's bootstrap
        // runs during the pass's writes. An ordinary open (stamp current) holds
        // it for milliseconds. It is an OS file lock on an open handle (flock;
        // LockFileEx on Windows), so the kernel releases it when the holder
        // exits or is killed: no PID to go stale or be reused (a restarted
        // container daemon is PID 1 again), and no lock-file content to tear.
        // Only an existing store can need the pass's repair: a new one is empty,
        // and its creation is serialized by the creation lock below. So a new
        // store (a staging build, a test) gets no lock file at all.
        let _derive_lock =
            if !path.as_os_str().is_empty() && path != Path::new(":memory:") && path.exists() {
                lock_for_derivation(&path)?
            } else {
                None
            };
        let _create_guard = if !path.as_os_str().is_empty() && path != Path::new(":memory:") {
            let guard = mae_mcp::file_lock::LockGuard::try_acquire_with_retry(
                &path,
                200,
                std::time::Duration::from_millis(25),
            );
            if !guard.acquired() {
                return Err(KbStoreError::Storage(format!(
                    "timed out waiting for the store-creation lock on {} (another process/\
                     thread held it for over 5s -- see issue #447)",
                    path.display()
                )));
            }
            Some(guard)
        } else {
            None
        };

        // See ROADMAP.md's "Architecture Debt" section for the cross-reference this
        // marker (and its sibling below) is tracked under.
        //
        // @ai-caution: [architecture-debt] sled 0.34's PageCache::start can panic
        // (not just Err) — "tried to serialize Uninitialized" in
        // sled::pagecache::snapshot — when opening a directory it can't use as a
        // valid store (permission-denied, corrupt/partial). Caught here so a broken
        // on-disk KB store degrades to a normal open failure instead of crashing the
        // editor at startup. Reproduced via `cargo test --release` under full-suite
        // load; see the two adversarial tests in crates/mae/src/bootstrap.rs that hit
        // this path (`init_kb_federation_notifies_on_a_real_store_open_failure`,
        // `init_kb_federation_notifies_on_a_real_migration_failure`).
        //
        // @ai-caution: [architecture-debt] a SECOND, distinct panic source lives in
        // the SAME `DbInstance::new` call for the sqlite engine specifically: a real
        // CI failure (nightly leg, not reproduced locally in dozens of runs --
        // genuinely timing-dependent) caught `new_cozo_sqlite`'s own bootstrap
        // `create table if not exists cozo` statement `.unwrap()`ing a
        // `SQLITE_BUSY`/"database is locked" `Err` while a DIFFERENT, already-open
        // `CozoKbStore` (a separate `Db` instance against the same file, opened by
        // an earlier concurrent caller of this same function) was mid-write-
        // transaction. This is NOT the same race the advisory lock above closes
        // (that one only serializes concurrent *entries into this function*) --
        // ADR-004's assumed "SQLite WAL + busy-retry" safety net did not exist
        // in cozo 0.7.6 (`journal_mode`/`busy_timeout` are never configured,
        // confirmed by direct source read). **Half of it exists now**: MAE sets
        // WAL out of band above, since it is a file-header property rather than
        // a connection one. `busy_timeout` is still absent, which is why the
        // application-level retry in `db.rs` remains. Since that gap lives in an external crate, MAE
        // compensates here: a bounded
        // retry specifically for this transient, well-understood SQLite condition
        // (never for a genuinely corrupt store, which is a different panic
        // message and correctly still fails fast below).
        // Put the file into WAL mode BEFORE cozo opens it. WAL is a header
        // property, so this persists into every cozo connection thereafter --
        // see `wal::ensure_wal`, which also explains why the pragma's own return
        // value is the portable "can this filesystem do WAL" check. Best-effort:
        // a store that stays in rollback-journal mode still works, just more
        // slowly under cross-process contention.
        // No `path.exists()` guard: `Connection::open` CREATES the file, so a
        // brand-new store is born in WAL mode rather than converting on its
        // second open. cozo's own bootstrap is `create table if not exists`, so
        // an empty database file waiting for it is fine.
        #[cfg(feature = "storage-sqlite")]
        if engine == "sqlite" {
            super::wal::ensure_wal(path.as_ref());
        }

        let db = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            retry_on_transient_sqlite_busy(|| DbInstance::new(&engine_owned, &path_str, ""))
        }))
        .map_err(|_| {
            KbStoreError::Storage(format!(
                "CozoDB open ({engine}) panicked internally (store directory likely \
                 inaccessible or corrupt)"
            ))
        })?
        .map_err(|e| KbStoreError::Storage(format!("CozoDB open ({engine}) failed: {e}")))?;

        #[cfg(feature = "storage-sqlite")]
        let checkpointer = (engine == "sqlite").then(|| super::wal::Checkpointer::new(&path));
        let store = Self {
            db,
            path,
            #[cfg(feature = "storage-sqlite")]
            checkpointer,
            generation: Default::default(),
        };
        store.ensure_schema()?;
        // The pass runs after the creation lock is released (other openers
        // are held by the derivation lock above, with its longer budget).
        drop(_create_guard);
        store.ensure_derivation_current()?;
        store.ensure_anchor_index_current()?;
        Ok(store)
    }
    /// Open an in-memory CozoDB store (for tests). No storage backend needed.
    pub fn open_mem() -> Result<Self, KbStoreError> {
        let db = DbInstance::new("mem", "", "")
            .map_err(|e| KbStoreError::Storage(format!("CozoDB mem open failed: {e}")))?;
        let store = Self {
            db,
            path: PathBuf::from(":memory:"),
            #[cfg(feature = "storage-sqlite")]
            checkpointer: None,
            generation: Default::default(),
        };
        store.ensure_schema()?;
        store.ensure_derivation_current()?;
        store.ensure_anchor_index_current()?;
        Ok(store)
    }
    /// Create schema relations if they don't exist.
    fn ensure_schema(&self) -> Result<(), KbStoreError> {
        // Nodes relation
        self.create_if_absent(
            r#"
            :create nodes {
                id: String
                =>
                title: String,
                kind: String,
                body: String,
                tags_json: String,
                todo_state: String,
                priority: String,
                source: String,
                source_version: Int,
                aliases_json: String,
                properties_json: String,
                crdt_doc: Bytes,
                has_crdt: Bool,
                origin_instance: String,
                assignee: String,
                due_date: Int,
                sprint: String,
                created_at: Int,
                updated_at: Int,
                kind_written: String default '',
                kind_key: String default ''
            }
            "#,
        )?;

        // ADR-114 D1/D3: a store made before the kind columns gains them.
        self.ensure_kind_columns()?;

        // Links relation (typed relationships with confidence)
        self.create_if_absent(
            r#"
            :create links {
                src: String,
                dst: String,
                rel_type: String
                =>
                display: String,
                weight: Float,
                confidence: Float,
                created_at: Int
            }
            "#,
        )?;

        // ADR-121 D5.4: what `links` does not hold about a derived edge (its
        // origin, its byte span, its unrecognised query keys). A SIBLING of
        // `links`, never new columns on it: an older binary keeps writing
        // `links` with its own column list, and never reads this relation.
        // Readers always join it with `links`, so a row an older binary left
        // behind is never seen.
        self.create_if_absent(Self::LINK_META_DDL)?;
        // ADR-121 D5.4 and the T1 amendment: property-origin edges, and the
        // body rows that are the same written link as one. Siblings again,
        // for the same reason: an older binary never touches them.
        self.create_if_absent(Self::PROP_LINKS_DDL)?;
        self.create_if_absent(Self::DRAWER_BODY_LINKS_DDL)?;
        // Each node's continuation (mae-org's: its element's text after its
        // nested nodes, in no body), with its own search index. A sibling of
        // `nodes` for the same reason: an older binary never touches it, and
        // a row it leaves behind is joined only through `nodes`.
        self.create_if_absent(NODE_CONTINUATIONS_DDL)?;
        self.create_if_absent(NODE_CONTINUATIONS_FTS_DDL)?;
        // The anchor index: a sibling of `nodes` again, with each row's body
        // fingerprint, so a row an older binary's rewrite left is never read.
        self.create_if_absent(Self::ANCHORS_DDL)?;
        self.create_if_absent(Self::ANCHORS_DERIVED_DDL)?;
        if let Err(e) = self.run_mut(Self::ANCHORS_INDEX_DDL) {
            let msg = e.to_string();
            if !msg.contains("already exists") && !msg.contains("conflicts with") {
                return Err(cozo_err(e));
            }
        }

        // Pending updates (offline queue)
        self.create_if_absent(
            r#"
            :create pending_updates {
                id: Int
                =>
                kb_id: String,
                node_id: String,
                update_bytes: Bytes,
                created_at: Int
            }
            "#,
        )?;

        // Counter for pending_updates auto-increment
        self.create_if_absent(
            r#"
            :create pending_counter {
                key: String
                =>
                val: Int
            }
            "#,
        )?;

        // Initialize counter if empty
        let result = self
            .run_immut("?[val] := *pending_counter{key: 'counter', val}")
            .map_err(cozo_err)?;
        if result.rows.is_empty() {
            self.run_mut(
                r#"?[key, val] <- [["counter", 0]]
                :put pending_counter {key => val}"#,
            )
            .map_err(cozo_err)?;
        }

        // Tantivy FTS index on nodes (title + body combined) — see
        // `NODES_FTS_DDL` for the separator invariant.
        // NOTE: Post-query verification in fts_search() guards against stale FTS
        // entries (observed with sled backend; kept as defensive measure).
        self.run_mut(NODES_FTS_DDL)
            .or_else(|e| {
                let msg = e.to_string();
                if msg.contains("already exists") || msg.contains("duplicate") {
                    Ok(NamedRows::default())
                } else {
                    Err(e)
                }
            })
            .map_err(cozo_err)?;

        // --- Phase B: Enhanced schema relations ---

        // Schema metadata: queryable type system for node kinds
        self.create_if_absent(
            r#":create node_types {
                kind: String
                =>
                label: String,
                description: String,
                namespace_prefix: String,
                icon: String,
                required_fields_json: String
            }"#,
        )?;

        // Schema metadata: relationship types with inverses
        self.create_if_absent(
            r#":create rel_types {
                name: String
                =>
                label: String,
                description: String,
                inverse_name: String,
                directed: Bool
            }"#,
        )?;

        // Block-level addressing: paragraphs within nodes
        self.create_if_absent(
            r#":create blocks {
                parent_id: String,
                block_idx: Int
                =>
                content: String,
                block_type: String,
                created_at: Int,
                updated_at: Int
            }"#,
        )?;

        // Meta-node composition: ordered member references
        self.create_if_absent(
            r#":create meta_members {
                meta_id: String,
                member_id: String,
                position: Int
                =>
                role: String
            }"#,
        )?;

        // Node versioning: append-only snapshots with content checksums
        self.create_if_absent(
            r#":create node_versions {
                id: String,
                version: Int
                =>
                title: String,
                body: String,
                tags_json: String,
                todo_state: String,
                priority: String,
                properties_json: String,
                assignee: String,
                change_summary: String,
                author: String,
                content_hash: String,
                created_at: Int
            }"#,
        )?;

        // View definitions for task management / agenda
        self.create_if_absent(
            r#":create views {
                id: String
                =>
                title: String,
                kind: String,
                query: String,
                display_config_json: String,
                owner: String,
                created_at: Int,
                updated_at: Int
            }"#,
        )?;

        // AI hygiene suggestion tracking
        self.create_if_absent(
            r#":create hygiene_suggestions {
                node_id: String,
                suggestion_id: Int
                =>
                category: String,
                message: String,
                suggested_action_json: String,
                confidence: Float,
                status: String,
                created_at: Int
            }"#,
        )?;

        // Federation identity (key-value metadata)
        self.create_if_absent(
            r#":create instance_meta {
                key: String
                =>
                val: String
            }"#,
        )?;

        // ADR-061 Phase F / D2: the SEARCHABLE per-node embedding relation is
        // created LAZILY, at the width of the first vector written to it
        // (`CozoKbStore::ensure_embeddings_relation`), not eagerly here at a
        // hardcoded width.
        //
        // It used to be created here as `<F32; 384>` with an
        // `::hnsw create embeddings:semantic` index, pinned to all-MiniLM-L6-v2's
        // dimensionality. That was unusable and measurably so: the shipped default
        // `ai_embedding_model` is `nomic-embed-text` (768-dim), and storing a
        // 768-dim vector returned
        // `Err(Storage("CozoDB: when executing against relation 'embeddings'"))`.
        // The relation had ZERO production writers for its whole life; its tests
        // passed only because they hand-picked 384-dim vectors, which is precisely
        // the "unicorn value chosen around the defect" principle #14 warns about.
        //
        // Dropping the eager create is a lossless migration for existing stores:
        // because nothing ever wrote the relation, any on-disk copy is provably
        // empty. `ensure_embeddings_relation` removes a legacy/mis-dimensioned one
        // rather than trying to migrate its contents.
        //
        // No HNSW index: the index is what forces a compile-time-fixed width, and
        // a brute-force scan over a fixed-width column measures 26ms at 8,000
        // nodes x 768 dims -- ample at this scale, and free of HNSW's awkward
        // deletion story for a corpus that mutates on every edit.

        // ADR-061 Phase B: content-addressed embedding cache -- deliberately a
        // SEPARATE relation from `embeddings` above, not an extra key column on it.
        // `embeddings` is keyed by (id, model) and HNSW-indexed with a FIXED
        // `<F32; 384>` vector width (all-MiniLM-L6-v2's dimension) because it's the
        // relation `vector_search`/`graphrag_search` actually query for similarity.
        // This cache answers a different question -- "have we already paid to embed
        // this exact (content, model, chunking) combination" -- pure exact-key
        // lookup, never similarity-searched, so its `vec` column is a plain
        // variable-length list (`[Float]`), not the fixed-width HNSW type. That
        // also means this cache is NOT locked to any one embedding model's output
        // dimension, unlike `embeddings` -- a real, separately-tracked limitation
        // (see the Phase B implementation note) rather than something this schema
        // change needs to fix. `chunk_version` is a small integer versioning MAE's
        // own chunking algorithm, bumped only when that algorithm changes.
        self.create_if_absent(
            r#":create embedding_cache {
                content_hash: String,
                model: String,
                chunk_version: Int
                =>
                vec: [Float]
            }"#,
        )?;

        // Source file tracking for ingestion pipeline.
        // Enables incremental reimport (only re-parse changed files).
        self.create_if_absent(
            r#":create source_files {
                file_path: String
                =>
                content_hash: String,
                last_mtime: Int,
                node_ids_json: String,
                last_import: Int
            }"#,
        )?;

        // ADR-115 D4: each node's attachments map, projected with the node.
        self.create_if_absent(Self::ATTACHMENTS_DDL)?;

        // Generate instance_id UUID if not already set
        self.ensure_instance_id()?;

        // Rebuild the FTS index if it was built by an older extractor
        // definition. MUST come after `instance_meta` exists.
        self.ensure_fts_index_current()?;

        Ok(())
    }
    /// Rebuild `nodes:fts` if it was built by a superseded [`NODES_FTS_DDL`].
    ///
    /// A CozoDB FTS index is populated at `::fts create` time and incrementally
    /// maintained on write — changing the DDL therefore has NO effect on a store
    /// whose index already exists. Without this, the separator fix documented on
    /// [`NODES_FTS_DDL`] would only ever reach brand-new KBs, and every KB
    /// already on disk would keep silently dropping search terms forever.
    ///
    /// Runs at most once per version bump: the stamp is written after a
    /// successful rebuild, so an interrupted rebuild retries on the next open
    /// rather than being recorded as done.
    /// Read one `instance_meta` value. `None` = never stamped.
    ///
    /// Extracted rather than inlined a second time: `ensure_fts_index_current`
    /// and `ensure_embeddings_relation` both stamp a schema-version-ish key into
    /// this relation, and principle #8 says one mechanism, not two copies of a
    /// five-line query.
    pub(crate) fn get_meta(&self, key: &str) -> Result<Option<String>, KbStoreError> {
        Ok(self
            .run_immut_params(
                "?[val] := *instance_meta{key: $key, val}",
                btree_params([("key", dv_str(key))]),
            )
            .map_err(cozo_err)?
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.get_str())
            .map(|s| s.to_string()))
    }

    /// Stamp one `instance_meta` value.
    pub(crate) fn set_meta(&self, key: &str, val: &str) -> Result<(), KbStoreError> {
        self.run_mut_params(
            r#"?[key, val] <- [[$key, $val]] :put instance_meta {key => val}"#,
            btree_params([("key", dv_str(key)), ("val", dv_str(val))]),
        )
        .map_err(cozo_err)?;
        Ok(())
    }

    /// The `body_format` this store's KB collection last declared, as recorded
    /// by the editor when it learned it (`None` = MAE's own format, or never
    /// recorded).
    ///
    /// A local, durable copy of a marker whose truth is the KB's collection
    /// CRDT: the editor holds that CRDT only in memory, from the moment it joins
    /// (or reconnects) until it exits, so without this copy a restarted, offline
    /// editor could not tell that the KB it is about to write is one it must not
    /// write. See mae-core `kb_ops::literal_guard`.
    pub fn collection_body_format(&self) -> Result<Option<String>, KbStoreError> {
        Ok(self
            .get_meta(COLLECTION_BODY_FORMAT_KEY)?
            .filter(|s| !s.is_empty()))
    }

    /// Record (`Some`) or clear (`None`) [`Self::collection_body_format`].
    pub fn set_collection_body_format(&self, format: Option<&str>) -> Result<(), KbStoreError> {
        self.set_meta(COLLECTION_BODY_FORMAT_KEY, format.unwrap_or(""))
    }

    fn ensure_fts_index_current(&self) -> Result<(), KbStoreError> {
        let stamped = self.get_meta(FTS_VERSION_KEY)?;

        if stamped.as_deref() == Some(FTS_EXTRACTOR_VERSION) {
            return Ok(());
        }

        // A failed rebuild must NOT stop the store from opening. `nodes` can be
        // on disk at an older/short arity (the artifact
        // `load_all_tolerates_query_bind_failure` pins), and `::fts create`
        // binds against it — propagating that error here would turn a store
        // that previously degraded gracefully into one that cannot be opened
        // at all, re-breaking the `kb_join` abort + main-thread-stall watchdog
        // that degradation was added for. Leave the old index in place and
        // skip the stamp, so the migration simply retries on the next open.
        if let Err(e) = self.rebuild_fts() {
            tracing::warn!(
                error = %e,
                "KB store: could not rebuild the FTS index; search may miss \
                 terms at the title/body boundary until this succeeds"
            );
            return Ok(());
        }
        self.set_meta(FTS_VERSION_KEY, FTS_EXTRACTOR_VERSION)?;
        Ok(())
    }
    /// Create a relation if it doesn't already exist.
    fn create_if_absent(&self, script: &str) -> Result<(), KbStoreError> {
        self.run_mut(script)
            .or_else(|e| {
                if e.to_string().contains("already exists")
                    || e.to_string().contains("conflicts with")
                {
                    Ok(NamedRows::default())
                } else {
                    Err(e)
                }
            })
            .map_err(cozo_err)?;
        Ok(())
    }
    /// Add `nodes.kind_written` and `nodes.kind_key` to a store made before
    /// them (ADR-114 D1/D3), and give every row a key. Cozo has no column
    /// add, so the relation is `:replace`d with every row carried over:
    /// `kind_written` unknown (`''`), `kind_key` the stored kind (the enum's
    /// spelling, already its own caseless key). The FTS index is dropped
    /// first (a relation with an index cannot be replaced) and rebuilt by
    /// the ensure steps that follow, so a run that stops in between rebuilds
    /// it on the next open. Afterwards, on every open, rows an older binary
    /// wrote get their key back: its `:put` leaves both columns at `''`.
    fn ensure_kind_columns(&self) -> Result<(), KbStoreError> {
        let cols: Vec<String> = self
            .run_immut("::columns nodes")
            .map_err(cozo_err)?
            .rows
            .iter()
            .filter_map(|r| r.first()?.get_str().map(str::to_string))
            .collect();
        // Like the FTS migration, a store this cannot repair (a damaged
        // `nodes`) still opens: the failure is logged and the store is left
        // as it was, never blocked.
        if !cols.iter().any(|c| c == "kind_written") {
            // Only a `nodes` with every column the migration carries over is
            // touched; anything else is damaged, and is left exactly as it is.
            let carried = Self::NODES_PRE_KIND_COLUMNS;
            if !carried.iter().all(|c| cols.iter().any(|have| have == c)) {
                tracing::warn!(
                    "nodes lacks columns the kind-column migration carries; left unmigrated"
                );
                return Ok(());
            }
            // A relation with an index cannot be replaced: both come off, and
            // the steps that follow put them back.
            let _ = self.run_mut("::fts drop nodes:fts");
            let _ = self.run_mut("::index drop nodes:kind_key");
            if let Err(e) = self.run_mut(Self::NODES_KIND_COLUMNS_MIGRATION) {
                // The FTS ensure step that follows recreates the dropped index.
                tracing::warn!(error = %e, "nodes kind-column migration failed; store left unmigrated");
                return Ok(());
            }
        }
        // The index makes the heal below a lookup of the rows that need it,
        // not a scan of every row (and its CRDT bytes) on every open. Cozo
        // maintains it on every `:put`, an older binary's included.
        if let Err(e) = self.run_mut("::index create nodes:kind_key {kind_key}") {
            let msg = e.to_string();
            if !msg.contains("already exists") && !msg.contains("conflicts with") {
                tracing::warn!(error = %e, "nodes kind_key index could not be created");
                return Ok(());
            }
        }
        if let Err(e) = self.run_mut(
            "?[id, kind_key] := *nodes:kind_key{kind_key: '', id}, *nodes{id, kind}, kind_key = kind \
             :update nodes {id => kind_key}",
        ) {
            tracing::warn!(error = %e, "nodes kind_key heal failed");
        }
        Ok(())
    }

    /// The columns of `nodes` before the kind columns, every one of which the
    /// migration carries over.
    const NODES_PRE_KIND_COLUMNS: [&'static str; 19] = [
        "id",
        "title",
        "kind",
        "body",
        "tags_json",
        "todo_state",
        "priority",
        "source",
        "source_version",
        "aliases_json",
        "properties_json",
        "crdt_doc",
        "has_crdt",
        "origin_instance",
        "assignee",
        "due_date",
        "sprint",
        "created_at",
        "updated_at",
    ];

    /// The `:replace` that adds the kind columns; see `ensure_kind_columns`.
    const NODES_KIND_COLUMNS_MIGRATION: &'static str = r#"
        ?[id, title, kind, body, tags_json, todo_state, priority, source, source_version,
          aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee, due_date,
          sprint, created_at, updated_at, kind_written, kind_key] :=
            *nodes{id, title, kind, body, tags_json, todo_state, priority, source, source_version,
                   aliases_json, properties_json, crdt_doc, has_crdt, origin_instance, assignee,
                   due_date, sprint, created_at, updated_at},
            kind_written = '', kind_key = kind
        :replace nodes {
            id: String
            =>
            title: String,
            kind: String,
            body: String,
            tags_json: String,
            todo_state: String,
            priority: String,
            source: String,
            source_version: Int,
            aliases_json: String,
            properties_json: String,
            crdt_doc: Bytes,
            has_crdt: Bool,
            origin_instance: String,
            assignee: String,
            due_date: Int,
            sprint: String,
            created_at: Int,
            updated_at: Int,
            kind_written: String default '',
            kind_key: String default ''
        }
    "#;

    /// Generate and store instance UUID if not already present.
    fn ensure_instance_id(&self) -> Result<(), KbStoreError> {
        let result = self
            .run_immut("?[val] := *instance_meta{key: 'instance_id', val}")
            .map_err(cozo_err)?;
        if result.rows.is_empty() {
            let uuid = generate_uuid_v4();
            self.run_mut_params(
                r#"?[key, val] <- [["instance_id", $uuid]]
                :put instance_meta {key => val}"#,
                btree_params([("uuid", dv_str(&uuid))]),
            )
            .map_err(cozo_err)?;
            let now = self.now_epoch().to_string();
            self.run_mut_params(
                r#"?[key, val] <- [["created_at", $now]]
                :put instance_meta {key => val}"#,
                btree_params([("now", dv_str(&now))]),
            )
            .map_err(cozo_err)?;
        }
        Ok(())
    }
}

impl CozoKbStore {
    /// Rebuild the FTS index to clean up stale entries.
    /// Call periodically or after bulk updates.
    pub fn rebuild_fts(&self) -> Result<(), KbStoreError> {
        // Drop and recreate the FTS index
        self.run_mut("::fts drop nodes:fts")
            .or_else(|e| {
                if e.to_string().contains("not found") {
                    Ok(NamedRows::default())
                } else {
                    Err(e)
                }
            })
            .map_err(cozo_err)?;
        self.run_mut(NODES_FTS_DDL).map_err(cozo_err)?;
        Ok(())
    }
    /// Get this instance's UUID (generated on first open).
    pub fn instance_id(&self) -> Result<String, KbStoreError> {
        let result = self
            .run_immut("?[val] := *instance_meta{key: 'instance_id', val}")
            .map_err(cozo_err)?;
        result
            .rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| v.get_str())
            .map(|s| s.to_string())
            .ok_or_else(|| KbStoreError::Storage("instance_id not found".into()))
    }
    /// Seed the node_types and rel_types metadata relations.
    /// Idempotent — overwrites existing entries.
    pub fn seed_type_system(&self) -> Result<(), KbStoreError> {
        // Node types: kind, label, description, namespace_prefix, icon, required_fields_json
        let node_types_script = concat!(
            "?[kind, label, description, namespace_prefix, icon, required_fields_json] <- [\n",
            r#"["index",      "Index",      "Top-level index/category node",                "",          "I",  "[]"],"#, "\n",
            r#"["command",    "Command",    "Editor command (ex-command or key-triggered)",  "cmd:",      "C",  "[]"],"#, "\n",
            r#"["concept",    "Concept",    "Architecture concept or design doc",            "concept:",  "c",  "[]"],"#, "\n",
            r#"["key",        "Key",        "Keybinding definition",                         "key:",      "K",  "[]"],"#, "\n",
            r#"["note",       "Note",       "General-purpose note",                          "",          "N",  "[]"],"#, "\n",
            r#"["project",    "Project",    "Project definition",                            "project:",  "P",  "[]"],"#, "\n",
            r#"["category",   "Category",   "Grouping/taxonomy node",                        "category:", "G",  "[]"],"#, "\n",
            r#"["lesson",     "Lesson",     "Tutorial lesson (ordered)",                     "lesson:",   "L",  "[]"],"#, "\n",
            r#"["tutorial",   "Tutorial",   "Tutorial track (contains lessons)",             "tutorial:", "T",  "[]"],"#, "\n",
            r#"["meta",       "Meta",       "Composite node (cached from members)",          "meta:",     "M",  "[]"],"#, "\n",
            r#"["block",      "Block",      "Paragraph-level sub-node",                      "",          "B",  "[]"],"#, "\n",
            r#"["scheme_api", "Scheme API", "Scheme primitive/variable documentation",       "scheme:",   "S",  "[]"],"#, "\n",
            r#"["task",       "Task",       "Work item with state/priority/assignee",        "task:",     "t",  "[]"],"#, "\n",
            r#"["view",       "View",       "Query-based view (kanban/agenda/etc)",          "view:",     "V",  "[]"]"#, "\n",
            "]\n",
            ":put node_types {kind => label, description, namespace_prefix, icon, required_fields_json}",
        );
        self.run_mut(node_types_script).map_err(cozo_err)?;

        // Relationship types: name, label, description, inverse_name, directed
        self.run_mut(
            r#"?[name, label, description, inverse_name, directed] <- [
                ["implements",       "Implements",       "Source implements/realizes target",            "implemented_by",   true],
                ["extends",          "Extends",          "Source extends/inherits from target",          "extended_by",      true],
                ["contradicts",      "Contradicts",      "Source contradicts/conflicts with target",     "contradicted_by",  true],
                ["explains",         "Explains",         "Source explains/clarifies target",             "explained_by",     true],
                ["references",       "References",       "Source references target (see also)",          "referenced_by",    true],
                ["supersedes",       "Supersedes",       "Source replaces/supersedes target",            "superseded_by",    true],
                ["part_of",          "Part Of",          "Source is a component of target",              "has_part",         true],
                ["related_to",       "Related To",       "General undirected relationship",              "related_to",       false],
                ["teaches",          "Teaches",          "Lesson/tutorial teaches concept",              "taught_by",        true],
                ["requires",         "Requires",         "Source requires target as prerequisite",       "required_by",      true],
                ["configures",       "Configures",       "Option/setting configures feature",            "configured_by",    true],
                ["binds",            "Binds",            "Keybinding binds to command",                  "bound_by",         true],
                ["categorized_under","Categorized Under","Node belongs to category",                     "categorizes",      true],
                ["documents",        "Documents",        "Concept documents command/feature",            "documented_by",    true],
                ["contains",         "Contains",         "Meta-node/parent contains member/block",       "contained_in",     true],
                ["federated_from",   "Federated From",   "Node originates from remote instance",         "federated_to",     true],
                ["assigned_to",      "Assigned To",      "Task assigned to user/entity",                 "assigned_from",    true],
                ["belongs_to_sprint","Belongs To Sprint","Task belongs to sprint/milestone",              "sprint_contains",  true],
                ["subtask_of",       "Subtask Of",       "Task is subtask of parent task/epic",          "has_subtask",      true],
                ["blocks_task",      "Blocks",           "Task blocks another task (scheduling dep)",    "blocked_by",       true]
            ]
            :put rel_types {name => label, description, inverse_name, directed}"#,
        )
        .map_err(cozo_err)?;

        Ok(())
    }
    /// Seed pre-built view definitions (6 flavors).
    /// Idempotent: uses :put so re-running overwrites with latest definitions.
    pub fn seed_views(&self) -> Result<(), KbStoreError> {
        let now = self.now_epoch();

        let views: Vec<(&str, &str, &str, &str, &str, &str)> = vec![
            (
                "view:kanban",
                "Kanban Board",
                "kanban",
                r#"?[id, title, todo, assignee, priority] := *nodes{id, title, kind, todo_state: todo, assignee, priority}, kind = "task""#,
                r#"{"group_by":"todo_state","columns":["TODO","IN_PROGRESS","REVIEW","DONE"],"sort_by":"priority"}"#,
                "Task management view grouped by todo state (TODO > IN_PROGRESS > REVIEW > DONE). Shows all task nodes with assignee and priority.",
            ),
            (
                "view:backlog",
                "Backlog",
                "backlog",
                r#"?[id, title, priority, created_at] := *nodes{id, title, kind, priority, sprint, created_at}, kind = "task", sprint = """#,
                r#"{"sort_by":"priority","columns":["id","title","priority","created_at"]}"#,
                "Unscheduled tasks (no sprint assigned). Sorted by priority, then creation date.",
            ),
            (
                "view:sprint",
                "Sprint View",
                "sprint",
                r#"?[id, title, todo, assignee, priority] := *nodes{id, title, kind, todo_state: todo, assignee, priority, sprint}, kind = "task", sprint != """#,
                r#"{"group_by":"assignee","sort_by":"priority","columns":["id","title","todo_state","priority"]}"#,
                "Tasks assigned to a sprint. Grouped by assignee, sorted by priority.",
            ),
            (
                "view:timeline",
                "Timeline",
                "timeline",
                r#"?[id, title, due_date, priority] := *nodes{id, title, kind, due_date, priority}, kind = "task", due_date != 0"#,
                r#"{"sort_by":"due_date","columns":["id","title","due_date","priority"]}"#,
                "Tasks with due dates, sorted chronologically. Colored by priority.",
            ),
            (
                "view:agenda",
                "Agenda",
                "agenda",
                r#"?[id, title, todo, priority, due_date] := *nodes{id, title, kind, todo_state: todo, priority, due_date}, kind = "task", todo != """#,
                r#"{"group_by":"priority","sort_by":"due_date","columns":["id","title","todo_state","due_date"]}"#,
                "Active tasks (with todo state) grouped by priority. Org-agenda-style daily/weekly view.",
            ),
            (
                "view:orphans",
                "Orphan Nodes",
                "custom",
                "all_linked[id] := *links{src: id} all_linked[id] := *links{dst: id} ?[id, title, kind] := *nodes{id, title, kind}, not all_linked[id]",
                r#"{"sort_by":"kind","columns":["id","title","kind"]}"#,
                "Custom Datalog view showing all nodes with no incoming or outgoing links.",
            ),
        ];

        for (id, title, kind, query, config, body) in &views {
            self.run_mut_params(
                "?[id, title, kind, query, display_config_json, owner, created_at, updated_at] <- [[$id, $title, $kind, $query, $config, $owner, $now, $now]] :put views {id => title, kind, query, display_config_json, owner, created_at, updated_at}",
                btree_params([
                    ("id", dv_str(id)),
                    ("title", dv_str(title)),
                    ("kind", dv_str(kind)),
                    ("query", dv_str(query)),
                    ("config", dv_str(config)),
                    ("owner", dv_str("")),
                    ("now", DataValue::from(now)),
                ]),
            )
            .map_err(cozo_err)?;

            // Also insert as KB node for help/search
            self.insert_node(&Node::new(*id, *title, NodeKind::View, *body))?;
        }

        Ok(())
    }
}
