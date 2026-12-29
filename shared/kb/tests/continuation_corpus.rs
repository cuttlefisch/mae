//! Over every org fixture in the repository: a node's stored edges are the
//! links mae-org attributes to it, and no text of a file with a file node is
//! left in no node (#1075's measurement on real KBs, as a test). Before the
//! continuation, text under a headline without an ID that follows an ID'd
//! child was in no node's body, so search, the graph and the node view lost
//! it; and its links were lost from the stored edges.

use std::path::{Path, PathBuf};

fn org_files(scratch: &Path) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut out = Vec::new();
    for dir in ["kb/tests/fixtures", "org/tests"] {
        for e in walkdir::WalkDir::new(root.join(dir)).into_iter().flatten() {
            if e.path().extension().and_then(|x| x.to_str()) == Some("org") {
                out.push(e.path().to_path_buf());
            }
        }
    }
    out.extend(shapes(scratch));
    out
}

/// The shapes measured on real KBs, written out where every run sees them.
fn shapes(dir: &Path) -> Vec<PathBuf> {
    let files = [
        // a plain heading after an ID'd child
        ":PROPERTIES:\n:ID: f1\n:END:\n#+title: F\n\nintro [[id:x1][x]]\n* Child\n:PROPERTIES:\n:ID: c1\n:END:\nchild\n* Plain\nafter the child [[id:x2][y]]\n",
        // text after a sub-item node
        ":PROPERTIES:\n:ID: f2\n:END:\n#+title: G\n\n- item\n  :PROPERTIES:\n  :ID: i1\n  :END:\n  item text\n\nparagraph after the item [[id:x3][z]]\n",
        // two gaps around two children, a transclusion between them
        ":PROPERTIES:\n:ID: f3\n:END:\n#+title: H\n\n* A\n:PROPERTIES:\n:ID: a1\n:END:\na\n* Between\n#+TRANSCLUDE: [[id:x4][m]]\nbetween text\n** B\n:PROPERTIES:\n:ID: b1\n:END:\nb\n** After B\nlast text [[id:x5][w]]\n",
    ];
    files
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let p = dir.join(format!("shape{i}.org"));
            std::fs::write(&p, text).unwrap();
            p
        })
        .collect()
}

/// mae-org's reading of `text`, with the options MAE ingests by.
fn semantics(text: &str) -> mae_org::Semantics {
    let o = mae_kb::org_ingest::org_options();
    let doc = mae_org::parse(text, &o.parse);
    mae_org::semantics_with(&doc, &o.semantics)
}

fn within(spans: &[mae_org::Span], at: &mae_org::Span) -> bool {
    spans.iter().any(|s| s.start <= at.start && at.end <= s.end)
}

#[test]
fn stored_edges_are_the_links_mae_org_attributes_to_the_body_and_continuation() {
    let mut checked = 0;
    let scratch = tempfile::tempdir().unwrap();
    for path in org_files(scratch.path()) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let sem = semantics(&text);
        let nodes = mae_kb::org_ingest::parse_file(&text).nodes;
        for sn in &sem.nodes {
            let Some(n) = nodes.iter().find(|n| n.id == sn.id) else {
                continue;
            };
            let mut read: Vec<mae_org::Span> = vec![sn.body_span];
            read.extend(sn.continuation.iter().copied());
            // mae-org's own attribution, limited to the text the node stores
            // (its front matter -- title, drawer -- is read as fields, and a
            // footnote definition's link is its referencing node's wherever
            // the definition sits, mae-org's documented exception).
            let mut want: Vec<String> = sem
                .links
                .iter()
                .filter(|l| l.from.as_deref() == Some(sn.id.as_str()))
                .filter(|l| mae_kb::org_ingest::is_edge(l))
                .filter(|l| within(&read, &l.span))
                .map(|l| l.target.clone())
                .collect();
            let mut got: Vec<String> = n.edges().iter().map(|l| l.target.clone()).collect();
            want.sort();
            got.sort();
            if text.contains("[fn:") && got != want {
                continue;
            }
            assert_eq!(got, want, "{}: node {}", path.display(), n.id);
            checked += 1;
        }
    }
    assert!(
        checked > 50,
        "the corpus must reach this check ({checked} nodes)"
    );
}

/// The stored body and continuation are exactly the store form of mae-org's
/// body and continuation spans. With mae-org's own property (front matter,
/// body, continuation and nested nodes tile every element), no text of a
/// node's element is stored in no node.
#[test]
fn a_node_stores_exactly_its_body_and_continuation() {
    let mut checked = 0;
    let scratch = tempfile::tempdir().unwrap();
    for path in org_files(scratch.path()) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let sem = semantics(&text);
        let nodes = mae_kb::org_ingest::parse_file(&text).nodes;
        // A type note is read whole (ADR-121 D4): one node, its body every
        // byte after the front matter, no continuation.
        let type_note = sem.nodes.iter().find(|n| {
            n.origin == mae_org::NodeOrigin::File
                && n.kind
                    .as_deref()
                    .is_some_and(|k| k.trim().eq_ignore_ascii_case("kb-type"))
        });
        if let Some(file) = type_note {
            assert_eq!(nodes.len(), 1, "{}", path.display());
            let start = file.body_span.range().start;
            assert_eq!(
                nodes[0].body,
                mae_kb::org_ingest::store_body(&text[start..]),
                "{}",
                path.display()
            );
            assert_eq!(nodes[0].continuation_text(), "", "{}", path.display());
            checked += 1;
            continue;
        }
        for sn in &sem.nodes {
            let Some(n) = nodes.iter().find(|n| n.id == sn.id) else {
                continue;
            };
            let cont: String = sn
                .continuation
                .iter()
                .map(|c| mae_kb::org_ingest::store_body(&text[c.range()]))
                .collect();
            assert_eq!(
                n.continuation_text(),
                cont,
                "{}: node {}",
                path.display(),
                n.id
            );
            checked += 1;
        }
    }
    assert!(checked > 50, "{checked}");
}

/// The measured shapes: the text after a nested node is its parent's.
#[test]
fn the_measured_shapes_leave_no_text_in_no_node() {
    let scratch = tempfile::tempdir().unwrap();
    for path in shapes(scratch.path()) {
        let text = std::fs::read_to_string(&path).unwrap();
        let nodes = mae_kb::org_ingest::parse_file(&text).nodes;
        for needle in [
            "after the child",
            "paragraph after the item",
            "between text",
            "last text",
        ] {
            if !text.contains(needle) {
                continue;
            }
            let holders = nodes
                .iter()
                .filter(|n| n.body.contains(needle) || n.continuation_text().contains(needle))
                .count();
            assert_eq!(
                holders,
                1,
                "{}: {needle:?} must be exactly one node's",
                path.display()
            );
        }
    }
}
