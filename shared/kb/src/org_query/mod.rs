//! Reads of an org tree by path, with no registration and no store: the
//! library behind `mae org` (research 126, R3), and what an MCP tool calls to
//! answer the same questions.
//!
//! A [`OrgTree`] is the in-scope files under one directory
//! ([`crate::org_tree`]'s rule, never another walk), read once. Every
//! answer is derived from the same parse the KB's ingest uses
//! ([`crate::org_ingest`], ADR-112), so the CLI and the KB agree on what a
//! node, an id and a link are:
//!
//! - [`OrgTree::search`]: every line matching a literal or a regex, exhaustive
//!   and in file order, with context and the enclosing node;
//! - [`OrgTree::get`]: every declaration of an id (more than one is the
//!   caller's to refuse, never one picked silently);
//! - [`OrgTree::links_to`]: every KB link to an id (`[[id:X]]`,
//!   `[[id:X][d]]`, and the rest of ADR-030's grammar);
//! - [`OrgTree::links_check`]: `mae check`'s dangling rule
//!   ([`crate::check::dangling::link_problems`]) over the scoped files, plus
//!   ids declared more than once;
//! - [`OrgTree::probe`]: counts, including the `.org` files the scope rule
//!   leaves out.
//!
//! [`rev::with_revision`] runs any of these on a tree as it is at a git
//! revision, from a temporary copy, without touching the working tree.

pub mod rev;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::org_ingest;

/// The largest compiled regex [`Pattern::new`] accepts, in bytes. A pattern
/// from an agent is untrusted input; `regex`'s own default (10 MiB per
/// program, and a lazy DFA of 2 MiB) is generous for a line search, and the
/// bound only needs to stop a pathological repetition from exhausting
/// memory, which 1 MiB does while admitting every ordinary pattern.
pub const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// One in-scope file, read.
#[derive(Debug)]
struct TreeFile {
    /// Relative to the root, `/`-separated.
    rel: String,
    path: PathBuf,
    text: String,
    /// The byte offset each line starts at.
    line_starts: Vec<usize>,
}

impl TreeFile {
    /// The 1-based line holding byte `at`.
    fn line_of(&self, at: usize) -> usize {
        self.line_starts.partition_point(|&s| s <= at).max(1)
    }

    /// Line `n` (1-based), without its newline or a trailing `\r`.
    fn line(&self, n: usize) -> &str {
        let start = self.line_starts[n - 1];
        let end = self.line_starts.get(n).copied().unwrap_or(self.text.len());
        let l = &self.text[start..end];
        let l = l.strip_suffix('\n').unwrap_or(l);
        l.strip_suffix('\r').unwrap_or(l)
    }

    fn line_count(&self) -> usize {
        self.line_starts.len()
    }
}

/// A node's place in its file, from `mae-org`'s semantics.
#[derive(Debug, Clone)]
struct Placed {
    id: String,
    title: Option<String>,
    start: usize,
    end: usize,
    body: (usize, usize),
}

fn placed(text: &str) -> Vec<Placed> {
    let (_, sem) = org_ingest::derive(text);
    sem.nodes
        .iter()
        .map(|n| Placed {
            id: n.id.clone(),
            title: n.title.clone(),
            start: n.span.start as usize,
            end: n.span.end as usize,
            body: (n.body_span.start as usize, n.body_span.end as usize),
        })
        .collect()
}

/// The innermost node whose element holds byte `at`.
fn enclosing(nodes: &[Placed], at: usize) -> Option<&Placed> {
    nodes
        .iter()
        .filter(|n| n.start <= at && at < n.end.max(n.start + 1))
        .max_by_key(|n| (n.start, std::cmp::Reverse(n.end)))
}

/// The in-scope org files of one directory. See the module docs.
#[derive(Debug)]
pub struct OrgTree {
    root: PathBuf,
    files: Vec<TreeFile>,
    /// Files that were not valid UTF-8 and were read lossily.
    pub warnings: Vec<String>,
}

/// What to search for.
#[derive(Debug, Clone)]
pub enum Pattern {
    /// A case-sensitive substring.
    Literal(String),
    Regex(regex::Regex),
}

impl Pattern {
    /// A pattern, or why it is refused: an empty pattern (it would match
    /// every line, which is a listing, not a search), or a regex that does
    /// not parse or exceeds [`REGEX_SIZE_LIMIT`].
    pub fn new(pattern: &str, regex: bool) -> Result<Pattern, String> {
        if pattern.is_empty() {
            return Err("the pattern is empty".into());
        }
        if !regex {
            return Ok(Pattern::Literal(pattern.to_string()));
        }
        regex::RegexBuilder::new(pattern)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .build()
            .map(Pattern::Regex)
            .map_err(|e| format!("invalid regex: {e}"))
    }

    fn is_match(&self, line: &str) -> bool {
        match self {
            Pattern::Literal(s) => line.contains(s.as_str()),
            Pattern::Regex(r) => r.is_match(line),
        }
    }
}

/// One matching line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub file: String,
    pub line: usize,
    pub text: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub node_id: Option<String>,
    pub node_title: Option<String>,
}

/// Every hit up to the limit, and how many there were in all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    /// Matching lines in the whole tree, shown or not.
    pub total: usize,
    pub truncated: bool,
}

/// One declaration of a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeRecord {
    pub id: String,
    pub title: String,
    pub file: String,
    pub line_start: usize,
    pub line_end: usize,
    pub kind: String,
    pub tags: Vec<String>,
    pub properties: BTreeMap<String, String>,
    /// The node's own body as written in the file (before any nested node).
    pub body: String,
}

/// One link to a node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRecord {
    pub src_id: Option<String>,
    pub src_title: Option<String>,
    pub file: String,
    pub line: usize,
    /// The line the link is on.
    pub text: String,
}

/// A link that names no node of the tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BrokenLink {
    pub file: String,
    pub line: usize,
    pub target: String,
    /// Present when the target is an anchor that several nodes hold, so it
    /// names none of them (`mae check`'s `ambiguous-target`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambiguous_between: Option<Vec<String>>,
}

/// An id declared more than once, with the file of each declaration (a file
/// appears twice when it declares the id twice).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DuplicateId {
    pub duplicate_id: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinksCheck {
    pub broken: Vec<BrokenLink>,
    pub duplicates: Vec<DuplicateId>,
}

impl LinksCheck {
    pub fn is_clean(&self) -> bool {
        self.broken.is_empty() && self.duplicates.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Probe {
    pub files: usize,
    pub nodes: usize,
    pub links: usize,
    pub duplicate_ids: usize,
    /// `.org` files under the root that the scope rule leaves out (hidden,
    /// gitignored, or the instance sentinel); `.maeignore` overrides it.
    pub excluded_files: usize,
}

impl OrgTree {
    /// Read the in-scope files of `root`. An unreadable file is an error
    /// (the answer would silently be about a smaller tree); a file that is
    /// not UTF-8 is read lossily and named in [`OrgTree::warnings`].
    pub fn load(root: &Path) -> Result<OrgTree, String> {
        if !root.is_dir() {
            return Err(format!("{} is not a directory", root.display()));
        }
        let mut files = Vec::new();
        let mut warnings = Vec::new();
        for path in crate::org_tree::org_files(root) {
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let rel = relative(root, &path);
            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(e) => {
                    warnings.push(format!("{rel}: not valid UTF-8, read lossily"));
                    String::from_utf8_lossy(e.as_bytes()).into_owned()
                }
            };
            let line_starts = std::iter::once(0)
                .chain(text.match_indices('\n').map(|(i, _)| i + 1))
                .filter(|&s| s < text.len() || s == 0)
                .collect();
            files.push(TreeFile {
                rel,
                path,
                text,
                line_starts,
            });
        }
        Ok(OrgTree {
            root: root.to_path_buf(),
            files,
            warnings,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The in-scope files, relative to the root.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.rel.as_str())
    }

    /// Every line of every in-scope file that matches, in file and line
    /// order, each with up to `context` lines either side. Never ranked:
    /// with `limit`, the first `limit` hits are returned and the rest only
    /// counted. Matching is per line, so a pattern never spans a newline.
    pub fn search(&self, pattern: &Pattern, context: usize, limit: Option<usize>) -> SearchResult {
        let mut hits = Vec::new();
        let mut total = 0;
        for f in &self.files {
            let mut nodes: Option<Vec<Placed>> = None;
            for n in 1..=f.line_count() {
                if !pattern.is_match(f.line(n)) {
                    continue;
                }
                total += 1;
                if limit.is_some_and(|l| hits.len() >= l) {
                    continue;
                }
                let nodes = nodes.get_or_insert_with(|| placed(&f.text));
                let node = enclosing(nodes, f.line_starts[n - 1]);
                let lines = |r: std::ops::RangeInclusive<usize>| -> Vec<String> {
                    r.map(|i| f.line(i).to_string()).collect()
                };
                hits.push(SearchHit {
                    file: f.rel.clone(),
                    line: n,
                    text: f.line(n).to_string(),
                    before: lines(n.saturating_sub(context).max(1)..=n - 1),
                    after: lines(n + 1..=(n + context).min(f.line_count())),
                    node_id: node.map(|p| p.id.clone()),
                    node_title: node.and_then(|p| p.title.clone()),
                });
            }
        }
        SearchResult {
            truncated: total > hits.len(),
            hits,
            total,
        }
    }

    /// Every declaration of `id`, in file order, as the KB's ingest reads
    /// it. More than one means the id is ambiguous in this tree.
    pub fn get(&self, id: &str) -> Vec<NodeRecord> {
        let mut out = Vec::new();
        for f in &self.files {
            // A cheap pre-filter: the id must be written in the file.
            if !f.text.contains(id) {
                continue;
            }
            let nodes = org_ingest::parse_nodes(&f.text);
            if !nodes.iter().any(|n| n.id == id) {
                continue;
            }
            let mut places: Vec<Placed> = placed(&f.text);
            for n in nodes.into_iter().filter(|n| n.id == id) {
                // Pair with this id's next placement in document order.
                let i = places.iter().position(|p| p.id == id);
                let p = i.map(|i| places.remove(i));
                let (start, end, body) =
                    p.map_or((0, f.text.len(), (0, 0)), |p| (p.start, p.end, p.body));
                out.push(NodeRecord {
                    id: n.id.clone(),
                    title: n.title.clone(),
                    file: f.rel.clone(),
                    line_start: f.line_of(start),
                    line_end: f.line_of(end.saturating_sub(1).max(start)),
                    kind: n.kind_str().to_string(),
                    tags: n.tags.clone(),
                    properties: n.properties.into_iter().collect(),
                    body: f.text.get(body.0..body.1).unwrap_or("").to_string(),
                });
            }
        }
        out
    }

    /// Every KB link whose target is `id`, in file order. A fragment link
    /// (`[[id:X#part]]`) counts; a link qualified with another KB (`?kb=`)
    /// does not, since it names a node of that KB.
    pub fn links_to(&self, id: &str) -> Vec<LinkRecord> {
        let mut out = Vec::new();
        for f in &self.files {
            if !f.text.contains(id) {
                continue;
            }
            let links: Vec<_> = org_ingest::edge_links(&f.text)
                .into_iter()
                .filter(|l| l.target == id && !l.attrs.iter().any(|(k, _)| k == "kb"))
                .collect();
            if links.is_empty() {
                continue;
            }
            let titles: HashMap<String, Option<String>> = placed(&f.text)
                .into_iter()
                .map(|p| (p.id, p.title))
                .collect();
            for l in links {
                let line = f.line_of(l.span.start as usize);
                out.push(LinkRecord {
                    src_title: l
                        .from
                        .as_ref()
                        .and_then(|s| titles.get(s).cloned().flatten()),
                    src_id: l.from,
                    file: f.rel.clone(),
                    line,
                    text: f.line(line).to_string(),
                });
            }
        }
        out
    }

    /// Links that name no node of the tree (`mae check`'s dangling rule),
    /// and ids declared more than once.
    pub fn links_check(&self) -> LinksCheck {
        let texts: Vec<(PathBuf, String)> = self
            .files
            .iter()
            .map(|f| (f.path.clone(), f.text.clone()))
            .collect();
        let broken = crate::check::dangling::link_problems(&texts)
            .into_iter()
            .map(|p| {
                let f = &self.files[p.file];
                BrokenLink {
                    file: f.rel.clone(),
                    line: f.line_of(p.offset),
                    target: p.target,
                    ambiguous_between: (!p.holders.is_empty()).then_some(p.holders),
                }
            })
            .collect();
        LinksCheck {
            broken,
            duplicates: self.duplicates(),
        }
    }

    fn declarations(&self) -> BTreeMap<String, Vec<String>> {
        let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in &self.files {
            for n in org_ingest::parse_nodes(&f.text) {
                by_id.entry(n.id).or_default().push(f.rel.clone());
            }
        }
        by_id
    }

    fn duplicates(&self) -> Vec<DuplicateId> {
        self.declarations()
            .into_iter()
            .filter(|(_, files)| files.len() > 1)
            .map(|(duplicate_id, files)| DuplicateId {
                duplicate_id,
                files,
            })
            .collect()
    }

    /// Counts over the tree. See [`Probe`].
    pub fn probe(&self) -> Probe {
        let decl = self.declarations();
        Probe {
            files: self.files.len(),
            nodes: decl.values().map(Vec::len).sum(),
            links: self
                .files
                .iter()
                .map(|f| org_ingest::edge_links(&f.text).len())
                .sum(),
            duplicate_ids: decl.values().filter(|f| f.len() > 1).count(),
            excluded_files: self.excluded_org_files(),
        }
    }

    /// How many `.org` files under the root the scope rule leaves out.
    ///
    /// A census for the probe, not a scope decision: what is in scope is
    /// [`crate::org_tree::org_files`]'s answer alone, and this only counts the
    /// `.org` files that answer did not include. `.git` is not entered.
    fn excluded_org_files(&self) -> usize {
        let listed: std::collections::HashSet<&Path> =
            self.files.iter().map(|f| f.path.as_path()).collect();
        walkdir::WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || e.file_name() != ".git")
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("org"))
            .filter(|e| !listed.contains(e.path()))
            .count()
    }
}

fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests;
