//! `dangling` (ADR-121 D6): a link to a node the KB does not hold.
//!
//! The KB is read exactly as [`crate::federation::import_org_dir`] reads it
//! (the same walk, the sentinel skipped), and links exactly as the body
//! derivation reads them ([`crate::org_ingest::is_edge`]), so a link is
//! dangling here if and only if the KB's own graph would hold a broken edge
//! for it. Links in property drawers count too (ADR-121 T1). Not reported:
//! a qualified link (`?kb=`), which ADR-121 D10 resolves in another KB and
//! reports as `unresolvable`, never `dangling`; and a fragment-only link
//! inside its own node.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::report::{line_and_key, Finding, Severity};

/// The KB's `.org` files, as `import_org_dir` walks them: the one scope rule.
fn org_files(root: &Path) -> Vec<PathBuf> {
    crate::org_tree::org_files(root)
}

pub(crate) fn relative(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Every `dangling` finding in the KB at `root`. An unreadable file is an
/// error (the tool could not run), never a silently smaller KB.
pub fn dangling(root: &Path) -> Result<Vec<Finding>, String> {
    let texts = read_kb(root)?;
    Ok(problem_findings(root, &texts, link_problems(&texts)))
}

/// The KB's files and their text, in walk order. An unreadable file is an
/// error, never a silently smaller KB.
pub(crate) fn read_kb(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut texts = Vec::new();
    for p in org_files(root) {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        texts.push((p, text));
    }
    Ok(texts)
}

/// `dangling`/`ambiguous-target` findings for `problems` found in `texts`.
pub(crate) fn problem_findings(
    root: &Path,
    texts: &[(PathBuf, String)],
    problems: Vec<LinkProblem>,
) -> Vec<Finding> {
    problems
        .into_iter()
        .map(|b| {
            let (path, text) = &texts[b.file];
            let (line, key) = line_and_key(text, b.offset);
            let (class, message, related) = match b.holders.as_slice() {
                [] => (
                    "dangling",
                    format!("link to {} names no node in this KB", b.target),
                    vec![b.target.clone()],
                ),
                many => (
                    "ambiguous-target",
                    format!(
                        "link to {} names a place {} nodes hold, so it names none",
                        b.target,
                        many.len()
                    ),
                    many.to_vec(),
                ),
            };
            Finding {
                check: "dangling".into(),
                class: class.into(),
                severity: Severity::Error,
                file: relative(root, path),
                line: Some(line),
                node_id: b.from,
                key,
                message,
                related,
                suppressed: false,
            }
        })
        .collect()
}

/// A link that names no node of the files it was read with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkProblem {
    /// Index into the `texts` the check was given.
    pub file: usize,
    /// Byte offset of the link in that file's text.
    pub offset: usize,
    /// The node the link sits in, if any.
    pub from: Option<String>,
    pub target: String,
    /// Empty: the target is held by nothing (`dangling`). Two or more: the
    /// target is an anchor that many nodes hold, so it names none
    /// (`ambiguous-target`).
    pub holders: Vec<String>,
}

/// The `dangling` rule over a given set of files `(path, text)`: the KB the
/// files make up is read as the body derivation reads it, and every link it
/// would hold as a broken edge is returned, in file order. The caller picks
/// the files (`mae check` its walk, `org_query` the `org_tree` scope).
pub fn link_problems(texts: &[(PathBuf, String)]) -> Vec<LinkProblem> {
    let nodes: Vec<crate::Node> = texts
        .iter()
        .flat_map(|(_, t)| crate::org_ingest::parse_nodes(t))
        .collect();
    let ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    // An id inside a node's text (an anchor, D10) names that node when one
    // node holds it; two or more holding it name none, and that is reported.
    let mut anchors: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for n in &nodes {
        for a in crate::CozoKbStore::anchors_of(n) {
            anchors.entry(a).or_default().push(n.id.clone());
        }
    }
    let mut out = Vec::new();
    for (file, (_, text)) in texts.iter().enumerate() {
        for l in crate::org_ingest::edge_links(text) {
            let qualified = l.attrs.iter().any(|(k, _)| k == "kb");
            if l.target.is_empty() || qualified || ids.contains(l.target.as_str()) {
                continue;
            }
            let holders = anchors.get(&l.target).map_or(&[][..], Vec::as_slice);
            if holders.len() == 1 {
                continue;
            }
            out.push(LinkProblem {
                file,
                offset: l.span.range().start,
                from: l.from.clone(),
                target: l.target.clone(),
                holders: holders.to_vec(),
            });
        }
    }
    out
}

#[cfg(test)]
#[path = "dangling_tests.rs"]
mod tests;
