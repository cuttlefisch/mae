//! The document's defects, read from what the engines wrote (ADR-126 D6).
//! Each is a [`Refusal`]: the PDF is not produced.

use crate::profile::babel_language;
use crate::{Failure, Refusal};

/// At most this many placeholders are reported; one is enough to refuse.
pub const MAX_REPORTED: usize = 20;

/// Defects in the LaTeX pandoc wrote, which is what is printed (titles and
/// captions included):
/// - a `[WORD:` placeholder, unless the copy is a draft. pandoc writes a `[`
///   that LaTeX would read otherwise as `{[}`, so both forms count. `WORD` is
///   an uppercase letter and at least one more of `A-Z0-9_-`; a `[` right
///   after another `[` (an Org link) is not one.
/// - an `\href` with no target.
pub fn check_tex(tex: &str, draft: bool) -> Vec<Refusal> {
    let mut out: Vec<Refusal> = match draft {
        true => Vec::new(),
        false => placeholders(tex)
            .take(MAX_REPORTED)
            .map(|w| Refusal::Placeholder {
                text: w.to_string(),
            })
            .collect(),
    };
    if tex.contains("\\href{}") {
        out.push(Refusal::EmptyLink);
    }
    out
}

fn placeholders(tex: &str) -> impl Iterator<Item = &str> {
    let b = tex.as_bytes();
    (0..b.len()).filter_map(move |i| {
        let start = match () {
            _ if b[i..].starts_with(b"{[}") => i + 3,
            _ if b[i] == b'[' => i + 1,
            _ => return None,
        };
        if i > 0 && b[i - 1] == b'[' {
            return None;
        }
        let word = b[start..]
            .iter()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b"_-".contains(c))
            .count();
        let first_upper = b.get(start).is_some_and(u8::is_ascii_uppercase);
        let colon = b.get(start + word) == Some(&b':');
        (first_upper && word >= 2 && colon).then(|| &tex[start..start + word])
    })
}

/// The worst line in xelatex's log overflowing the margin by more than
/// `max_overfull_pt`, with its source line.
pub fn check_log(log: &str, max_overfull_pt: f64) -> Vec<Refusal> {
    worst_overfull(log)
        .filter(|(pt, _)| *pt > max_overfull_pt)
        .map(|(pt, line)| Refusal::Overfull { line, pt })
        .into_iter()
        .collect()
}

const OVERFULL: &str = "Overfull \\hbox (";

fn worst_overfull(log: &str) -> Option<(f64, Option<u32>)> {
    let mut worst: Option<(f64, Option<u32>)> = None;
    for (at, _) in log.match_indices(OVERFULL) {
        let rest = &log[at + OVERFULL.len()..];
        let Some(pt) = rest
            .split_once("pt too wide)")
            .and_then(|(n, _)| n.parse::<f64>().ok())
            .filter(|n| n.is_finite())
        else {
            continue;
        };
        let line_text = rest.split('\n').next().unwrap_or("");
        let line = line_text
            .split_once("at lines ")
            .and_then(|(_, n)| n.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|n| n.parse().ok());
        if worst.is_none_or(|(w, _)| pt > w) {
            worst = Some((pt, line));
        }
    }
    worst
}

/// The line a profile's template must print once babel is loaded, so the
/// render can see which hyphenation rules are in force (inside
/// `\makeatletter`…`\makeatother` where `@` is not a letter):
///
/// ```latex
/// \typeout{mae-render-hyphenation:\ifnum\language=\l@english english\else own\fi}
/// ```
///
/// A positive marker, because babel's absence of a warning proves nothing:
/// loaded with `provide=*`, a language without patterns falls back to
/// English rules and logs only an informational line. (`\l@<lang>`
/// existing proves nothing either: babel aliases it to `\l@english`.)
///
/// Measured with xelatex and babel `provide=*` on TeX Live 2026: English
/// prints `english`, Spanish `own`, and Catalan, with no Catalan patterns
/// installed, `english`, with no warning in the log.
pub const HYPHENATION_MARKER: &str = "mae-render-hyphenation:";

/// The document's language is hyphenated by its own rules. Fails closed:
/// - no marker in the log is a template that does not meet the contract;
/// - English rules for any other language are missing patterns in the image.
///
/// Both are the operator's to fix (exit 3), not the author's.
pub fn check_hyphenation(log: &str, language: &str) -> Result<(), Failure> {
    let fail = |found: Option<&str>| Failure::Hyphenation {
        language: language.to_string(),
        found: found.map(str::to_string),
    };
    let english = babel_language(language) == Some("english");
    let mut seen = false;
    for line in log.lines() {
        let Some(rules) = line.trim().strip_prefix(HYPHENATION_MARKER) else {
            continue;
        };
        seen = true;
        match rules.trim() {
            "own" => {}
            "english" if english => {}
            other => return Err(fail(Some(other))),
        }
    }
    match seen {
        true => Ok(()),
        false => Err(fail(None)),
    }
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
