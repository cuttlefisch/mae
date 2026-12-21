//! Exporting a seeded KB: each node written back to its source path as
//! `regen(fields) + body`, which for a node unedited since the seed is N(F).
//!
//! The header is rebuilt from the node: its properties in the recorded file
//! order (`org_header.property_order`), a key the order does not name placed
//! after the ordered ones in sorted order, a key the order names that the node
//! no longer has skipped, each of those reported; `#+title:` and `#+filetags:`
//! written when the node has a value or when the file had the line. The node's
//! source path comes from the daemon's seed record.
//!
//! Every file is checked before it is written: `split` of the text must give
//! back exactly the node's fields and body. A node that would not (someone put
//! a `#+title:` or a drawer into its body, or changed its `ID` property) is
//! refused by name and not written, because its file would seed differently.
//!
//! Then the node the text would seed back to ([`super::apply`]'s
//! `node_from_file` of the re-split file) must equal the node itself, every
//! field of [`MaterializedNode`]: a node carrying something the file cannot
//! (an `aliases` array, a todo state, a priority, links, a source version, a
//! `kind` that is not its `KIND` property, an attachment no
//! `[[attachment:NAME]]` link of the text names) is refused naming those fields
//! (`unrepresentable`), never written without them. Three fields are exempt,
//! because the seed sets them by definition rather than reading them from the
//! file: `source` (always `user_org`), `created_at` (from git history, kept in
//! the seed record) and `org_header` (the file's own shape, which the export
//! writes from the node and reports in its notes).
//!
//! **Attachments** (ADR-115 P4, D7). Each `[[attachment:NAME]]` link of the
//! written text is read with the seed's own function (`attach::links`), and
//! the node's map entry for NAME is written, as the bytes the store holds, at
//! org-attach's layout next to the page (`data/<ID[0:2]>/<ID[2:]>/NAME`).
//! The bytes are checked against their sha256 before they are written. A
//! node is refused, nothing of it written, when a link names no entry or a
//! blob the store lacks (the file would not seed back), when two of its NAMEs
//! are one file on APFS or NTFS (writing both would lose one), or when one of
//! its files is the same file as another node's (`AttachmentCollision`). What
//! is written is the PROCESSED image: an image the seed stripped or rotated
//! does not come back byte for byte as it was in the repository, though it
//! seeds back to the same hash (processing is idempotent).
//!
//! @ai-caution: [security] The target directory is the operator's, and a seed
//! path is input. Paths are relative and normal; every directory on the way
//! must be a real directory inside the target (a symlink is refused, never
//! followed), and a file is created with `create_new`, which does not follow a
//! symlink at its own name.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use std::collections::BTreeMap;

use mae_sync::kb::{
    AttachmentRef, KbCollectionDoc, KbNodeDoc, MaterializedNode, BODY_FORMAT_ORG_LITERAL_V1,
};
use mae_sync::DocAddress;

use super::apply::node_from_file;
use super::attach;
use super::{regen, split, SeedError, SplitFile};
use crate::doc_store::DocStore;
use crate::storage::SeedNodeRow;

/// Why a node was not exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRefusalKind {
    /// The node has no source path in the seed record (not made by the seed),
    /// and no new-pages folder was named.
    NoSourcePath,
    /// A new-pages folder was named, but the node's id is not a lowercase
    /// UUID, so it cannot name its own file there.
    IdNotUuid,
    /// The path is not a normal relative path.
    BadPath,
    /// The written text would not split back to the node's fields and body.
    NotReproducible,
    /// The node has content an org-literal-v1 file cannot carry (aliases, a
    /// todo state, a kind that is not its `KIND` property, …): the node the
    /// file would seed back to differs from it in the named fields.
    Unrepresentable,
    /// The node document could not be read.
    Unreadable,
    /// Writing the file failed (or would have followed a symlink).
    WriteFailed,
    /// Another node's path names the same file on a case- or
    /// normalization-insensitive filesystem; neither is written.
    PathCollision,
    /// An `[[attachment:NAME]]` link names no entry of the node's map, or a
    /// blob the store does not hold (or no longer holds intact): the file
    /// would not seed back.
    AttachmentMissing,
    /// Two of the node's NAMEs, or one of its files and another node's, are
    /// one file on a case- or normalization-insensitive filesystem.
    AttachmentCollision,
}

impl ExportRefusalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoSourcePath => "no_source_path",
            Self::IdNotUuid => "id_not_uuid",
            Self::BadPath => "bad_path",
            Self::NotReproducible => "not_reproducible",
            Self::Unrepresentable => "unrepresentable",
            Self::Unreadable => "unreadable",
            Self::WriteFailed => "write_failed",
            Self::PathCollision => "path_collision",
            Self::AttachmentMissing => "attachment_missing",
            Self::AttachmentCollision => "attachment_collision",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRefusal {
    pub node_id: String,
    pub kind: ExportRefusalKind,
    pub detail: String,
}

/// What an export did. Sorted by node id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportReport {
    /// Paths written.
    pub written: Vec<String>,
    /// Attachment files written (ADR-115 D7), by repository path.
    pub attachments: Vec<String>,
    pub refused: Vec<ExportRefusal>,
    /// Header adjustments (keys outside the recorded order, or missing from
    /// the node), one line each, `node_id: …`.
    pub notes: Vec<String>,
}

/// The file text of one node, with its notes and the attachment files it
/// carries.
pub struct Rendered {
    pub text: String,
    pub notes: Vec<String>,
    pub attachments: Vec<RenderedAttachment>,
}

/// One attachment an export writes: its NAME, the directory the text puts it
/// in (relative to the page's own, `data/ab/cdef…/`), and its entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedAttachment {
    pub name: String,
    pub dir: String,
    pub entry: AttachmentRef,
}

/// Export KB `kb_id` into `dir`. Refuses a non-empty `dir` unless `force`.
/// A node the seed did not make is refused (`no_source_path`).
pub async fn export(
    store: &DocStore,
    kb_id: &str,
    dir: &Path,
    force: bool,
) -> Result<ExportReport, SeedError> {
    export_with(
        store,
        kb_id,
        dir,
        ExportOptions {
            force,
            new_pages: None,
        },
    )
    .await
}

/// How an export treats its target and the pages created after the seed.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExportOptions<'a> {
    /// Write into a non-empty target.
    pub force: bool,
    /// A folder inside the target for nodes the seed record has no path for:
    /// each is written as `<folder>/<id>.org`, when its id is a lowercase UUID
    /// (`id_not_uuid` otherwise). The page must already be complete (its `ID`
    /// property, its header shape): the export fills nothing in, and a page
    /// that would not seed back to itself is refused naming what differs.
    pub new_pages: Option<&'a str>,
}

/// [`export`] with options.
pub async fn export_with(
    store: &DocStore,
    kb_id: &str,
    dir: &Path,
    opts: ExportOptions<'_>,
) -> Result<ExportReport, SeedError> {
    if let Some(folder) = opts.new_pages {
        checked_relative(folder).map_err(|d| SeedError(format!("--new-pages: {d}")))?;
    }
    let force = opts.force;
    let coll = literal_collection(store, kb_id).await?;
    match store.seed_update(kb_id).await {
        Ok(None) => {}
        Ok(Some((u, _))) => {
            return Err(SeedError(format!(
                "an update of KB '{kb_id}' to plan {} is in progress: finish it (re-run \
                 `kb seed --update` with that plan) before exporting",
                u.plan_hash
            )))
        }
        Err(e) => return Err(SeedError(format!("seed update of '{kb_id}': {e}"))),
    }
    let rows: HashMap<String, SeedNodeRow> = match store.seed_record(kb_id).await {
        Ok(found) => found.map(|(_, r)| r).unwrap_or_default(),
        Err(e) => return Err(SeedError(format!("seed record of '{kb_id}': {e}"))),
    }
    .into_iter()
    .map(|r| (r.node_id.clone(), r))
    .collect();
    prepare_dir(dir, force)?;
    let mut ids: Vec<String> = coll.list_nodes().into_iter().map(|(id, _)| id).collect();
    ids.sort();
    let mut report = ExportReport::default();
    // Every node's file: its seed path, or its place in the new-pages folder.
    let mut paths: HashMap<String, String> = HashMap::new();
    for id in &ids {
        if let Some(row) = rows.get(id) {
            paths.insert(id.clone(), row.path.clone());
        } else if let Some(folder) = opts.new_pages {
            if is_lowercase_uuid(id) {
                paths.insert(id.clone(), format!("{folder}/{id}.org"));
            }
        }
    }
    let colliding = colliding_nodes(&ids, &paths);
    let mut prepared = Vec::new();
    for id in ids {
        if let Some(detail) = colliding.get(&id) {
            report.refused.push(ExportRefusal {
                node_id: id.clone(),
                kind: ExportRefusalKind::PathCollision,
                detail: detail.clone(),
            });
            continue;
        }
        if !paths.contains_key(&id) && opts.new_pages.is_some() {
            report.refused.push(ExportRefusal {
                node_id: id.clone(),
                kind: ExportRefusalKind::IdNotUuid,
                detail: "a page created after the seed is written as <id>.org, and only a \
                         lowercase UUID id can name its file"
                    .into(),
            });
            continue;
        }
        match prepare_node(store, kb_id, &id, paths.get(&id).map(String::as_str)).await {
            Ok(p) => prepared.push(p),
            Err(r) => report.refused.push(r),
        }
    }
    let colliding = colliding_files(&prepared);
    for p in prepared {
        match colliding.get(&p.id) {
            Some(detail) => report.refused.push(ExportRefusal {
                node_id: p.id,
                kind: ExportRefusalKind::AttachmentCollision,
                detail: detail.clone(),
            }),
            None => write_node(store, kb_id, p, dir, &mut report),
        }
    }
    report.refused.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    Ok(report)
}

/// One node ready to write: its page and its attachment files.
struct Prepared {
    id: String,
    path: String,
    rel: PathBuf,
    text: String,
    notes: Vec<String>,
    /// `(repository path, entry)` of each attachment file.
    files: Vec<(String, AttachmentRef)>,
}

/// Every node whose attachment file is the same file as another written
/// file (a page, or another node's attachment) once case and Unicode
/// normalization are ignored: all of them are refused, never first-wins.
fn colliding_files(prepared: &[Prepared]) -> HashMap<String, String> {
    let mut by_key: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
    for p in prepared {
        let paths = std::iter::once(p.path.as_str()).chain(p.files.iter().map(|f| f.0.as_str()));
        for path in paths {
            by_key
                .entry(super::path_fold_key(path))
                .or_default()
                .push((&p.id, path));
        }
    }
    let mut out = HashMap::new();
    for group in by_key.into_values().filter(|g| g.len() > 1) {
        let paths: Vec<&str> = group.iter().map(|(_, p)| *p).collect();
        for (id, _) in &group {
            out.insert(
                id.to_string(),
                format!(
                    "{} would be one file on a case- or normalization-insensitive filesystem",
                    paths.join(", ")
                ),
            );
        }
    }
    out
}

async fn literal_collection(store: &DocStore, kb_id: &str) -> Result<KbCollectionDoc, SeedError> {
    let name = DocAddress::KbCollection {
        kb_id: kb_id.to_string(),
    }
    .to_doc_name();
    let bytes = store
        .encode_state(&name)
        .await
        .map_err(|e| SeedError(format!("KB '{kb_id}': {e}")))?;
    let coll = KbCollectionDoc::from_bytes(&bytes)
        .map_err(|e| SeedError(format!("KB '{kb_id}': bad collection: {e}")))?;
    match coll.body_format() {
        Some(f) if f == BODY_FORMAT_ORG_LITERAL_V1 => Ok(coll),
        other => Err(SeedError(format!(
            "KB '{kb_id}' has body format {other:?}, not {BODY_FORMAT_ORG_LITERAL_V1}: its \
             bodies are not literal org text, so there is no file to write back"
        ))),
    }
}

/// Nodes whose source path folds ([`super::path_fold_key`]) to the same key as
/// another node's: every one of them is refused, never first-wins.
fn colliding_nodes(ids: &[String], paths: &HashMap<String, String>) -> HashMap<String, String> {
    let mut by_key: HashMap<String, Vec<(&str, &str)>> = HashMap::new();
    for id in ids {
        if let Some(path) = paths.get(id) {
            by_key
                .entry(super::path_fold_key(path))
                .or_default()
                .push((id, path));
        }
    }
    let mut out = HashMap::new();
    for group in by_key.into_values().filter(|g| g.len() > 1) {
        let paths: Vec<&str> = group.iter().map(|(_, p)| *p).collect();
        for (id, path) in &group {
            out.insert(
                id.to_string(),
                format!(
                    "{path} names the same file as another of {}",
                    paths.join(", ")
                ),
            );
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn colliding_nodes_for_test(
    ids: &[String],
    rows: &HashMap<String, SeedNodeRow>,
) -> HashMap<String, String> {
    let paths = rows
        .iter()
        .map(|(id, r)| (id.clone(), r.path.clone()))
        .collect();
    colliding_nodes(ids, &paths)
}

/// The target must be a real directory (created if missing) and empty, unless
/// `force`.
fn prepare_dir(dir: &Path, force: bool) -> Result<(), SeedError> {
    let err = |e: std::io::Error| SeedError(format!("{}: {e}", dir.display()));
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir).map_err(err)
        }
        Err(e) => Err(err(e)),
        Ok(m) if !m.is_dir() => Err(SeedError(format!(
            "{} is not a directory (a symlink is not followed)",
            dir.display()
        ))),
        Ok(_) if !force && std::fs::read_dir(dir).map_err(err)?.next().is_some() => {
            Err(SeedError(format!(
                "{} is not empty; pass --force to write into it anyway",
                dir.display()
            )))
        }
        Ok(_) => Ok(()),
    }
}

async fn prepare_node(
    store: &DocStore,
    kb_id: &str,
    id: &str,
    path: Option<&str>,
) -> Result<Prepared, ExportRefusal> {
    let refuse = |kind, detail: String| ExportRefusal {
        node_id: id.to_string(),
        kind,
        detail,
    };
    let path = path.ok_or_else(|| {
        refuse(
            ExportRefusalKind::NoSourcePath,
            "the seed record has no source path for this node (a page created after the \
             seed: name a folder for it with --new-pages)"
                .into(),
        )
    })?;
    let rel = checked_relative(path).map_err(|d| refuse(ExportRefusalKind::BadPath, d))?;
    let name = mae_sync::kb_node_doc_name(kb_id, id);
    let doc = match store
        .encode_state(&name)
        .await
        .map(|b| KbNodeDoc::from_bytes(&b))
    {
        Ok(Ok(doc)) => doc,
        Ok(Err(e)) => return Err(refuse(ExportRefusalKind::Unreadable, e.to_string())),
        Err(e) => return Err(refuse(ExportRefusalKind::Unreadable, e.to_string())),
    };
    let r = render(id, &doc).map_err(|(kind, d)| refuse(kind, d))?;
    let mut files = Vec::with_capacity(r.attachments.len());
    for a in r.attachments {
        let file = attach::file_path(path, &a.dir, &a.name)
            .map_err(|d| refuse(ExportRefusalKind::BadPath, d))?;
        checked_relative(&file).map_err(|d| refuse(ExportRefusalKind::BadPath, d))?;
        let held = store
            .blob_store()
            .map(|b| b.get(kb_id, &a.entry.sha256))
            .transpose()
            .map_err(|e| refuse(ExportRefusalKind::Unreadable, e.to_string()))?
            .flatten();
        if held.is_none() {
            return Err(refuse(
                ExportRefusalKind::AttachmentMissing,
                format!(
                    "[[attachment:{}]]: the store holds no blob {} for this KB (or this \
                     daemon stores no attachments)",
                    a.name, a.entry.sha256
                ),
            ));
        }
        files.push((file, a.entry));
    }
    Ok(Prepared {
        id: id.to_string(),
        path: path.to_string(),
        rel,
        text: r.text,
        notes: r.notes,
        files,
    })
}

/// Write a prepared node: its attachment files first, each checked against
/// its sha256 as read, then its page. A failure leaves the page unwritten.
fn write_node(store: &DocStore, kb_id: &str, p: Prepared, dir: &Path, report: &mut ExportReport) {
    let refuse = |kind, detail: String| ExportRefusal {
        node_id: p.id.clone(),
        kind,
        detail,
    };
    let mut written = Vec::new();
    for (path, entry) in &p.files {
        let bytes = store
            .blob_store()
            .ok_or_else(|| "this daemon stores no attachments".to_string())
            .and_then(|b| {
                std::fs::read(b.blob_path(kb_id, &entry.sha256)).map_err(|e| e.to_string())
            });
        let bytes = match bytes {
            Ok(b) if super::plan::sha256_hex(&b) == entry.sha256 => b,
            Ok(_) => {
                report.refused.push(refuse(
                    ExportRefusalKind::AttachmentMissing,
                    format!("{path}: the stored blob {} is damaged", entry.sha256),
                ));
                return;
            }
            Err(e) => {
                report.refused.push(refuse(
                    ExportRefusalKind::AttachmentMissing,
                    format!("{path}: blob {}: {e}", entry.sha256),
                ));
                return;
            }
        };
        let rel = Path::new(path);
        if let Err(d) = write_inside(dir, rel, &bytes) {
            report
                .refused
                .push(refuse(ExportRefusalKind::WriteFailed, d));
            return;
        }
        written.push(path.clone());
    }
    match write_inside(dir, &p.rel, p.text.as_bytes()) {
        Ok(()) => {
            report.written.push(p.path.clone());
            report.attachments.extend(written);
            report
                .notes
                .extend(p.notes.into_iter().map(|n| format!("{}: {n}", p.id)));
        }
        Err(d) => report
            .refused
            .push(refuse(ExportRefusalKind::WriteFailed, d)),
    }
}

/// The file a node exports to, checked to read back as the node; or why it
/// must not be written.
pub fn render(id: &str, doc: &KbNodeDoc) -> Result<Rendered, (ExportRefusalKind, String)> {
    let (properties, notes) = ordered_properties(doc);
    let header = doc.org_header();
    let title = doc.title();
    let tags = doc.tags();
    let has_title_line = header.as_ref().is_some_and(|h| h.has_title_line);
    let has_filetags_line = header.as_ref().is_some_and(|h| h.has_filetags_line);
    let file = SplitFile {
        id: id.to_string(),
        properties,
        title: (has_title_line || !title.is_empty()).then_some(title),
        filetags: (has_filetags_line || !tags.is_empty()).then_some(tags),
        body: doc.body(),
        anchors: Vec::new(),
    };
    let text = regen(&file);
    let back = reads_back(&file, &text).map_err(|d| (ExportRefusalKind::NotReproducible, d))?;
    let node = doc.materialize();
    let attachments = linked_attachments(&text, &node.attachments)?;
    let carried = attachments
        .iter()
        .map(|a| (a.name.clone(), a.entry.clone()))
        .collect();
    let lost = unrepresented(node, &back, carried);
    if !lost.is_empty() {
        return Err((
            ExportRefusalKind::Unrepresentable,
            unrepresented_detail(&lost),
        ));
    }
    Ok(Rendered {
        text,
        notes,
        attachments,
    })
}

/// The attachments `text` carries: one per NAME its `[[attachment:NAME]]`
/// links name, each with its map entry and the directory the text puts it in,
/// checked as the seed checks them (`attach::wanted`), so a file this writes
/// seeds back. A link naming no entry, and two NAMEs of the map that are one
/// file, refuse the node.
fn linked_attachments(
    text: &str,
    map: &BTreeMap<String, AttachmentRef>,
) -> Result<Vec<RenderedAttachment>, (ExportRefusalKind, String)> {
    // @ai-caution: [kb-truth] Two NAMEs of one node can fold to one key
    // (`mae_sync::portable_name::fold_key`) although every writer refuses the
    // second, because two peers can bind them concurrently and the reader
    // keeps both. They are one file on APFS and NTFS, so writing both loses
    // one image silently: refuse such a node naming both, never pick one.
    let mut keys: HashMap<String, &str> = HashMap::new();
    for name in map.keys() {
        if let Some(other) = keys.insert(super::path_fold_key(name), name) {
            return Err((
                ExportRefusalKind::AttachmentCollision,
                format!(
                    "the NAMEs {other:?} and {name:?} are one file on a case- or \
                     normalization-insensitive filesystem; rename one, then export"
                ),
            ));
        }
    }
    // The seed's own reading of the text: its refusals are this node's.
    let (wanted, problems) = attach::wanted("", text);
    if let Some(p) = problems.first() {
        return Err((
            ExportRefusalKind::NotReproducible,
            format!("the text would be refused by the seed: {}", p.detail),
        ));
    }
    let mut out = Vec::with_capacity(wanted.len());
    for (name, w) in wanted {
        let Some(entry) = map.get(&name) else {
            return Err((
                ExportRefusalKind::AttachmentMissing,
                format!("[[attachment:{name}]] names no attachment of this node"),
            ));
        };
        let dir = w
            .path
            .strip_suffix(name.as_str())
            .unwrap_or_default()
            .to_string();
        out.push(RenderedAttachment {
            name,
            dir,
            entry: entry.clone(),
        });
    }
    Ok(out)
}

/// The node's properties in the recorded order, then the rest sorted.
fn ordered_properties(doc: &KbNodeDoc) -> (Vec<(String, String)>, Vec<String>) {
    let mut props = doc.properties();
    let order = doc
        .org_header()
        .map(|h| h.property_order)
        .unwrap_or_default();
    let mut out = Vec::with_capacity(props.len());
    let mut notes = Vec::new();
    let mut seen = HashSet::new();
    for key in order {
        if !seen.insert(key.clone()) {
            continue;
        }
        match props.remove(&key) {
            Some(v) => out.push((key, v)),
            None => notes.push(format!(
                "property {key:?} is in the recorded order but not on the node; skipped"
            )),
        }
    }
    let mut rest: Vec<(String, String)> = props.into_iter().collect();
    rest.sort();
    for (k, _) in &rest {
        notes.push(format!(
            "property {k:?} has no recorded position; written after the ordered ones"
        ));
    }
    out.extend(rest);
    (out, notes)
}

/// `split(text)` must give back the node's id, fields and body exactly.
/// Returns the re-split file.
fn reads_back(file: &SplitFile, text: &str) -> Result<SplitFile, String> {
    let back = split(text).map_err(|ps| {
        let kinds: Vec<&str> = ps.iter().map(|p| p.kind.as_str()).collect();
        format!(
            "the exported text would be refused by the seed: {}",
            kinds.join(", ")
        )
    })?;
    let differs = [
        ("ID property", back.id != file.id),
        ("properties", back.properties != file.properties),
        ("title", back.title != file.title),
        ("filetags", back.filetags != file.filetags),
        ("body", back.body != file.body),
    ];
    let bad: Vec<&str> = differs
        .iter()
        .filter(|(_, d)| *d)
        .map(|(n, _)| *n)
        .collect();
    if bad.is_empty() {
        Ok(back)
    } else {
        Err(format!(
            "the exported text would seed back with a different {} (a header line or \
             drawer in the body, or an edited ID?)",
            bad.join(", ")
        ))
    }
}

/// The fields of `node` that the file `back` would not seed back: the seed's
/// own node for the file, compared with `node` field by field. The fields the
/// seed sets by definition, not from the file, are taken from `node`.
fn unrepresented(
    node: MaterializedNode,
    back: &SplitFile,
    carried: BTreeMap<String, AttachmentRef>,
) -> Vec<&'static str> {
    // The creation time is overwritten below; any value would do.
    let mut reseeded = node_from_file(back, 0).materialize();
    // What the written files seed back to: the entries the text links,
    // written as the stored bytes, which processing maps to the same hash.
    reseeded.attachments = carried;
    // Provenance: a seed always writes `user_org`.
    reseeded.source = node.source.clone();
    // From git history, kept in the seed record; no file line carries it.
    reseeded.created_at = node.created_at;
    // The file's shape, which this export writes from the node itself (and
    // reports in its notes where it departs from the recorded order).
    reseeded.org_header = node.org_header.clone();
    differing_fields(&node, &reseeded)
}

/// The names of the fields in which `a` and `b` differ.
fn differing_fields(a: &MaterializedNode, b: &MaterializedNode) -> Vec<&'static str> {
    // No `..`: a field added to MaterializedNode must be compared here too, or
    // an export could drop it silently.
    let MaterializedNode {
        id,
        title,
        body,
        tags,
        links,
        kind,
        todo_state,
        priority,
        aliases,
        properties,
        source_version,
        source,
        created_at,
        org_header,
        attachments,
    } = a;
    [
        ("id", *id != b.id),
        ("title", *title != b.title),
        ("body", *body != b.body),
        ("tags", *tags != b.tags),
        ("links", *links != b.links),
        ("kind", *kind != b.kind),
        ("todo_state", *todo_state != b.todo_state),
        ("priority", *priority != b.priority),
        ("aliases", *aliases != b.aliases),
        ("properties", *properties != b.properties),
        ("source_version", *source_version != b.source_version),
        ("source", *source != b.source),
        ("created_at", *created_at != b.created_at),
        ("org_header", *org_header != b.org_header),
        ("attachments", *attachments != b.attachments),
    ]
    .into_iter()
    .filter(|(_, differs)| *differs)
    .map(|(name, _)| name)
    .collect()
}

fn unrepresented_detail(fields: &[&str]) -> String {
    let mut out = format!(
        "the node's {} cannot be written to an org-literal-v1 file, which would seed back \
         without {}; put the content in the file's own terms or clear the field, then export",
        fields.join(", "),
        if fields.len() == 1 { "it" } else { "them" },
    );
    if fields.contains(&"aliases") {
        out.push_str(" (aliases belong in the ROAM_ALIASES property)");
    }
    if fields.contains(&"kind") {
        out.push_str(" (the kind is the KIND property's value)");
    }
    if fields.contains(&"attachments") {
        out.push_str(
            " (an attachment is exported only where an [[attachment:NAME]] link of the text \
             names it)",
        );
    }
    out
}

/// `8-4-4-4-12` lowercase hex: the only ids that name their own file in the
/// new-pages folder, so a file name is never case-folded, normalised or
/// escaped into a different node's.
fn is_lowercase_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| {
            g.len() == n
                && g.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// A repo path as a relative path of normal components only, written in its
/// one canonical form. `Path::components` drops an empty or a mid-path `.`
/// component, so `a//b`, `a/./b` and `new/` would pass as normal; a path built
/// from such a string then names the same file as its canonical spelling while
/// the collision check, which compares strings, sees two. Refused.
fn checked_relative(path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    let normal = !path.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
    let canonical = p
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if normal && canonical == path {
        Ok(p.to_path_buf())
    } else {
        Err(format!(
            "{path:?} is not a normal relative path in canonical form"
        ))
    }
}

/// Write `bytes` at `dir/rel`, creating real directories on the way and never
/// following a symlink.
fn write_inside(dir: &Path, rel: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut at = dir.to_path_buf();
    let parts: Vec<_> = rel.components().collect();
    let (file, parents) = parts.split_last().ok_or("empty path")?;
    for part in parents {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{} is not a real directory", at.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?
            }
            Err(e) => return Err(format!("{}: {e}", at.display())),
        }
    }
    at.push(file);
    replace_file(&at, bytes)
}

fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Ok(m) = std::fs::symlink_metadata(path) {
        if m.file_type().is_symlink() || !m.is_file() {
            return Err(format!(
                "{} exists and is not a regular file",
                path.display()
            ));
        }
    }
    // Write beside the target, then rename over it: a crash leaves either the
    // old file or the new one, never neither (`--force` used to remove first).
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.mae-export-tmp"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    let written = f
        .write_all(bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    Ok(())
}
