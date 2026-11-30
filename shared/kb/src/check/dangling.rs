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

/// The KB's `.org` files, as `import_org_dir` walks them.
fn org_files(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("org"))
        .filter(|p| !crate::federation::is_instance_sentinel(p))
        .collect();
    out.sort();
    out
}

fn relative(root: &Path, p: &Path) -> String {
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
    let mut texts = Vec::new();
    for p in org_files(root) {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        texts.push((p, text));
    }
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
    let mut findings = Vec::new();
    for (p, text) in &texts {
        for l in crate::org_ingest::edge_links(text) {
            let qualified = l.attrs.iter().any(|(k, _)| k == "kb");
            if l.target.is_empty() || qualified || ids.contains(l.target.as_str()) {
                continue;
            }
            let holders = anchors.get(&l.target).map_or(&[][..], Vec::as_slice);
            if holders.len() == 1 {
                continue;
            }
            let (class, message, related) = match holders {
                [] => (
                    "dangling",
                    format!("link to {} names no node in this KB", l.target),
                    vec![l.target.clone()],
                ),
                many => (
                    "ambiguous-anchor",
                    format!(
                        "link to {} names a place {} nodes hold, so it names none",
                        l.target,
                        many.len()
                    ),
                    many.to_vec(),
                ),
            };
            let (line, key) = line_and_key(text, l.span.range().start);
            findings.push(Finding {
                check: "dangling".into(),
                class: class.into(),
                severity: Severity::Error,
                file: relative(root, p),
                line: Some(line),
                node_id: l.from.clone(),
                key,
                message,
                related,
                suppressed: false,
            });
        }
    }
    Ok(findings)
}

#[cfg(test)]
#[path = "dangling_tests.rs"]
mod tests;
