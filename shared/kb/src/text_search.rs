//! The rules of a KB text search (`kb/query.search`), as pure functions: what
//! a query means, what of a page is searched, how text folds, which pages
//! match, in what order, and where the first match in a body is.
//! `docs/verification/fixtures/search/search.json` is their source of truth.
//!
//! - **Text.** A page's title, and its body's search text as mae-org renders
//!   it ([`mae_org::text`]): link descriptions but no targets, a web link
//!   without one as the URL the page shows, no drawers, keywords or comments,
//!   footnotes and source blocks included, entities decoded, markup removed.
//! - **Folding.** NFD, full Unicode case folding ([`mae_sync::portable_name::fold_key`]),
//!   every nonspacing mark (`Mn`) removed, NFC. So `arbol` = `árbol` =
//!   `ÁRBOL`, `nino` = `niño`, `strasse` = `straße`. Any run of whitespace is
//!   one space. Text folds one character at a time, so a match maps back to
//!   the text it came from.
//! - **Query.** Text between a pair of double quotes is one phrase; the rest
//!   splits on whitespace into words; an unpaired quote is ignored; empty
//!   terms are dropped. A word written `#name` is a tag term. No terms
//!   matches nothing.
//! - **Match.** Every text term is a substring of the folded title or of the
//!   folded body text (each term within one of them), and every tag term
//!   names one of the page's tags, folded.
//! - **Order.** The query's text terms, folded and joined by one space, are
//!   the whole query. Tier 1: the folded, trimmed title equals it; 2: starts
//!   with it; 3: holds every text term; 4: the rest. Within a tier, by folded
//!   title, then id.

use std::cmp::Ordering;

use icu_properties::props::GeneralCategory;
use icu_properties::CodePointMapData;
use unicode_normalization::UnicodeNormalization;

/// One term of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// A word or a quoted phrase, folded.
    Text(String),
    /// `#name`: the page has a tag that folds to `name` folded.
    Tag(String),
}

/// A parsed query: its terms, in the order written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub terms: Vec<Term>,
}

impl Query {
    /// `q` read by the rules above.
    pub fn parse(q: &str) -> Query {
        fn words(w: &str, terms: &mut Vec<Term>) {
            for part in w.split_whitespace() {
                match part.strip_prefix('#') {
                    Some(tag) => {
                        let t = fold(tag);
                        if !t.is_empty() {
                            terms.push(Term::Tag(t));
                        }
                    }
                    None => terms.push(Term::Text(fold(part))),
                }
            }
        }
        let mut terms = Vec::new();
        // Quotes pair from the left; an unpaired last one is ignored.
        let pieces: Vec<&str> = q.split('"').collect();
        let paired = if pieces.len().is_multiple_of(2) {
            pieces.len() - 1
        } else {
            pieces.len()
        };
        for (i, piece) in pieces.iter().enumerate() {
            if i % 2 == 1 && i < paired {
                let phrase = fold(piece);
                if !phrase.trim().is_empty() {
                    terms.push(Term::Text(phrase.trim().to_string()));
                }
            } else {
                words(piece, &mut terms);
            }
        }
        terms.retain(|t| !matches!(t, Term::Text(s) if s.is_empty()));
        Query { terms }
    }

    /// The folded text terms.
    pub fn text_terms(&self) -> impl Iterator<Item = &str> {
        self.terms.iter().filter_map(|t| match t {
            Term::Text(s) => Some(s.as_str()),
            Term::Tag(_) => None,
        })
    }

    /// The folded tag terms.
    pub fn tag_terms(&self) -> impl Iterator<Item = &str> {
        self.terms.iter().filter_map(|t| match t {
            Term::Tag(s) => Some(s.as_str()),
            Term::Text(_) => None,
        })
    }

    /// The whole query: its text terms joined by one space.
    pub fn whole(&self) -> String {
        self.text_terms().collect::<Vec<_>>().join(" ")
    }
}

/// `c` folded: NFD, full case folding, nonspacing marks removed, NFC.
fn fold_char(c: char, out: &mut String) {
    // ASCII folds to its lowercase and has no marks.
    if c.is_ascii() {
        return out.push(c.to_ascii_lowercase());
    }
    let gc = CodePointMapData::<GeneralCategory>::new();
    let folded = mae_sync::portable_name::fold_key(c.encode_utf8(&mut [0; 4]));
    let kept: String = folded
        .nfd()
        .filter(|&m| gc.get(m) != GeneralCategory::NonspacingMark)
        .collect();
    out.extend(kept.nfc());
}

/// `s` folded, whitespace runs as one space.
pub fn fold(s: &str) -> String {
    Folded::of(s).text
}

/// Text folded one character at a time, with where each folded character
/// came from: `from[i]` is the index, in the NFC text's characters, of the
/// character folded character `i` belongs to.
#[derive(Debug, Clone, Default)]
pub struct Folded {
    /// The text in NFC.
    pub original: Vec<char>,
    /// The folded text.
    pub text: String,
    /// Per folded character (not byte), its original character's index.
    from: Vec<usize>,
}

impl Folded {
    pub fn of(s: &str) -> Folded {
        let original: Vec<char> = s.nfc().collect();
        let mut text = String::with_capacity(s.len());
        let mut from = Vec::with_capacity(original.len());
        let mut in_space = false;
        for (i, &c) in original.iter().enumerate() {
            if c.is_whitespace() {
                if !in_space {
                    text.push(' ');
                    from.push(i);
                }
                in_space = true;
                continue;
            }
            in_space = false;
            let before = text.len();
            fold_char(c, &mut text);
            let added = text[before..].chars().count();
            from.extend(std::iter::repeat_n(i, added));
        }
        Folded {
            original,
            text,
            from,
        }
    }

    /// The original text (NFC) a folded byte range `[start, end)` came from.
    pub fn original_of(&self, start: usize, end: usize) -> String {
        let (s, e) = (self.char_index(start), self.char_index(end));
        if s >= e || e > self.from.len() {
            return String::new();
        }
        let (a, b) = (self.from[s], self.from[e - 1]);
        self.original[a..=b].iter().collect()
    }

    /// The original character range a folded byte range covers.
    pub fn original_range(&self, start: usize, end: usize) -> (usize, usize) {
        let (s, e) = (self.char_index(start), self.char_index(end));
        if s >= e || e > self.from.len() {
            return (0, 0);
        }
        (self.from[s], self.from[e - 1] + 1)
    }

    fn char_index(&self, byte: usize) -> usize {
        self.text[..byte].chars().count()
    }
}

/// What matching and ranking read of a page: its folded title, body text
/// and tags. Small enough to keep for a whole KB; built once per content.
#[derive(Debug, Clone, Default)]
pub struct Indexed {
    /// The folded title, trimmed.
    pub title_key: String,
    /// The body's search text, folded.
    pub body_key: String,
    /// The page's tags, folded.
    pub tags: Vec<String>,
}

impl Indexed {
    /// `title`, `body` (org source) and `tags` read by the rules above.
    pub fn new(title: &str, body_org: &str, tags: &[String]) -> Indexed {
        Indexed::with_body_key(title, fold(&body_text(body_org)), tags)
    }

    fn with_body_key(title: &str, body_key: String, tags: &[String]) -> Indexed {
        Indexed {
            title_key: fold(title).trim().to_string(),
            body_key,
            tags: tags.iter().map(|t| fold(t)).collect(),
        }
    }

    /// Bytes this index holds, for a cache's bound: its text, and a
    /// fixed allowance for the allocations around it (the entry, the
    /// strings' and the vector's headers, a map slot), so many small pages
    /// cannot hold far more than the bound counts.
    pub fn weight(&self) -> usize {
        const PER_ENTRY: usize = 256;
        const PER_TAG: usize = 32;
        PER_ENTRY + PER_TAG * self.tags.len() + self.text_bytes()
    }

    fn text_bytes(&self) -> usize {
        self.title_key.len()
            + self.body_key.len()
            + self.tags.iter().map(String::len).sum::<usize>()
    }

    /// Whether every term of `q` matches, and `q` has a term.
    pub fn matches(&self, q: &Query) -> bool {
        !q.terms.is_empty()
            && q.terms.iter().all(|t| match t {
                Term::Text(s) => self.title_key.contains(s) || self.body_key.contains(s),
                Term::Tag(s) => self.tags.iter().any(|t| t == s),
            })
    }

    /// The tier of a matching page (1 best, 4 rest).
    pub fn tier(&self, q: &Query) -> u8 {
        let whole = q.whole();
        let mut text = q.text_terms().peekable();
        if text.peek().is_none() {
            return 4;
        }
        if self.title_key == whole {
            1
        } else if self.title_key.starts_with(&whole) {
            2
        } else if text.all(|t| self.title_key.contains(t)) {
            3
        } else {
            4
        }
    }
}

/// A page as the search reads it: its index, and its body text with the map
/// back to it, for the excerpt.
#[derive(Debug, Clone)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub index: Indexed,
    /// The body's search text, folded, with its map back.
    pub body: Folded,
}

impl Page {
    /// `id`, `title`, `body` (org source) and `tags` read by the rules above.
    pub fn new(id: &str, title: &str, body_org: &str, tags: &[String]) -> Page {
        let body = Folded::of(&body_text(body_org));
        Page {
            id: id.to_string(),
            title: title.to_string(),
            index: Indexed::with_body_key(title, body.text.clone(), tags),
            body,
        }
    }

    /// Whether every term of `q` matches, and `q` has a term.
    pub fn matches(&self, q: &Query) -> bool {
        self.index.matches(q)
    }

    /// The tier of a matching page (1 best, 4 rest).
    pub fn tier(&self, q: &Query) -> u8 {
        self.index.tier(q)
    }

    /// The first match in the body: of the text terms found in it, the
    /// longest by folded length, at its earliest occurrence, the earliest
    /// among terms of that length. As the folded byte range of the body.
    /// `None` when no text term is in the body (the page matched by title or
    /// tag only).
    pub fn first_match(&self, q: &Query) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize, usize)> = None; // (len, start, end)
        for t in q.text_terms() {
            let Some(at) = self.body.text.find(t) else {
                continue;
            };
            let len = t.chars().count();
            let better = match best {
                None => true,
                Some((l, s, _)) => len > l || (len == l && at < s),
            };
            if better {
                best = Some((len, at, at + t.len()));
            }
        }
        best.map(|(_, s, e)| (s, e))
    }

    /// This page as a hit for `q`, if it matches.
    pub fn hit<T>(&self, q: &Query, extra: T) -> Option<Hit<T>> {
        if !self.matches(q) {
            return None;
        }
        let highlight = self
            .first_match(q)
            .map(|m| excerpt(&self.body, m, EXCERPT_CONTEXT));
        let excerpt = match &highlight {
            Some(parts) => parts.concat(),
            None => lead(&self.body, EXCERPT_LEAD),
        };
        Some(Hit {
            id: self.id.clone(),
            title: self.title.clone(),
            excerpt,
            highlight,
            extra,
        })
    }
}

/// The search text of a body written in org: mae-org's.
pub fn body_text(body_org: &str) -> String {
    let doc = mae_org::parse(body_org, &mae_org::ParseOptions::default());
    let sem = mae_org::semantics(&doc);
    mae_org::text(&doc, &sem)
}

/// `pages` that match `q`, best first.
pub fn rank<'a>(pages: impl IntoIterator<Item = &'a Page>, q: &Query) -> Vec<&'a Page> {
    let cands = pages
        .into_iter()
        .filter_map(|p| Candidate::of(&p.id, &p.index, q, p))
        .collect();
    page(cands, 0, usize::MAX).items
}

/// Characters of body text kept on each side of a match in an excerpt.
pub const EXCERPT_CONTEXT: usize = 80;
/// Characters of body text in the excerpt of a page that matched by its
/// title or a tag only.
pub const EXCERPT_LEAD: usize = 200;

/// One matching page, as an answer gives it.
#[derive(Debug, Clone)]
pub struct Hit<T> {
    pub id: String,
    pub title: String,
    /// Plain text, whitespace runs as one space: around the first match, or
    /// the body's start when the body holds no text term.
    pub excerpt: String,
    /// The excerpt split as `[before, match, after]`, when the body holds a
    /// text term. Joined, they are `excerpt`.
    pub highlight: Option<[String; 3]>,
    /// What the caller's view adds to a result (a revision, say).
    pub extra: T,
}

/// A matching page waiting to be ranked, carrying what the caller needs to
/// answer for it once it is on the page asked for.
#[derive(Debug, Clone)]
pub struct Candidate<T> {
    tier: u8,
    title_key: String,
    id: String,
    pub item: T,
}

impl<T> Candidate<T> {
    /// Page `id` as a candidate for `q`, if its index matches.
    pub fn of(id: &str, index: &Indexed, q: &Query, item: T) -> Option<Candidate<T>> {
        index.matches(q).then(|| Candidate {
            tier: index.tier(q),
            title_key: index.title_key.clone(),
            id: id.to_string(),
            item,
        })
    }
}

/// One page of an answer.
#[derive(Debug, Clone)]
pub struct Ranked<T> {
    /// The items from `offset`, at most `limit`, best first.
    pub items: Vec<T>,
    /// How many pages matched, over every page examined.
    pub matched: usize,
    /// The `offset` of the next page, when there are more.
    pub next_offset: Option<usize>,
}

/// `cands` ranked (tier, then folded title, then id), then
/// `[offset, offset + limit)` of them.
pub fn page<T>(mut cands: Vec<Candidate<T>>, offset: usize, limit: usize) -> Ranked<T> {
    cands.sort_by(|a, b| order((a.tier, &a.title_key, &a.id), (b.tier, &b.title_key, &b.id)));
    let matched = cands.len();
    let end = offset.saturating_add(limit).min(matched);
    let next_offset = (end < matched).then_some(end);
    let items = if offset >= matched {
        Vec::new()
    } else {
        cands.drain(offset..end).map(|c| c.item).collect()
    };
    Ranked {
        items,
        matched,
        next_offset,
    }
}

fn order(a: (u8, &str, &str), b: (u8, &str, &str)) -> Ordering {
    a.cmp(&b)
}

/// A window of the body's text around `range` (a folded byte range), as
/// `[before, match, after]` in the original text with whitespace runs as one
/// space, at most `context` characters each side, cut at a space when one is
/// near.
pub fn excerpt(body: &Folded, range: (usize, usize), context: usize) -> [String; 3] {
    let (s, e) = body.original_range(range.0, range.1);
    let o = &body.original;
    let start = cut_before(o, s.saturating_sub(context), s);
    let end = cut_after(o, (e + context).min(o.len()), e);
    let squash = |cs: &[char]| -> String {
        let mut out = String::new();
        for &c in cs {
            if c.is_whitespace() {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            } else {
                out.push(c);
            }
        }
        out
    };
    let mut before = squash(&o[start..s]);
    if start > 0 {
        before = format!("…{}", before.trim_start());
    }
    let mut after = squash(&o[e..end]);
    if end < o.len() {
        after = format!("{}…", after.trim_end());
    }
    [before, squash(&o[s..e]), after]
}

/// The start of a window that should begin near `at`: the character after
/// the first space between `at` and `limit`, else `at`. Never `limit`
/// itself, which would leave the window nothing before it.
fn cut_before(o: &[char], at: usize, limit: usize) -> usize {
    if at == 0 {
        return 0;
    }
    o[at..limit]
        .iter()
        .position(|c| c.is_whitespace())
        .map(|p| at + p + 1)
        .filter(|&s| s < limit)
        .unwrap_or(at)
}

/// The end of a window that should stop near `at`: the last space between
/// `limit` and `at`, else `at`. Never `limit` itself, which would leave the
/// window nothing after it.
fn cut_after(o: &[char], at: usize, limit: usize) -> usize {
    if at >= o.len() {
        return o.len();
    }
    o[limit..at]
        .iter()
        .rposition(|c| c.is_whitespace())
        .map(|p| limit + p)
        .filter(|&e| e > limit)
        .unwrap_or(at)
}

/// The first `n` characters of the body text, whitespace runs as one space:
/// the excerpt of a page that matched by its title or a tag.
pub fn lead(body: &Folded, n: usize) -> String {
    let o = &body.original;
    let start = o.iter().position(|c| !c.is_whitespace()).unwrap_or(o.len());
    let end = cut_after(o, (start + n).min(o.len()), start);
    let mut out = String::new();
    for &c in &o[start..end] {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    }
    if end < o.len() {
        out = format!("{}…", out.trim_end());
    }
    out
}

#[cfg(test)]
#[path = "text_search_tests.rs"]
mod tests;
