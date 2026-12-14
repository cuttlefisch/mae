//! The `[export]` configuration (ADR-126 D2): named profiles, every value an
//! operator gives checked against a grammar before it can reach TeX (D3).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Failure;

/// The `[export]` section: named profiles and the one a request without a
/// profile gets.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportConfig {
    pub default_profile: String,
    pub profiles: BTreeMap<String, Profile>,
    pub sandbox: crate::sandbox::SandboxConfig,
}

/// A file the render reads, named with the SHA-256 it must have.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pinned {
    pub path: PathBuf,
    pub sha256: String,
}

/// One way of printing a document: its template, style, fonts, page and
/// furniture.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// The engine (ADR-126 D9). TeX is the only one; a profile naming any
    /// other is refused as configuration, not rendered with TeX.
    #[serde(default)]
    pub engine: Engine,
    /// The pandoc template.
    pub template: Pinned,
    /// The style package, a `.sty` the template loads by name.
    pub style: Pinned,
    /// Static fonts: a directory holding exactly the files its `SHA256SUMS`
    /// lists, and that manifest's own hash ([`crate::pins::verify_fonts`]).
    pub fonts: Fonts,
    /// The body font size, as `11pt`.
    pub size: String,
    /// The `geometry` package's options, as `a4paper,margin=2cm`.
    pub geometry: String,
    /// The most a line may overflow the margin, in points (D6).
    #[serde(default = "default_max_overfull_pt")]
    pub max_overfull_pt: f64,
    #[serde(default)]
    pub furniture: Furniture,
    #[serde(default)]
    pub limits: Limits,
}

/// What turns the document into a PDF (D9).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// pandoc to LaTeX, then xelatex.
    #[default]
    Tex,
}

fn default_max_overfull_pt() -> f64 {
    3.0
}

/// The fonts directory and the hash of its manifest.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    pub dir: PathBuf,
    pub manifest_sha256: String,
}

/// Sizes past which the document is refused (ADR-126 D6).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// The input HTML. The default is the daemon's largest node body
    /// (`DEFAULT_MAX_BODY_BYTES`, 10 MiB): a revision it serves, it prints.
    pub max_html_bytes: u64,
    /// All the revision's attachments together.
    pub max_attachments_bytes: u64,
    /// The PDF produced.
    pub max_pdf_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_html_bytes: 10 << 20,
            max_attachments_bytes: 100 << 20,
            max_pdf_bytes: 100 << 20,
        }
    }
}

/// Header and footer texts, as `{field}` patterns over the document's fields.
#[derive(Debug, Clone, Default, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Furniture {
    pub header_left: Option<String>,
    pub header_right: Option<String>,
    /// The footer, per copy kind.
    #[serde(default)]
    pub footer_left: BTreeMap<CopyKind, String>,
    /// The mark on every page of a draft, per language code.
    #[serde(default)]
    pub draft_mark: BTreeMap<String, String>,
}

/// Which copy is printed. What each says on the page is the profile's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CopyKind {
    Uncontrolled,
    ForSignature,
    Draft,
}

/// What is known about the document being printed.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub title: String,
    /// Named fields the furniture may use, as `{code}`.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    pub copy: CopyKind,
    /// A language code with hyphenation the render checks ([`babel_language`]).
    pub language: String,
    /// The frozen revision's time, in seconds (`SOURCE_DATE_EPOCH`).
    pub epoch: i64,
    pub profile: Option<String>,
}

/// The language names babel reports, for the codes the render accepts. A
/// code not here is refused rather than printed without its hyphenation.
pub fn babel_language(code: &str) -> Option<&'static str> {
    Some(match code {
        "en" => "english",
        "es" => "spanish",
        "ca" => "catalan",
        "fr" => "french",
        "de" => "german",
        "it" => "italian",
        "pt" => "portuguese",
        _ => return None,
    })
}

impl ExportConfig {
    /// The profile `doc` asks for, or the default; checked (D3).
    pub fn profile_for(&self, doc: &Document) -> Result<&Profile, Failure> {
        let name = doc.profile.as_deref().unwrap_or(&self.default_profile);
        let p = self
            .profiles
            .get(name)
            .ok_or_else(|| Failure::config(format!("no page profile {name:?} in [export]")))?;
        p.check(name)?;
        Ok(p)
    }
}

impl Profile {
    /// Every value that goes to TeX as a variable has the expected form.
    pub fn check(&self, name: &str) -> Result<(), Failure> {
        let bad = |what: &str| Err(Failure::config(format!("profile {name:?}: {what}")));
        if !is_size(&self.size) {
            return bad("size is not like 11pt");
        }
        if !is_geometry(&self.geometry) {
            return bad("geometry is not a list of key or key=length");
        }
        if !is_safe_path(&self.fonts.dir.to_string_lossy()) {
            return bad("fonts.dir is not a plain absolute path");
        }
        style_package(&self.style.path)
            .map_err(|e| Failure::config(format!("profile {name:?}: {e}")))?;
        if !(self.max_overfull_pt.is_finite() && self.max_overfull_pt >= 0.0) {
            return bad("max_overfull_pt is not a non-negative number");
        }
        Ok(())
    }
}

/// `\d{1,2}pt`.
pub fn is_size(s: &str) -> bool {
    let Some(n) = s.strip_suffix("pt") else {
        return false;
    };
    (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())
}

/// A comma-separated list of `key` or `key=<number><mm|cm|pt|in>`, keys of
/// lowercase letters and digits.
pub fn is_geometry(s: &str) -> bool {
    !s.is_empty() && s.split(',').all(is_geometry_item)
}

fn is_geometry_item(item: &str) -> bool {
    let (key, value) = match item.split_once('=') {
        Some((k, v)) => (k, Some(v)),
        None => (item, None),
    };
    let key_ok = !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    key_ok && value.is_none_or(is_length)
}

fn is_length(v: &str) -> bool {
    let Some(n) = ["mm", "cm", "pt", "in"]
        .iter()
        .find_map(|u| v.strip_suffix(u))
    else {
        return false;
    };
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// An absolute path TeX reads as written: `/` then letters, digits, `.`,
/// `_`, `-` and `/` only.
pub fn is_safe_path(s: &str) -> bool {
    s.starts_with('/')
        && s.len() > 1
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

/// The package name of a style file: its file name without `.sty`, letters,
/// digits and `-` only, from a plain absolute path.
pub fn style_package(path: &std::path::Path) -> Result<String, String> {
    let s = path.to_string_lossy();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = name.strip_suffix(".sty").unwrap_or("");
    let ok = is_safe_path(&s)
        && (1..=64).contains(&stem.len())
        && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    match ok {
        true => Ok(stem.to_string()),
        false => Err("the style must be a .sty file with a simple name at a plain path".into()),
    }
}

/// `pattern` with each `{field}` replaced by the document's field of that
/// name (or `{title}` by its title); a field it does not have is empty.
pub fn fill(pattern: &str, doc: &Document) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}').map(|close| (&after[..close], close)) {
            Some((name, close)) if is_field_name(name) => {
                out.push_str(field(doc, name));
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn is_field_name(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn field<'a>(doc: &'a Document, name: &str) -> &'a str {
    match name {
        "title" => &doc.title,
        _ => doc.fields.get(name).map_or("", String::as_str),
    }
}

#[cfg(test)]
#[path = "profile_tests.rs"]
pub(crate) mod tests;
