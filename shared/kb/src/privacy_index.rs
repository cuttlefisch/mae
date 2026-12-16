//! Finds a private note's text inside any outgoing text, whatever produced it.
//!
//! The guard at an exit (an MCP tool result, for a start) asks one question of
//! the text about to leave: does it carry a private note? It does not trust
//! the tool that produced it to have filtered, so a new tool, a raw query, a
//! file read or a shell command that prints a private file are all covered.
//!
//! What counts as carrying a note, after both sides are normalized the same
//! way ([`normalize`]: lower case, JSON escapes undone, whitespace runs
//! collapsed):
//! - its id (when at least [`MIN_ID`] characters, so `n:a` in a test does not
//!   match every text with an `n:a` in it);
//! - its title or an alias (at least [`MIN_PHRASE`] characters);
//! - a body or continuation shorter than [`WINDOW_RUN`]: the whole of it (at
//!   least [`MIN_PHRASE`]). One of 32 to 46 characters has fewer windows
//!   than [`MIN_SHINGLES`], so it would never be found by its windows;
//! - a longer one: [`MIN_SHINGLES`] of its [`SHINGLE`]-character windows,
//!   which a run of 47 characters of it carries. A phrase shorter than that
//!   which a private note shares with a public one (a template line) does
//!   not withhold the public one; longer shared boilerplate does, which
//!   fails closed. A search snippet is longer than that.
//!
//! @ai-caution: [security] This is the backstop, not the filter: tools that
//! can drop a private node from their results should, so that a whole result
//! is rarely withheld. Matching is on normalized text, so a reformatting the
//! normalization does not undo (HTML escaping, a translation, a summary by a
//! local model) is not caught. Stated in the design's "does not do".

use aho_corasick::AhoCorasick;
use std::collections::{HashMap, HashSet};

/// Characters in a body window.
pub const SHINGLE: usize = 32;
/// Windows of one body an output must carry to count as carrying it: a run
/// of `SHINGLE + MIN_SHINGLES - 1` = 47 characters.
pub const MIN_SHINGLES: usize = 16;
/// The run of characters [`MIN_SHINGLES`] windows span: a body shorter than
/// this is matched whole, as a phrase.
pub const WINDOW_RUN: usize = SHINGLE + MIN_SHINGLES - 1;
/// The shortest id matched.
pub const MIN_ID: usize = 8;
/// The shortest title, alias or short body matched.
pub const MIN_PHRASE: usize = 12;

/// The text of private notes, indexed for [`PrivateIndex::carried`].
#[derive(Debug, Default)]
pub struct PrivateIndex {
    ids: Vec<String>,
    /// Ids, titles, aliases and short bodies; `phrase_owner[i]` is the note.
    phrases: Option<AhoCorasick>,
    phrase_owner: Vec<usize>,
    /// Window hash -> the notes whose bodies hold it.
    shingles: HashMap<u64, Vec<u32>>,
}

/// One private note's text, as [`PrivateIndex::build`] takes it.
pub struct NoteText<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub aliases: &'a [String],
    pub texts: [&'a str; 2],
}

impl PrivateIndex {
    pub fn build<'a>(notes: impl IntoIterator<Item = NoteText<'a>>) -> Self {
        let mut ids = Vec::new();
        let mut phrases: Vec<String> = Vec::new();
        let mut phrase_owner = Vec::new();
        let mut shingles: HashMap<u64, Vec<u32>> = HashMap::new();
        for (i, n) in notes.into_iter().enumerate() {
            ids.push(n.id.to_string());
            let mut phrase = |p: String, min: usize| {
                if p.chars().count() >= min {
                    phrases.push(p);
                    phrase_owner.push(i);
                }
            };
            phrase(normalize(n.id), MIN_ID);
            phrase(normalize(n.title), MIN_PHRASE);
            for a in n.aliases {
                phrase(normalize(a), MIN_PHRASE);
            }
            for text in n.texts {
                let t: Vec<char> = normalize(text).chars().collect();
                if t.len() < WINDOW_RUN {
                    phrase(t.into_iter().collect(), MIN_PHRASE);
                    continue;
                }
                for h in window_hashes(&t) {
                    let owners = shingles.entry(h).or_default();
                    if owners.last() != Some(&(i as u32)) {
                        owners.push(i as u32);
                    }
                }
            }
        }
        let built = (!phrases.is_empty())
            .then(|| AhoCorasick::new(&phrases).expect("plain literal patterns"));
        Self {
            ids,
            phrases: built,
            phrase_owner,
            shingles,
        }
    }

    /// How many notes the index holds.
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The ids of the private notes `text` carries, sorted.
    pub fn carried(&self, text: &str) -> Vec<String> {
        if self.ids.is_empty() {
            return Vec::new();
        }
        let norm = normalize(text);
        let mut hit: HashSet<usize> = HashSet::new();
        if let Some(ac) = &self.phrases {
            for m in ac.find_overlapping_iter(&norm) {
                hit.insert(self.phrase_owner[m.pattern().as_usize()]);
            }
        }
        if !self.shingles.is_empty() {
            let chars: Vec<char> = norm.chars().collect();
            let mut windows: HashMap<u32, HashSet<u64>> = HashMap::new();
            for h in window_hashes(&chars) {
                if let Some(owners) = self.shingles.get(&h) {
                    for &o in owners {
                        windows.entry(o).or_default().insert(h);
                    }
                }
            }
            hit.extend(
                windows
                    .into_iter()
                    .filter(|(_, w)| w.len() >= MIN_SHINGLES)
                    .map(|(o, _)| o as usize),
            );
        }
        let mut out: Vec<String> = hit.into_iter().map(|i| self.ids[i].clone()).collect();
        out.sort();
        out
    }
}

/// Lower case, JSON string escapes undone (`\n`, `\t`, `\r` become space;
/// `\"`, `\\`, `\/` their character), and every whitespace run one space,
/// trimmed. Applied to both the notes and the text searched, so a body that
/// reaches a client inside a JSON string matches as it was written.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut space = true; // trims leading whitespace
    while let Some(c) = chars.next() {
        let c = match c {
            '\\' => match chars.peek().copied() {
                Some('n' | 't' | 'r') => {
                    chars.next();
                    ' '
                }
                Some(e @ ('"' | '\\' | '/')) => {
                    chars.next();
                    e
                }
                _ => c,
            },
            c => c,
        };
        if c.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.extend(c.to_lowercase());
            space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// The hash of every [`SHINGLE`]-character window, by a rolling polynomial
/// hash, so a long output costs one pass.
fn window_hashes(chars: &[char]) -> impl Iterator<Item = u64> + '_ {
    const B: u64 = 1_000_003;
    let top = (1..SHINGLE).fold(1u64, |p, _| p.wrapping_mul(B));
    let mut h = 0u64;
    let mut i = 0usize;
    std::iter::from_fn(move || loop {
        if i >= chars.len() {
            return None;
        }
        if i >= SHINGLE {
            h = h.wrapping_sub((chars[i - SHINGLE] as u64).wrapping_mul(top));
        }
        h = h.wrapping_mul(B).wrapping_add(chars[i] as u64);
        i += 1;
        if i >= SHINGLE {
            return Some(h);
        }
    })
}

#[cfg(test)]
#[path = "privacy_index_tests.rs"]
mod tests;
