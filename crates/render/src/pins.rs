//! Every file the render reads is the file the configuration names
//! (ADR-126 D2, D1): pinned files by their hash, the fonts directory by its
//! pinned manifest, and attachments by the hash that is their name.
//!
//! A mismatch is the operator's side (exit 3), except an attachment, which
//! comes with the revision: its mismatch is the same failure, since a client
//! that hands over the wrong bytes is not the document's author.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::profile::{Fonts, Pinned};
use crate::Failure;

/// The manifest's name inside a fonts directory.
pub const FONTS_MANIFEST: &str = "SHA256SUMS";

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn mismatch(path: &Path) -> Failure {
    Failure::PinMismatch {
        path: path.display().to_string(),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, Failure> {
    fs::read(path).map_err(|e| Failure::config(format!("{}: {e}", path.display())))
}

/// A 64-character lowercase hex digest.
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The file has the hash its pin names; returns the bytes that were
/// checked, so what is used is what was hashed.
pub fn verify_pinned(pin: &Pinned) -> Result<Vec<u8>, Failure> {
    if !is_sha256(&pin.sha256) {
        return Err(Failure::config(format!(
            "{}: the pin is not a lowercase SHA-256",
            pin.path.display()
        )));
    }
    let bytes = read(&pin.path)?;
    match sha256_hex(&bytes) == pin.sha256 {
        true => Ok(bytes),
        false => Err(mismatch(&pin.path)),
    }
}

/// A manifest in `sha256sum` form: `<hash>  <name>` per line (`*` before the
/// name, binary mode, is accepted). Names are flat: no `/`, no `..`, no
/// leading `.`, and each once.
pub fn parse_manifest(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let bad = |what: &str| Err(format!("manifest line {}: {what}", i + 1));
        let Some((hash, rest)) = line.split_once(' ') else {
            return bad("not `<hash>  <name>`");
        };
        let name = match rest.strip_prefix(' ').or_else(|| rest.strip_prefix('*')) {
            Some(n) => n,
            None => return bad("not `<hash>  <name>`"),
        };
        if !is_sha256(hash) {
            return bad("not a lowercase SHA-256");
        }
        if name.is_empty() || name.starts_with('.') || name.contains('/') || name.contains('\\') {
            return bad("a name must be flat");
        }
        if name == FONTS_MANIFEST {
            return bad("the manifest cannot list itself");
        }
        if out.insert(name.to_string(), hash.to_string()).is_some() {
            return bad("a name listed twice");
        }
    }
    match out.is_empty() {
        true => Err("the manifest lists no fonts".into()),
        false => Ok(out),
    }
}

/// The fonts directory holds exactly the files its pinned manifest lists,
/// each with its listed hash: no more (an unpinned font the engine could
/// reach), no fewer, and nothing that is not a regular file.
pub fn verify_fonts(fonts: &Fonts) -> Result<(), Failure> {
    let manifest_path = fonts.dir.join(FONTS_MANIFEST);
    let manifest = verify_pinned(&Pinned {
        path: manifest_path,
        sha256: fonts.manifest_sha256.clone(),
    })?;
    let text = String::from_utf8(manifest)
        .map_err(|_| Failure::config("the fonts manifest is not UTF-8"))?;
    let listed = parse_manifest(&text).map_err(Failure::config)?;
    let entries = fs::read_dir(&fonts.dir)
        .map_err(|e| Failure::config(format!("{}: {e}", fonts.dir.display())))?;
    let mut seen = 0usize;
    for entry in entries {
        let entry = entry.map_err(|e| Failure::config(e.to_string()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == FONTS_MANIFEST {
            continue;
        }
        let path = entry.path();
        let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
        let Some(want) = listed.get(&name).filter(|_| is_file) else {
            return Err(mismatch(&path));
        };
        if &sha256_hex(&read(&path)?) != want {
            return Err(mismatch(&path));
        }
        seen += 1;
    }
    match seen == listed.len() {
        true => Ok(()),
        false => Err(Failure::config(
            "the fonts directory lacks a file its manifest lists",
        )),
    }
}

/// The attachments directory: every entry a regular file named by the
/// SHA-256 of its bytes. Returns each name (the hash an `<img>` may name)
/// with its printable image type, if it is one ([`crate::images::sniff`]),
/// and the total size.
pub type Attachments = BTreeMap<String, Option<String>>;

/// Reading stops at the first file that takes the total past `max`: the
/// total returned is then over `max`, and nothing past it was read.
pub fn verify_attachments(dir: &Path, max: u64) -> Result<(Attachments, u64), Failure> {
    let entries =
        fs::read_dir(dir).map_err(|e| Failure::config(format!("{}: {e}", dir.display())))?;
    let mut out = BTreeMap::new();
    let mut total = 0u64;
    for entry in entries {
        let entry = entry.map_err(|e| Failure::config(e.to_string()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
        if !is_file || !is_sha256(&name) {
            return Err(mismatch(&path));
        }
        let len = entry
            .metadata()
            .map_err(|e| Failure::config(e.to_string()))?
            .len();
        if total.saturating_add(len) > max {
            return Ok((out, total.saturating_add(len)));
        }
        let bytes = read(&path)?;
        if sha256_hex(&bytes) != name {
            return Err(mismatch(&path));
        }
        total += bytes.len() as u64;
        out.insert(name, crate::images::sniff(&bytes).map(str::to_string));
    }
    Ok((out, total))
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
