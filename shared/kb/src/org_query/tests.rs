//! `OrgTree` on small trees: the enclosing node of a hit, every copy of an
//! id, both link forms, and the scope rule applied (a scratch copy and a
//! hidden worktree are never read).

use super::*;
use std::fs;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

const A: &str = "\
:PROPERTIES:
:ID: a-file
:END:
#+title: File A

intro needle
* Heading one
:PROPERTIES:
:ID: h-one
:KIND: decision
:END:
body of one needle
see [[id:b-file]] and [[id:b-file][the B file]]
* Heading two
plain needle
";

const B: &str = "\
:PROPERTIES:
:ID: b-file
:END:
#+title: File B

links to [[id:h-one]] and [[id:nowhere]]
";

fn tree() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "scratch/\n").unwrap();
    write(r, "a.org", A);
    write(r, "sub/b.org", B);
    // Out of scope: a gitignored scratch copy and a hidden worktree.
    write(r, "scratch/a.org", A);
    write(r, ".claude/worktrees/w/a.org", A);
    d
}

#[test]
fn a_hit_names_the_innermost_node_and_its_context() {
    let d = tree();
    let t = OrgTree::load(d.path()).unwrap();
    let p = Pattern::new("needle", false).unwrap();
    let r = t.search(&p, 1, None);
    let got: Vec<_> = r
        .hits
        .iter()
        .map(|h| (h.file.as_str(), h.line, h.node_id.as_deref()))
        .collect();
    // Heading two has no :ID:, so its line belongs to the file node.
    assert_eq!(
        got,
        vec![
            ("a.org", 6, Some("a-file")),
            ("a.org", 12, Some("h-one")),
            ("a.org", 15, Some("a-file")),
        ]
    );
    assert_eq!(r.hits[1].before, vec![":END:"]);
    assert_eq!(
        r.hits[1].after,
        vec!["see [[id:b-file]] and [[id:b-file][the B file]]"]
    );
    assert_eq!(r.hits[1].node_title.as_deref(), Some("Heading one"));
    assert!(!r.truncated);
}

#[test]
fn the_limit_counts_what_it_does_not_show() {
    let d = tree();
    let t = OrgTree::load(d.path()).unwrap();
    let r = t.search(&Pattern::new("needle", false).unwrap(), 0, Some(1));
    assert_eq!((r.hits.len(), r.total, r.truncated), (1, 3, true));
}

#[test]
fn get_reads_the_node_as_ingest_does_with_its_lines() {
    let d = tree();
    let t = OrgTree::load(d.path()).unwrap();
    let got = t.get("h-one");
    assert_eq!(got.len(), 1, "{got:?}");
    let n = &got[0];
    assert_eq!(
        (n.file.as_str(), n.title.as_str()),
        ("a.org", "Heading one")
    );
    assert_eq!(n.kind, "decision");
    assert_eq!((n.line_start, n.line_end), (7, 13));
    assert!(n.body.contains("body of one needle"), "{:?}", n.body);
    assert!(t.get("no-such-id").is_empty());
}

#[test]
fn links_to_finds_both_forms_and_check_finds_the_dangling_one() {
    let d = tree();
    let t = OrgTree::load(d.path()).unwrap();
    let to_b: Vec<_> = t
        .links_to("b-file")
        .into_iter()
        .map(|l| (l.file, l.line, l.src_id))
        .collect();
    assert_eq!(
        to_b,
        vec![
            ("a.org".into(), 13, Some("h-one".into())),
            ("a.org".into(), 13, Some("h-one".into())),
        ]
    );
    let c = t.links_check();
    assert_eq!(
        c.broken,
        vec![BrokenLink {
            file: "sub/b.org".into(),
            line: 6,
            target: "nowhere".into(),
            ambiguous_between: None,
        }]
    );
    assert!(c.duplicates.is_empty());
    let p = t.probe();
    assert_eq!(
        (p.files, p.nodes, p.links, p.duplicate_ids, p.excluded_files),
        (2, 3, 4, 0, 2)
    );
}

#[test]
fn a_regex_too_large_or_malformed_is_refused() {
    assert!(Pattern::new("(", true).is_err());
    assert!(Pattern::new("", false).is_err());
    assert!(Pattern::new(r"\w{1000}{1000}", true).is_err());
    assert!(Pattern::new(r"ne+dle", true).is_ok());
}
