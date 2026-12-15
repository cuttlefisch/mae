//! Link integrity within reach (ADR-121 D6 over D8, Amendment 4): the link
//! checks of [`super::dangling`], run over the nodes a path spec reaches from
//! one node, to a declared depth.
//!
//! The checked set is the start node and every node the walk reaches within
//! `depth` hops; every link *written in* a checked node is checked. A link
//! whose target names no node cannot be followed, so it ends the walk there
//! and is itself the finding. Links are read exactly as the body derivation
//! reads them ([`crate::org_ingest::edge_links`]), so the walk follows the
//! edges the KB's own graph holds, untyped `[[id:]]` links included under
//! `over *` ([`crate::traverse::ANY_REL`]).
//!
//! **Budgets.** A walk whose node or path budget runs out reports one
//! `not-evaluated` finding: what was checked is reported, what was not is
//! unknown, and the run is never a pass ([`super::exit_code`] gives 3).
//!
//! **Reproducible.** The report is a pure function of the files, the start
//! and the spec: findings sort by (file, line, check, key), the checked set
//! is sorted, and [`ReachReport::corpus_digest`] names the files read, so
//! two runs can be compared byte for byte and the input they saw named.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::dangling::{link_problems, problem_findings, read_kb, relative};
use super::report::{absent_key, Finding, Severity, NOT_EVALUATED};
use crate::traverse::{self, EdgeIndex, Limits, PathSpec, TypedEdge};

/// What a scoped check found, and over what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachReport {
    pub findings: Vec<Finding>,
    /// The start and every node reached, sorted.
    pub checked: Vec<String>,
    /// A budget ran out (also reported as a `not-evaluated` finding).
    pub truncated: bool,
    /// SHA-256 over every file read, as `relative-path NUL sha256(text) LF`
    /// lines in path order: the input the report is a function of.
    pub corpus_digest: String,
}

/// Check the links of every node within `spec` of `start`, in the KB at
/// `root`. `Err` when the check cannot run: an unreadable file, or a start
/// the KB does not hold (a typo must not read as a clean report).
pub fn dangling_within(
    root: &Path,
    start: &str,
    spec: &PathSpec,
    limits: Limits,
) -> Result<ReachReport, String> {
    let texts = read_kb(root)?;
    let graph = Graph::of(&texts);
    if !graph.ids.contains(start) {
        return Err(format!("no node `{start}` in the KB at {}", root.display()));
    }
    let walk = traverse::walk(&graph.edges, spec, start, limits).map_err(|e| e.to_string())?;
    let checked: BTreeSet<String> = std::iter::once(start.to_string())
        .chain(walk.reached.into_iter().map(|(id, _)| id))
        .collect();
    let problems = link_problems(&texts)
        .into_iter()
        .filter(|p| p.from.as_ref().is_some_and(|f| checked.contains(f)))
        .collect();
    let mut findings = problem_findings(root, &texts, problems);
    if walk.truncated {
        findings.push(not_evaluated(root, &texts, &graph, start, spec, limits));
    }
    super::report::sort(&mut findings);
    Ok(ReachReport {
        findings,
        checked: checked.into_iter().collect(),
        truncated: walk.truncated,
        corpus_digest: corpus_digest(root, &texts),
    })
}

/// The KB's nodes and the edges between them, as the derivation reads them.
struct Graph {
    ids: HashSet<String>,
    /// Where each node is written, for a finding about one.
    home: BTreeMap<String, usize>,
    edges: EdgeIndex,
}

impl Graph {
    fn of(texts: &[(PathBuf, String)]) -> Graph {
        let mut ids = HashSet::new();
        let mut home = BTreeMap::new();
        let mut anchors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (i, (_, text)) in texts.iter().enumerate() {
            for n in crate::org_ingest::parse_nodes(text) {
                for a in crate::CozoKbStore::anchors_of(&n) {
                    anchors.entry(a).or_default().push(n.id.clone());
                }
                home.entry(n.id.clone()).or_insert(i);
                ids.insert(n.id);
            }
        }
        // A link's target: the node of that id, else the one node holding it
        // as an anchor. Anything else names no node and cannot be followed
        // (it is reported by `link_problems`, never walked through).
        let resolve = |t: &str| -> Option<String> {
            if ids.contains(t) {
                return Some(t.to_string());
            }
            match anchors.get(t).map(Vec::as_slice) {
                Some([one]) => Some(one.clone()),
                _ => None,
            }
        };
        let mut edges = Vec::new();
        for (_, text) in texts {
            for l in crate::org_ingest::edge_links(text) {
                let qualified = l.attrs.iter().any(|(k, _)| k == "kb");
                let (Some(src), false) = (l.from.clone(), qualified) else {
                    continue;
                };
                if let Some(dst) = resolve(&l.target) {
                    edges.push(TypedEdge {
                        src,
                        dst,
                        rel: l.rel.clone(),
                        origin: "body".to_string(),
                    });
                }
            }
        }
        Graph {
            ids,
            home,
            edges: EdgeIndex::new(edges),
        }
    }
}

fn not_evaluated(
    root: &Path,
    texts: &[(PathBuf, String)],
    graph: &Graph,
    start: &str,
    spec: &PathSpec,
    limits: Limits,
) -> Finding {
    let subject = format!("{start} {}", describe(spec));
    Finding {
        check: "dangling".into(),
        class: NOT_EVALUATED.into(),
        severity: Severity::Warning,
        file: graph
            .home
            .get(start)
            .map(|&i| relative(root, &texts[i].0))
            .unwrap_or_default(),
        line: None,
        node_id: Some(start.to_string()),
        key: absent_key(NOT_EVALUATED, &subject),
        message: format!(
            "the walk from {start} ({}) stopped at its budget ({} nodes, {} paths): \
             links beyond it were not checked",
            describe(spec),
            limits.max_nodes,
            limits.max_paths
        ),
        related: Vec::new(),
        suppressed: false,
    }
}

/// The spec as written back: `over a, b [inverse] depth N`.
fn describe(spec: &PathSpec) -> String {
    format!(
        "over {}{} depth {}",
        spec.rels.join(", "),
        if spec.inverse { " inverse" } else { "" },
        spec.depth
    )
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// See [`ReachReport::corpus_digest`].
pub fn corpus_digest(root: &Path, texts: &[(PathBuf, String)]) -> String {
    let mut lines: Vec<String> = texts
        .iter()
        .map(|(p, t)| format!("{}\0{}\n", relative(root, p), sha256_hex(t.as_bytes())))
        .collect();
    lines.sort();
    sha256_hex(lines.concat().as_bytes())
}

#[cfg(test)]
#[path = "reach_tests.rs"]
mod tests;
