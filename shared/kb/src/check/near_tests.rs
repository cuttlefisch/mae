//! Link checks after a write. Synthetic KBs, ingested the way the editor's
//! mirror is, so the scope and the findings read off the fixture.

use super::*;

fn note(id: &str, body: &str) -> String {
    format!(":PROPERTIES:\n:ID: {id}\n:END:\n#+title: {id}\n\n{body}\n")
}

fn kb_of(files: &[(&str, String)]) -> (tempfile::TempDir, KnowledgeBase) {
    let d = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join(name), text).unwrap();
    }
    let mut kb = KnowledgeBase::new();
    kb.ingest_org_dir(d.path());
    (d, kb)
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn rows(f: &[NearFinding]) -> Vec<(String, String, String)> {
    f.iter().map(NearFinding::identity).collect()
}

/// A change to `b` puts `b` and every node linking to it in scope, and
/// nothing else: `c`, which `b` links to, is not.
#[test]
fn the_scope_is_the_node_and_its_backlinks() {
    let (_d, kb) = kb_of(&[
        ("a.org", note("a", "[[id:b][b]]")),
        ("b.org", note("b", "[[id:c][c]]")),
        ("c.org", note("c", "x")),
    ]);
    let s: Vec<_> = scope(&kb, &ids(&["b"])).into_iter().collect();
    assert_eq!(s, ids(&["a", "b"]));
}

/// Deleting a node breaks the links written elsewhere: those are found,
/// though the deleted node itself is gone. This is the case a check of the
/// written node alone would miss.
#[test]
fn deleting_a_node_reports_the_links_it_broke_elsewhere() {
    let (_d, mut kb) = kb_of(&[
        ("a.org", note("a", "[[id:b][b]]")),
        ("x.org", note("x", "and [[id:b][b]] too")),
        ("b.org", note("b", "x")),
    ]);
    let before = link_findings(&kb, &scope(&kb, &ids(&["b"])));
    assert!(before.is_empty());
    kb.remove("b");
    let after = link_findings(&kb, &scope(&kb, &ids(&["b"])));
    assert_eq!(
        rows(&after),
        vec![
            ("a".into(), "b".into(), "dangling".into()),
            ("x".into(), "b".into(), "dangling".into()),
        ]
    );
}

/// The line is the link's own line in the node's file.
#[test]
fn a_finding_names_its_file_and_line() {
    let text = format!("{}\nfiller\n\nthen [[id:nowhere][n]]\n", note("a", "intro"));
    let (d, kb) = kb_of(&[("a.org", text.clone())]);
    let f = link_findings(&kb, &scope(&kb, &ids(&["a"])));
    let want = text.lines().position(|l| l.contains("id:nowhere")).unwrap() + 1;
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].line, Some(want));
    assert_eq!(
        f[0].file
            .as_deref()
            .map(|p| p.file_name().unwrap().to_owned()),
        Some(d.path().join("a.org").file_name().unwrap().to_owned())
    );
}

/// A node with no file (a native KB) is still checked from its body.
#[test]
fn a_node_without_a_file_is_checked_from_its_body() {
    let mut kb = KnowledgeBase::new();
    let mut n = crate::Node::new(
        "solo",
        "Solo",
        crate::NodeKind::Note,
        "see [[id:absent][a]]",
    );
    n.source_file = None;
    kb.insert(n);
    let f = link_findings(&kb, &scope(&kb, &ids(&["solo"])));
    assert_eq!(
        rows(&f),
        vec![("solo".into(), "absent".into(), "dangling".into())]
    );
    assert_eq!(f[0].line, None);
}

/// What a write introduced is what was not there before, by identity: a
/// pre-existing broken link whose line moved is not new.
#[test]
fn introduced_ignores_a_broken_link_that_only_moved() {
    let (d, mut kb) = kb_of(&[("a.org", note("a", "[[id:old-gone][o]]"))]);
    let before = link_findings(&kb, &scope(&kb, &ids(&["a"])));
    std::fs::write(
        d.path().join("a.org"),
        note("a", "new line\n\n[[id:old-gone][o]] and [[id:new-gone][n]]"),
    )
    .unwrap();
    kb.ingest_org_file(d.path().join("a.org"));
    let after = link_findings(&kb, &scope(&kb, &ids(&["a"])));
    assert_eq!(after.len(), 2);
    assert_eq!(
        rows(&introduced(&before, &after)),
        vec![("a".into(), "new-gone".into(), "dangling".into())]
    );
}

/// A link to a node of the KB, or to an anchor exactly one node holds, is
/// fine; a qualified link belongs to another KB and is not judged here.
#[test]
fn resolvable_and_qualified_links_are_not_findings() {
    let (_d, kb) = kb_of(&[
        ("a.org", note("a", "[[id:b][b]] [[id:far?kb=other][f]]")),
        ("b.org", note("b", "x")),
    ]);
    assert!(link_findings(&kb, &scope(&kb, &ids(&["a"]))).is_empty());
}

/// A type note, read whole, whose headlines' ids are anchors.
fn type_note(id: &str, anchors: &[&str]) -> String {
    let mut t = format!(":PROPERTIES:\n:ID: {id}\n:KIND: kb-type\n:END:\n#+title: T\n");
    for a in anchors {
        t.push_str(&format!("* V\n:PROPERTIES:\n:ID: {a}\n:END:\n"));
    }
    t
}

/// A link to an anchor resolves to its holder, so a change to a holder puts
/// the anchor's linkers in scope: here a second holder has made the link
/// ambiguous, and a check of that holder finds it.
#[test]
fn a_change_to_an_anchors_holder_checks_the_links_to_the_anchor() {
    let (_d, kb) = kb_of(&[
        ("t1.org", type_note("type:1", &["v:a", "v:mine"])),
        ("t2.org", type_note("type:2", &["v:a"])),
        ("n.org", note("n", "[[id:v:a][a]] [[id:v:mine][m]]")),
    ]);
    let s = scope(&kb, &ids(&["type:2"]));
    assert!(
        s.contains("n"),
        "the anchor's linker is out of scope: {s:?}"
    );
    let f = link_findings(&kb, &s);
    assert_eq!(
        rows(&f),
        vec![("n".into(), "v:a".into(), "ambiguous-target".into())]
    );
    assert_eq!(f[0].holders, ids(&["type:1", "type:2"]));
}

/// The KB as it holds the node now decides what is broken, not a file that
/// lags it: the file's old broken link is not reported, the body's new one
/// is, and no line is claimed for a link the file does not hold.
#[test]
fn a_stale_file_does_not_decide_what_is_broken() {
    let (_d, mut kb) = kb_of(&[("a.org", note("a", "[[id:old-gone][o]]"))]);
    let mut n = kb.get("a").unwrap().clone();
    assert!(n.source_file.is_some());
    n.body = "now [[id:new-gone][n]]".into();
    kb.insert(n);
    let f = link_findings(&kb, &scope(&kb, &ids(&["a"])));
    assert_eq!(
        rows(&f),
        vec![("a".into(), "new-gone".into(), "dangling".into())]
    );
    assert_eq!((f[0].file.clone(), f[0].line), (None, None));
}

/// A link in a node's continuation (the text after its subtree) is the
/// node's, as its edges are: it is checked too.
#[test]
fn a_link_in_the_continuation_is_checked() {
    let mut kb = KnowledgeBase::new();
    let mut n = crate::Node::new("c", "C", crate::NodeKind::Note, "clean body");
    n.continuation = Some("later [[id:cont-gone][g]]\n".into());
    kb.insert(n);
    let f = link_findings(&kb, &scope(&kb, &ids(&["c"])));
    assert_eq!(
        rows(&f),
        vec![("c".into(), "cont-gone".into(), "dangling".into())]
    );
}
