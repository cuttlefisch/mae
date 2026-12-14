//! What pandoc and xelatex are given (ADR-126 D3, D4, D5).
//!
//! Everything from the document goes to pandoc as metadata (`-M`), which
//! pandoc escapes as text. Only checked operator configuration goes as a
//! template variable (`-V`), which the template prints as LaTeX.

use std::path::Path;

use crate::profile::{babel_language, fill, style_package, CopyKind, Document, Profile};
use crate::Failure;

/// The files of one job, relative to its directory.
pub const HTML_FILE: &str = "doc.html";
/// pandoc's tree of the HTML, as read, and after images are rewritten.
pub const READ_FILE: &str = "read.json";
pub const TREE_FILE: &str = "doc.json";
/// The profile's template and style, copied in from their verified bytes.
pub const TEMPLATE_FILE: &str = "template.latex";
pub const TEX_FILE: &str = "doc.tex";
pub const LOG_FILE: &str = "doc.log";
pub const PDF_FILE: &str = "doc.pdf";

/// pandoc's first pass: the HTML to its document tree, which the render
/// rewrites ([`crate::images`]) before any LaTeX is written.
pub fn pandoc_read_args() -> Vec<String> {
    [
        "--sandbox",
        "--from=html",
        "--to=json",
        &format!("--output={READ_FILE}"),
        HTML_FILE,
    ]
    .map(str::to_string)
    .to_vec()
}

/// pandoc's second pass: the rewritten tree to LaTeX through the profile's
/// template, copied into the job.
pub fn pandoc_args(doc: &Document, profile: &Profile) -> Result<Vec<String>, Failure> {
    let language = babel_language(&doc.language).ok_or_else(|| {
        Failure::config(format!(
            "no hyphenation is configured for {:?}",
            doc.language
        ))
    })?;
    let style = style_package(&profile.style.path).map_err(Failure::config)?;
    let f = &profile.furniture;
    let pattern = |p: Option<&String>| p.map(|p| fill(p, doc)).unwrap_or_default();
    let draft = doc.copy == CopyKind::Draft;
    let meta = [
        ("title", doc.title.clone()),
        ("header-left", pattern(f.header_left.as_ref())),
        ("header-right", pattern(f.header_right.as_ref())),
        ("footer-left", pattern(f.footer_left.get(&doc.copy))),
        (
            "draft-mark",
            match draft {
                true => pattern(f.draft_mark.get(&doc.language)),
                false => String::new(),
            },
        ),
    ];
    let vars = [
        (
            "fonts",
            Some(profile.fonts.dir.to_string_lossy().into_owned()),
        ),
        ("style", Some(style)),
        ("size", Some(profile.size.clone())),
        ("geometry", Some(profile.geometry.clone())),
        ("language", Some(language.to_string())),
        ("draft", draft.then(|| "true".to_string())),
    ];
    let mut out = vec![
        "--sandbox".to_string(),
        "--from=json".to_string(),
        "--to=latex".to_string(),
        "--no-highlight".to_string(),
        format!("--template={TEMPLATE_FILE}"),
    ];
    for (k, v) in meta.iter().filter(|(_, v)| !v.is_empty()) {
        out.extend(["-M".to_string(), format!("{k}={v}")]);
    }
    for (k, v) in vars.iter().filter_map(|(k, v)| v.as_ref().map(|v| (k, v))) {
        out.extend(["-V".to_string(), format!("{k}={v}")]);
    }
    out.extend([format!("--output={TEX_FILE}"), TREE_FILE.to_string()]);
    Ok(out)
}

/// xelatex's arguments. It runs twice, for references and page totals.
pub const XELATEX_ARGS: &[&str] = &[
    "-no-shell-escape",
    "-interaction=nonstopmode",
    "-halt-on-error",
    TEX_FILE,
];

/// The environment both engines run in, and nothing else of the caller's:
/// - dates fixed to the revision's (D5);
/// - TeX's own file restrictions, as defence in depth (D4);
/// - every cache and `HOME` inside the job directory (D4), so nothing is
///   written outside it and no state carries from one job to the next.
pub fn engine_env(
    epoch: i64,
    job_dir: &Path,
    path: &str,
) -> Result<Vec<(String, String)>, Failure> {
    if epoch < 0 {
        return Err(Failure::config("the revision's time is negative"));
    }
    let job = job_dir.to_string_lossy();
    let cache = format!("{job}/.cache");
    Ok([
        ("PATH", path.to_string()),
        ("HOME", job.to_string()),
        ("SOURCE_DATE_EPOCH", epoch.to_string()),
        ("FORCE_SOURCE_DATE", "1".to_string()),
        ("TZ", "UTC".to_string()),
        ("LC_ALL", "C.UTF-8".to_string()),
        ("shell_escape", "f".to_string()),
        ("openin_any", "p".to_string()),
        ("openout_any", "p".to_string()),
        ("TEXMFVAR", format!("{cache}/texmf-var")),
        ("TEXMFCACHE", format!("{cache}/texmf-cache")),
        ("XDG_CACHE_HOME", cache),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect())
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
