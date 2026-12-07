//! A store of captures on disk, for [`crate::assemble`].
//!
//! A store is one or more root folders. Under a root:
//! - a **capture** is any folder holding a regular file `manifest.json`;
//! - a **manifest** is a regular file named `SHA256SUMS` or `*.sha256`, in
//!   `sha256sum` format (`<64 hex>  <path>` or `<64 hex> *<path>`), its paths
//!   relative to its own folder. It may list files in subfolders, so a
//!   manifest at a root can cover every capture under it. A name holding
//!   `.before-` is a historical manifest (hashes from before a redaction):
//!   it is ignored.
//!
//! Nothing here follows a symbolic link: a linked folder is not walked, and
//! a linked file is not a regular file, so it never verifies. A malformed
//! manifest line, or a listed path that leaves its manifest's folder, stops
//! the assembly: a manifest that cannot be read must not quietly unlist the
//! files it was meant to cover.
//!
//! Only `manifest.json` files and the files records name are read and
//! hashed. A capture's folder is also listed, to count the files no manifest
//! lists: a capture with any is not clean, so it closes nothing
//! (`assemble_close`).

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
}

/// A manifest's name, current or historical: never itself listed.
fn manifest_like(name: &str) -> bool {
    name == "SHA256SUMS" || name.starts_with("SHA256SUMS.") || name.ends_with(".sha256")
}

fn is_manifest(name: &str) -> bool {
    (name == "SHA256SUMS" || name.ends_with(".sha256")) && !name.contains(".before-")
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
            _ => return Err(format!("{path:?} leaves its manifest's folder")),
        }
    }
    Ok(parts.join("/"))
}

/// One manifest's entries, as store-relative paths and hashes.
fn parse_manifest(text: &str, folder: &str, name: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || format!("{folder}/{name} line {}: not a sha256sum line", n + 1);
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
    /// Walk every root. Two roots with the same final name are refused: their
    /// labels would collide.
    pub fn scan(roots: &[PathBuf]) -> Result<Store, String> {
        let mut store = Store::default();
        for root in roots {
            let meta =
                std::fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
            if !meta.is_dir() {
                return Err(format!("{} is not a folder", root.display()));
            }
            let name = root
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| format!("{} has no usable name", root.display()))?
                .to_string();
            if store.roots.insert(name.clone(), root.clone()).is_some() {
                return Err(format!("two store roots are named {name:?}"));
            }
            store.walk(root, &name)?;
        }
        Ok(store)
    }

    fn walk(&mut self, dir: &Path, rel: &str) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e
                .file_name()
                .into_string()
                .map_err(|n| format!("{n:?} is not UTF-8"))?;
            let path = e.path();
            let ty = e
                .file_type()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let child = format!("{rel}/{name}");
            if ty.is_dir() {
                self.walk(&path, &child)?;
            } else if ty.is_file() && name == "manifest.json" {
                self.captures.insert(rel.to_string(), dir.to_path_buf());
            } else if ty.is_file() && is_manifest(&name) {
                let text = std::fs::read_to_string(&path).map_err(|e| format!("{child}: {e}"))?;
                for (p, h) in parse_manifest(&text, rel, &name)? {
                    let slot = self
                        .listed
                        .entry(p)
                        .or_insert_with(|| Listed::Once(h.clone()));
                    if *slot != Listed::Once(h) {
                        *slot = Listed::Conflict;
                    }
                }
            }
        }
        Ok(())
    }

    /// Count, into `n`, the files under `dir` (a capture's folder, at label
    /// `rel`) that no manifest lists, not descending into another capture.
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
            } else if !(ty.is_file() && manifest_like(&name)) && !self.listed.contains_key(&child) {
                *n += 1;
            }
        }
    }

    /// Every capture's label, in order.
    pub fn captures(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.captures.iter().map(|(l, p)| (l.as_str(), p.as_path()))
    }
}

/// The SHA-256 of a regular file, never following a link.
fn hash(path: &Path) -> Actual {
    match std::fs::symlink_metadata(path) {
        Err(_) => return Actual::Missing,
        Ok(m) if !m.is_file() => return Actual::NotRegular,
        Ok(_) => {}
    }
    let Ok(mut f) = File::open(path) else {
        return Actual::Missing;
    };
    // The path may have become a link between the check and the open: the
    // file opened must be the one checked.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(now), Ok(then)) = (f.metadata(), std::fs::symlink_metadata(path)) else {
            return Actual::Missing;
        };
        if !then.is_file() || (now.dev(), now.ino()) != (then.dev(), then.ino()) {
            return Actual::NotRegular;
        }
    }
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

impl Files for Store {
    fn unlisted(&self, capture: &str) -> usize {
        match self.captures.get(capture) {
            Some(dir) => {
                let mut n = 0;
                self.count_unlisted(dir, capture, &mut n);
                n
            }
            // Not a capture of this store: nothing of it can be listed.
            None => 1,
        }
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
        let listed = self
            .listed
            .get(&format!("{capture}/{file}"))
            .cloned()
            .unwrap_or(Listed::No);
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
