//! Building a [`SeedPlan`]: selection, per-file split, cross-file checks and the
//! plan hash. [`plan`] reads git; [`plan_entries`] is the same logic over
//! entries and blob bytes already in hand, so it is testable without a repo.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use mae_sync::kb::AttachmentRef;

use sha2::{Digest, Sha256};

use super::attach::{self, AttachmentLimits, BlobReader, GitBlobs, PlannedAttachment, Wanted};
use super::git::{GitRepo, TreeEntry};
use super::glob::Glob;
use super::history::{self, History};
use super::manifest::AttachmentsManifest;
use super::split::{regen, split, SplitFile};
use super::{Problem, ProblemKind, SeedError, CONTRACT, DEFAULT_INCLUDE};
use crate::blob_store::sniff::sniff;
use crate::blob_store::MediaType;

/// What to plan.
#[derive(Debug, Clone)]
pub struct PlanOptions {
    pub repo: PathBuf,
    pub rev: String,
    /// `--include` globs. Empty means [`DEFAULT_INCLUDE`].
    pub include: Vec<String>,
    /// `--exclude` paths: exact repo-relative paths inside the selection.
    pub exclude: Vec<String>,
    pub max_body_bytes: usize,
    pub require_canonical: bool,
    /// `--code-property`: the drawer key holding a page's document code
    /// (ADR-113 D2). `None`: no codes are reported or required.
    pub code_property: Option<String>,
    /// `--allow-received-times`: accept a node whose time had to be the time
    /// the plan was made. Such times are listed and left out of `plan_hash`.
    pub allow_received_times: bool,
    /// The bounds attachment files are read and processed under (ADR-115
    /// D7): the daemon's own upload limits.
    pub attachment_limits: AttachmentLimits,
    /// `--attachments-manifest`: the registry the files it names are checked
    /// against ([`super::manifest`]). Read by [`plan`].
    pub attachments_manifest: Option<PathBuf>,
}

impl PlanOptions {
    /// The patterns actually in force, defaults applied.
    pub fn effective_include(&self) -> Vec<String> {
        if self.include.is_empty() {
            vec![DEFAULT_INCLUDE.to_string()]
        } else {
            self.include.clone()
        }
    }
}

/// The commit a plan was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub repo: String,
    pub rev: String,
    pub commit: String,
    pub tree: String,
}

/// A checkout-affecting attribute on a selected path (`git::CHECKOUT_ATTRS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutAttr {
    pub path: String,
    pub attr: String,
    pub value: String,
}

/// Everything [`plan_entries`] needs besides the options: the tree, the blob
/// bytes by sha, and the checkout attributes of the selected paths.
#[derive(Clone)]
pub struct PlanInput {
    /// Where attachment files are read from. `None`: from `blobs`.
    pub reader: Option<Arc<dyn BlobReader>>,
    pub source: Source,
    pub entries: Vec<TreeEntry>,
    pub blobs: HashMap<String, Vec<u8>>,
    /// Blob sizes from `cat-file --batch-check`, by sha. A selected blob over
    /// [`read_limit`] has no bytes in `blobs` and is refused from its size.
    pub sizes: HashMap<String, u64>,
    pub attrs: Vec<CheckoutAttr>,
    /// The history walk: path lineages and the first appearance of each id.
    pub history: History,
    /// How many tag, commit and tree objects were hash-checked
    /// (`GitRepo::verify_objects`).
    pub objects_verified: usize,
    /// When the plan was made: both times of a file git has no history for.
    pub received_at: i64,
    /// The `--attachments-manifest`, parsed.
    pub attachments_manifest: Option<AttachmentsManifest>,
}

impl std::fmt::Debug for PlanInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanInput")
            .field("source", &self.source)
            .field("entries", &self.entries.len())
            .field("blobs", &self.blobs.len())
            .field("reader", &self.reader.is_some())
            .finish_non_exhaustive()
    }
}

/// Where a node's time came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSource {
    /// The first appearance of the node's `:ID:` in history (creation only).
    GitId,
    /// `git log -1 -- PATH` at the rev (modification only).
    Git,
    /// No history: the time the plan was made. Not reproducible.
    Received,
}

impl TimeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TimeSource::GitId => "git-id",
            TimeSource::Git => "git",
            TimeSource::Received => "received",
        }
    }
}

/// One file that would become one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedNode {
    pub path: String,
    pub blob: String,
    pub file: SplitFile,
    /// `F == N(F)`.
    pub canonical: bool,
    /// For a non-canonical file: the lines of F and of N(F) that differ
    /// (common leading and trailing lines removed), each with its `\n`.
    pub header_diff: Option<(Vec<String>, Vec<String>)>,
    /// Creation (unix seconds): the first commit in which the node's `:ID:`
    /// appeared, at any path (`history`).
    pub created_at: i64,
    pub created_source: TimeSource,
    /// Last modification: the last commit that changed the file's own path
    /// lineage at the rev.
    pub modified_at: i64,
    pub modified_source: TimeSource,
    /// The value of `--code-property` in the file drawer, if set and non-empty.
    pub code: Option<String>,
    /// The files its `[[attachment:NAME]]` links name, by NAME (ADR-115 D7).
    pub attachments: Vec<PlannedAttachment>,
}

impl PlannedNode {
    /// The node's `attachments` map.
    pub fn attachment_map(&self) -> BTreeMap<String, AttachmentRef> {
        self.attachments
            .iter()
            .map(|a| (a.name.clone(), a.entry()))
            .collect()
    }
}

/// A reason the plan cannot be applied, attached to a path (`""` for the run).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Refusal {
    pub path: String,
    pub kind: ProblemKind,
    pub detail: String,
}

/// The outcome of planning. Applying is allowed only when `refusals` is empty.
#[derive(Debug, Clone)]
pub struct SeedPlan {
    pub source: Source,
    pub include: Vec<String>,
    pub max_body_bytes: usize,
    pub require_canonical: bool,
    pub code_property: Option<String>,
    /// Sorted by path.
    pub nodes: Vec<PlannedNode>,
    /// Selected paths removed by `--exclude`, sorted. Never silent: the report
    /// lists every one, and apply will record them in the seed provenance.
    pub excluded: Vec<String>,
    /// Paths in the tree that no `--include` matches, sorted.
    pub not_selected: Vec<String>,
    /// Sorted by path, then kind.
    pub refusals: Vec<Refusal>,
    /// With `--code-property`: the planned nodes that have no code. Listed,
    /// not refused (no document codes exist yet).
    pub missing_code: Vec<String>,
    /// With `--allow-received-times`: the nodes with a receipt time, which
    /// `plan_hash` leaves out. Without the flag each is a refusal instead.
    pub received_times: Vec<String>,
    pub allow_received_times: bool,
    /// How many history blobs were read to date the ids (the walk's cost).
    pub history_blobs_read: usize,
    /// How many `*.org` tree-diff entries the history pass parsed.
    pub history_diff_entries: usize,
    /// How many tag, commit and tree objects were hash-checked.
    pub objects_verified: usize,
    /// The `--attachments-manifest` the plan was checked against; its sha256
    /// is in `plan_hash`.
    pub attachments_manifest: Option<AttachmentsManifest>,
    /// Its entries no page links, sorted: listed, not refused (a file may be
    /// registered before the page that links it).
    pub manifest_unused: Vec<String>,
}

impl SeedPlan {
    pub fn ok(&self) -> bool {
        self.refusals.is_empty()
    }

    /// The identity of what would be seeded: a SHA-256 over the contract and
    /// every node's fields and body, in path order. Equal for two plans of the
    /// same content under the same contract; `None` for a refused plan, so a
    /// hash is never mistaken for a seedable one.
    pub fn plan_hash(&self) -> Option<String> {
        let manifest = self
            .attachments_manifest
            .as_ref()
            .map(|m| m.sha256.as_str());
        self.ok().then(|| plan_hash(&self.nodes, manifest))
    }

    pub fn anchor_count(&self) -> usize {
        self.nodes.iter().map(|n| n.file.anchors.len()).sum()
    }

    /// Every attachment of the plan, each processed file once (two NAMEs
    /// may bind the same file), in order of its sha256.
    pub fn unique_attachments(&self) -> Vec<&PlannedAttachment> {
        let mut seen = BTreeMap::new();
        for a in self.nodes.iter().flat_map(|n| &n.attachments) {
            seen.entry(a.sha256.as_str()).or_insert(a);
        }
        seen.into_values().collect()
    }
}

/// Plan the seed of `opts.rev` in `opts.repo`. Reads git only.
pub fn plan(opts: &PlanOptions) -> Result<SeedPlan, SeedError> {
    let received_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    plan_received_at(opts, received_at)
}

/// [`plan`] with the receipt time given: the time a page git cannot date
/// would carry (`TimeSource::Received`).
pub(crate) fn plan_received_at(
    opts: &PlanOptions,
    received_at: i64,
) -> Result<SeedPlan, SeedError> {
    let globs = parse_globs(opts)?;
    let attachments_manifest = match &opts.attachments_manifest {
        Some(path) => Some(AttachmentsManifest::load(path)?),
        None => None,
    };
    let repo = GitRepo::new(&opts.repo);
    repo.preflight()?;
    let (commit, tree) = repo.resolve(&opts.rev)?;
    let format = repo.object_format()?;
    let objects_verified = repo.verify_objects(&opts.rev, &commit, &format)?;
    let entries = repo.ls_tree(&commit)?;
    let selection = select(&entries, &globs, &opts.exclude);
    let paths: Vec<String> = selection.selected.iter().map(|(p, _)| p.clone()).collect();
    let shas: Vec<String> = selection.selected.iter().map(|(_, s)| s.clone()).collect();
    let attrs = repo
        .checkout_attributes(&commit, &paths)?
        .into_iter()
        .map(|(path, attr, value)| CheckoutAttr { path, attr, value })
        .collect();
    // Sizes first: a blob too large to be a page is refused unread.
    let sizes: HashMap<String, u64> = shas.iter().cloned().zip(repo.blob_sizes(&shas)?).collect();
    let limit = read_limit(opts);
    let readable: Vec<String> = shas
        .iter()
        .filter(|s| sizes[*s] <= limit)
        .cloned()
        .collect();
    let mut blobs = HashMap::new();
    for (sha, bytes) in readable.iter().zip(repo.read_blobs(&readable)?) {
        // The object store is input too: a loose object under a real name
        // can hold other bytes (confirmed). Every selected blob read in full
        // must hash to its name.
        if super::git::blob_name(&format, &bytes) != *sha {
            return Err(SeedError(format!(
                "object {sha} does not hash to its name: the repository is corrupt or forged"
            )));
        }
        blobs.insert(sha.clone(), bytes);
    }
    let history = history::history(&repo, &commit, &paths)?;
    let reader: Arc<dyn BlobReader> = Arc::new(GitBlobs::open(&opts.repo, &commit)?);
    let source = Source {
        repo: opts.repo.display().to_string(),
        rev: opts.rev.clone(),
        commit,
        tree,
    };
    plan_entries(
        PlanInput {
            reader: Some(reader),
            source,
            entries,
            blobs,
            sizes,
            attrs,
            history,
            objects_verified,
            received_at,
            attachments_manifest,
        },
        opts,
    )
}

/// [`plan`] over a tree and its blobs already in hand.
pub fn plan_entries(input: PlanInput, opts: &PlanOptions) -> Result<SeedPlan, SeedError> {
    let globs = parse_globs(opts)?;
    let selection = select(&input.entries, &globs, &opts.exclude);
    let mut refusals = selection.refusals;
    refusals.extend(input.attrs.iter().map(|a| Refusal {
        path: a.path.clone(),
        kind: ProblemKind::CheckoutAttribute,
        detail: format!(
            "{}={} is set by the commit's own .gitattributes: a checkout's bytes would \
             differ from the commit's",
            a.attr, a.value
        ),
    }));
    let mut nodes = plan_files(&selection.selected, &input, opts, &mut refusals)?;
    let reader: &dyn BlobReader = match &input.reader {
        Some(r) => r.as_ref(),
        None => &input.blobs,
    };
    let manifest_unused = plan_attachments(
        &mut nodes,
        &input.entries,
        reader,
        (&opts.attachment_limits, input.attachments_manifest.as_ref()),
        &mut refusals,
    )?;
    refusals.extend(duplicate_ids(&nodes));
    refusals.extend(path_collisions(&nodes));
    let received_times = received_times(&nodes, opts, &mut refusals);
    if opts.require_canonical {
        refusals.extend(nodes.iter().filter(|n| !n.canonical).map(|n| Refusal {
            path: n.path.clone(),
            kind: ProblemKind::NonCanonical,
            detail: "the header is not in canonical form (--require-canonical)".to_string(),
        }));
    }
    refusals.sort();
    let missing_code = match opts.code_property {
        Some(_) => nodes
            .iter()
            .filter(|n| n.code.is_none())
            .map(|n| n.path.clone())
            .collect(),
        None => Vec::new(),
    };
    Ok(SeedPlan {
        source: input.source,
        include: opts.effective_include(),
        max_body_bytes: opts.max_body_bytes,
        require_canonical: opts.require_canonical,
        code_property: opts.code_property.clone(),
        missing_code,
        received_times,
        allow_received_times: opts.allow_received_times,
        history_blobs_read: input.history.blobs_read,
        history_diff_entries: input.history.diff_entries,
        objects_verified: input.objects_verified,
        attachments_manifest: input.attachments_manifest,
        manifest_unused,
        nodes,
        excluded: selection.excluded,
        not_selected: selection.not_selected,
        refusals,
    })
}

/// Size check, split and stamp each selected file; a file that cannot be
/// planned adds its refusals instead of a node.
fn plan_files(
    selected: &[(String, String)],
    input: &PlanInput,
    opts: &PlanOptions,
    refusals: &mut Vec<Refusal>,
) -> Result<Vec<PlannedNode>, SeedError> {
    let mut nodes = Vec::new();
    for (path, sha) in selected {
        if let Some(size) = input.sizes.get(sha).filter(|s| **s > read_limit(opts)) {
            refusals.push(refusal(
                path,
                ProblemKind::BodyTooLarge,
                &format!(
                    "the file is {size} bytes, more than the body limit ({}) plus {} bytes of \
                     header; it was not read",
                    opts.max_body_bytes,
                    super::HEADER_ALLOWANCE_BYTES
                ),
            ));
            continue;
        }
        let bytes = input
            .blobs
            .get(sha)
            .cloned()
            .ok_or_else(|| SeedError(format!("no bytes were read for {path} ({sha})")))?;
        match plan_file(path, sha, bytes, opts) {
            Ok(mut node) => {
                stamp(&mut node, input, opts);
                nodes.push(node);
            }
            Err(problems) => refusals.extend(problems.into_iter().map(|p| at(path, p))),
        }
    }
    Ok(nodes)
}

/// The nodes carrying a receipt time. Without `--allow-received-times` each
/// is a refusal: the plan's hash would not reproduce.
fn received_times(
    nodes: &[PlannedNode],
    opts: &PlanOptions,
    refusals: &mut Vec<Refusal>,
) -> Vec<String> {
    let received: Vec<String> = nodes
        .iter()
        .filter(|n| {
            n.created_source == TimeSource::Received || n.modified_source == TimeSource::Received
        })
        .map(|n| n.path.clone())
        .collect();
    if !opts.allow_received_times {
        refusals.extend(received.iter().map(|p| {
            refusal(
                p,
                ProblemKind::ReceivedTime,
                "git gives no time for this page, so the plan would carry the time it was \
                 made and its hash would not be reproducible (--allow-received-times accepts \
                 it, leaving the time out of plan_hash)",
            )
        }));
    }
    received
}

/// Times and document code, which depend on the history and the run, not the file.
fn stamp(node: &mut PlannedNode, input: &PlanInput, opts: &PlanOptions) {
    (node.modified_at, node.modified_source) = match input.history.modified.get(&node.path) {
        Some(t) => (*t, TimeSource::Git),
        None => (input.received_at, TimeSource::Received),
    };
    (node.created_at, node.created_source) = match input.history.ids.get(&node.file.id) {
        Some(t) => (*t, TimeSource::GitId),
        None => (input.received_at, TimeSource::Received),
    };
    node.code = opts.code_property.as_ref().and_then(|key| {
        node.file
            .properties
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    });
}

/// The largest selected file that is read at all.
fn read_limit(opts: &PlanOptions) -> u64 {
    (opts.max_body_bytes + super::HEADER_ALLOWANCE_BYTES) as u64
}

fn parse_globs(opts: &PlanOptions) -> Result<Vec<Glob>, SeedError> {
    opts.effective_include()
        .iter()
        .map(|p| Glob::new(p).map_err(|e| SeedError(e.0)))
        .collect()
}

fn at(path: &str, p: Problem) -> Refusal {
    Refusal {
        path: path.to_string(),
        kind: p.kind,
        detail: p.detail,
    }
}

/// Which tree entries are seeded, excluded, out of the selection, or refused.
#[derive(Default)]
struct Selection {
    /// `(path, blob sha)`, in path order.
    selected: Vec<(String, String)>,
    excluded: Vec<String>,
    not_selected: Vec<String>,
    refusals: Vec<Refusal>,
}

fn select(entries: &[TreeEntry], globs: &[Glob], exclude: &[String]) -> Selection {
    let mut sorted: Vec<&TreeEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| path_bytes(a).cmp(path_bytes(b)));
    let mut sel = Selection::default();
    let mut used = HashSet::new();
    for e in sorted {
        classify_entry(e, globs, exclude, &mut used, &mut sel);
    }
    for x in exclude.iter().filter(|x| !used.contains(*x)) {
        sel.refusals.push(Refusal {
            path: x.clone(),
            kind: ProblemKind::ExcludeNotSelected,
            detail: "--exclude names a path that is not in the selection".to_string(),
        });
    }
    if sel.selected.is_empty() && sel.refusals.is_empty() {
        sel.refusals.push(Refusal {
            path: String::new(),
            kind: ProblemKind::NothingSelected,
            detail: "no file in the tree matches --include".to_string(),
        });
    }
    sel
}

fn path_bytes(e: &TreeEntry) -> &[u8] {
    match &e.path {
        Ok(p) => p.as_bytes(),
        Err(raw) => raw,
    }
}

fn classify_entry(
    e: &TreeEntry,
    globs: &[Glob],
    exclude: &[String],
    used: &mut HashSet<String>,
    sel: &mut Selection,
) {
    let selected = |p: &str| globs.iter().any(|g| g.matches(p));
    let path = match &e.path {
        Ok(p) => p.clone(),
        Err(raw) => {
            let lossy = String::from_utf8_lossy(raw).into_owned();
            if selected(&lossy) || raw.ends_with(b".org") {
                sel.refusals.push(refusal(
                    &lossy,
                    ProblemKind::NonUtf8Path,
                    "the path is not UTF-8",
                ));
            } else {
                sel.not_selected.push(lossy);
            }
            return;
        }
    };
    if !selected(&path) {
        sel.not_selected.push(path);
    } else if exclude.contains(&path) {
        used.insert(path.clone());
        sel.excluded.push(path);
    } else if e.kind == "commit" {
        sel.refusals.push(refusal(
            &path,
            ProblemKind::Submodule,
            "a submodule, not a file",
        ));
    } else if e.mode == "120000" {
        sel.refusals.push(refusal(
            &path,
            ProblemKind::Symlink,
            "a symlink, not a file",
        ));
    } else if !path.ends_with(".org") {
        sel.refusals.push(refusal(
            &path,
            ProblemKind::NotOrgFile,
            "selected, but not an .org file",
        ));
    } else {
        sel.selected.push((path, e.sha.clone()));
    }
}

fn refusal(path: &str, kind: ProblemKind, detail: &str) -> Refusal {
    Refusal {
        path: path.to_string(),
        kind,
        detail: detail.to_string(),
    }
}

fn plan_file(
    path: &str,
    sha: &str,
    bytes: Vec<u8>,
    opts: &PlanOptions,
) -> Result<PlannedNode, Vec<Problem>> {
    let text = String::from_utf8(bytes).map_err(|_| {
        vec![Problem::new(
            ProblemKind::NotUtf8,
            "the file is not valid UTF-8",
        )]
    })?;
    let file = split(&text)?;
    let mut problems = Vec::new();
    if file.body.len() > opts.max_body_bytes {
        problems.push(Problem::new(
            ProblemKind::BodyTooLarge,
            format!(
                "the body is {} bytes; the limit is {} (it is never truncated)",
                file.body.len(),
                opts.max_body_bytes
            ),
        ));
    }
    let normalised = regen(&file);
    if !round_trips(&file, &normalised) {
        problems.push(Problem::new(
            ProblemKind::NotRoundTrippable,
            "the regenerated file does not split back to the same fields and body",
        ));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let canonical = normalised == text;
    Ok(PlannedNode {
        path: path.to_string(),
        blob: sha.to_string(),
        header_diff: (!canonical).then(|| line_diff(&text, &normalised)),
        file,
        canonical,
        created_at: 0,
        created_source: TimeSource::Received,
        modified_at: 0,
        modified_source: TimeSource::Received,
        code: None,
        attachments: Vec::new(),
    })
}

/// G2: the regenerated file splits back to exactly these fields and body.
///
/// No input `split` accepts is known to fail this (the property tests generate
/// thousands and none does); it is kept because a failure would mean a seed
/// whose export does not read back as what was seeded, which no other check
/// would notice. Pinned by `plan_tests::the_round_trip_guard_rejects_a_file_that_does_not_read_back`.
pub(crate) fn round_trips(file: &SplitFile, normalised: &str) -> bool {
    matches!(split(normalised), Ok(ref again) if again == file)
}

/// Every id (file or anchor) that occurs in more than one file: one refusal
/// per occurrence, naming the other paths.
fn duplicate_ids(nodes: &[PlannedNode]) -> Vec<Refusal> {
    let mut seen: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for n in nodes {
        let ids = std::iter::once(&n.file.id).chain(&n.file.anchors);
        for id in ids.collect::<HashSet<_>>() {
            seen.entry(id).or_default().push(&n.path);
        }
    }
    let mut out = Vec::new();
    for (id, paths) in seen.into_iter().filter(|(_, p)| p.len() > 1) {
        for p in &paths {
            let others: Vec<&str> = paths.iter().copied().filter(|o| o != p).collect();
            out.push(refusal(
                p,
                ProblemKind::DuplicateId,
                &format!("the id {id:?} also appears in {}", others.join(", ")),
            ));
        }
    }
    out
}

/// Every path that names the same file as another selected path on a
/// case- or normalization-insensitive filesystem ([`super::path_fold_key`]):
/// one refusal per path, naming the others.
fn path_collisions(nodes: &[PlannedNode]) -> Vec<Refusal> {
    let mut seen: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for n in nodes {
        seen.entry(super::path_fold_key(&n.path))
            .or_default()
            .push(&n.path);
    }
    let mut out = Vec::new();
    for paths in seen.into_values().filter(|p| p.len() > 1) {
        for p in &paths {
            let others: Vec<&str> = paths.iter().copied().filter(|o| o != p).collect();
            out.push(refusal(
                p,
                ProblemKind::PathCollision,
                &format!(
                    "names the same file as {} on a case- or normalization-insensitive filesystem",
                    others.join(", ")
                ),
            ));
        }
    }
    out
}

/// The differing middle of two texts, by whole lines.
fn line_diff(a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let la: Vec<&str> = a.split_inclusive('\n').collect();
    let lb: Vec<&str> = b.split_inclusive('\n').collect();
    let prefix = la.iter().zip(&lb).take_while(|(x, y)| x == y).count();
    let max_suffix = la.len().min(lb.len()) - prefix;
    let suffix = la
        .iter()
        .rev()
        .zip(lb.iter().rev())
        .take(max_suffix)
        .take_while(|(x, y)| x == y)
        .count();
    let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    (
        own(&la[prefix..la.len() - suffix]),
        own(&lb[prefix..lb.len() - suffix]),
    )
}

/// @ai-caution: [kb-truth] Digests every input the apply writes into a node,
/// each node's attachments included (ADR-115 D7): NAME, path, and the sha256,
/// size and media type of the PROCESSED bytes, so two plans differing only in
/// one image's bytes have different hashes. Processing is deterministic for
/// one daemon build (a pure function of the bytes; the limits only refuse),
/// so planning twice gives one hash; a build whose processing writes other
/// bytes gives another, and the apply refuses rather than store what was not
/// reviewed.
///
/// A node without attachments adds nothing, so every plan made before P4
/// keeps its hash. A node with some adds [`ATTACHMENTS_TAG`] first: eight
/// bytes no field's length prefix can be, so the block cannot be read as the
/// next node's path.
fn plan_hash(nodes: &[PlannedNode], manifest: Option<&str>) -> String {
    let mut h = Sha256::new();
    field(&mut h, b"mae-seed-plan");
    field(&mut h, CONTRACT.as_bytes());
    count(&mut h, nodes.len());
    for n in nodes {
        let f = &n.file;
        field(&mut h, n.path.as_bytes());
        field(&mut h, f.id.as_bytes());
        // A receipt time is the clock at planning, not a fact about the
        // input: it stays out, so an accepted plan's hash still reproduces.
        time(&mut h, n.created_at, n.created_source);
        time(&mut h, n.modified_at, n.modified_source);
        count(&mut h, f.properties.len());
        for (k, v) in &f.properties {
            field(&mut h, k.as_bytes());
            field(&mut h, v.as_bytes());
        }
        optional(&mut h, f.title.as_ref().map(|t| vec![t.clone()]));
        optional(&mut h, f.filetags.clone());
        field(&mut h, f.body.as_bytes());
        if !n.attachments.is_empty() {
            h.update(ATTACHMENTS_TAG.to_le_bytes());
            count(&mut h, n.attachments.len());
            for a in &n.attachments {
                field(&mut h, a.name.as_bytes());
                field(&mut h, a.path.as_bytes());
                field(&mut h, a.sha256.as_bytes());
                h.update(a.size.to_le_bytes());
                field(&mut h, a.media_type.as_bytes());
            }
        }
    }
    // After the counted nodes, so it is never read as one; absent, the hash
    // is the one a plan without a manifest always had.
    if let Some(sha) = manifest {
        h.update(MANIFEST_TAG.to_le_bytes());
        field(&mut h, sha.as_bytes());
    }
    hex::encode(h.finalize())
}

/// Marks a node's attachment block in `plan_hash`: a length no field has.
const ATTACHMENTS_TAG: u64 = u64::MAX;

/// Marks the `--attachments-manifest` in `plan_hash`.
const MANIFEST_TAG: u64 = u64::MAX - 1;

fn time(h: &mut Sha256, t: i64, source: TimeSource) {
    match source {
        TimeSource::Received => h.update([0u8]),
        _ => {
            h.update([1u8]);
            h.update(t.to_le_bytes());
        }
    }
}

fn field(h: &mut Sha256, bytes: &[u8]) {
    count(h, bytes.len());
    h.update(bytes);
}

fn count(h: &mut Sha256, n: usize) {
    h.update((n as u64).to_le_bytes());
}

fn optional(h: &mut Sha256, v: Option<Vec<String>>) {
    match v {
        None => h.update([0u8]),
        Some(items) => {
            h.update([1u8]);
            count(h, items.len());
            for i in items {
                field(h, i.as_bytes());
            }
        }
    }
}

/// SHA-256 of `bytes`, hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// One file a node wants, found in the tree: `(node index, NAME and path,
/// git blob)`.
type Found = (usize, Wanted, String);

/// ADR-115 D7: every `[[attachment:NAME]]` file of every planned node, found
/// in the commit's tree, read once each, and processed as an upload would be.
/// A file that cannot be carried is a refusal at its page, naming the file.
fn plan_attachments(
    nodes: &mut [PlannedNode],
    entries: &[TreeEntry],
    reader: &dyn BlobReader,
    (limits, manifest): (&AttachmentLimits, Option<&AttachmentsManifest>),
    refusals: &mut Vec<Refusal>,
) -> Result<Vec<String>, SeedError> {
    let tree: HashMap<&str, &TreeEntry> = entries
        .iter()
        .filter_map(|e| e.path.as_ref().ok().map(|p| (p.as_str(), e)))
        .collect();
    let mut found: Vec<Found> = Vec::new();
    let mut linked = BTreeSet::new();
    for (i, n) in nodes.iter().enumerate() {
        let (wanted, problems) = attach::wanted(&n.path, &regen(&n.file));
        refusals.extend(problems.into_iter().map(|p| at(&n.path, p)));
        for w in wanted.into_values() {
            linked.insert(w.name.clone());
            match locate(&tree, &w) {
                Ok(sha) => found.push((i, w, sha)),
                Err(p) => refusals.push(at(&n.path, p)),
            }
        }
    }
    let attrs =
        reader.checkout_attributes(&found.iter().map(|f| f.1.path.clone()).collect::<Vec<_>>())?;
    found.retain(|(i, w, _)| {
        let set: Vec<String> = attrs
            .iter()
            .filter(|a| a.path == w.path)
            .map(|a| format!("{}={}", a.attr, a.value))
            .collect();
        if !set.is_empty() {
            refusals.push(refusal(
                &nodes[*i].path,
                ProblemKind::CheckoutAttribute,
                &format!(
                    "{}: {} is set by the commit's own .gitattributes: the commit holds other \
                     bytes than a checkout (a Git LFS pointer, a converted file)",
                    w.path,
                    set.join(", ")
                ),
            ));
        }
        set.is_empty()
    });
    let (outcomes, originals) = describe_files(&found, reader, limits)?;
    for (i, w, sha) in found {
        let registered = manifest.and_then(|m| m.entry_for(&w.name));
        let original = originals.get(&sha);
        if let Some(p) = registered.and_then(|r| manifest_problem(r, original?, &outcomes[&sha])) {
            refusals.push(refusal(
                &nodes[i].path,
                p.kind,
                &format!("{}: {}", w.path, p.detail),
            ));
            continue;
        }
        match &outcomes[&sha] {
            Ok((sha256, size, media_type)) => nodes[i].attachments.push(PlannedAttachment {
                name: w.name,
                path: w.path,
                blob: sha,
                sha256: sha256.clone(),
                size: *size,
                media_type: media_type.clone(),
            }),
            Err(p) => refusals.push(refusal(
                &nodes[i].path,
                p.kind,
                &format!("{}: {}", w.path, p.detail),
            )),
        }
    }
    for n in nodes.iter_mut() {
        n.attachments.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(manifest.map_or_else(Vec::new, |m| {
        m.unused(&linked).into_iter().map(str::to_string).collect()
    }))
}

/// Why a file the manifest registers as `registered` cannot be seeded as it:
/// an image (which is never stored as it arrived), other bytes than the
/// registered ones, or bytes processing would change. `original` is the
/// file's sha256 and sniffed type; `outcome`, what processing made of it.
pub(super) fn manifest_problem(
    registered: &str,
    original: &(String, MediaType),
    outcome: &attach::Outcome,
) -> Option<Problem> {
    let (sha, media) = original;
    if is_image(*media) {
        return Some(Problem::new(
            ProblemKind::AttachmentManifestImage,
            format!(
                "the attachments manifest registers it, but it is an image ({}): a registered \
                 download is stored byte for byte, and an image is always rewritten on the way \
                 in",
                media.as_str()
            ),
        ));
    }
    if sha != registered {
        return Some(Problem::new(
            ProblemKind::AttachmentManifestMismatch,
            format!("its sha256 is {sha}; the attachments manifest registers {registered}"),
        ));
    }
    match outcome {
        Ok((stored, _, _)) if stored != registered => Some(Problem::new(
            ProblemKind::AttachmentManifestMismatch,
            format!(
                "it would be stored as {stored}, not byte for byte as the attachments manifest \
                 registers it"
            ),
        )),
        _ => None,
    }
}

/// A type processing rewrites: every raster image, and SVG.
fn is_image(t: MediaType) -> bool {
    !matches!(t, MediaType::Pdf | MediaType::Other)
}

/// The git blob of a wanted file, or why the tree has none the seed may read.
fn locate(tree: &HashMap<&str, &TreeEntry>, w: &Wanted) -> Result<String, Problem> {
    let link = format!("[[attachment:{}]]", w.name);
    // A symlinked directory on the way hides the file from the tree.
    let mut prefix = String::new();
    for part in w.path.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(part);
        if tree
            .get(prefix.as_str())
            .is_some_and(|e| e.mode == "120000")
        {
            return Err(Problem::new(
                ProblemKind::AttachmentSymlink,
                format!("{link}: {prefix} is a symlink, which is never followed"),
            ));
        }
    }
    match tree.get(w.path.as_str()) {
        None => Err(Problem::new(
            ProblemKind::AttachmentMissing,
            format!("{link}: no file at {} in the commit", w.path),
        )),
        Some(e) if e.kind != "blob" => Err(Problem::new(
            ProblemKind::AttachmentMissing,
            format!("{link}: {} is a submodule, not a file", w.path),
        )),
        Some(e) => Ok(e.sha.clone()),
    }
}

/// Each distinct blob of `found` described once: refused from its size
/// alone when over the cap (it is never read), else read and processed.
/// Also, for each blob read, the sha256 of its bytes and their sniffed type.
#[allow(clippy::type_complexity)]
fn describe_files(
    found: &[Found],
    reader: &dyn BlobReader,
    limits: &AttachmentLimits,
) -> Result<
    (
        HashMap<String, attach::Outcome>,
        HashMap<String, (String, MediaType)>,
    ),
    SeedError,
> {
    let mut shas: Vec<String> = found.iter().map(|f| f.2.clone()).collect();
    shas.sort();
    shas.dedup();
    let sizes = reader.sizes(&shas)?;
    let mut out = HashMap::new();
    let mut readable = Vec::new();
    for (sha, size) in shas.into_iter().zip(sizes) {
        if size > limits.max_bytes {
            out.insert(
                sha,
                Err(Problem::new(
                    ProblemKind::AttachmentTooLarge,
                    format!(
                        "the file is {size} bytes, over the attachment limit of {} \
                         (oauth.max_attachment_bytes); it was not read",
                        limits.max_bytes
                    ),
                )),
            );
        } else {
            readable.push(sha);
        }
    }
    let mut originals = HashMap::new();
    reader.for_each(&readable, &mut |sha, bytes| {
        originals.insert(sha.to_string(), (sha256_hex(bytes), sniff(bytes)));
        out.insert(sha.to_string(), attach::describe(bytes, limits));
    })?;
    for sha in readable {
        if !out.contains_key(&sha) {
            return Err(SeedError(format!("no bytes were read for blob {sha}")));
        }
    }
    Ok((out, originals))
}
