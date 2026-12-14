//! The document's defects, read from what the engines wrote (ADR-126 D6).
//! Each is a [`Refusal`]: the PDF is not produced.

use crate::profile::babel_language;
use crate::Refusal;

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

/// Defects in xelatex's log:
/// - the worst line overflowing the margin by more than `max_overfull_pt`,
///   with its source line;
/// - babel reporting no hyphenation patterns for the document's language.
pub fn check_log(log: &str, language: &str, max_overfull_pt: f64) -> Vec<Refusal> {
    let mut out = Vec::new();
    if let Some((pt, line)) = worst_overfull(log).filter(|(pt, _)| *pt > max_overfull_pt) {
        out.push(Refusal::Overfull { line, pt });
    }
    if let Some(name) = babel_language(language) {
        if missing_hyphenation(log, name) {
            out.push(Refusal::Hyphenation {
                language: language.to_string(),
            });
        }
    }
    out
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

const NO_PATTERNS: &str = "no hyphenation patterns were preloaded for";

/// babel's warning names the language within a few lines of its start.
fn missing_hyphenation(log: &str, babel_name: &str) -> bool {
    let lower = log.to_ascii_lowercase();
    let wanted = format!("the language `{babel_name}");
    let bare = format!("the language {babel_name}");
    lower.match_indices(NO_PATTERNS).any(|(at, _)| {
        let tail = &lower[at + NO_PATTERNS.len()..];
        let window = &tail[..floor_char_boundary(tail, 120)];
        window.contains(&wanted) || window.contains(&bare)
    })
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    let mut i = max.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
