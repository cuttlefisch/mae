//! `--attachments-manifest`: the registry a publication keeps of its
//! downloadable files, each NAME with the sha256 of its original bytes (G1.5).
//!
//! A seed given one checks, in the plan and so before anything is stored,
//! that every linked file the manifest names is that file, byte for byte, and
//! is stored as it is:
//!
//! - the sha256 of the file's bytes in the commit is the manifest's;
//! - the file is not an image or an SVG. Those are rewritten on the way in
//!   (metadata stripped, orientation applied, SVG sanitised, ADR-115 D3a), so
//!   what is stored would not be what was registered. A registered download
//!   that is an image is a mistake in the registry, and the plan refuses it
//!   rather than store it unsanitised;
//! - what the seed would store hashes to the manifest's sha256 too. For
//!   anything that is not an image it does by construction (PDFs and other
//!   files are stored as they arrived); the check keeps that true if
//!   processing ever changes;
//! - every entry is linked by some page, so a misspelt NAME cannot leave a
//!   file unchecked.
//!
//! An entry no page links is listed, not refused: a file may be registered
//! before the page that links it.
//!
//! **The file** is the publication's own registry, read exactly as its gate
//! reads it: `{"schema": 1, "files": [{"file": "<path under downloads/>",
//! "sha256": "<hex>"}, ...]}`. Other keys of an entry are ignored, so the
//! generator can add some. It is read whole and refused whole: an unknown
//! `schema`, an entry without a string `file` and `sha256`, a `file` that is
//! not a plain relative path, a sha256 that is not 64 lowercase hex digits, a
//! `file` listed twice, or no entry at all, and nothing is checked. Its own
//! sha256 enters `plan_hash`, so a plan reviewed with one manifest is applied
//! with that manifest only.
//!
//! **Which link an entry is**: [`AttachmentsManifest::entry_for`], the one
//! place the rule lives. A link's NAME is the entry whose `file` is exactly
//! that NAME; an entry in a subfolder of `downloads/` is therefore never
//! linked, and is listed as unused.
//!
//! @ai-caution: [kb-truth] A NAME the manifest names is never processed
//! differently from any other file: the manifest only adds refusals. Skipping
//! the image sanitiser for a registered file is exactly what it must not do.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use mae_sync::kb::validate_attachment_name;
use serde::Deserialize;

use super::SeedError;

/// The largest manifest read, in bytes: far above any registry of downloads,
/// and a bound on what a mistaken path can make the plan read.
pub const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// The `schema` values this reads.
pub const SCHEMAS: &[u64] = &[1];

/// A parsed manifest: each registered `file` with the sha256 (lowercase hex)
/// of its original bytes, and the sha256 of the manifest file itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentsManifest {
    pub entries: BTreeMap<String, String>,
    pub sha256: String,
}

impl AttachmentsManifest {
    /// The registered sha256 of the file a `[[attachment:NAME]]` link names,
    /// if the manifest has it.
    pub fn entry_for(&self, name: &str) -> Option<&str> {
        self.entries.get(name).map(String::as_str)
    }

    /// The entries no link in `linked` (NAMEs) is, sorted.
    pub fn unused<'a>(&'a self, linked: &BTreeSet<String>) -> Vec<&'a str> {
        self.entries
            .keys()
            .filter(|f| !linked.contains(f.as_str()))
            .map(String::as_str)
            .collect()
    }

    /// Read and parse the manifest at `path`.
    pub fn load(path: &Path) -> Result<Self, SeedError> {
        let refuse =
            |why: String| SeedError(format!("--attachments-manifest {}: {why}", path.display()));
        let meta = std::fs::metadata(path).map_err(|e| refuse(e.to_string()))?;
        if !meta.is_file() {
            return Err(refuse("not a regular file".into()));
        }
        if meta.len() > MAX_MANIFEST_BYTES {
            return Err(refuse(format!(
                "{} bytes, over the {MAX_MANIFEST_BYTES}-byte limit",
                meta.len()
            )));
        }
        let bytes = std::fs::read(path).map_err(|e| refuse(e.to_string()))?;
        Self::parse(&bytes).map_err(refuse)
    }

    /// Parse a manifest's bytes; any defect refuses the whole file.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(format!("over the {MAX_MANIFEST_BYTES}-byte limit"));
        }
        let doc: Registry = serde_json::from_slice(bytes)
            .map_err(|e| format!("not a registry of downloads: {e}"))?;
        if !SCHEMAS.contains(&doc.schema) {
            return Err(format!(
                "schema {} is not one this daemon reads ({SCHEMAS:?})",
                doc.schema
            ));
        }
        if doc.files.is_empty() {
            return Err("lists no file".into());
        }
        let mut entries = BTreeMap::new();
        for e in doc.files {
            if !is_relative_path(&e.file) {
                return Err(format!(
                    "{:?} is not a plain relative path under downloads/",
                    e.file
                ));
            }
            if !is_sha256_hex(&e.sha256) {
                return Err(format!(
                    "{}: {:?} is not a sha256 in lowercase hex (64 characters)",
                    e.file, e.sha256
                ));
            }
            if entries.insert(e.file.clone(), e.sha256).is_some() {
                return Err(format!("{} is listed twice", e.file));
            }
        }
        Ok(AttachmentsManifest {
            entries,
            sha256: super::plan::sha256_hex(bytes),
        })
    }
}

/// One or more `/`-separated components, each a valid attachment NAME (no
/// `..`, `.`, empty part, backslash or control character).
fn is_relative_path(file: &str) -> bool {
    !file.is_empty() && file.split('/').all(|c| validate_attachment_name(c).is_ok())
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The registry as its gate reads it. `deny_unknown_fields` is deliberately
/// absent: the generator may add keys.
#[derive(Deserialize)]
struct Registry {
    schema: u64,
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    file: String,
    sha256: String,
}
