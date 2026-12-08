//! A store of captures on disk, for [`crate::assemble`].
//!
//! A store is one or more root folders, none inside another. Under a root:
//! - a **capture** is any folder holding a regular file `manifest.json`;
//! - a **manifest** is a regular file in `sha256sum` format (`<64 hex>
//!   <path>` or `<64 hex> *<path>`), its paths relative to its own folder.
//!   Inside a capture's folder tree only a file named exactly `SHA256SUMS`
//!   in a capture's own folder is one: a capture's raw outputs are data,
//!   and a raw output named `SHA256SUMS` or `*.sha256` (a host's own, copied
//!   with the rest) must not vouch for its neighbours. Outside every capture,
//!   `SHA256SUMS` and `*.sha256` both are. A manifest may list files in
//!   subfolders, so one at a root can cover every capture under it. A name
//!   holding `.before-` is a historical manifest (hashes from before a
//!   redaction): it is not read.
//!
//! A manifest that cannot be read (a malformed line, a listed path leaving
//! its folder) does not stop the store: every file under its folder is
//! **unreadable**, so none of them verifies and no capture under it is clean.
//! A manifest that cannot be read must not quietly unlist what it covered,
//! nor let one bad file deny the rest of the store.
//!
//! Nothing here follows a symbolic link: a linked folder is not walked, and
//! a linked file is not a regular file, so it never verifies. A record's file
//! inside another capture's folder never verifies either: a capture cites
//! its own outputs. What may be a capture but cannot be read as one (a
//! `manifest.json` that is not a regular file, a link to a folder or to
//! nothing) is counted as **unread**: it may hold a later record of any
//! pair, so it voids every closure (`assemble_close`).
//!
//! A folder whose name starts with `.` is **unpublished**, never walked: a
//! collector writes a capture under a hidden name and renames it once
//! sealed, so a hidden folder is a capture not yet published, or one whose
//! publication was cut short. One holding a `manifest.json` anywhere is
//! counted, and voids every closure as unread does: it may hold a later
//! record of any pair. Its records are never evidence, so a sealed copy
//! beside its published twin is not read twice.
//!
//! Read and hashed: `manifest.json` files, manifests, the files records
//! name, and, to decide whether a capture is clean (`assemble_close`), every
//! file its folder holds or its manifests list.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::assemble::{safe_name, Actual, FileState, Files, Listed};

/// What the manifests list, keyed by a path relative to the store: the
/// root's own name, then the path under it.
#[derive(Debug, Default)]
pub struct Store {
    roots: BTreeMap<String, PathBuf>,
    listed: BTreeMap<String, Listed>,
    /// Capture label (store-relative folder path) to its folder.
    captures: BTreeMap<String, PathBuf>,
    /// Folders whose manifest cannot be read.
    unreadable: Vec<String>,
    /// What may be a capture but cannot be read as one.
    unread: usize,
    /// Hidden folders holding a `manifest.json`.
    unpublished: usize,
    /// Each capture's own `SHA256SUMS`, the bytes its listing was parsed
    /// from, so a signature is checked over exactly what was listed.
    own_sums: BTreeMap<String, Vec<u8>>,
    /// Each capture's `SHA256SUMS.sig`, or why it cannot be read.
    sigs: BTreeMap<String, Result<Vec<u8>, String>>,
}

/// A file found by the walk that may be a manifest.
struct Candidate {
    folder: String,
    name: String,
    path: PathBuf,
}

/// Whether `dir` holds an entry named `manifest.json` at any depth, links
/// not followed. What cannot be read may hold one, and so may a link to a
/// folder or to nothing, as the walk counts it `unread`.
fn holds_manifest(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return true;
    };
    entries.into_iter().any(|e| {
        let Ok(e) = e else { return true };
        let path = e.path();
        e.file_name() == "manifest.json"
            || match e.file_type() {
                Err(_) => true,
                Ok(t) if t.is_dir() => holds_manifest(&path),
                Ok(t) if t.is_symlink() => std::fs::metadata(&path).map_or(true, |m| m.is_dir()),
                Ok(_) => false,
            }
    })
}

/// A historical manifest's name, never read and never itself listed.
fn historical(name: &str) -> bool {
    name.contains(".before-") && (name.starts_with("SHA256SUMS") || name.ends_with(".sha256"))
}

/// Whether `key` (a store-relative path) is `folder` or under it.
fn under(key: &str, folder: &str) -> bool {
    key == folder || key.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))
}

/// A path relative to a folder, `/`-separated, staying inside it.
fn relative(folder: &str, path: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = if folder.is_empty() {
        Vec::new()
    } else {
        folder.split('/').collect()
    };
    let floor = parts.len();
    for c in Path::new(path).components() {
        match c {
            Component::Normal(p) => parts.push(p.to_str().ok_or("a path is not UTF-8")?),
            Component::CurDir => {}
            Component::ParentDir if parts.len() > floor => {
                parts.pop();
            }
            _ => return Err("a listed path leaves its manifest's folder".to_string()),
        }
    }
    Ok(parts.join("/"))
}

/// One manifest's entries, as store-relative paths and hashes.
pub(crate) fn parse_manifest(text: &str, folder: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || format!("line {} is not a sha256sum line", n + 1);
        let (hash, rest) = line.split_at_checked(64).ok_or_else(bad)?;
        if !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let path = rest
            .strip_prefix("  ")
            .or_else(|| rest.strip_prefix(" *"))
            .ok_or_else(bad)?;
        if path.is_empty() {
            return Err(bad());
        }
        out.push((relative(folder, path)?, hash.to_ascii_lowercase()));
    }
    Ok(out)
}

impl Store {
    /// Walk every root, then read the manifests. Two roots with the same
    /// final name, or one inside another, are refused: their labels would
    /// collide, or one capture would be assembled twice.
    pub fn scan(roots: &[PathBuf]) -> Result<Store, String> {
        let mut store = Store::default();
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut candidates = Vec::new();
        for root in roots {
            let meta =
                std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
            if !meta.is_dir() {
                return Err(format!("{} is not a folder", root.display()));
            }
            let real =
                std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
            if seen
                .iter()
                .any(|s| real.starts_with(s) || s.starts_with(&real))
            {
                return Err(format!(
                    "{} is, or holds, or is inside, another root",
                    root.display()
                ));
            }
            seen.push(real);
            let name = root
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| format!("{} has no usable name", root.display()))?
                .to_string();
            if store.roots.insert(name.clone(), root.clone()).is_some() {
                return Err(format!("two store roots are named {name:?}"));
            }
            store.walk(root, &name, &mut candidates)?;
        }
        for c in candidates {
            store.read_manifest(c);
        }
        store.read_signatures();
        Ok(store)
    }

    fn walk(
        &mut self,
        dir: &Path,
        rel: &str,
        candidates: &mut Vec<Candidate>,
    ) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e
                .file_name()
                .into_string()
                .map_err(|_| format!("a name in {rel} is not UTF-8"))?;
            let path = e.path();
            let ty = e
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if name == "manifest.json" && !ty.is_file() {
                self.unread += 1;
            }
            if ty.is_dir() && name.starts_with('.') {
                if holds_manifest(&path) {
                    self.unpublished += 1;
                }
            } else if ty.is_dir() {
                self.walk(&path, &format!("{rel}/{name}"), candidates)?;
            } else if name == "manifest.json" {
                if ty.is_file() {
                    self.captures.insert(rel.to_string(), dir.to_path_buf());
                }
            } else if ty.is_symlink() {
                // Only to classify it: a link to a folder may hide a capture.
                if std::fs::metadata(&path).map_or(true, |m| m.is_dir()) {
                    self.unread += 1;
                }
            } else if ty.is_file()
                && !historical(&name)
                && (name == "SHA256SUMS" || name.ends_with(".sha256"))
            {
                candidates.push(Candidate {
                    folder: rel.to_string(),
                    name,
                    path,
                });
            }
        }
        Ok(())
    }

    /// Whether `key` lies in some capture's folder tree.
    fn in_capture(&self, key: &str) -> bool {
        self.captures.keys().any(|c| under(key, c))
    }

    fn read_manifest(&mut self, c: Candidate) {
        let own = c.name == "SHA256SUMS" && self.captures.contains_key(&c.folder);
        if !own && self.in_capture(&c.folder) {
            return; // a capture's raw output, not a manifest
        }
        let bytes = std::fs::read(&c.path).map_err(|e| e.to_string());
        if own {
            if let Ok(b) = &bytes {
                self.own_sums.insert(c.folder.clone(), b.clone());
            }
        }
        let entries = bytes.and_then(|b| {
            let text = String::from_utf8(b).map_err(|_| "not UTF-8".to_string())?;
            parse_manifest(&text, &c.folder)
        });
        let Ok(entries) = entries else {
            self.unreadable.push(c.folder);
            return;
        };
        for (p, h) in entries {
            let slot = self
                .listed
                .entry(p)
                .or_insert_with(|| Listed::Once(h.clone()));
            if *slot != Listed::Once(h) {
                *slot = Listed::Conflict;
            }
        }
    }

    /// Read every capture's signature, not following a link: one that is
    /// not a regular file is recorded as such, never read through.
    fn read_signatures(&mut self) {
        for (label, dir) in &self.captures {
            let path = dir.join(crate::assemble_sig::SIG_FILE);
            if std::fs::symlink_metadata(&path).is_err() {
                continue;
            }
            let read = match open_regular(&path) {
                Ok(mut f) => {
                    let mut b = Vec::new();
                    f.read_to_end(&mut b)
                        .map(|_| b)
                        .map_err(|_| "cannot be read".to_string())
                }
                Err(Actual::NotRegular) => Err("is not a regular file".to_string()),
                Err(_) => Err("cannot be read".to_string()),
            };
            self.sigs.insert(label.clone(), read);
        }
    }

    /// How the manifests list `key`.
    fn listing(&self, key: &str) -> Listed {
        if self.unreadable.iter().any(|f| under(key, f)) {
            return Listed::Unreadable;
        }
        self.listed.get(key).cloned().unwrap_or(Listed::No)
    }

    /// Whether `key` lies in a capture nested inside `capture`.
    fn in_nested(&self, capture: &str, key: &str) -> bool {
        self.captures
            .keys()
            .any(|c| c != capture && under(c, capture) && under(key, c))
    }

    /// Count, into `n`, the files under `dir` (at `rel`) that no manifest
    /// lists, not descending into another capture.
    /// A link counts as a file. A folder or an entry that cannot be read
    /// counts as one: what it holds is unknown.
    fn count_unlisted(&self, dir: &Path, rel: &str, n: &mut usize) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            *n += 1;
            return;
        };
        for e in entries {
            let Ok(e) = e else {
                *n += 1;
                continue;
            };
            let (Ok(name), Ok(ty)) = (e.file_name().into_string(), e.file_type()) else {
                *n += 1;
                continue;
            };
            let child = format!("{rel}/{name}");
            if ty.is_dir() {
                if !self.captures.contains_key(&child) {
                    self.count_unlisted(&e.path(), &child, n);
                }
            } else if ty.is_file()
                && self.captures.contains_key(rel)
                && (name == "SHA256SUMS"
                    || name == crate::assemble_sig::SIG_FILE
                    || historical(&name))
            {
                // A capture's own manifest is not listed in itself, nor is
                // the signature over it.
            } else if self.listing(&child) == Listed::No {
                *n += 1;
            }
        }
    }

    /// A capture's `manifest.json` bytes, read without following a link:
    /// the bytes assembled are the bytes of the file the walk found.
    pub fn manifest(&self, label: &str) -> Result<Vec<u8>, String> {
        let dir = self
            .captures
            .get(label)
            .ok_or_else(|| format!("{label} is not a capture of the store"))?;
        let mut f = open_regular(&dir.join("manifest.json"))
            .map_err(|_| format!("{label}/manifest.json is no longer a regular file"))?;
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)
            .map_err(|e| format!("{label}/manifest.json: {e}"))?;
        Ok(bytes)
    }

    /// Every capture's label, in order.
    pub fn captures(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.captures.iter().map(|(l, p)| (l.as_str(), p.as_path()))
    }
}

/// A regular file, opened without following a link, or what it is instead.
fn open_regular(path: &Path) -> Result<File, Actual> {
    match std::fs::symlink_metadata(path) {
        Err(_) => return Err(Actual::Missing),
        Ok(m) if !m.is_file() => return Err(Actual::NotRegular),
        Ok(_) => {}
    }
    let Ok(f) = File::open(path) else {
        return Err(Actual::Missing);
    };
    // The path may have become a link between the check and the open: the
    // file opened must be the one checked.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(now), Ok(then)) = (f.metadata(), std::fs::symlink_metadata(path)) else {
            return Err(Actual::Missing);
        };
        if !then.is_file() || (now.dev(), now.ino()) != (then.dev(), then.ino()) {
            return Err(Actual::NotRegular);
        }
    }
    Ok(f)
}

/// The SHA-256 of a regular file, never following a link.
fn hash(path: &Path) -> Actual {
    let mut f = match open_regular(path) {
        Ok(f) => f,
        Err(a) => return a,
    };
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return Actual::Missing,
        }
    }
    Actual::Sha256(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Whether a file's state verifies.
fn verifies(st: &FileState) -> bool {
    matches!((&st.listed, &st.actual), (Listed::Once(l), Actual::Sha256(a)) if l == a)
}

impl Files for Store {
    fn unread(&self) -> usize {
        self.unread
    }

    fn unpublished(&self) -> usize {
        self.unpublished
    }

    fn signature(&self, capture: &str) -> Option<crate::assemble::SignatureRead> {
        let sig = self.sigs.get(capture)?.clone();
        let sig = match self.own_sums.get(capture) {
            Some(sums) => return Some((sums.clone(), sig)),
            None => Err("signs no SHA256SUMS of the capture's own".to_string()),
        };
        Some((Vec::new(), sig))
    }

    fn problems(&self, capture: &str) -> usize {
        let Some(dir) = self.captures.get(capture) else {
            // Not a capture of this store: nothing of it can be listed.
            return 1;
        };
        let mut n = 0;
        self.count_unlisted(dir, capture, &mut n);
        if self
            .unreadable
            .iter()
            .any(|f| under(capture, f) || under(f, capture))
        {
            n += 1;
        }
        let prefix = format!("{capture}/");
        for key in self.listed.keys().filter(|k| k.starts_with(&prefix)) {
            if !self.in_nested(capture, key)
                && !verifies(&self.state(capture, &key[prefix.len()..]))
            {
                n += 1;
            }
        }
        n
    }

    fn state(&self, capture: &str, file: &str) -> FileState {
        let Some(dir) = self.captures.get(capture) else {
            return FileState {
                listed: Listed::No,
                actual: Actual::Missing,
            };
        };
        if safe_name(file).is_err() {
            return FileState {
                listed: Listed::No,
                actual: Actual::NotRegular,
            };
        }
        let key = format!("{capture}/{file}");
        let listed = self.listing(&key);
        if self.in_nested(capture, &key) {
            return FileState {
                listed,
                actual: Actual::InOtherCapture,
            };
        }
        let mut path = dir.clone();
        for p in file.split('/') {
            // A folder on the way that is a link is not followed either.
            if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir()) {
                return FileState {
                    listed,
                    actual: Actual::NotRegular,
                };
            }
            path.push(p);
        }
        FileState {
            listed,
            actual: hash(&path),
        }
    }
}

/// Assemble the captures under `roots` into the map whose JSON text is
/// `map_text`: the sequence `mae-verify assemble` and the daemon's periodic
/// checks (ADR-123 D11) both run, so the two cannot drift. The map's
/// SHA-256 is of `map_text` exactly. An `Err` means nothing was assembled,
/// including when the assembled snapshot does not load; a record's problem
/// is in the log, never an `Err`.
pub fn assemble_stores(
    map_text: &str,
    claims: &crate::assemble::Claims,
    source_kind: &str,
    roots: &[PathBuf],
    collectors: Option<&crate::assemble_sig::Collectors>,
) -> Result<(serde_json::Value, crate::assemble::Log), String> {
    let map_sha256 = crate::assemble::sha256_hex(map_text.as_bytes());
    let map = crate::model::strict_json(map_text).map_err(|e| format!("the map: {e}"))?;
    let store = Store::scan(roots)?;
    let manifests: Vec<(String, Vec<u8>)> = store
        .captures()
        .map(|(label, _)| store.manifest(label).map(|b| (label.to_string(), b)))
        .collect::<Result<_, _>>()?;
    let captures: Vec<crate::assemble::Capture> = manifests
        .iter()
        .map(|(label, bytes)| crate::assemble::Capture {
            label,
            manifest: bytes,
        })
        .collect();
    let (snapshot, log) = crate::assemble::assemble_signed(
        &map,
        claims,
        source_kind,
        &captures,
        &store,
        &map_sha256,
        collectors,
    )?;
    crate::Snapshot::from_value(&snapshot)
        .map_err(|e| format!("the assembled snapshot does not load: {e}"))?;
    Ok((snapshot, log))
}

/// What the stores under `roots` hold, cheaply: the SHA-256 over every
/// entry's path, type, size and modification time, in path order. Two equal
/// fingerprints taken around an assembly say nothing moved while it read;
/// a copy still being written changes one. It hashes no content, and
/// follows no link (a link is recorded as one).
pub fn fingerprint(roots: &[PathBuf]) -> Result<String, String> {
    let mut lines = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        walk_meta(root, &format!("{i}"), &mut lines)?;
    }
    lines.sort();
    let mut h = Sha256::new();
    for l in &lines {
        h.update(l.as_bytes());
        h.update(b"\n");
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn walk_meta(dir: &Path, rel: &str, out: &mut Vec<String>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in entries {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = e.path();
        let m = std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = format!("{rel}/{}", e.file_name().to_string_lossy());
        let mtime = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let ty = if m.file_type().is_symlink() {
            "link"
        } else if m.is_dir() {
            "dir"
        } else {
            "file"
        };
        out.push(format!("{name}\0{ty}\0{}\0{mtime}", m.len()));
        if ty == "dir" {
            walk_meta(&path, &name, out)?;
        }
    }
    Ok(())
}
