//! KB Federation — multi-KB registry and cross-instance operations.
//!
//! CozoDB is the durable source of truth for KB data.
//! Org directories are an import/export format, not the runtime store.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::store::KbStoreError;
use crate::{KnowledgeBase, Node};

/// AI-provider residency policy for a KB (ADR-048). A **provider-trust** axis — deliberately
/// not named `LocalOnly` to avoid colliding with [`KbScope::LocalOnly`] below, which is an
/// unrelated **network-locality** axis ("only the primary/local instance participates in this
/// query"). `LocalModelsOnly` here means "no hosted/cloud AI provider may read or write this
/// KB's content, only a locally-classified model (e.g. Ollama) may" — enforced at tool
/// dispatch, not a network property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AiResidency {
    /// No provider restriction (status quo, default — non-breaking for existing KBs).
    #[default]
    Open,
    /// Only a locally-classified AI provider (e.g. Ollama) may read/write this KB's content.
    LocalModelsOnly,
}

/// AI provider names MAE classifies as local (self-hosted). Single source of truth —
/// relocated here from `mae-core` (ADR-061 Phase A) so the daemon workspace, which does not
/// depend on `mae-core` (ADR-014's two-workspace split), can also consult it: enrichment's
/// embedding-provider residency gate must run from `daemon/src/scheduler.rs`'s background
/// sweep, which has no `Editor` and cannot reach `crates/core`. `shared/kb` (`mae-kb`) is the
/// closest common crate both the editor workspace (via `mae-core`) and the daemon workspace
/// already depend on directly, and it already owns `AiResidency` — so the provider-residency
/// predicate now lives right next to the policy enum it decides against. `mae-core::ai_
/// residency` re-exports this rather than duplicating it.
pub const LOCAL_AI_PROVIDERS: &[&str] = &["ollama"];

/// Is `provider` one MAE classifies as local (self-hosted)?
pub fn is_local_provider(provider: &str) -> bool {
    LOCAL_AI_PROVIDERS.contains(&provider)
}

/// Does `residency` permit `provider` to read/write this KB's content? The core
/// provider-vs-residency decision, usable from both the editor (via `mae-core::ai_residency::
/// check_kb_residency`, which already has KB/tool context to gather `residency` from) and the
/// daemon (which can read a `KbInstance`'s `ai_residency` field directly, with no `Editor` in
/// the loop at all). `Open` always permits; `LocalModelsOnly` permits only a locally-classified
/// provider.
pub fn residency_permits_provider(residency: AiResidency, provider: &str) -> bool {
    match residency {
        AiResidency::Open => true,
        AiResidency::LocalModelsOnly => is_local_provider(provider),
    }
}

/// What role a registered `KbInstance` plays (ADR-058 Phase A). Purely descriptive — nothing
/// in the query/storage layer branches on it yet; `KbScope::Project` (Phase C) is the first
/// consumer. `#[serde(default)]` on the `kind` field below means every registry file written
/// before this field existed deserializes every non-primary entry as `UserRegistered` — this is
/// intentionally correct, not a placeholder: see [`KbInstance::effective_kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum KbInstanceKind {
    /// The single machine-global primary KB. Never actually stored in a `KbInstance.kind`
    /// field in practice (the primary has no `KbInstance` row of its own — see
    /// `KbRegistry`'s doc comment on `primary_shared`); exists as a variant so
    /// `effective_kind()` has a value to return for the primary case, and so downstream
    /// matches over `KbInstanceKind` are exhaustive without a bolted-on `Option`.
    Primary,
    /// Scoped to a single project root (`project_root`, Phase A/C).
    Project,
    /// The dev-practices/guidance KB (`ai_guidance_kb`) — a distinguished role orthogonal to
    /// project scoping (ADR-057 row 8 / ADR-058's own Decision D: guidance-KB reachability is
    /// untouched by `KbScope::Project`, so this variant matters for *identification*, not for
    /// exclusion from project-scoped queries).
    Guidance,
    /// Any other explicitly user-registered instance (`kb_register`) — the default, and the
    /// only value that existed before this field, preserving today's behavior exactly for
    /// every already-registered non-primary KB.
    #[default]
    UserRegistered,
    /// A hub KB reachable only via ADR-053's live scoped read-through `kb/query.*`
    /// surface (ADR-062 Phase C) — never mirrored locally as a Cozo copy (the Hard Rule:
    /// see `RemoteHubConfig`'s doc comment). Structurally distinct from `shared`/
    /// `collab_id` (ADR-019 push/pull collaborative sync of a *local* store): a
    /// `RemoteHub` instance has no local store at all, only a live connection to a
    /// remote one.
    RemoteHub,
}

/// How a `RemoteHub` instance's bearer token (ADR-052 OAuth2.1) is obtained at call time.
/// A *reference*, never the raw token — mirroring `collab_bridge::resolve_client_credential`'s
/// existing `cmd:`-sentinel-or-keystore-key precedent for peer auth (`crates/mae/src/collab_bridge/mod.rs`)
/// rather than inventing a new storage shape. A reference (not a cached token) is required
/// by ADR-062 Phase D's own verification bar: an expired/revoked token must be caught at
/// the point of use, which means re-resolving it per call, not trusting a value stored here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RemoteHubAuth {
    /// Run an external command at call time and use its stdout (trimmed) as the bearer
    /// token — same convention as collab's `cmd:` credential sentinel.
    Command(String),
    /// Resolve from a named entry in the collab keystore (`mae_mcp::keystore`).
    KeystoreKey(String),
}

/// Connection info for a `RemoteHub`-kind instance (ADR-062 Phase C). `None` for every
/// other kind.
///
/// **Hard rule (ADR-062, following org-roam's own established best practice of never
/// syncing the derived DB itself — see the ADR's Context section):** a `RemoteHub`
/// instance is *always* queried live through this connection info by Phase D's bridging
/// code; nothing here ever seeds a local Cozo copy of the hub's content. This struct
/// describes how to reach the hub on each call, not a cache of what it contains.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteHubConfig {
    /// The hub daemon's OAuth-HTTPS-listener origin (e.g. `https://kb.example.org:8443`).
    pub base_url: String,
    /// The `kb_id` to pass in every `kb/query.*` call — the hub-side collaborative KB
    /// id (`kbc:{kb_id}`), independent of this instance's own local `uuid`.
    pub hub_kb_id: String,
    pub auth: RemoteHubAuth,
}

/// Where an instance's content comes from — the axis the KB cutover turns on.
///
/// Orthogonal to every existing axis: `enabled` means "exists at all", `kind` is
/// the instance's role, `shared` is whether peers see it. None of those answer
/// "may a `.org` file overwrite what is in the store", which is the question
/// eleven separate ingest paths were each answering for themselves.
///
/// @ai-caution: [kb-truth] A new ingest path MUST consult this before writing.
/// Ingest is a destructive whole-row `:put` (`update_node` IS `insert_node`, with
/// no merge anywhere), so a path that skips this check silently reverts a
/// detached KB to text — which is the class of bug #729 was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum IngestPolicy {
    /// The `.org` directory is authoritative: text overwrites the store. Today's
    /// behaviour, and the `#[serde(default)]`, so every registry entry written
    /// before this field existed keeps working exactly as it did.
    #[default]
    FromOrgDir,
    /// The store is authoritative and no ingest may write to it. The `.org`
    /// directory, if one remains, is a stale archive.
    StoreIsTruth,
}

impl IngestPolicy {
    /// Whether an ingest may write this instance's store.
    pub fn allows_ingest(self) -> bool {
        matches!(self, Self::FromOrgDir)
    }
}

/// What a KB was built from, kept so mae can tell the KB apart from the text
/// it came from — and can say so to a user poking around in the old files.
///
/// Populated at import. `retired_*` are set when `:kb-retire-archive` moves the
/// source out, which is what turns a *migrating* KB into a *native* one.
///
/// @ai-caution: [kb-truth] `KbInstance` had no record of where its content came
/// from, so mae could not distinguish "these files ARE the KB's former source"
/// from "these files merely sit in the same directory" — and on a real machine
/// a KB's `org_dir` is frequently a whole project repo. Keep this accurate:
/// it is what a retirement is verified and reported against.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KbImportRecord {
    /// The directory the content was imported from.
    #[serde(default)]
    pub origin: PathBuf,
    /// When, as `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_at: Option<String>,
    /// How many `.org` files were seen at import.
    #[serde(default)]
    pub file_count: usize,
    /// The origin's git remote, when it lives in a tracked repo. Retiring such
    /// an archive removes files someone else may be relying on, so a plan must
    /// be able to say that out loud.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_remote: Option<String>,
    /// Set when the archive was retired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at: Option<String>,
    /// Where the retired files were moved to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_to: Option<PathBuf>,
}

/// The filename that marks a directory as a MAE KB instance.
pub const INSTANCE_SENTINEL: &str = "eor-instance.org";

/// Is `path` MAE's own instance sentinel?
///
/// @ai-caution: [kb-truth] Ingest SKIPS this file, so it is never recorded in
/// `source_files`. Anything that verifies an archive against `source_files`
/// must skip it the same way — otherwise every KB looks like it has one
/// unrepresented file and can never be retired. That was found by running the
/// retirement dry run against a real KB, where it was the sole blocker.
/// The literal was open-coded in six places before this existed.
pub fn is_instance_sentinel(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()) == Some(INSTANCE_SENTINEL)
}

/// A registered KB instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KbInstance {
    pub uuid: String,
    pub name: String,
    /// Meaningless for a `RemoteHub`-kind instance (no local store) — left as an empty
    /// `PathBuf` (`register_remote_hub` sets it that way) rather than made `Option`, since
    /// every other kind relies on it being a plain, always-present `PathBuf` and 30+
    /// call sites across the codebase already assume that. Don't read this field for a
    /// `RemoteHub` instance; check `kind`/`remote_hub` first.
    pub org_dir: PathBuf,
    /// Meaningless for a `RemoteHub`-kind instance — same empty-`PathBuf` convention as
    /// `org_dir` above.
    pub db_path: PathBuf,
    pub primary: bool,
    pub enabled: bool,
    pub last_import: Option<String>,
    /// Collaborative KB identity (FNV-1a hash of name + creator).
    /// Present only for shared KBs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collab_id: Option<String>,
    /// Whether this KB is shared with peers.
    #[serde(default)]
    pub shared: bool,
    /// Connected peers for this KB.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_peers: Vec<String>,
    /// Last sync timestamp (ISO 8601).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<String>,
    /// AI-provider residency policy (ADR-048). `#[serde(default)]` for backward compat with
    /// registry files written before this field existed — they load as `Open`, preserving
    /// today's behavior for every already-registered KB.
    #[serde(default)]
    pub ai_residency: AiResidency,
    /// The project root this instance is scoped to (ADR-058 Phase A), when it's a
    /// `Project`-kind instance. `#[serde(default)]` — absent/`None` for every instance
    /// registered before this field existed, and for non-project-scoped kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<PathBuf>,
    /// The project's **durable identity** (ADR-058 / Story B, R11) — the opaque
    /// key from [`crate::project_identity::ProjectIdentity::key`].
    ///
    /// `project_root` above is a path, and a path is not an identity: a rename, a
    /// move, a `cp -r`, a container rebuild or a cloud-sync redirection all break
    /// it, which is the VS Code `workspaceStorage` bug reproduced. This field is
    /// what actually keys the project; `project_root` demotes to a **repairable
    /// cache** of where that project was last seen, and is corrected in place by
    /// [`KbRegistry::adopt_moved_project`] when the two disagree.
    ///
    /// `#[serde(default)]` — `None` for every instance registered before this
    /// field existed, and for anything that is not a project KB. Matching falls
    /// back to path equality in that case, so no existing registry changes
    /// behaviour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_key: Option<String>,
    /// This instance's role (ADR-058 Phase A). Prefer `effective_kind()` over reading this
    /// field directly — see that method's doc comment for why.
    #[serde(default)]
    pub kind: KbInstanceKind,
    /// Whether a `.org` ingest may overwrite this instance's store. `#[serde(default)]`
    /// is `FromOrgDir`, so every pre-existing registry entry is unchanged.
    #[serde(default)]
    pub ingest_policy: IngestPolicy,
    /// What this KB was built from. `None` for a KB that never had an org
    /// source -- i.e. a natively-created one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_record: Option<KbImportRecord>,
    /// Federated search priority (ADR-062 Phase B). Higher wins when two instances'
    /// results collide on the same node id — replaces the previous implicit "whichever
    /// instance was registered/iterated first" rule with an explicit, user-controllable
    /// one. `#[serde(default)]` — every pre-062 instance defaults to `0` (equal weight),
    /// preserving today's behavior (ties still resolve by iteration order) until a user
    /// deliberately raises an instance's priority.
    #[serde(default)]
    pub priority: u32,
    /// Connection info when `kind == RemoteHub`; `None` otherwise. `#[serde(default,
    /// skip_serializing_if = "Option::is_none")]` — every pre-062 registry entry
    /// round-trips unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_hub: Option<RemoteHubConfig>,
}

impl KbInstance {
    /// Whether this instance is shared/remote (collaborative). Used by
    /// `KbScope::RemoteOnly` to select only network-backed instances. A `RemoteHub`
    /// instance (ADR-062 Phase C) is definitionally remote — it has no local store at
    /// all — so it counts here alongside the pre-existing ADR-019 push/pull sync markers.
    pub fn is_remote(&self) -> bool {
        self.shared
            || self.collab_id.is_some()
            || !self.remote_peers.is_empty()
            || self.kind == KbInstanceKind::RemoteHub
    }

    /// This instance's role. Simply the stored `kind` field (which serde has already
    /// defaulted to `UserRegistered` for any registry file predating this field — no
    /// migration step needed).
    ///
    /// **Deliberately does NOT special-case `self.primary`**, correcting an assumption an
    /// earlier version of this method made — caught by a real 3-way-concurrent adversarial
    /// test (`kb_init_project_converges_to_one_instance_under_a_three_way_race`) exercising
    /// the exact case where they collide: `primary: bool` (set by `register()` as
    /// `self.instances.is_empty()`, above) means "this was the first-ever `KbInstance` row
    /// registered on this machine" — an artifact of registration *order*, not an alias for
    /// `KbInstanceKind::Primary`. The real, machine-global primary KB has no `KbInstance` row
    /// at all (see `KbRegistry`'s `primary_shared`/`primary_ai_residency` doc comments — its
    /// durable metadata lives on `KbRegistry` directly, precisely because it isn't one of
    /// `instances`). Treating `primary: true` as `effective_kind() == Primary` was therefore
    /// never correct: it silently reclassified the first `Project`/`Guidance`-kind instance
    /// ever registered on a machine back to `Primary`, exactly the scenario the adversarial
    /// test above hits (the very first project a user provisions).
    pub fn effective_kind(&self) -> KbInstanceKind {
        self.kind
    }

    /// Whether this instance participates in `KbScope::Project(root)` (ADR-058 Phase C): a
    /// `Project`-kind instance whose own `project_root` equals `root` exactly. Comparison is
    /// a plain path equality — callers on both the registration side (Phase B) and the
    /// resolution side (Phase C) are expected to pass an already-canonicalized path (the same
    /// discipline `KbRegistry::register`'s own `org_dir` canonicalization already requires),
    /// so two paths naming the same directory via different spellings don't silently fail to
    /// match, and — the sibling risk — two *different* directories don't silently collide.
    /// Whether an ingest may write this instance's store (Phase 1 of the KB
    /// cutover). Prefer this over reading `ingest_policy` directly — a future
    /// policy variant should not require auditing every call site again.
    pub fn allows_ingest(&self) -> bool {
        self.ingest_policy.allows_ingest()
    }

    /// A plain local instance: registered from an org dir, not shared, no project
    /// scoping.
    ///
    /// The counterpart to [`KbInstance::joined`], and it exists for the same
    /// reason — every `KbInstance` literal has to spell out all eighteen fields,
    /// so **adding one field edits every call site**, which is both a merge
    /// hazard and (measurably) enough to push several already-oversized
    /// functions past the structural ceiling for no behavioural reason.
    pub fn local(uuid: String, name: String, org_dir: PathBuf, db_path: PathBuf) -> Self {
        KbInstance {
            uuid,
            name,
            org_dir,
            db_path,
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::default(),
            ingest_policy: IngestPolicy::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        }
    }

    /// A KB joined from a peer/hub, as a first-class registry row.
    ///
    /// A constructor rather than a struct literal at the call site: every new
    /// `KbInstance` field has to be spelled out at every literal, and the one in
    /// `kb_ops/sync.rs` is where `project_key` was silently forgotten until the
    /// compiler caught it. One place to update beats four (principle #8).
    pub fn joined(uuid: String, kb_id: &str, db_path: PathBuf, now: String) -> Self {
        KbInstance {
            uuid,
            name: kb_id.to_string(),
            org_dir: PathBuf::new(),
            db_path,
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: Some(kb_id.to_string()),
            shared: true,
            remote_peers: Vec::new(),
            last_sync: Some(now),
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::default(),
            ingest_policy: IngestPolicy::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        }
    }

    pub fn matches_project_root(&self, root: &Path) -> bool {
        self.effective_kind() == KbInstanceKind::Project
            && self.project_root.as_deref() == Some(root)
    }

    /// Identity-first project matching (Story B / R11).
    ///
    /// A path is where a project *was*; `project_key` is what it *is*. When both
    /// sides carry a key, the key decides and the path is irrelevant — which is
    /// exactly the case a rename or a move produces, and the case every
    /// path-keyed system in the survey gets wrong.
    ///
    /// With no key on either side this is plain path equality, so a registry
    /// written before this field existed behaves precisely as it did.
    pub fn matches_project(&self, root: &Path, key: Option<&str>) -> bool {
        if self.effective_kind() != KbInstanceKind::Project {
            return false;
        }
        match (self.project_key.as_deref(), key) {
            (Some(mine), Some(theirs)) => mine == theirs,
            _ => self.project_root.as_deref() == Some(root),
        }
    }
}

/// Which federated KB instances participate in a search/traversal query.
///
/// This is a query-time selector, not new plumbing (plan decision D4): it
/// filters which of the primary + registered instances contribute results.
/// Parsed from the `kb_search_scope` option / AI-tool `scope` argument.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum KbScope {
    /// Primary (local) KB + all enabled instances. Default.
    #[default]
    All,
    /// Only the primary (local) KB.
    LocalOnly,
    /// Only shared/remote (collaborative) instances; skip the primary.
    RemoteOnly,
    /// A single instance addressed by name. `primary` / `default` address the
    /// machine-global local store instead (`PRIMARY_NAME_ALIASES`).
    Named(String),
    /// Only `Project`-kind instances whose `project_root` equals the given, already-resolved
    /// path (ADR-058 Phase C). Excludes the primary — narrowing to "just this project" is the
    /// whole point, mirroring `RemoteOnly`'s existing precedent for scopes whose purpose is
    /// orthogonal to the machine-global primary. Carries the resolved root rather than being
    /// resolved lazily: `KbScope` has no access to `detect_project_root` (that lives in the
    /// `mae-core` crate, a layer above this one) — callers resolve fresh each time via
    /// `Editor::resolve_kb_scope`, so this always reflects the *current* project, never a
    /// stale cached one. `KbScope::parse` deliberately does NOT construct this variant (a bare
    /// string has no project-root context to attach) — see `Editor::resolve_kb_scope`.
    Project(PathBuf),
}

impl KbScope {
    /// Does the machine-global local store (`primary.cozo`) participate?
    ///
    /// @ai-caution: [kb-identity] This and [`KbScope::includes_instance`] are
    /// the ONLY places scope membership is decided. Health, agenda, search and
    /// `node_matches_scope` each used to decide it inline, and every copy read
    /// `KbInstance.primary` — "first row ever registered" (ADR-110 D7) — as if
    /// it meant "the local store". After the KB cutover the two are different
    /// stores, so the primary-flagged KB was silently dropped from `all`
    /// health and agenda, and scoping to it by NAME returned the local store's
    /// nodes instead of its own (#814). The copies also disagreed on what
    /// `remote` means; it means `is_remote()`, as documented to callers.
    pub fn includes_local(&self) -> bool {
        match self {
            KbScope::All | KbScope::LocalOnly => true,
            KbScope::Named(n) => crate::kb_identity::PRIMARY_NAME_ALIASES
                .iter()
                .any(|a| n.eq_ignore_ascii_case(a)),
            KbScope::RemoteOnly | KbScope::Project(_) => false,
        }
    }

    /// Does the registered instance `inst` participate? Never consults
    /// `inst.primary` — see [`KbScope::includes_local`].
    pub fn includes_instance(&self, inst: &KbInstance) -> bool {
        match self {
            KbScope::All => true,
            KbScope::LocalOnly => false,
            KbScope::RemoteOnly => inst.is_remote(),
            KbScope::Named(n) => &inst.name == n,
            KbScope::Project(root) => inst.matches_project_root(root),
        }
    }

    /// Parse a scope token from config / AI-tool input.
    /// `"" | "all"` → All, `"local"` → LocalOnly, `"remote"` → RemoteOnly,
    /// anything else → `Named(<trimmed>)`. Does NOT handle the `"project"` token — that
    /// requires resolving a current project root, which this pure-string parser has no way
    /// to do; use `Editor::resolve_kb_scope` for a token that may be `"project"`.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "all" => KbScope::All,
            "local" | "local-only" | "localonly" => KbScope::LocalOnly,
            "remote" | "remote-only" | "remoteonly" => KbScope::RemoteOnly,
            _ => KbScope::Named(s.trim().to_string()),
        }
    }

    /// Canonical token for persistence / display. `Project`'s specific root is intentionally
    /// NOT included — `kb_search_scope`'s persisted value is a general preference ("prefer
    /// project scope"), re-resolved against whatever project is current at each query, not a
    /// snapshot of one specific path.
    pub fn as_token(&self) -> String {
        match self {
            KbScope::All => "all".to_string(),
            KbScope::LocalOnly => "local".to_string(),
            KbScope::RemoteOnly => "remote".to_string(),
            KbScope::Named(n) => n.clone(),
            KbScope::Project(_) => "project".to_string(),
        }
    }
}

/// Why [`KbRegistry::update`] changed nothing. Displays as a sentence that
/// completes "KB registry …" (e.g. "KB registry could not be read (…); nothing
/// was changed").
pub type RegistryUpdateError = mae_mcp::file_lock::LockedUpdateError<String>;

/// Registry of all known KB instances. Persisted as TOML.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KbRegistry {
    pub instances: Vec<KbInstance>,
    /// Whether the **primary** KB is shared for collaboration (ADR-019). The
    /// primary KB has no `KbInstance` row, so its durable share marker lives
    /// here — making "is the primary KB syncing?" reconstructable across
    /// restarts instead of depending on a transient in-memory event.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub primary_shared: bool,
    /// Collaborative id the primary KB is shared under (when `primary_shared`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_collab_id: Option<String>,
    /// AI-provider residency policy for the **primary** KB (ADR-048). The primary KB has no
    /// `KbInstance` row, so — mirroring `primary_shared`/`primary_collab_id` above — its
    /// residency policy lives here instead.
    #[serde(default)]
    pub primary_ai_residency: AiResidency,
    /// Ingest policy for the **primary** KB (KB cutover, Phase 1). The primary
    /// has no `KbInstance` row, so — mirroring `primary_ai_residency` above — its
    /// policy lives here. `#[serde(default)]` is `FromOrgDir`, preserving today's
    /// behaviour for every existing registry.
    #[serde(default)]
    pub primary_ingest_policy: IngestPolicy,
    /// Project roots (already-canonicalized, matching `Editor::resolve_kb_scope`'s and
    /// `register`'s own canonicalization discipline) the user has explicitly declined
    /// project-KB provisioning for (ADR-058 Phase E) — never re-prompt for these. Lives here,
    /// not in the global `OptionRegistry`, because it's a growing per-project *set*, not a
    /// single preference value; storing it in `KbRegistry` reuses this struct's own
    /// already-proven durable, concurrent-write-safe persistence (`KbRegistry::update`) rather
    /// than needing a second mechanism.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declined_project_provisioning: Vec<PathBuf>,
}

/// Test-only count of the registry entries `find_by_uuid` compares (#1067),
/// so a test pins the lookup's work instead of timing it. Compiled out of
/// non-test builds, as `crate::search_work` is (#961).
#[cfg(test)]
pub(crate) mod lookup_work {
    use std::cell::Cell;
    thread_local!(static COMPARED: Cell<u64> = const { Cell::new(0) });
    pub fn bump() {
        COMPARED.with(|c| c.set(c.get() + 1));
    }
    pub fn take() -> u64 {
        COMPARED.with(|c| c.replace(0))
    }
}

impl KbRegistry {
    /// Whether the user has already declined project-KB provisioning for `root` (ADR-058
    /// Phase E). `root` is expected already-canonicalized (same discipline as
    /// `matches_project_root`) — the caller is responsible for that, this is a plain lookup.
    pub fn has_declined_project(&self, root: &Path) -> bool {
        self.declined_project_provisioning
            .iter()
            .any(|p| p.as_path() == root)
    }

    /// Record a decline for `root` (idempotent — declining an already-declined root is a
    /// no-op, not a duplicate entry).
    /// Find the project KB for `root`, repairing a stale `project_root` when the
    /// project has moved (Story B / R11).
    ///
    /// **This is the fix for the bug VS Code classified as a backlog feature
    /// request**: rename or move a project and its per-project state is
    /// permanently orphaned, because the state is keyed on the path. Here the key
    /// is the durable identity, so the path is corrected rather than the KB lost.
    ///
    /// Returns the matching instance's uuid, and whether a stale path was
    /// repaired — the caller persists the registry when it was.
    pub fn adopt_moved_project(
        &mut self,
        canonical_root: &Path,
        key: Option<&str>,
    ) -> Option<(String, bool)> {
        let idx = self
            .instances
            .iter()
            .position(|i| i.matches_project(canonical_root, key))?;
        let inst = &mut self.instances[idx];
        let stale = inst.project_root.as_deref() != Some(canonical_root);
        if stale {
            tracing::info!(
                from = ?inst.project_root,
                to = %canonical_root.display(),
                kb = %inst.name,
                "project KB matched by durable identity at a new path — repairing the \
                 stale project_root rather than orphaning the KB"
            );
            inst.project_root = Some(canonical_root.to_path_buf());
        }
        Some((inst.uuid.clone(), stale))
    }

    pub fn decline_project(&mut self, root: PathBuf) {
        if !self.has_declined_project(&root) {
            self.declined_project_provisioning.push(root);
        }
    }

    /// Load registry from `~/.local/share/mae/kb-registry.toml`.
    ///
    /// **A machine that has run MAE for a while may also have a LEGACY
    /// `kb/registry.toml`** (#798). That path is not read, and editing it has no
    /// effect — but `kb/` is where the stores live, so it is the *intuitive*
    /// location and people reach for it. The result is an empty registry, which
    /// is indistinguishable from "no KBs registered yet" on a fresh install, and
    /// every later operation reports "No such KB" — describing the symptom rather
    /// than the cause.
    ///
    /// So the legacy file is **adopted** when the live one is absent, rather than
    /// merely warned about: telling the user their file is in the wrong place is
    /// worse than putting it in the right one, and the two cannot both be
    /// authoritative. When BOTH exist the live path wins and the legacy one is
    /// only reported, because silently preferring a stale file would be the same
    /// wrong-answer failure in the other direction.
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("kb-registry.toml");
        let legacy = data_dir.join("kb").join("registry.toml");

        if !path.exists() {
            if legacy.exists() {
                tracing::warn!(
                    legacy = %legacy.display(),
                    live = %path.display(),
                    "KB registry found at the LEGACY path; adopting it. Move or \
                     delete the legacy file to silence this."
                );
                // Promote only what was actually READ. Promoting the empty
                // registry an unreadable legacy file degrades to would create
                // the live file empty — after which the legacy file is
                // "ignored" for good and its KBs are unreachable.
                let adopted = match Self::read_checked(&legacy) {
                    Ok(reg) => reg,
                    Err(e) => {
                        tracing::error!(
                            legacy = %legacy.display(), error = %e,
                            "the LEGACY KB registry could not be read; continuing with an \
                             EMPTY registry and NOT promoting it (the file is left as is)"
                        );
                        return Self::default();
                    }
                };
                // Best-effort promotion, so the next load is unambiguous. A
                // failure here is not fatal: the registry is already loaded.
                if let Err(e) = adopted.save(data_dir) {
                    tracing::warn!(error = %e, "could not promote the legacy KB registry");
                }
                return adopted;
            }
            return Self::default();
        }

        if legacy.exists() {
            tracing::warn!(
                legacy = %legacy.display(),
                "a LEGACY KB registry exists alongside the live one and is being \
                 IGNORED — edits to it have no effect. Delete it to avoid confusion."
            );
        }
        Self::read_or_default(&path)
    }

    /// [`load`], but a present-yet-unreadable registry is an `Err` rather than an
    /// empty registry.
    ///
    /// Callers that *replace* live state from the result must use this: `load`
    /// cannot distinguish "no KBs registered" from "the read failed", and any
    /// caller that deletes what is missing from the result will delete everything
    /// on a transient failure. `kb_ops::watchers` is exactly that caller.
    pub fn load_checked(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join("kb-registry.toml");
        if !path.exists() {
            // Absent is legitimately empty — unless a LEGACY registry is there to
            // adopt. That one must be read checked too: `load` would turn an
            // unreadable legacy file into an empty registry and promote it over
            // the live path, losing every KB the legacy file listed.
            let legacy = data_dir.join("kb").join("registry.toml");
            if legacy.exists() {
                Self::read_checked(&legacy)
                    .map_err(|e| format!("legacy registry {}: {e}", legacy.display()))?;
            }
            return Ok(Self::load(data_dir));
        }
        Self::read_checked(&path)
    }

    fn read_or_default(path: &Path) -> Self {
        Self::read_checked(path).unwrap_or_else(|e| {
            tracing::error!(
                path = %path.display(), error = %e,
                "KB registry could not be read; continuing with an EMPTY registry. \
                 Every registered KB will appear to be gone until this is resolved \
                 (the file on disk is not modified by this)."
            );
            Self::default()
        })
    }

    /// Read a registry file, distinguishing "unreadable/unparseable" from "empty".
    ///
    /// @ai-caution: [kb-truth] The `Err` case used to be `unwrap_or_default()`, and
    /// that single call silently converted a transient read failure into "this user
    /// has no KBs". Combined with the non-atomic `save` below and the reload watcher
    /// in `kb_ops::watchers` — which deletes every instance absent from a freshly
    /// loaded registry — a reader that caught a writer mid-truncate lost its entire
    /// KB federation, with no log line and an intact file on disk. Observed live: 9
    /// instances to 0, recovered only by restarting. Never reintroduce a silent
    /// default here; an absent file is empty, an unreadable one is an error.
    fn read_checked(path: &Path) -> Result<Self, String> {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut reg: Self = toml::from_str(&content).map_err(|e| e.to_string())?;
        reg.canonicalize_paths();
        Ok(reg)
    }

    /// #832 rule 1: stored directories have one spelling. Applied to every
    /// read, so rows written before canonicalization — or edited by hand — are
    /// repaired here and written back canonical on the next save, and no reader
    /// has to cope with a second spelling. An empty path means "none" and stays
    /// empty.
    fn canonicalize_paths(&mut self) {
        for inst in &mut self.instances {
            if !inst.org_dir.as_os_str().is_empty() {
                inst.org_dir = crate::paths::canonical_lenient(&inst.org_dir);
            }
            if let Some(rec) = inst.import_record.as_mut() {
                if !rec.origin.as_os_str().is_empty() {
                    rec.origin = crate::paths::canonical_lenient(&rec.origin);
                }
            }
        }
    }

    /// Save registry to `~/.local/share/mae/kb-registry.toml`.
    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let path = data_dir.join("kb-registry.toml");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self).map_err(|e| io::Error::other(e.to_string()))?;

        // @ai-caution: [kb-truth] Write atomically. `std::fs::write` truncates the
        // file and then fills it, so any concurrent reader — another `mae`, the
        // daemon, or this process's own registry watcher reacting to the change
        // event — can read a partial or empty file and conclude the user has no
        // KBs. Writers coordinate through `with_locked_update`; readers take no
        // lock at all, so the write itself has to be indivisible. The temp file
        // must live in the SAME directory as the target: `rename` is only atomic
        // within a filesystem, and `data_dir` is routinely a different mount from
        // any system temp dir.
        let tmp = path.with_extension(format!("toml.tmp.{}", std::process::id()));
        std::fs::write(&tmp, content)?;
        match std::fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Reload-fresh -> mutate -> save, under a cross-process advisory lock, and
    /// only under it (`mae_mcp::file_lock::locked_update`).
    ///
    /// Multiple `mae` processes commonly run concurrently (one per project
    /// directory). Calling `load()` once at startup and blindly `save()`-ing
    /// a long-held in-memory copy loses concurrent registrations from other
    /// processes — this happened for real (a KB registration was silently
    /// wiped by another process's stale save). `update()` always reloads the
    /// freshest on-disk registry immediately before applying `mutate`, so a
    /// save reflects "current disk state + my change", not "my stale
    /// snapshot + my change". Callers should replace their long-lived
    /// in-memory registry with the returned value so it also absorbs any
    /// concurrent additions from other processes.
    ///
    /// @ai-caution: [kb-truth] The registry is the only record of which KBs
    /// exist, so every failure is an `Err` with nothing saved and `mutate` not
    /// run: another process holding the lock past its wait, a registry that
    /// cannot be read (corrupt, truncated, or holding a value this build does
    /// not know — saving "empty + my change" over it dropped every KB), or a
    /// failed save. NOT detected: a newer MAE's unknown FIELDS, which serde
    /// ignores and a save then drops — there is no registry schema version yet. On
    /// `Err` the caller keeps its previous in-memory registry and reports the
    /// failure; it must not apply the change in memory and report success,
    /// which is what the old `(Self, R, io::Result<()>)` shape invited.
    /// Contract tests: `federation_durability_tests.rs`.
    pub fn update<R>(
        data_dir: &Path,
        mutate: impl FnOnce(&mut Self) -> R,
    ) -> Result<(Self, R), RegistryUpdateError> {
        let path = data_dir.join("kb-registry.toml");
        mae_mcp::file_lock::locked_update(
            &path,
            || Self::load_checked(data_dir),
            mutate,
            |reg| reg.save(data_dir),
        )
    }

    /// Register a new org-roam directory.
    ///
    /// If a `KbDataDir` is provided, the SQLite database is placed in the
    /// standardized `kb/local/{slug}/kb.sqlite` layout. Otherwise falls back
    /// to the legacy `{data_dir}/{uuid}.db` flat layout.
    /// Register a **native** KB: a store with no org directory behind it.
    ///
    /// The counterpart to [`KbRegistry::register`], which imports an existing
    /// org directory. Without this there is no way to create a KB at all
    /// except from files or by joining a peer — so "start native and never see
    /// an org directory" was not actually possible.
    ///
    /// @ai-caution: [kb-truth] Deliberately does NOT reuse `register`'s
    /// duplicate check, which matches on `org_dir`. A native KB's is empty and
    /// a RETIRED KB's is cleared to empty, so that check would treat every
    /// native KB as a duplicate of the first one and silently hand back its
    /// uuid. Identity for a KB with no directory is its NAME.
    pub fn register_native(
        &mut self,
        name: String,
        data_dir: &Path,
        kb_data_dir: Option<&crate::data_dir::KbDataDir>,
    ) -> Result<String, String> {
        if crate::system_kb::is_reserved_name(&name) {
            return Err(format!(
                "'{name}' is a reserved MAE system KB name. Use a different name."
            ));
        }
        // Names are the identity here, so a clash with ANY existing instance is
        // a refusal rather than a silent adoption — including one that still
        // has an org dir, where "the same KB" would be a different claim.
        if let Some(existing) = self.instances.iter().find(|i| i.name == name) {
            if existing.org_dir.as_os_str().is_empty() {
                return Ok(existing.uuid.clone());
            }
            return Err(format!(
                "'{name}' already exists and is backed by {}. Pick a different name.",
                existing.org_dir.display()
            ));
        }

        let uuid = generate_uuid();
        let slug = crate::data_dir::slugify(&name);
        let db_path = if let Some(kdd) = kb_data_dir {
            let meta = crate::data_dir::LocalKbMeta {
                name: name.clone(),
                uuid: uuid.clone(),
                created_at: crate::data_dir::chrono_now_iso(),
                org_dir: None,
            };
            match kdd.init_local_kb(&slug, &meta) {
                Ok(path) => path,
                Err(e) => {
                    tracing::warn!(error = %e, slug, "failed to init local KB dir, using legacy path");
                    data_dir.join(format!("{}.db", uuid))
                }
            }
        } else {
            data_dir.join(format!("{}.db", uuid))
        };

        // No sentinel: there is no directory to mark.
        let mut inst = KbInstance::local(uuid.clone(), name, PathBuf::new(), db_path);
        // Native by definition — StoreIsTruth with an empty org_dir is exactly
        // what the three-state model calls native, so it is not a migration
        // waiting to happen.
        inst.ingest_policy = IngestPolicy::StoreIsTruth;
        self.instances.push(inst);
        Ok(uuid)
    }

    pub fn register(
        &mut self,
        name: String,
        org_dir: PathBuf,
        data_dir: &Path,
        kb_data_dir: Option<&crate::data_dir::KbDataDir>,
    ) -> Result<String, String> {
        // A system-KB name (`crate::system_kb`) is MAE's own, and answers to
        // exactly one corpus. Refused here rather than at `Editor::kb_register`
        // so every caller is covered — the daemon registers instances too, and
        // an enforcement point one layer up is one an alternate path walks past.
        //
        // This also fixes a real ambiguity rather than merely adding a rule:
        // the duplicate check below matches on `org_dir` and never on `name`,
        // so registering a second `DevPractices` used to append a shadowed row
        // that `find()` would never return. ADR-076 D4's documented "your own
        // registration always wins" therefore held only if you happened to
        // register BEFORE startup auto-registration ran. Reserving the name
        // makes the answer order-independent: to override MAE's practices with
        // your own, register under your own name and point `ai_guidance_kb` at
        // it — an explicit choice that still wins, and one that says so.
        if crate::system_kb::is_reserved_name(&name) {
            return Err(format!(
                "'{name}' is a reserved MAE system KB name. Register your own KB under a \
                 different name, then point `ai_guidance_kb` at it if you want it used as \
                 guidance."
            ));
        }

        // Canonicalize so a symlinked/relative/non-normalized path registers
        // to the same, stable location every time (#303) — otherwise a
        // node's `source_file` (stamped from the walked, canonical-ish path
        // at import time) can drift from what's stored here as `org_dir`,
        // surfacing later as a spurious ENOENT in `help_edit_source`. Falls
        // back to the given path if it doesn't exist yet (canonicalize
        // requires the path to exist) — registration shouldn't hard-fail on
        // a not-yet-existing directory.
        let org_dir = crate::paths::canonical_lenient(&org_dir);

        // Check for existing registration with same path
        if let Some(existing) = self.instances.iter().find(|i| i.org_dir == org_dir) {
            return Ok(existing.uuid.clone());
        }

        // Check for sentinel file with existing UUID
        let uuid = read_sentinel_uuid(&org_dir).unwrap_or_else(generate_uuid);

        // The sentinel travels WITH the directory, so a moved/copied org dir
        // hands back a uuid the registry already holds. Appending would create
        // two rows with one uuid — and every uuid lookup in the tree is a
        // `find(|i| i.uuid == …)`, i.e. FIRST match wins, so a later
        // `KbRegistry::update` silently patches the wrong row while `find()`
        // returns the other.
        //
        // Found by falsifying the project-identity move test: the test passed on
        // uuid equality while the registry underneath it was corrupt. Adopt the
        // existing row and correct its path instead.
        if let Some(existing) = self.instances.iter_mut().find(|i| i.uuid == uuid) {
            refuse_sentinel_hijack(existing, &org_dir)?;
            if existing.org_dir != org_dir {
                tracing::info!(
                    from = %existing.org_dir.display(),
                    to = %org_dir.display(),
                    kb = %existing.name,
                    "org dir moved (matched by its instance sentinel) — repointing the \
                     existing registry row rather than appending a duplicate uuid"
                );
                existing.org_dir = org_dir;
            }
            return Ok(uuid);
        }

        let slug = crate::data_dir::slugify(&name);
        // @ai-caution: [kb-truth] The store directory is derived from the NAME
        // (`kb/local/{slug}/`), and `init_local_kb` reuses an existing one. The
        // duplicate check above matches only `org_dir`, and a retired KB has
        // none — so registering a retired KB's name again appended a fresh
        // `FromOrgDir` row pointing at the SAME live store, and the adoption
        // that follows imported the directory straight over it: a second route
        // to #825's overwrite that `:kb-attach`'s verification never saw.
        // Refuse any registration whose store directory is already a KB's.
        if let Some(existing) = self
            .instances
            .iter()
            .find(|i| crate::data_dir::slugify(&i.name) == slug)
        {
            let remedy = if existing.ingest_policy.allows_ingest() {
                "Pick a different name."
            } else {
                "To make its org directory authoritative again use :kb-attach, which \
                 compares the directory with the store first."
            };
            return Err(format!(
                "'{name}' would share a store with the registered KB '{}' (both map to \
                 `{slug}`), so registering {} would import it into that KB's live store. \
                 {remedy}",
                existing.name,
                org_dir.display()
            ));
        }
        let db_path = if let Some(kdd) = kb_data_dir {
            // Standardized layout: kb/local/{slug}/kb.sqlite
            let meta = crate::data_dir::LocalKbMeta {
                name: name.clone(),
                uuid: uuid.clone(),
                created_at: crate::data_dir::chrono_now_iso(),
                org_dir: Some(org_dir.clone()),
            };
            match kdd.init_local_kb(&slug, &meta) {
                Ok(path) => path,
                Err(e) => {
                    tracing::warn!(error = %e, slug, "failed to init local KB dir, using legacy path");
                    data_dir.join(format!("{}.db", uuid))
                }
            }
        } else {
            // Legacy flat layout
            data_dir.join(format!("{}.db", uuid))
        };

        // Write sentinel file (idempotent)
        if let Err(e) = write_sentinel(&org_dir, &uuid, &name) {
            tracing::warn!(error = %e, uuid, "failed to write KB instance sentinel file");
        }

        let instance = KbInstance {
            uuid: uuid.clone(),
            name,
            org_dir,
            db_path,
            primary: self.instances.is_empty(),
            enabled: true,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::default(),
            ingest_policy: Default::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        };
        self.instances.push(instance);
        Ok(uuid)
    }

    /// Register a `RemoteHub`-kind instance (ADR-062 Phase C) — a hub KB reachable only
    /// via ADR-053's live `kb/query.*` surface, never mirrored locally. Unlike `register`,
    /// there's no local directory to canonicalize/sentinel-stamp or local `db_path` to
    /// allocate; `org_dir`/`db_path` are left as empty placeholders (see their doc
    /// comments on `KbInstance`). Idempotent on `(base_url, hub_kb_id)`, mirroring
    /// `register`'s own idempotence-on-`org_dir` behavior — registering the same hub
    /// twice returns the existing uuid rather than creating a duplicate row.
    pub fn register_remote_hub(
        &mut self,
        name: String,
        base_url: String,
        hub_kb_id: String,
        auth: RemoteHubAuth,
    ) -> Result<String, String> {
        if let Some(existing) = self.instances.iter().find(|i| {
            i.kind == KbInstanceKind::RemoteHub
                && i.remote_hub
                    .as_ref()
                    .is_some_and(|r| r.base_url == base_url && r.hub_kb_id == hub_kb_id)
        }) {
            return Ok(existing.uuid.clone());
        }
        // Same name rules as `register`: a reserved system-KB name answers to
        // MAE's own corpus, and a second row with a taken name (or slug) makes
        // `find(name)` and a name-scoped search pick one of the two silently.
        if crate::system_kb::is_reserved_name(&name) {
            return Err(format!("'{name}' is a reserved MAE system KB name."));
        }
        let slug = crate::data_dir::slugify(&name);
        if let Some(existing) = self
            .instances
            .iter()
            .find(|i| crate::data_dir::slugify(&i.name) == slug)
        {
            return Err(format!(
                "'{name}' is already taken by the registered KB '{}'. Pick a different name.",
                existing.name
            ));
        }

        let uuid = generate_uuid();
        let instance = KbInstance {
            uuid: uuid.clone(),
            name,
            org_dir: PathBuf::new(),
            db_path: PathBuf::new(),
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::RemoteHub,
            ingest_policy: Default::default(),
            import_record: None,
            priority: 0,
            remote_hub: Some(RemoteHubConfig {
                base_url,
                hub_kb_id,
                auth,
            }),
        };
        self.instances.push(instance);
        Ok(uuid)
    }

    /// Unregister an instance by name or UUID.
    pub fn unregister(&mut self, name_or_uuid: &str) {
        self.instances
            .retain(|i| i.name != name_or_uuid && i.uuid != name_or_uuid);
    }

    /// Set the AI-residency policy (ADR-048) for the primary/local KB (which has no
    /// `KbInstance` row, so it is addressed by any of [`PRIMARY_NAME_ALIASES`]) or a
    /// registered instance by name/UUID. Returns `false` if `name_or_uuid` names neither —
    /// the caller should treat that as "no such KB", not silently succeed.
    ///
    /// Accepted only `"primary"` until ADR-105 D4, which meant `"default"` — the name
    /// `KB_DEFAULT_NAME` gives the primary everywhere else in MAE, and the one users and
    /// the `kb_set_ai_residency` tool naturally pass — was rejected with "no instance
    /// found matching 'default'". A residency policy that silently declines to apply is
    /// worse than most bugs of this size: ADR-048 exists to keep a sensitive KB away from
    /// hosted models, and the caller was told the KB did not exist.
    /// Set an instance's ingest policy, or the primary's (KB cutover, Phase 1).
    ///
    /// Mirrors [`Self::set_ai_residency`] exactly, including primary aliasing —
    /// the primary KB has no `KbInstance` row, so its policy lives on the
    /// registry. Returns whether anything matched.
    pub fn set_ingest_policy(&mut self, name_or_uuid: &str, policy: IngestPolicy) -> bool {
        if crate::kb_identity::PRIMARY_NAME_ALIASES
            .iter()
            .any(|a| name_or_uuid.eq_ignore_ascii_case(a))
        {
            self.primary_ingest_policy = policy;
            return true;
        }
        match self.find_mut(name_or_uuid) {
            Some(inst) => {
                inst.ingest_policy = policy;
                true
            }
            None => false,
        }
    }

    pub fn set_ai_residency(&mut self, name_or_uuid: &str, policy: AiResidency) -> bool {
        if crate::kb_identity::PRIMARY_NAME_ALIASES
            .iter()
            .any(|a| name_or_uuid.eq_ignore_ascii_case(a))
        {
            self.primary_ai_residency = policy;
            return true;
        }
        match self.find_mut(name_or_uuid) {
            Some(inst) => {
                inst.ai_residency = policy;
                true
            }
            None => false,
        }
    }

    /// Find an instance by name or UUID.
    pub fn find(&self, name_or_uuid: &str) -> Option<&KbInstance> {
        self.instances
            .iter()
            .find(|i| i.name == name_or_uuid || i.uuid == name_or_uuid)
    }

    /// Find an instance by UUID.
    pub fn find_by_uuid(&self, uuid: &str) -> Option<&KbInstance> {
        self.instances.iter().find(|i| {
            #[cfg(test)]
            lookup_work::bump();
            i.uuid == uuid
        })
    }

    /// Find a mutable instance by name or UUID (ADR-019: the share path stamps
    /// `shared`/`collab_id` durable markers).
    pub fn find_mut(&mut self, name_or_uuid: &str) -> Option<&mut KbInstance> {
        self.instances
            .iter_mut()
            .find(|i| i.name == name_or_uuid || i.uuid == name_or_uuid)
    }

    /// Find a shared instance by its collaborative id (ADR-019: receive-side
    /// routing + reconstruction resolve a `collab_id` back to its instance).
    pub fn find_by_collab_id(&self, collab_id: &str) -> Option<&KbInstance> {
        self.instances
            .iter()
            .find(|i| i.collab_id.as_deref() == Some(collab_id))
    }
}

/// Federated KB — wraps local KB plus imported instances.
#[derive(Debug, Default, Clone)]
pub struct FederatedKb {
    pub local: KnowledgeBase,
    pub instances: HashMap<String, KnowledgeBase>,
    pub registry: KbRegistry,
}

impl FederatedKb {
    pub fn new(local: KnowledgeBase) -> Self {
        FederatedKb {
            local,
            instances: HashMap::new(),
            registry: KbRegistry::default(),
        }
    }

    /// Search across local KB and all instances.
    pub fn search(&self, query: &str) -> Vec<(Option<&str>, &Node)> {
        let mut results: Vec<(Option<&str>, &Node)> = Vec::new();

        // Local KB first
        for id in self.local.search(query) {
            if let Some(node) = self.local.get(&id) {
                results.push((None, node));
            }
        }

        // Then each instance
        for (uuid, kb) in &self.instances {
            for id in kb.search(query) {
                if let Some(node) = kb.get(&id) {
                    results.push((Some(uuid.as_str()), node));
                }
            }
        }

        results
    }

    /// Get a node by ID, searching local first then instances.
    pub fn get(&self, id: &str) -> Option<(Option<&str>, &Node)> {
        if let Some(node) = self.local.get(id) {
            return Some((None, node));
        }
        for (uuid, kb) in &self.instances {
            if let Some(node) = kb.get(id) {
                return Some((Some(uuid.as_str()), node));
            }
        }
        None
    }

    /// Get from a specific instance.
    pub fn get_from_instance(&self, uuid: &str, id: &str) -> Option<&Node> {
        self.instances.get(uuid)?.get(id)
    }

    /// Resolve an `eor:` link.
    /// Format: `eor:node-id` (local-first) or `eor:uuid/node-id` (targeted).
    pub fn resolve_eor_link<'a>(&'a self, link: &'a str) -> Option<(Option<&'a str>, &'a Node)> {
        let link = link.strip_prefix("eor:").unwrap_or(link);

        if let Some(slash_pos) = link.find('/') {
            // Targeted: eor:uuid/node-id
            let uuid = &link[..slash_pos];
            let node_id = &link[slash_pos + 1..];
            if let Some(node) = self.get_from_instance(uuid, node_id) {
                return Some((Some(uuid), node));
            }
            return None;
        }

        // Local-first
        self.get(link)
    }

    /// Number of total nodes across all KBs.
    pub fn total_nodes(&self) -> usize {
        self.local.len() + self.instances.values().map(|kb| kb.len()).sum::<usize>()
    }

    /// List instance names and node counts.
    pub fn instance_summary(&self) -> Vec<(String, String, usize, bool)> {
        self.registry
            .instances
            .iter()
            .map(|inst| {
                let count = self
                    .instances
                    .get(&inst.uuid)
                    .map(|kb| kb.len())
                    .unwrap_or(0);
                (inst.uuid.clone(), inst.name.clone(), count, inst.enabled)
            })
            .collect()
    }
}

/// How to ingest an external KB directory.
///
/// @ai-caution: [architecture-debt] `Incremental` skips re-parsing (and
/// re-stamping any per-node metadata a code fix might newly add, e.g. the
/// `source_file` field — see the 2026-07 fix in `org.rs`'s `ingest_org_dir`
/// and this file's `import_org_dir`/`import_org_dir_to_store`) for any file
/// whose content hash hasn't changed since the last import. A node
/// persisted by an older version of this ingestion logic stays exactly as
/// stale as it was until a `Full` reimport runs — restarting the daemon
/// process alone does NOT fix this, since it just reloads the same
/// persisted rows. `Full` is the enum default, but callers reaching this
/// through anything that explicitly requests `Incremental` won't get the
/// fix. Tracked more broadly (the daemon has no way to surface "this
/// instance's persisted data predates the code currently running") in
/// https://github.com/cuttlefisch/mae/issues/323. Also cross-referenced in
/// ROADMAP.md's "Architecture Debt" section.
#[derive(Debug, Clone, Default)]
pub enum IngestMode {
    /// Re-parse all files. Existing nodes updated, deleted files' nodes removed.
    #[default]
    Full,
    /// Only re-parse files whose content hash has changed since last import.
    /// Never removes anything: a deleted file's nodes stay.
    Incremental,
    /// Re-parse only the files whose content changed, and remove the nodes of
    /// files that are gone: what `Full` would produce for a store `Full` last
    /// brought up to date, at an incremental pass's cost. Not a substitute for
    /// `Full` after the ingest logic itself changes (an unchanged file is not
    /// re-derived — see the note above), which is why the daemon's watcher runs
    /// `Full` first and this after. An id declared by more than one file (an
    /// error every import reports in `duplicate_ids`) can resolve differently,
    /// as it does between two `Full` passes: which file wins depends on walk
    /// order.
    Sync,
}

impl IngestMode {
    /// Parse a mode a person or an agent named, refusing anything else.
    ///
    /// Strict on purpose. This replaced `from_str_lossy`, which mapped `"sync"`
    /// and every typo to `Full`, so a caller asking for one pass silently ran
    /// another and the result's `mode` was the only trace of it (#1281). A
    /// refusal that names the valid values costs one retry; a silent `Full`
    /// costs knowing which path touched the store.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_lowercase().as_str() {
            "full" => Ok(IngestMode::Full),
            "sync" => Ok(IngestMode::Sync),
            "incremental" | "incr" => Ok(IngestMode::Incremental),
            _ => Err(format!(
                "unknown ingest mode '{}': expected full, sync or incremental",
                s.trim()
            )),
        }
    }
}

/// Import report from ingesting an org directory.
#[derive(Debug, Clone, Default)]
pub struct ImportReport {
    pub nodes_imported: usize,
    pub nodes_skipped: usize,
    pub nodes_updated: usize,
    pub nodes_unchanged: usize,
    pub nodes_removed: usize,
    pub links_created: usize,
    pub duplicate_ids: Vec<(String, PathBuf)>,
    pub errors: Vec<(PathBuf, String)>,
    pub path_to_ids: Vec<(std::path::PathBuf, Vec<String>)>,
    pub mode: String,
    pub duration_ms: u64,
    /// **An INDEPENDENT census of the source** — how many `.org` files the
    /// importer's own walk saw, counted without consulting any of the counters
    /// above (Story D / R8).
    ///
    /// The counters are the importer describing itself. This is the corpus
    /// describing itself, and the two are reconciled by
    /// [`unaccounted`](Self::unaccounted).
    pub source_files_seen: usize,
    /// `.org` files that produced NO node and were recorded by no counter — the
    /// unaccounted delta. See [`unaccounted`](Self::unaccounted).
    pub unaccounted_files: Vec<PathBuf>,
}

impl ImportReport {
    /// Files the census saw that no counter explains.
    ///
    /// **This is the check that actually works, and it exists because the
    /// counters demonstrably do not.** The best-documented failure in this space
    /// — obsidian-importer#547 — lost **748 notes out of 7,460 (~10%) silently**,
    /// with `skipped` and `failed` BOTH reading zero throughout, because the loss
    /// happened on code paths that never called the reporter. Obsidian *already
    /// had* the instrumentation.
    ///
    /// An importer cannot audit itself with its own counters: a path that forgets
    /// to count is exactly the path that loses data. Three unrelated systems
    /// (AWS DMS, `rclone check`, `rsync --itemize-changes`) independently
    /// converged on the same answer — count the source, count the target,
    /// reconcile the delta.
    ///
    /// Non-zero means files vanished without any counter noticing. That is a
    /// **bug report**, not a warning.
    pub fn unaccounted(&self) -> usize {
        self.unaccounted_files.len()
    }

    /// The one-line reconciliation R8 specifies:
    /// `{source} → {output} ({delta} unaccounted)`.
    pub fn census_line(&self) -> String {
        let produced = self.nodes_imported + self.nodes_updated + self.nodes_unchanged;
        format!(
            "{} source file(s) → {} node(s) ({} unaccounted)",
            self.source_files_seen,
            produced,
            self.unaccounted()
        )
    }
}

/// Health metrics computed after ingestion.
#[derive(Debug, Clone, Default)]
pub struct ImportHealth {
    pub total_nodes: usize,
    pub total_links: usize,
    pub orphan_count: usize,
    pub broken_link_count: usize,
    pub broken_link_deleted: usize,
    pub broken_link_malformed: usize,
    pub namespace_counts: HashMap<String, usize>,
}

impl ImportHealth {
    /// Compute health metrics from a freshly-imported KB.
    pub fn from_kb(kb: &KnowledgeBase) -> Self {
        let report = kb.health_report();
        Self {
            total_nodes: report.total_nodes,
            total_links: report.total_links,
            orphan_count: report.orphan_ids.len(),
            broken_link_count: report.broken_links.len(),
            broken_link_deleted: report
                .broken_links
                .iter()
                .filter(|b| b.kind == crate::BrokenLinkKind::TargetNotFound)
                .count(),
            broken_link_malformed: report
                .broken_links
                .iter()
                .filter(|b| b.kind == crate::BrokenLinkKind::MalformedId)
                .count(),
            namespace_counts: report.namespace_counts,
        }
    }
}

/// Best-effort re-derivation of a node's source file when the stored,
/// possibly-stale absolute path (`stale_path` — stamped once at import time
/// and never re-validated, #303) no longer resolves on disk, but the owning
/// instance's *current* `org_dir` does. Searches `org_dir` for a `.org` file
/// with the same file name as `stale_path`; returns its path only if the
/// match is unambiguous (more than one file with that name anywhere under
/// `org_dir` is treated as unresolvable — reporting "no source file" is
/// safer than guessing wrong and opening an unrelated file).
pub fn resolve_stale_source_file(org_dir: &Path, stale_path: &Path) -> Option<PathBuf> {
    let file_name = stale_path.file_name()?;
    let mut found: Option<PathBuf> = None;
    for entry in walkdir::WalkDir::new(org_dir)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if path.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("org")
            && path.file_name() == Some(file_name)
        {
            if found.is_some() {
                return None; // ambiguous
            }
            found = Some(path.to_path_buf());
        }
    }
    found
}

/// Import an org-roam directory (recursively) into a MAE KB instance.
///
/// Story D / R8: reconcile the independent census against everything the
/// counters explain, and record what is left.
///
/// `{source} -> {output} ({delta} unaccounted)`. A non-zero delta means files
/// vanished with NO counter noticing — a bug report, not a warning.
///
/// This is the check that would have caught all six of obsidian-importer#547's
/// bugs, where **748 of 7,460 notes were lost while `skipped` and `failed` both
/// read zero** the whole time. An importer cannot audit itself with its own
/// bookkeeping: the path that forgets to count is precisely the path that loses
/// data. Three unrelated systems (AWS DMS, `rclone check`,
/// `rsync --itemize-changes`) independently converged on the same answer.
fn reconcile_census(report: &mut ImportReport, census: Vec<PathBuf>, explained_extra: &[PathBuf]) {
    report.source_files_seen = census.len();
    let explained: std::collections::HashSet<&PathBuf> = report
        .path_to_ids
        .iter()
        .map(|(p, _)| p)
        .chain(report.errors.iter().map(|(p, _)| p))
        .chain(explained_extra.iter())
        .collect();
    report.unaccounted_files = census
        .iter()
        .filter(|p| !explained.contains(*p))
        .cloned()
        .collect();
}

/// Uses `walkdir` to handle nested subdirectories. Skips the sentinel
/// file (`eor-instance.org`) and files without `:ID:` properties.
pub fn import_org_dir(org_dir: &Path) -> (KnowledgeBase, ImportReport, ImportHealth) {
    // Story D / R8 — see `reconcile_census`.
    let mut census: Vec<PathBuf> = Vec::new();
    let mut skipped_paths: Vec<PathBuf> = Vec::new();

    let mut kb = KnowledgeBase::new();
    let mut report = ImportReport::default();
    let mut seen_ids = std::collections::HashSet::new();
    let mut file_id_map: HashMap<PathBuf, Vec<String>> = HashMap::new();

    let walker = walkdir::WalkDir::new(org_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok());

    for entry in walker {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("org") {
            continue;
        }
        census.push(path.to_path_buf()); // see `reconcile_census`
                                         // Skip sentinel file
        if is_instance_sentinel(path) {
            continue;
        }

        match std::fs::read_to_string(path) {
            Ok(content) => {
                let nodes = crate::org_ingest::parse_nodes(&content);
                if nodes.is_empty() {
                    report.nodes_skipped += 1;
                    skipped_paths.push(path.to_path_buf());
                } else {
                    for mut node in nodes {
                        crate::privacy::from_file(&mut node, path);
                        report.links_created += node.links().len();
                        if seen_ids.insert(node.id.clone()) {
                            let nid = node.id.clone();
                            kb.insert(node);
                            report.nodes_imported += 1;
                            file_id_map.entry(path.to_path_buf()).or_default().push(nid);
                        } else {
                            report
                                .duplicate_ids
                                .push((node.id.clone(), path.to_path_buf()));
                        }
                    }
                }
            }
            Err(e) => {
                report.errors.push((path.to_path_buf(), e.to_string()));
            }
        }
    }

    report.path_to_ids = file_id_map.into_iter().collect();
    let health = ImportHealth::from_kb(&kb);
    reconcile_census(&mut report, census, &skipped_paths);

    (kb, report, health)
}

/// Import an org-roam directory directly into a CozoDB store.
///
/// Unlike `import_org_dir`, this writes nodes directly to CozoDB (no
/// intermediate in-memory KB). Supports full and incremental modes.
///
/// The unchanged-file fast path: if the store already holds this file's content
/// hash, reload its nodes into the in-memory mirror rather than re-parsing.
///
/// Returns whether the file was handled (and the caller should move on).
/// Extracted so `import_org_dir_to_store` stays under the structural ceiling —
/// it was 168 lines before Story D's census added anything.
fn unchanged_fast_path(
    store: &crate::CozoKbStore,
    kb: &mut KnowledgeBase,
    file_path_str: &str,
    content_hash: &str,
    report: &mut ImportReport,
    seen_ids: Option<&mut std::collections::HashSet<String>>,
) -> bool {
    use crate::store::KbStore as _;
    let Ok(Some(stored_hash)) = store.get_source_file_hash(file_path_str) else {
        return false;
    };
    if stored_hash != content_hash {
        return false;
    }
    // Content unchanged — load existing node IDs into the in-memory KB.
    if let Ok(node_ids) = store.get_source_file_node_ids(file_path_str) {
        for id in &node_ids {
            if let Ok(Some(node)) = store.get_node(id) {
                kb.insert(node);
            }
        }
        // `Sync` removes vanished files' nodes afterwards, sparing every id it
        // saw this pass; an unchanged file's ids are still on disk, so they
        // count as seen (a node that moved into it from a deleted file stays).
        if let Some(seen) = seen_ids {
            seen.extend(node_ids);
        }
    }
    report.nodes_unchanged += 1;
    true
}

/// The ids `Sync` removes at the end of a pass unless a file it reads declares
/// them: those recorded against tracked files the walk no longer lists.
///
/// A file's record lists only the ids it claimed first in its pass, so an id
/// two files declare is recorded against one of them. When that file goes,
/// the other still declares the id, but it is unchanged, so the fast path
/// would skip it, and its record does not list the id: the node was deleted
/// and no later pass re-created it. So a file whose text names an id at risk
/// is parsed, never skipped. A substring match over-approximates (a link to
/// the id matches too), which costs a parse and loses nothing; any doubt about
/// the records parses every file, as `Full` does.
enum AtRisk {
    Nothing,
    Ids(aho_corasick::AhoCorasick),
    Unknown,
}

impl AtRisk {
    fn of(store: &crate::CozoKbStore, listing: &[PathBuf], mode: &IngestMode) -> Self {
        if !matches!(mode, IngestMode::Sync) {
            return Self::Nothing;
        }
        let listed: std::collections::HashSet<String> = listing
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let Ok(tracked) = store.list_source_files() else {
            return Self::Unknown;
        };
        let mut ids = Vec::new();
        for (path, _, _) in tracked.iter().filter(|(p, _, _)| !listed.contains(p)) {
            match store.get_source_file_node_ids(path) {
                Ok(recorded) => ids.extend(recorded.into_iter().filter(|i| !i.is_empty())),
                Err(_) => return Self::Unknown,
            }
        }
        if ids.is_empty() {
            return Self::Nothing;
        }
        aho_corasick::AhoCorasick::new(&ids).map_or(Self::Unknown, Self::Ids)
    }

    fn named_in(&self, text: &str) -> bool {
        match self {
            Self::Nothing => false,
            Self::Ids(ids) => ids.is_match(text),
            Self::Unknown => true,
        }
    }
}

/// A Full ingest deletes the nodes of every tracked file it does not find. A
/// directory that is gone (moved project, unmounted disk) finds none, so it
/// would empty the store. Refused here because every Full caller — reimport,
/// the daemon's watcher, adoption — goes through `import_org_dir_to_store`.
fn refuse_full_ingest_of_missing_dir(
    org_dir: &Path,
    mode: &IngestMode,
) -> Result<(), KbStoreError> {
    if matches!(mode, IngestMode::Full | IngestMode::Sync) && !org_dir.is_dir() {
        return Err(KbStoreError::NotFound(format!(
            "org directory {} does not exist — refusing a full ingest that would \
             delete every node it tracks",
            org_dir.display()
        )));
    }
    Ok(())
}

/// The ingest mode of a process's pass over a KB directory: its first pass
/// re-derives everything (`Full`, #323), later ones parse only what changed
/// (`Sync`) and still remove vanished files' nodes.
///
/// The editor's adoption and the daemon's watcher take their mode from here,
/// and so does `kb-upgrade-probe`: a change to what a user's first start runs
/// changes what the upgrade check runs.
pub fn pass_mode(first_in_process: bool) -> IngestMode {
    if first_in_process {
        IngestMode::Full
    } else {
        IngestMode::Sync
    }
}

/// Every `.org` file under `org_dir` but the instance sentinel, in walk order:
/// the files a KB directory's ingest reads.
pub fn org_listing(org_dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(org_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("org"))
        .filter(|p| !is_instance_sentinel(p))
        .collect()
}

/// Removal spares what a listed file declares, which is unknown for a file
/// this pass could not read: then remove nothing, and say so. Stale nodes wait
/// for a pass that reads every file; a lost node would not come back.
fn remove_unless_unread(
    store: &crate::CozoKbStore,
    org_dir: &Path,
    (visited_files, seen_ids): (
        &std::collections::HashSet<String>,
        &std::collections::HashSet<String>,
    ),
    unread: usize,
    report: &mut ImportReport,
) {
    if unread == 0 {
        report.nodes_removed += remove_vanished_files(store, visited_files, seen_ids);
    } else {
        report.errors.push((
            org_dir.to_path_buf(),
            format!("removed nothing: {unread} listed file(s) could not be read"),
        ));
    }
}

/// Full-mode deletion: drop every tracked file this pass did not visit, and the
/// nodes it produced — except ids this same pass re-imported from another key
/// (a renamed file, or the directory walked under another spelling). Returns
/// the number of nodes removed.
fn remove_vanished_files(
    store: &crate::CozoKbStore,
    visited_files: &std::collections::HashSet<String>,
    seen_ids: &std::collections::HashSet<String>,
) -> usize {
    let Ok(tracked_files) = store.list_source_files() else {
        return 0;
    };
    tracked_files
        .into_iter()
        .filter(|(path, _, _)| !visited_files.contains(path))
        .filter_map(|(path, _, _)| store.remove_source_file(&path, seen_ids).ok())
        .map(|removed| removed.len())
        .sum()
}

/// Which of `ids` a file listed under `org_dir` still declares, and the files
/// declaring them. `None` when a listed file cannot be read, since it might
/// declare any of them: a caller then deletes none.
///
/// Every delete of an id its own file stopped declaring goes through this:
/// another file (a copy, a split, a duplicate) may declare it still, and the
/// store's records cannot say so (records written before duplicates were
/// recorded list only first claims). Reads every listed file, so it runs only
/// when something was dropped; a substring prefilter limits parsing to files
/// that name a candidate.
pub fn still_declared(
    org_dir: &Path,
    ids: &std::collections::HashSet<String>,
) -> Option<Vec<(PathBuf, Vec<String>)>> {
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let finder = aho_corasick::AhoCorasick::new(ids).ok()?;
    let mut declaring = Vec::new();
    for path in org_listing(org_dir) {
        let text = std::fs::read_to_string(&path).ok()?;
        if !finder.is_match(&text) {
            continue;
        }
        let found: Vec<String> = crate::org_ingest::parse_file(&text)
            .nodes
            .into_iter()
            .map(|n| n.id)
            .filter(|id| ids.contains(id))
            .collect();
        if !found.is_empty() {
            declaring.push((path, found));
        }
    }
    Some(declaring)
}

/// Retract the ids files dropped this pass, except those a listed file still
/// declares: those files are ingested again, so the node takes their text and
/// their record lists it. With a listed file unreadable, retract nothing.
fn retract_unless_declared(
    store: &crate::CozoKbStore,
    org_dir: &Path,
    (kb, report, seen_ids): (
        &mut KnowledgeBase,
        &mut ImportReport,
        &mut std::collections::HashSet<String>,
    ),
    candidates: std::collections::HashSet<String>,
) -> Result<(), KbStoreError> {
    let Some(declaring) = still_declared(org_dir, &candidates) else {
        report.errors.push((
            org_dir.to_path_buf(),
            format!(
                "retracted nothing: {} id(s) dropped, and a listed file could not be read",
                candidates.len()
            ),
        ));
        return Ok(());
    };
    let mut kept = std::collections::HashSet::new();
    for (path, ids) in declaring {
        // The first declaring file in listing order gives the node its text.
        let wanted: std::collections::HashSet<String> = ids
            .into_iter()
            .filter(|id| kept.insert(id.clone()))
            .collect();
        if !wanted.is_empty() {
            take_text_from(store, (kb, report, seen_ids), &path, &wanted)?;
        }
    }
    let gone: Vec<String> = candidates
        .into_iter()
        .filter(|id| !kept.contains(id))
        .collect();
    store.retract_ids(&gone)
}

/// Give each of `wanted` the text `path` declares for it. Nothing else of
/// the file is re-inserted, and the report gains no duplicates, links or
/// `path_to_ids` entry for it: the watcher seeds its path→ids map from
/// `path_to_ids`.
///
/// Its record is rewritten to list everything it declares only when its
/// bytes still match the stored hash (it was skipped this pass, unchanged).
/// A file that changed after the walk, or that the walk could not read, had
/// its other nodes inserted by nobody: recording its new hash would let every
/// later pass skip them. Its record is left for the next pass to parse.
fn take_text_from(
    store: &crate::CozoKbStore,
    (kb, report, seen_ids): (
        &mut KnowledgeBase,
        &mut ImportReport,
        &mut std::collections::HashSet<String>,
    ),
    path: &Path,
    wanted: &std::collections::HashSet<String>,
) -> Result<(), KbStoreError> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Ok(()); // read a moment ago; its ids are kept either way
    };
    let nodes = crate::org_ingest::parse_file(&content).nodes;
    let declared: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
    for mut node in nodes.into_iter().filter(|n| wanted.contains(&n.id)) {
        crate::privacy::from_file(&mut node, path);
        let id = node.id.clone();
        match store.insert_node_with_history(&node, "replaced by org-directory ingest") {
            Ok(_) => {
                seen_ids.insert(id);
                kb.insert(node);
            }
            Err(e) => report.errors.push((
                path.to_path_buf(),
                format!("node '{id}': persist failed: {e}"),
            )),
        }
    }
    let key = path.to_string_lossy();
    let hash = source_content_hash(&content);
    if store.get_source_file_hash(&key)?.as_deref() == Some(hash.as_str()) {
        // Its drops are not this pass's to decide: it was not parsed.
        store.record_source_file_deferred(&key, &hash, source_mtime_secs(path), &declared)?;
    }
    Ok(())
}

/// One parsed file into the store: insert each id this pass has not seen yet,
/// record the file, and return the ids it dropped since its last record, for
/// [`retract_unless_declared`] to decide once every file is read.
fn ingest_parsed_file(
    store: &crate::CozoKbStore,
    (kb, report, seen_ids): (
        &mut KnowledgeBase,
        &mut ImportReport,
        &mut std::collections::HashSet<String>,
    ),
    path: &Path,
    content_hash: &str,
    parse_result: crate::org::OrgParseResult,
) -> Result<Vec<String>, KbStoreError> {
    let file_path_str = path.to_string_lossy().to_string();
    let mut file_node_ids = Vec::new();
    let mut also_declared = Vec::new();
    // The source-file hash is per-file (constant across this file's nodes),
    // so look it up ONCE instead of re-querying per heading. Capturing it
    // before the loop also fixes a miscount: an insert mid-loop could make
    // later nodes of a brand-new file look like updates.
    let file_already_known = matches!(
        store.get_source_file_hash(&file_path_str),
        Ok(Some(ref h)) if !h.is_empty()
    );
    for mut node in parse_result.nodes {
        crate::privacy::from_file(&mut node, path);
        report.links_created += node.links().len();

        if seen_ids.insert(node.id.clone()) {
            // #265: write to CozoDB FIRST and tolerate a single bad node — do NOT
            // `?`-abort the whole import. A failure at node k of N used to leave the
            // persistent store partially populated (no rollback) while the caller
            // silently swapped to an unpersisted in-memory copy; instead record the
            // error and keep importing the rest. Only track the node (dedup id, kb
            // mirror, counts) once it actually persisted.
            let node_id = node.id.clone();
            // Snapshot whatever this ingest is about to overwrite, so a
            // clobber is undoable via `kb_restore`. No-op when the node is
            // new or its content is unchanged, which is the overwhelmingly
            // common case for a re-ingest.
            if let Err(e) =
                store.insert_node_with_history(&node, "replaced by org-directory ingest")
            {
                report.errors.push((
                    path.to_path_buf(),
                    format!("node '{node_id}': persist failed: {e}"),
                ));
                seen_ids.remove(&node_id);
                // links were counted optimistically at parse time; undo this node's.
                report.links_created = report.links_created.saturating_sub(node.links().len());
                continue;
            }
            file_node_ids.push(node_id);
            kb.insert(node);

            // Update vs new is a per-file property (captured before the loop).
            if file_already_known {
                report.nodes_updated += 1;
            } else {
                report.nodes_imported += 1;
            }
        } else {
            report
                .duplicate_ids
                .push((node.id.clone(), path.to_path_buf()));
            also_declared.push(node.id);
        }
    }

    // Wire transclusions to meta_members.
    for (order, (meta_id, member_id, role)) in parse_result.transclusions.iter().enumerate() {
        if let Err(e) = store.add_meta_member(meta_id, member_id, order as i32, role) {
            tracing::debug!(meta = %meta_id, member = %member_id, error = %e, "meta_member insert failed");
        }
    }

    // Record source file metadata for incremental reimport: every id the
    // file declares, those another file claimed first included. A record
    // that lists only first claims lets a pass delete a node a surviving
    // file still declares (#1277).
    let recorded: Vec<String> = file_node_ids
        .iter()
        .chain(&also_declared)
        .cloned()
        .collect();
    let dropped = store.record_source_file_deferred(
        &file_path_str,
        content_hash,
        source_mtime_secs(path),
        &recorded,
    )?;

    report.path_to_ids.push((path.to_path_buf(), file_node_ids));
    Ok(dropped)
}

/// Returns a report and also populates an in-memory KB for the caller
/// to use as a read cache.
pub fn import_org_dir_to_store(
    org_dir: &Path,
    store: &crate::CozoKbStore,
    mode: &IngestMode,
) -> Result<(KnowledgeBase, ImportReport), KbStoreError> {
    refuse_full_ingest_of_missing_dir(org_dir, mode)?;
    // Story D / R8 — see `reconcile_census`.
    let mut census: Vec<PathBuf> = Vec::new();
    let mut skipped_paths: Vec<PathBuf> = Vec::new();
    let mut accounted: Vec<PathBuf> = Vec::new();

    let start = std::time::Instant::now();
    let mut kb = KnowledgeBase::new();
    let mut report = ImportReport {
        mode: format!("{mode:?}"),
        ..Default::default()
    };
    let mut seen_ids = std::collections::HashSet::new();

    // Listed before reading, so `AtRisk` knows which tracked files are gone.
    let listing = org_listing(org_dir);
    let at_risk = AtRisk::of(store, &listing, mode);

    // Track which files we visit (for detecting deletions in Full mode).
    let mut visited_files = std::collections::HashSet::new();
    // A listed file this pass could not read declares ids nobody knows.
    let mut unread = 0usize;
    // A store not yet stamped holds private notes unmarked: this pass
    // re-ingests every file that may be private instead of trusting its
    // stored rows (`crate::privacy`).
    let unstamped = !crate::privacy::is_stamped(store)?;
    // Ids files dropped since their last record; retracted after the walk.
    let mut dropped: Vec<String> = Vec::new();

    for path in &listing {
        let path = path.as_path();
        census.push(path.to_path_buf()); // see `reconcile_census`

        let file_path_str = path.to_string_lossy().to_string();
        visited_files.insert(file_path_str.clone());

        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                report.errors.push((path.to_path_buf(), e.to_string()));
                unread += 1;
                continue;
            }
        };

        // Compute content hash for change detection.
        let content_hash = source_content_hash(&content);

        // In incremental mode, skip files whose content hasn't changed.
        if matches!(mode, IngestMode::Incremental | IngestMode::Sync)
            && !at_risk.named_in(&content)
            && !(unstamped && crate::privacy::may_be_private(path, &content))
            && unchanged_fast_path(
                store,
                &mut kb,
                &file_path_str,
                &content_hash,
                &mut report,
                matches!(mode, IngestMode::Sync).then_some(&mut seen_ids),
            )
        {
            accounted.push(path.to_path_buf());
            continue;
        }

        // ADR-030: a link's rel/weight/confidence live in its `?query`, which
        // the stored body keeps, so `insert_node` derives the typed edges from
        // the body like every other write (#854) -- no side path here.
        let parse_result = crate::org_ingest::parse_file(&content);
        if parse_result.nodes.is_empty() {
            report.nodes_skipped += 1;
            skipped_paths.push(path.to_path_buf());
            continue;
        }

        dropped.extend(ingest_parsed_file(
            store,
            (&mut kb, &mut report, &mut seen_ids),
            path,
            &content_hash,
            parse_result,
        )?);
    }

    // Only once every file is read: a file reached later may declare an id
    // one reached earlier dropped. An id a parse inserted this pass has its
    // text from a file that declares it; any other dropped id, even one an
    // unchanged file's record lists, may hold the dropping file's old text.
    let parsed: std::collections::HashSet<&String> =
        report.path_to_ids.iter().flat_map(|(_, ids)| ids).collect();
    let candidates = dropped
        .into_iter()
        .filter(|id| !parsed.contains(id))
        .collect();
    retract_unless_declared(
        store,
        org_dir,
        (&mut kb, &mut report, &mut seen_ids),
        candidates,
    )?;

    if matches!(mode, IngestMode::Full | IngestMode::Sync) {
        remove_unless_unread(
            store,
            org_dir,
            (&visited_files, &seen_ids),
            unread,
            &mut report,
        );
    }
    // Every listed file was read, and every one that may be private was
    // parsed, so every private node now carries its mark. A file not read
    // may be private: the next pass tries again.
    if unstamped && unread == 0 {
        crate::privacy::record_stamp(store)?;
    }
    // A bulk write: fold the WAL back now rather than at the store's next
    // periodic checkpoint (see `CozoKbStore::checkpoint`).
    let _ = store.checkpoint();

    reconcile_census(&mut report, census, &skipped_paths);

    report.duration_ms = start.elapsed().as_millis() as u64;
    Ok((kb, report))
}

/// The instance sentinel travels with a directory, so a copy of a KB's
/// directory — or a checkout of an old revision that still tracks it — carries
/// that KB's uuid. Re-pointing the row is right only for a real MOVE, where the
/// old directory is gone; otherwise it would silently swap the KB's source for
/// the copy's content (#832). A row with no directory at all (a native or
/// retired KB) is never given one here: making a directory authoritative again
/// is `:kb-attach`'s job, because it compares the content first (#825).
fn refuse_sentinel_hijack(existing: &KbInstance, org_dir: &Path) -> Result<(), String> {
    if existing.org_dir == org_dir {
        return Ok(());
    }
    if existing.org_dir.as_os_str().is_empty() {
        return Err(format!(
            "{} carries the instance marker of '{}', which is store-authoritative. To make \
             this directory its source again use :kb-attach, which compares the content \
             first; to register it as a separate KB, delete {} from it.",
            org_dir.display(),
            existing.name,
            INSTANCE_SENTINEL
        ));
    }
    if existing.org_dir.exists() {
        return Err(format!(
            "{} carries the instance marker of '{}', whose directory still exists at {} — \
             this is a copy or another checkout, not a move. To register it as a separate \
             KB, delete {} from it.",
            org_dir.display(),
            existing.name,
            existing.org_dir.display(),
            INSTANCE_SENTINEL
        ));
    }
    Ok(())
}

/// The content hash every ingest path records for a source file. One
/// definition, so a file tracked by a full import and one tracked by an editor
/// save or the watcher compare equal (#832).
pub fn source_content_hash(content: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(content.as_bytes()))
}

/// A source file's modification time in whole seconds, 0 when unreadable.
pub fn source_mtime_secs(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Record that `path` produced `ids` — the `source_files` row a full import
/// writes, for the ingest paths that bypass `import_org_dir_to_store` (an
/// editor save, the watcher). Without it those files were in the store but
/// invisible to retirement, the stale-archive guard, and a full ingest's
/// deletion step (#832).
///
/// Returns the ids the file's last record listed that it no longer declares,
/// and deletes none: the caller retracts them only after [`still_declared`].
pub fn record_ingested_file(
    store: &crate::CozoKbStore,
    path: &Path,
    ids: &[String],
) -> Result<Vec<String>, KbStoreError> {
    let content =
        std::fs::read_to_string(path).map_err(|e| KbStoreError::Storage(e.to_string()))?;
    store.record_source_file_deferred(
        &path.to_string_lossy(),
        &source_content_hash(&content),
        source_mtime_secs(path),
        ids,
    )
}

/// Read UUID from sentinel file in org directory.
fn read_sentinel_uuid(org_dir: &Path) -> Option<String> {
    let sentinel = org_dir.join(INSTANCE_SENTINEL);
    if !sentinel.exists() {
        return None;
    }
    let content = std::fs::read_to_string(&sentinel).ok()?;
    for line in content.lines() {
        if let Some(id) = line.strip_prefix(":ID:") {
            return Some(id.trim().to_string());
        }
    }
    None
}

/// Write sentinel file to org directory (idempotent).
fn write_sentinel(org_dir: &Path, uuid: &str, name: &str) -> io::Result<()> {
    let sentinel = org_dir.join(INSTANCE_SENTINEL);
    if sentinel.exists() {
        return Ok(()); // Don't overwrite
    }
    let content = format!(
        ":PROPERTIES:\n:ID: {}\n:END:\n#+title: {} (MAE KB Instance)\n\nThis file marks this directory as a MAE KB instance.\nIt is safe to delete — MAE will recreate it on next registration.\n",
        uuid, name
    );
    std::fs::write(&sentinel, content)
}

/// Generate a random UUID (RFC 4122 version 4, 122 bits of OS entropy).
///
/// Mints KB instance ids and — since ADR-105 D4 — KB collab ids, which are
/// signed into every membership op and are write-once for the life of the KB. A
/// collision is therefore not a cosmetic problem: two KBs sharing an id share a
/// collection, a membership list, and a node-document namespace.
///
/// **This used to derive the id from a nanosecond clock and 16 bits of pid, with
/// no randomness at all**, so uniqueness came entirely from the clock advancing
/// between calls.
///
/// That is not a theoretical weakness — it **collided in practice, on macOS**, and
/// CI caught it the first time the uniqueness property was asserted:
/// `generate_uuid collided within one process`. macOS's `SystemTime::now()` is
/// coarser than Linux's, so consecutive mints landed in the same tick. Twenty
/// thousand mints had measured clean on Linux, which made the whole risk look
/// cross-machine and remote; it was neither. Per CLAUDE.md principle #13, a
/// property that holds on one developer's platform and not the other is not a
/// property.
///
/// Its trailing 48-bit field was dead as well: `ts >> 64` is zero for
/// nanoseconds-since-epoch until the year 2554, so every id ended in
/// `000000000000` and the real entropy was ~80 bits at best, concentrated in a
/// value two machines can easily agree on.
///
/// `rand::random` is the version-stable top-level API (the idiom already used in
/// `mae-sync`'s `content_crypto`), backed by the OS CSPRNG.
///
/// Probability is only the first of three layers, because "very unlikely" is not
/// a failure mode anyone can debug. See [`KbRegistry::collab_id_for_share`] for
/// the local uniqueness check and the daemon's `kb_share_ownership` for what
/// happens when two machines collide anyway.
pub fn generate_uuid() -> String {
    let mut b = rand::random::<[u8; 16]>();
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // RFC 4122 variant
    let h = |s: &[u8]| s.iter().map(|x| format!("{x:02x}")).collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        h(&b[0..4]),
        h(&b[4..6]),
        h(&b[6..8]),
        h(&b[8..10]),
        h(&b[10..16])
    )
}

/// Parse an `eor:` link into (optional_uuid, node_id).
pub fn parse_eor_link(link: &str) -> (Option<&str>, &str) {
    let link = link.strip_prefix("eor:").unwrap_or(link);
    if let Some(slash_pos) = link.find('/') {
        (Some(&link[..slash_pos]), &link[slash_pos + 1..])
    } else {
        (None, link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    // ADR-061 Phase A: provider-residency gate, relocated from mae-core so
    // the daemon (which has no Editor and doesn't depend on mae-core) can
    // also consult it for enrichment's embedding-provider check.

    #[test]
    fn is_local_provider_recognizes_ollama_only() {
        assert!(is_local_provider("ollama"));
        assert!(!is_local_provider("claude"));
        assert!(!is_local_provider("openai"));
        assert!(!is_local_provider("gemini"));
        assert!(!is_local_provider("deepseek"));
        assert!(!is_local_provider(""));
    }

    #[test]
    fn residency_permits_provider_open_allows_any_provider() {
        assert!(residency_permits_provider(AiResidency::Open, "claude"));
        assert!(residency_permits_provider(AiResidency::Open, "ollama"));
        assert!(residency_permits_provider(AiResidency::Open, "anything"));
    }

    #[test]
    fn residency_permits_provider_local_models_only_denies_hosted_provider() {
        // This is the exact adversarial case ADR-061 Phase A's own
        // Verification names: "a hosted-provider configuration pointed at
        // a LocalModelsOnly-residency KB must be rejected."
        assert!(!residency_permits_provider(
            AiResidency::LocalModelsOnly,
            "claude"
        ));
        assert!(!residency_permits_provider(
            AiResidency::LocalModelsOnly,
            "openai"
        ));
        assert!(!residency_permits_provider(
            AiResidency::LocalModelsOnly,
            "gemini"
        ));
    }

    #[test]
    fn residency_permits_provider_local_models_only_allows_ollama() {
        assert!(residency_permits_provider(
            AiResidency::LocalModelsOnly,
            "ollama"
        ));
    }

    #[test]
    fn kb_scope_parse_tokens() {
        assert_eq!(KbScope::parse(""), KbScope::All);
        assert_eq!(KbScope::parse("all"), KbScope::All);
        assert_eq!(KbScope::parse("ALL"), KbScope::All);
        assert_eq!(KbScope::parse("local"), KbScope::LocalOnly);
        assert_eq!(KbScope::parse("local-only"), KbScope::LocalOnly);
        assert_eq!(KbScope::parse("remote"), KbScope::RemoteOnly);
        assert_eq!(KbScope::parse("MyNotes"), KbScope::Named("MyNotes".into()));
        // Round-trip through the canonical token.
        assert_eq!(
            KbScope::parse(&KbScope::RemoteOnly.as_token()),
            KbScope::RemoteOnly
        );
        assert_eq!(
            KbScope::parse(&KbScope::Named("Work".into()).as_token()),
            KbScope::Named("Work".into())
        );
    }

    #[test]
    fn kb_instance_is_remote() {
        let mut inst = KbInstance {
            uuid: "u".into(),
            name: "n".into(),
            org_dir: PathBuf::from("/tmp/n"),
            db_path: PathBuf::from("/tmp/n.db"),
            primary: false,
            enabled: true,
            last_import: None,
            collab_id: None,
            shared: false,
            remote_peers: Vec::new(),
            last_sync: None,
            ai_residency: AiResidency::default(),
            project_root: None,
            project_key: None,
            kind: KbInstanceKind::default(),
            ingest_policy: Default::default(),
            import_record: None,
            priority: 0,
            remote_hub: None,
        };
        assert!(!inst.is_remote(), "plain local import is not remote");
        inst.shared = true;
        assert!(inst.is_remote(), "shared instance is remote");
        inst.shared = false;
        inst.remote_peers.push("peer1".into());
        assert!(inst.is_remote(), "instance with peers is remote");
    }

    /// ADR-058 Phase A adversarial test: a registry file written by pre-058 `mae` (no
    /// `project_root`/`kind` fields at all, and predating several other already-`#[serde(default)]`
    /// fields too, to genuinely simulate an old file rather than a hand-picked convenient one)
    /// must deserialize unchanged — every pre-058 field preserved, the two new fields defaulting
    /// to `None`/`UserRegistered` — and re-serializing that result must be *stable*: parsing the
    /// re-serialized TOML again produces the identical `KbRegistry`, not a value that drifts on
    /// a second round-trip.
    #[test]
    fn pre_058_registry_toml_round_trips_unchanged_and_stably() {
        let pre_058_toml = r#"
primary_shared = false

[[instances]]
uuid = "abc-123"
name = "Work"
org_dir = "/home/user/notes"
db_path = "/home/user/.local/share/mae/kb/work.cozo"
primary = false
enabled = true
"#;
        let registry: KbRegistry =
            toml::from_str(pre_058_toml).expect("pre-058 registry TOML must still parse");
        assert_eq!(registry.instances.len(), 1);
        let inst = &registry.instances[0];

        // Every pre-058 field is preserved exactly.
        assert_eq!(inst.uuid, "abc-123");
        assert_eq!(inst.name, "Work");
        assert_eq!(inst.org_dir, PathBuf::from("/home/user/notes"));
        assert_eq!(
            inst.db_path,
            PathBuf::from("/home/user/.local/share/mae/kb/work.cozo")
        );
        assert!(!inst.primary);
        assert!(inst.enabled);
        assert_eq!(inst.last_import, None);
        assert_eq!(inst.ai_residency, AiResidency::Open);

        // The two new fields default correctly for a pre-058 entry.
        assert_eq!(inst.project_root, None);
        assert_eq!(inst.kind, KbInstanceKind::UserRegistered);
        assert_eq!(inst.effective_kind(), KbInstanceKind::UserRegistered);

        // Stable re-serialization: round-tripping the *deserialized* value again must
        // produce byte-identical TOML, not merely an equivalent-but-differently-shaped one.
        let reserialized = toml::to_string_pretty(&registry).expect("re-serializing must succeed");
        let reparsed: KbRegistry =
            toml::from_str(&reserialized).expect("re-serialized TOML must itself parse");
        let reparsed_inst = &reparsed.instances[0];
        assert_eq!(reparsed_inst.uuid, inst.uuid);
        assert_eq!(reparsed_inst.project_root, inst.project_root);
        assert_eq!(reparsed_inst.kind, inst.kind);
        assert_eq!(reparsed_inst.ai_residency, inst.ai_residency);

        // A third round-trip must be a fixed point — no further drift.
        let reserialized2 =
            toml::to_string_pretty(&reparsed).expect("second re-serialization must succeed");
        assert_eq!(
            reserialized, reserialized2,
            "re-serialization must be a stable fixed point, not drift on repeated round-trips"
        );
    }

    /// ADR-062 Phase C: `register_remote_hub` produces a well-formed `RemoteHub`
    /// instance, is idempotent on `(base_url, hub_kb_id)` (mirroring `register`'s own
    /// idempotence-on-`org_dir` contract — calling it twice for the same hub must not
    /// create a duplicate registry row), and a different hub at the same base_url (a
    /// multi-tenant hub daemon serving several `kb_id`s) registers as a distinct instance.
    #[test]
    fn register_remote_hub_is_idempotent_per_hub_and_distinguishes_kb_id() {
        let mut reg = KbRegistry::default();
        let uuid1 = reg
            .register_remote_hub(
                "Team Hub".to_string(),
                "https://kb.example.org:8443".to_string(),
                "team-notes".to_string(),
                RemoteHubAuth::KeystoreKey("team-hub-token".to_string()),
            )
            .expect("register");
        assert!(!uuid1.is_empty());
        assert_eq!(reg.instances.len(), 1);

        let inst = reg
            .find_by_uuid(&uuid1)
            .expect("registered instance must be findable");
        assert_eq!(inst.kind, KbInstanceKind::RemoteHub);
        assert!(
            inst.is_remote(),
            "a RemoteHub instance must report is_remote() == true"
        );
        assert_eq!(inst.org_dir, PathBuf::new());
        assert_eq!(inst.db_path, PathBuf::new());
        let hub = inst
            .remote_hub
            .as_ref()
            .expect("remote_hub config must be populated");
        assert_eq!(hub.base_url, "https://kb.example.org:8443");
        assert_eq!(hub.hub_kb_id, "team-notes");
        assert_eq!(
            hub.auth,
            RemoteHubAuth::KeystoreKey("team-hub-token".to_string())
        );

        // Same hub registered again: idempotent, no duplicate row.
        let uuid1_again = reg
            .register_remote_hub(
                "Team Hub (renamed locally)".to_string(),
                "https://kb.example.org:8443".to_string(),
                "team-notes".to_string(),
                RemoteHubAuth::Command("op read op://vault/team-hub-token".to_string()),
            )
            .expect("re-register is idempotent, not a refusal");
        assert_eq!(
            uuid1, uuid1_again,
            "same (base_url, hub_kb_id) must not duplicate"
        );
        assert_eq!(reg.instances.len(), 1);

        // A different kb_id on the SAME hub daemon is a genuinely distinct instance.
        let uuid2 = reg
            .register_remote_hub(
                "Team Hub — Archive".to_string(),
                "https://kb.example.org:8443".to_string(),
                "team-archive".to_string(),
                RemoteHubAuth::KeystoreKey("team-hub-token".to_string()),
            )
            .expect("register");
        assert_ne!(uuid1, uuid2);
        assert_eq!(reg.instances.len(), 2);
    }

    /// A hub must not take a name another row answers to: `find(name)` and a
    /// name-scoped search would silently pick one of the two. Same rules as
    /// `register`, including the reserved system-KB names.
    #[test]
    fn register_remote_hub_refuses_reserved_and_taken_names() {
        let mut reg = KbRegistry::default();
        let local = KbInstance::local(
            "u-local".into(),
            "Team Notes".into(),
            PathBuf::from("/nonexistent/team-notes"),
            PathBuf::from("/nonexistent/team-notes.db"),
        );
        reg.instances.push(local);
        let reserved = crate::system_kb::SYSTEM_KBS
            .first()
            .map(|k| k.name)
            .expect("at least one system KB");

        for name in [
            reserved.to_string(),
            "Team Notes".into(),
            "team-notes".into(),
        ] {
            let err = reg
                .register_remote_hub(
                    name.clone(),
                    "https://kb.example.org:8443".into(),
                    "some-kb".into(),
                    RemoteHubAuth::KeystoreKey("k".into()),
                )
                .expect_err(&format!("'{name}' must be refused"));
            assert!(!err.is_empty());
        }
        assert_eq!(reg.instances.len(), 1, "no refused hub left a row behind");
    }

    /// ADR-062 Phase C: a `RemoteHub` instance (including the new nested
    /// `RemoteHubConfig`/`RemoteHubAuth` enum) must round-trip through TOML exactly like
    /// every other instance, and a pre-062 registry with no `remote_hub` field at all
    /// (predating this ADR) must still deserialize cleanly with `remote_hub: None` —
    /// same backward-compatibility contract `pre_058_registry_toml_round_trips_unchanged_and_stably`
    /// already proves for the ADR-058 fields.
    #[test]
    fn remote_hub_instance_round_trips_through_toml_and_pre_062_files_still_parse() {
        let mut reg = KbRegistry::default();
        reg.register_remote_hub(
            "Team Hub".to_string(),
            "https://kb.example.org:8443".to_string(),
            "team-notes".to_string(),
            RemoteHubAuth::Command("op read op://vault/team-hub-token".to_string()),
        )
        .expect("register");

        let toml_str = toml::to_string_pretty(&reg).expect("serialize");
        let reparsed: KbRegistry = toml::from_str(&toml_str).expect("deserialize");
        assert_eq!(reparsed.instances.len(), 1);
        let inst = &reparsed.instances[0];
        assert_eq!(inst.kind, KbInstanceKind::RemoteHub);
        let hub = inst.remote_hub.as_ref().unwrap();
        assert_eq!(hub.base_url, "https://kb.example.org:8443");
        assert_eq!(hub.hub_kb_id, "team-notes");
        assert_eq!(
            hub.auth,
            RemoteHubAuth::Command("op read op://vault/team-hub-token".to_string())
        );

        // Pre-062 file: no `remote_hub` key at all for a plain non-hub instance.
        let pre_062_toml = r#"
[[instances]]
uuid = "abc-123"
name = "Work"
org_dir = "/home/user/notes"
db_path = "/home/user/.local/share/mae/kb/work.cozo"
primary = false
enabled = true
"#;
        let pre_062: KbRegistry =
            toml::from_str(pre_062_toml).expect("pre-062 registry TOML must still parse");
        assert_eq!(pre_062.instances[0].remote_hub, None);
        assert_eq!(pre_062.instances[0].kind, KbInstanceKind::UserRegistered);
    }

    /// A user (or an AI peer, via the `kb_register` MCP tool) must not be able
    /// to claim a name MAE's own corpora answer to.
    ///
    /// The oracle is the registry's *contents*, not just the returned `Err`: a
    /// refusal that still appended a row would leave exactly the shadowed
    /// duplicate this reservation exists to prevent — `find()` returns the
    /// first match, so a second `DevPractices` row was previously unreachable
    /// but permanently present.
    #[test]
    fn a_reserved_system_kb_name_cannot_be_registered_and_leaves_no_row() {
        let mut reg = KbRegistry::default();
        let tmp = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();

        for reserved in ["DevPractices", "MaePractices", "manual", "ADR"] {
            let err = reg
                .register(
                    reserved.to_string(),
                    tmp.path().to_path_buf(),
                    data.path(),
                    None,
                )
                .expect_err("a system-KB name must be refused");
            assert!(err.contains("reserved"), "{err}");
        }
        assert!(
            reg.instances.is_empty(),
            "a refused registration must not append a row: {:?}",
            reg.instances.iter().map(|i| &i.name).collect::<Vec<_>>()
        );
    }

    /// Case-insensitively, because the reservation is worthless if
    /// `devpractices` slips past the check and then resolves to the system
    /// corpus at read time (`system_kb::find` is itself case-insensitive).
    #[test]
    fn reservation_is_case_insensitive() {
        let mut reg = KbRegistry::default();
        let tmp = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        assert!(reg
            .register(
                "devpractices".to_string(),
                tmp.path().to_path_buf(),
                data.path(),
                None
            )
            .is_err());
    }

    /// The half that matters more: reserving names blocks `kb_register`, so
    /// over-reserving locks users out of names MAE has no claim to. A
    /// near-miss ("Practices" is not "MaePractices") must still register.
    #[test]
    fn an_unreserved_name_still_registers_including_near_misses() {
        let data = tempfile::tempdir().unwrap();
        for name in ["Practices", "MyDevPractices", "adr-notes", "FieldJournal"] {
            let mut reg = KbRegistry::default();
            let tmp = tempfile::tempdir().unwrap();
            let uuid = reg
                .register(
                    name.to_string(),
                    tmp.path().to_path_buf(),
                    data.path(),
                    None,
                )
                .unwrap_or_else(|e| panic!("{name} must be registrable: {e}"));
            assert!(!uuid.is_empty());
            assert!(reg.find(name).is_some(), "{name} must be findable");
        }
    }

    #[test]
    fn registry_register_and_find() {
        let mut reg = KbRegistry::default();
        let tmp = std::env::temp_dir().join("mae-test-fed-1");
        let _ = std::fs::create_dir_all(&tmp);
        let data = std::env::temp_dir().join("mae-test-fed-data");
        let _ = std::fs::create_dir_all(&data);

        let uuid = reg
            .register("Test".to_string(), tmp.clone(), &data, None)
            .unwrap();
        assert!(!uuid.is_empty());
        assert!(reg.find("Test").is_some());
        assert!(reg.find(&uuid).is_some());

        // Idempotent
        let uuid2 = reg
            .register("Test2".to_string(), tmp.clone(), &data, None)
            .unwrap();
        assert_eq!(uuid, uuid2);
        assert_eq!(reg.instances.len(), 1);

        // Cleanup
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A registry file that exists but cannot be parsed must be an ERROR, never
    /// an empty registry.
    ///
    /// `read_or_default` used to be `toml::from_str(..).unwrap_or_default()`, which
    /// made "I could not read this" indistinguishable from "you have no KBs". The
    /// reload watcher deletes every instance missing from a freshly loaded
    /// registry, so that one call could wipe a live federation.
    #[test]
    fn an_unparseable_registry_is_an_error_not_an_empty_registry() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join("kb-registry.toml");

        // Exactly what a reader catching a non-atomic writer mid-truncate sees.
        for corrupt in ["", "[[instances]]\nuuid = \"half-writ", "\0\0\0"] {
            std::fs::write(&path, corrupt).unwrap();
            let r = KbRegistry::load_checked(data.path());
            assert!(
                r.is_err(),
                "a present-but-unparseable registry ({corrupt:?}) must be Err, got {:?} instances",
                r.map(|x| x.instances.len())
            );
        }

        // An ABSENT file is genuinely empty — the distinction this test exists for.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            KbRegistry::load_checked(data.path())
                .unwrap()
                .instances
                .len(),
            0,
            "an absent registry is legitimately empty, not an error"
        );
    }

    /// `save` must be atomic: a concurrent reader must never observe a partial
    /// file. With the previous `std::fs::write` (truncate, then fill) a reader
    /// racing a writer saw an empty or half-written file and concluded the user
    /// had no KBs.
    #[test]
    fn a_concurrent_reader_never_observes_a_partially_written_registry() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let data = tempfile::tempdir().unwrap();
        let dir = data.path().to_path_buf();

        let mut reg = KbRegistry::default();
        for i in 0..9 {
            reg.instances.push(KbInstance {
                uuid: format!("uuid-{i}"),
                name: format!("kb-{i}"),
                org_dir: std::path::PathBuf::from(format!("/tmp/org-{i}")),
                db_path: std::path::PathBuf::from(format!("/tmp/db-{i}")),
                primary: false,
                enabled: true,
                last_import: None,
                collab_id: None,
                shared: false,
                remote_peers: Vec::new(),
                last_sync: None,
                ai_residency: AiResidency::default(),
                project_root: None,
                project_key: None,
                kind: KbInstanceKind::default(),
                ingest_policy: Default::default(),
                import_record: None,
                priority: 0,
                remote_hub: None,
            });
        }
        reg.save(&dir).unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let writer = {
            let (dir, reg, stop) = (dir.clone(), reg.clone(), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    reg.save(&dir).unwrap();
                }
            })
        };

        // The oracle is the exact count, not "non-empty": a torn read that happened
        // to parse would still be wrong, and 0 is the specific value that caused
        // the live incident.
        let mut observed_bad = 0usize;
        for _ in 0..3_000 {
            match KbRegistry::load_checked(&dir) {
                Ok(r) if r.instances.len() == 9 => {}
                _ => observed_bad += 1,
            }
        }
        stop.store(true, Ordering::Relaxed);
        writer.join().unwrap();

        assert_eq!(
            observed_bad, 0,
            "{observed_bad} reads saw a torn or empty registry while a writer was \
             running — `save` is not atomic"
        );
    }

    #[test]
    fn registry_unregister() {
        let mut reg = KbRegistry::default();
        let tmp = std::env::temp_dir().join("mae-test-fed-2");
        let _ = std::fs::create_dir_all(&tmp);
        let data = std::env::temp_dir().join("mae-test-fed-data-2");
        let _ = std::fs::create_dir_all(&data);

        let _ = reg.register("Test".to_string(), tmp.clone(), &data, None);
        assert_eq!(reg.instances.len(), 1);
        reg.unregister("Test");
        assert_eq!(reg.instances.len(), 0);

        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Regression test for the incident that motivated `KbRegistry::update`:
    /// a KB registration was silently wiped when a second, independently
    /// loaded in-memory registry saved over it. Simulates two long-lived
    /// `mae` processes, each holding its own stale snapshot from before
    /// either one registered anything, both going through `update()`.
    #[test]
    fn concurrent_update_preserves_both_writers_instances() {
        let data = tempfile::TempDir::new().unwrap();
        let org_a = tempfile::TempDir::new().unwrap();
        let org_b = tempfile::TempDir::new().unwrap();

        // Both "processes" load a snapshot before either one writes anything.
        let _stale_a = KbRegistry::load(data.path());
        let _stale_b = KbRegistry::load(data.path());

        // "Process A" registers via the locked-update path.
        let (_, uuid_a) = KbRegistry::update(data.path(), |reg| {
            reg.register(
                "A".to_string(),
                org_a.path().to_path_buf(),
                data.path(),
                None,
            )
            .expect("'A' is not a reserved system-KB name")
        })
        .unwrap();

        // "Process B" registers next — even though ITS OWN in-memory copy
        // (_stale_b) never saw A's write, update() reloads fresh internally,
        // so A's registration must survive.
        let (final_reg, uuid_b) = KbRegistry::update(data.path(), |reg| {
            reg.register(
                "B".to_string(),
                org_b.path().to_path_buf(),
                data.path(),
                None,
            )
            .expect("'B' is not a reserved system-KB name")
        })
        .unwrap();

        assert!(
            final_reg.find(&uuid_a).is_some(),
            "A's registration must survive B's save"
        );
        assert!(final_reg.find(&uuid_b).is_some());

        // Re-load independently from disk to prove it's actually persisted,
        // not just true of the in-memory return value.
        let reloaded = KbRegistry::load(data.path());
        assert_eq!(
            reloaded.instances.len(),
            2,
            "on-disk file must contain BOTH instances, not just B"
        );
    }

    /// ADR-058 Phase B adversarial test: 3 REAL concurrent threads (not the sequential
    /// simulation above) racing to `register()` the SAME `org_dir` via `KbRegistry::update`
    /// must converge to exactly one registry entry, not three duplicates.
    ///
    /// This test caught two real bugs during ADR-058 Phase B's implementation, both fixed
    /// alongside it: (1) `mae_mcp::file_lock::acquire_lock` used a non-atomic
    /// read-then-write check, letting multiple threads believe they'd each acquired the lock
    /// within the same microsecond window — fixed via `OpenOptions::create_new` (atomic
    /// `O_CREAT|O_EXCL`); (2) `KbInstance::effective_kind()` incorrectly treated `primary:
    /// true` (which `register()` sets whenever `self.instances.is_empty()` — an artifact of
    /// *registration order*, not an alias for `KbInstanceKind::Primary`) as overriding the
    /// stored `kind`, silently reclassifying the very first project a user ever provisions.
    /// Both were verified to make this exact test fail before their fixes landed.
    #[test]
    fn kb_registry_register_converges_under_a_three_way_race() {
        let shared_tmp = tempfile::tempdir().unwrap();
        let data_dir = shared_tmp.path().join("data");
        let org_dir = shared_tmp.path().join("project").join(".mae-kb");
        std::fs::create_dir_all(&org_dir).unwrap();
        let canonical_org_dir = org_dir.canonicalize().unwrap();

        let handles: Vec<_> = (0..3)
            .map(|_| {
                let data_dir = data_dir.clone();
                let canonical_org_dir = canonical_org_dir.clone();
                std::thread::spawn(move || {
                    let (_, uuid) = KbRegistry::update(&data_dir, |reg| {
                        reg.register(
                            "project".to_string(),
                            canonical_org_dir.clone(),
                            &data_dir,
                            None,
                        )
                        .expect("'project' is not a reserved system-KB name")
                    })
                    .unwrap();
                    uuid
                })
            })
            .collect();

        let uuids: std::collections::HashSet<String> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(
            uuids.len(),
            1,
            "all 3 concurrent registrations of the same org_dir must converge on the SAME \
             uuid, got {uuids:?}"
        );

        let reloaded = KbRegistry::load(&data_dir);
        let matching: Vec<_> = reloaded
            .instances
            .iter()
            .filter(|i| i.org_dir == canonical_org_dir)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "the on-disk registry must have exactly one entry for this org_dir, not \
             duplicates: {matching:?}"
        );
    }

    #[test]
    fn federated_search_local_first() {
        let mut local = KnowledgeBase::new();
        local.insert(Node::new(
            "test-node",
            "Test Node",
            NodeKind::Note,
            "content",
        ));

        let fed = FederatedKb::new(local);
        let results = fed.search("test");
        assert_eq!(results.len(), 1);
        assert!(results[0].0.is_none()); // from local
    }

    #[test]
    fn federated_search_across_instances() {
        let mut local = KnowledgeBase::new();
        local.insert(Node::new("local-node", "Local", NodeKind::Note, "local"));

        let mut instance = KnowledgeBase::new();
        instance.insert(Node::new("remote-node", "Remote", NodeKind::Note, "remote"));

        let mut fed = FederatedKb::new(local);
        fed.instances.insert("inst-1".to_string(), instance);

        let results = fed.search("node");
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn federated_get_local_first() {
        let mut local = KnowledgeBase::new();
        local.insert(Node::new("shared-id", "Local Version", NodeKind::Note, ""));

        let mut instance = KnowledgeBase::new();
        instance.insert(Node::new("shared-id", "Remote Version", NodeKind::Note, ""));

        let mut fed = FederatedKb::new(local);
        fed.instances.insert("inst-1".to_string(), instance);

        let result = fed.get("shared-id").unwrap();
        assert!(result.0.is_none()); // local wins
        assert_eq!(result.1.title, "Local Version");
    }

    #[test]
    fn resolve_eor_link_local_first() {
        let mut local = KnowledgeBase::new();
        local.insert(Node::new("my-node", "Node", NodeKind::Note, ""));

        let fed = FederatedKb::new(local);
        let result = fed.resolve_eor_link("eor:my-node");
        assert!(result.is_some());
        assert!(result.unwrap().0.is_none());
    }

    #[test]
    fn resolve_eor_link_targeted() {
        let local = KnowledgeBase::new();
        let mut instance = KnowledgeBase::new();
        instance.insert(Node::new("target", "Target", NodeKind::Note, ""));

        let mut fed = FederatedKb::new(local);
        fed.instances.insert("uuid-123".to_string(), instance);

        let result = fed.resolve_eor_link("eor:uuid-123/target");
        assert!(result.is_some());
        assert_eq!(result.unwrap().0, Some("uuid-123"));
    }

    #[test]
    fn resolve_eor_link_not_found() {
        let fed = FederatedKb::new(KnowledgeBase::new());
        assert!(fed.resolve_eor_link("eor:nonexistent").is_none());
    }

    #[test]
    fn parse_eor_link_formats() {
        assert_eq!(parse_eor_link("eor:node-id"), (None, "node-id"));
        assert_eq!(
            parse_eor_link("eor:uuid/node-id"),
            (Some("uuid"), "node-id")
        );
        assert_eq!(parse_eor_link("node-id"), (None, "node-id"));
    }

    #[test]
    fn total_nodes_count() {
        let mut local = KnowledgeBase::new();
        local.insert(Node::new("a", "A", NodeKind::Note, ""));
        local.insert(Node::new("b", "B", NodeKind::Note, ""));

        let mut instance = KnowledgeBase::new();
        instance.insert(Node::new("c", "C", NodeKind::Note, ""));

        let mut fed = FederatedKb::new(local);
        fed.instances.insert("i1".to_string(), instance);
        assert_eq!(fed.total_nodes(), 3);
    }

    #[test]
    fn import_org_dir_populates_source_file() {
        let tmp = std::env::temp_dir().join("mae-test-source-file");
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(
            tmp.join("note.org"),
            ":PROPERTIES:\n:ID: src-test-1\n:END:\n#+title: Source Test\n\nBody.\n",
        )
        .unwrap();
        let (kb, report, _health) = import_org_dir(&tmp);
        assert!(kb.get("src-test-1").is_some());
        let node = kb.get("src-test-1").unwrap();
        assert!(
            node.source_file.is_some(),
            "source_file should be populated"
        );
        assert!(node.source_file.as_ref().unwrap().ends_with("note.org"));
        // path_to_ids populated
        assert!(!report.path_to_ids.is_empty());
        let ids_for_note: Vec<_> = report
            .path_to_ids
            .iter()
            .filter(|(p, _)| p.ends_with("note.org"))
            .collect();
        assert!(!ids_for_note.is_empty());
        assert!(ids_for_note[0].1.contains(&"src-test-1".to_string()));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sentinel_roundtrip() {
        let tmp = std::env::temp_dir().join("mae-test-sentinel");
        let _ = std::fs::create_dir_all(&tmp);
        let _ = std::fs::remove_file(tmp.join("eor-instance.org"));

        assert!(read_sentinel_uuid(&tmp).is_none());
        write_sentinel(&tmp, "test-uuid-123", "MyKB").unwrap();
        assert_eq!(read_sentinel_uuid(&tmp), Some("test-uuid-123".to_string()));

        // Idempotent — doesn't overwrite
        write_sentinel(&tmp, "different-uuid", "Other").unwrap();
        assert_eq!(read_sentinel_uuid(&tmp), Some("test-uuid-123".to_string()));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// `find_by_uuid` scans the registry once: it compares each entry at most
    /// once, and stops at the match. The registry holds registered KB
    /// instances (one per project plus a few personal KBs), a population
    /// orders of magnitude smaller than node counts, so one linear scan is
    /// right. What must never happen is a regression to more than one scan
    /// per lookup (a nested lookup inside the loop). #1067: this used to time
    /// the lookup against a wall-clock budget, which failed under CPU
    /// contention with no code change; counting compared entries pins the
    /// same property deterministically.
    #[test]
    fn registry_find_by_uuid_compares_each_entry_at_most_once() {
        fn synth(n: usize) -> KbRegistry {
            let mut reg = KbRegistry::default();
            for i in 0..n {
                reg.instances.push(KbInstance {
                    uuid: format!("uuid-{i:06}"),
                    name: format!("kb-name-{i:06}"),
                    org_dir: PathBuf::from(format!("/tmp/bench-kb-{i}")),
                    db_path: PathBuf::from(format!("/tmp/bench-kb-{i}.db")),
                    primary: false,
                    enabled: true,
                    last_import: None,
                    collab_id: None,
                    shared: false,
                    remote_peers: Vec::new(),
                    last_sync: None,
                    ai_residency: AiResidency::default(),
                    project_root: None,
                    project_key: None,
                    kind: KbInstanceKind::default(),
                    ingest_policy: Default::default(),
                    import_record: None,
                    priority: 0,
                    remote_hub: None,
                });
            }
            reg
        }

        for n in [500usize, 2000, 5000] {
            let reg = synth(n);
            let _ = lookup_work::take();
            let last = format!("uuid-{:06}", n - 1);
            assert!(reg.find_by_uuid(&last).is_some());
            assert_eq!(lookup_work::take(), n as u64, "n={n}: the last entry");
            assert_eq!(
                reg.find_by_uuid("uuid-000000").map(|i| i.name.as_str()),
                Some("kb-name-000000")
            );
            assert_eq!(
                lookup_work::take(),
                1,
                "n={n}: the first entry stops at once"
            );
            assert!(reg.find_by_uuid("no-such-uuid").is_none());
            assert_eq!(lookup_work::take(), n as u64, "n={n}: a missing entry");
        }
    }
}

/// Story D / R8: the import census.
#[cfg(test)]
#[path = "federation_path_tests.rs"]
mod path_tests;

#[cfg(test)]
#[path = "federation_durability_tests.rs"]
mod durability_tests;

#[cfg(test)]
#[path = "federation_sync_tests.rs"]
mod sync_tests;

#[cfg(test)]
#[path = "federation_privacy_tests.rs"]
mod privacy_tests;

#[cfg(test)]
mod import_census_tests {
    use super::*;
    use tempfile::TempDir;

    fn write(dir: &std::path::Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    fn node_file(id: &str) -> String {
        format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\nbody\n")
    }

    /// A clean import must reconcile exactly: every source file explained, zero
    /// unaccounted.
    #[test]
    fn a_clean_import_leaves_nothing_unaccounted() {
        let dir = TempDir::new().unwrap();
        for i in 0..5 {
            write(
                dir.path(),
                &format!("n{i}.org"),
                &node_file(&format!("n:{i}")),
            );
        }
        let (_kb, report, _health) = import_org_dir(dir.path());

        assert_eq!(report.source_files_seen, 5, "the census counts the source");
        assert_eq!(
            report.unaccounted(),
            0,
            "a clean import must reconcile exactly: {:?}",
            report.unaccounted_files
        );
    }

    /// **A file that produces no node is still ACCOUNTED FOR** — it lands in the
    /// skip counter, so the census reconciles.
    ///
    /// This is the distinction the whole mechanism turns on: "produced nothing"
    /// is fine when something says so. Silence is not.
    #[test]
    fn a_file_with_no_id_is_skipped_and_therefore_accounted() {
        let dir = TempDir::new().unwrap();
        write(dir.path(), "good.org", &node_file("n:1"));
        write(
            dir.path(),
            "no-id.org",
            "#+title: no id here\n\njust prose\n",
        );

        let (_kb, report, _health) = import_org_dir(dir.path());

        assert_eq!(report.source_files_seen, 2);
        assert!(report.nodes_skipped >= 1, "the id-less file is skipped");
        assert_eq!(
            report.unaccounted(),
            0,
            "a SKIPPED file is explained, so it must not read as unaccounted: {:?}",
            report.unaccounted_files
        );
    }

    /// **The reconciliation line R8 specifies**, so a human sees the shape
    /// rather than having to add up counters.
    #[test]
    fn the_census_line_states_source_output_and_delta() {
        let dir = TempDir::new().unwrap();
        write(dir.path(), "a.org", &node_file("n:a"));
        let (_kb, report, _health) = import_org_dir(dir.path());

        let line = report.census_line();
        assert!(line.contains("1 source file"), "{line}");
        assert!(line.contains("0 unaccounted"), "{line}");
    }

    /// **The #547 shape, reproduced.** A file that vanishes on a path which
    /// increments NO counter must show up as unaccounted.
    ///
    /// Simulated by reconciling a census against a report whose counters were
    /// never told — exactly obsidian-importer#547, where `skipped` and `failed`
    /// both read zero through a 10% loss. The point is that the reconciliation
    /// notices WITHOUT the importer's cooperation, because an importer that
    /// forgets to count is the one losing data.
    #[test]
    fn a_file_lost_on_an_unreported_path_shows_up_as_unaccounted() {
        let mut report = ImportReport {
            source_files_seen: 3,
            ..Default::default()
        };
        // Two files explained; the third silently vanished.
        report
            .path_to_ids
            .push((PathBuf::from("/kb/a.org"), vec!["n:a".into()]));
        report
            .path_to_ids
            .push((PathBuf::from("/kb/b.org"), vec!["n:b".into()]));
        report.unaccounted_files = vec![PathBuf::from("/kb/lost.org")];

        assert_eq!(report.unaccounted(), 1);
        assert!(
            report.census_line().contains("1 unaccounted"),
            "the reconciliation must SAY it, not merely record it: {}",
            report.census_line()
        );
    }
}

/// #798: two registry paths exist; the legacy one must not silently vanish.
#[cfg(test)]
mod legacy_registry_path_tests {
    use super::*;
    use tempfile::TempDir;

    fn write_registry(path: &Path, name: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!(
                "[[instances]]\nuuid = \"u-{name}\"\nname = \"{name}\"\n\
                 org_dir = \"/tmp/{name}\"\ndb_path = \"/tmp/{name}.db\"\n\
                 primary = false\nenabled = true\n"
            ),
        )
        .unwrap();
    }

    /// **The silent-empty-registry bug.** A registry at the legacy path used to
    /// load as EMPTY — indistinguishable from a fresh install, with every later
    /// operation reporting "No such KB" and naming the symptom rather than the
    /// cause.
    #[test]
    fn a_registry_at_the_legacy_path_is_adopted_not_ignored() {
        let d = TempDir::new().unwrap();
        write_registry(&d.path().join("kb").join("registry.toml"), "Legacy");

        let reg = KbRegistry::load(d.path());
        assert_eq!(
            reg.instances.len(),
            1,
            "a legacy-path registry must be adopted, not silently read as empty"
        );
        assert_eq!(reg.instances[0].name, "Legacy");
    }

    /// ...and promoted, so the next load is unambiguous rather than depending on
    /// the fallback forever.
    #[test]
    fn an_adopted_legacy_registry_is_promoted_to_the_live_path() {
        let d = TempDir::new().unwrap();
        write_registry(&d.path().join("kb").join("registry.toml"), "Legacy");

        let _ = KbRegistry::load(d.path());

        assert!(
            d.path().join("kb-registry.toml").exists(),
            "the adopted registry must be written to the live path"
        );
        assert_eq!(
            KbRegistry::load(d.path()).instances[0].name,
            "Legacy",
            "and reload cleanly from there"
        );
    }

    /// **The live path wins when both exist.** Silently preferring a stale file
    /// would be the same wrong-answer failure in the other direction — and the
    /// legacy file on a real machine is genuinely stale (a month older here).
    #[test]
    fn the_live_path_wins_when_both_exist() {
        let d = TempDir::new().unwrap();
        write_registry(&d.path().join("kb").join("registry.toml"), "Stale");
        write_registry(&d.path().join("kb-registry.toml"), "Live");

        let reg = KbRegistry::load(d.path());
        assert_eq!(
            reg.instances[0].name, "Live",
            "the live registry must win; the legacy one is only reported"
        );
    }

    /// A genuinely fresh install still loads empty — no false adoption.
    #[test]
    fn no_registry_anywhere_is_still_empty() {
        let d = TempDir::new().unwrap();
        assert!(KbRegistry::load(d.path()).instances.is_empty());
    }
}

/// A Full ingest removes the nodes of files that vanished — and must not remove
/// a node it just re-imported from somewhere else in the same pass.
///
/// The deletion step deleted every node id recorded under a key this pass did
/// not visit. When the same notes are found under a DIFFERENT key — a renamed
/// file, or the whole directory walked under a different spelling (symlink,
/// macOS `/var` vs `/private/var`, Windows `\\?\`) — those are the ids this pass
/// had just upserted, so the store lost them. The in-memory mirror hid it until
/// the next restart.
#[cfg(test)]
mod full_ingest_deletion_tests {
    use super::*;
    use crate::KbStore;
    use tempfile::TempDir;

    fn note(id: &str) -> String {
        format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\nbody of {id}\n")
    }

    fn full(dir: &Path, store: &crate::CozoKbStore) -> ImportReport {
        import_org_dir_to_store(dir, store, &IngestMode::Full)
            .expect("ingest")
            .1
    }

    fn in_store(store: &crate::CozoKbStore, id: &str) -> bool {
        matches!(store.get_node(id), Ok(Some(_)))
    }

    /// The everyday trigger: `git mv a.org b.org`, then a Full reimport.
    #[test]
    fn a_renamed_file_keeps_its_node() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.org"), note("n:moved")).unwrap();
        std::fs::write(dir.path().join("keep.org"), note("n:keep")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        full(dir.path(), &store);

        std::fs::rename(dir.path().join("a.org"), dir.path().join("b.org")).unwrap();
        let report = full(dir.path(), &store);

        assert!(in_store(&store, "n:moved"), "the renamed note must survive");
        assert!(in_store(&store, "n:keep"));
        assert_eq!(report.nodes_removed, 0, "nothing was deleted from disk");
        let keys: Vec<String> = store
            .list_source_files()
            .unwrap()
            .into_iter()
            .map(|(k, _, _)| k)
            .collect();
        assert!(
            !keys.iter().any(|k| k.ends_with("a.org")),
            "the vanished file's key is still dropped: {keys:?}"
        );
    }

    /// The same notes walked under another spelling of the same directory.
    #[cfg(unix)]
    #[test]
    fn a_respelled_directory_keeps_every_node() {
        let real = TempDir::new().unwrap();
        for i in 0..4 {
            std::fs::write(
                real.path().join(format!("n{i}.org")),
                note(&format!("n:{i}")),
            )
            .unwrap();
        }
        let links = TempDir::new().unwrap();
        let alias = links.path().join("notes");
        std::os::unix::fs::symlink(real.path(), &alias).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        full(&alias, &store);

        full(&real.path().canonicalize().unwrap(), &store);

        for i in 0..4 {
            assert!(in_store(&store, &format!("n:{i}")), "n:{i} was wiped");
        }
    }

    /// A directory that is gone (moved, unmounted) finds no files, so a Full
    /// ingest would treat every tracked file as deleted and empty the store.
    #[test]
    fn a_full_ingest_of_a_missing_directory_is_refused_and_deletes_nothing() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.org"), note("n:a")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        full(dir.path(), &store);
        let gone = dir.path().to_path_buf();
        drop(dir);

        let res = import_org_dir_to_store(&gone, &store, &IngestMode::Full);

        assert!(res.is_err(), "a missing directory must be refused");
        assert!(in_store(&store, "n:a"), "…and the store left as it was");
    }

    /// Control: the fix must not neuter deletion. A file really removed from
    /// disk still takes its node with it.
    #[test]
    fn a_deleted_file_still_removes_its_node() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("gone.org"), note("n:gone")).unwrap();
        std::fs::write(dir.path().join("stay.org"), note("n:stay")).unwrap();
        let store = crate::CozoKbStore::open_mem().unwrap();
        full(dir.path(), &store);

        std::fs::remove_file(dir.path().join("gone.org")).unwrap();
        let report = full(dir.path(), &store);

        assert!(!in_store(&store, "n:gone"));
        assert!(in_store(&store, "n:stay"));
        assert_eq!(report.nodes_removed, 1);
    }
}

#[cfg(test)]
#[path = "federation_retract_tests.rs"]
mod retract_tests;
