//! ADR-127 M1: the read payloads over a small KB with a known chain,
//! a rests-on b rests-on c, and d that only mentions c.

use super::*;
use crate::{CozoKbStore, Node, NodeKind};

fn chain() -> CozoKbStore {
    let s = CozoKbStore::open_mem().unwrap();
    for (id, body) in [
        ("c", "The loan period is 21 days."),
        (
            "b",
            "Stamp 21 days ahead, as [[id:c?rel=rests-on][the period]] says.",
        ),
        ("a", "Notices follow [[id:b?rel=rests-on][the desk]]."),
        ("d", "See [[id:c][the period]]."),
    ] {
        s.insert_node(&Node::new(id, id.to_uppercase(), NodeKind::Note, body))
            .unwrap();
    }
    s
}

fn reached(v: &Value) -> Vec<(String, u64)> {
    v["reached"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_string(),
                r["hops"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn impact(s: &CozoKbStore, id: &str, spec: &str, max: Option<usize>) -> Value {
    let q = ImpactQuery::new(id, spec, max).unwrap();
    let w = q.run(s).unwrap();
    q.to_json(s, &w).unwrap()
}

#[test]
fn impact_of_c_is_b_then_a_and_never_the_plain_mention() {
    let s = chain();
    let v = impact(&s, "c", "over rests-on depth 3", None);
    assert_eq!(reached(&v), [("b".into(), 1), ("a".into(), 2)]);
    assert_eq!(v["truncated"], false);
    assert_eq!(v["depth"], 3);
    assert_eq!(v["relations"], json!(["rests-on"]));
    // Each path is a list of edges as stored (src -> dst).
    assert_eq!(
        v["paths"],
        json!([
            [{"src": "b", "dst": "c", "rel": "rests-on", "origin": "body"}],
            [{"src": "b", "dst": "c", "rel": "rests-on", "origin": "body"},
             {"src": "a", "dst": "b", "rel": "rests-on", "origin": "body"}]
        ])
    );
}

#[test]
fn impact_is_bounded_by_depth_and_by_the_node_budget() {
    let s = chain();
    let v = impact(&s, "c", "over rests-on", None);
    assert_eq!(reached(&v), [("b".into(), 1)], "depth 1 when absent");
    assert_eq!(v["truncated"], false);
    let v = impact(&s, "c", "over rests-on depth 3", Some(1));
    assert_eq!(reached(&v), [("b".into(), 1)]);
    assert_eq!(v["truncated"], true, "the budget ran out and says so");
    assert_eq!(v["max_nodes"], 1);
    // A budget is never raised above the default.
    let v = impact(&s, "c", "over rests-on", Some(usize::MAX));
    assert_eq!(v["max_nodes"], Limits::default().max_nodes);
    // `references` is the relation of the plain mention: d, and only d.
    let v = impact(&s, "c", "over references", None);
    assert_eq!(reached(&v), [("d".into(), 1)]);
}

#[test]
fn a_missing_node_or_a_bad_spec_is_an_error_not_an_empty_impact() {
    let s = chain();
    let q = ImpactQuery::new("nope", "over rests-on", None).unwrap();
    assert!(q.run(&s).unwrap_err().contains("No KB node"));
    assert!(ImpactQuery::new("c", "rests-on", None).is_err());
    assert!(ImpactQuery::new("c", "over rests-on depth 99", None).is_err());
}

#[test]
fn withholding_a_node_drops_every_path_that_names_it() {
    let s = chain();
    let q = ImpactQuery::new("c", "over rests-on depth 3", None).unwrap();
    let mut w = q.run(&s).unwrap();
    assert_eq!(retain_nodes(&mut w, |id| id != "b"), 1);
    let v = q.to_json(&s, &w).unwrap();
    assert_eq!(reached(&v), [("a".into(), 2)]);
    assert_eq!(v["paths"], json!([]), "both paths pass through b");
}

#[test]
fn suggestions_are_listed_bounded_and_counted() {
    let s = chain();
    for (n, cat) in [("a", "orphan"), ("b", "orphan"), ("c", "broken_link")] {
        s.insert_suggestion(n, cat, &format!("{n} {cat}"), "{}", 1.0)
            .unwrap();
    }
    let all = |v: &Value| -> Vec<String> {
        v["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["node_id"].as_str().unwrap().to_string())
            .collect()
    };
    let v = suggestions_json(&s, None, None, None, |_| true).unwrap();
    assert_eq!(all(&v), ["a", "b", "c"]);
    assert_eq!(
        (v["total"].as_u64(), v["truncated"].as_bool()),
        (Some(3), Some(false))
    );
    assert_eq!(v["suggestions"][0]["suggested_action"], "{}");
    let v = suggestions_json(&s, None, None, Some(2), |_| true).unwrap();
    assert_eq!(all(&v), ["a", "b"]);
    assert_eq!(v["truncated"], true);
    let v = suggestions_json(&s, Some("broken_link"), None, None, |_| true).unwrap();
    assert_eq!(all(&v), ["c"]);
    let v = suggestions_json(&s, None, None, None, |id| id != "b").unwrap();
    assert_eq!(all(&v), ["a", "c"]);
    assert_eq!(v["withheld"], 1, "a withheld row is counted, not hidden");
    let v = suggestions_json(&s, None, Some("dismissed"), None, |_| true).unwrap();
    assert_eq!(all(&v), Vec::<String>::new());
}

/// ADR-127 D1a: the all-or-nothing refusal costs no edge, and the reports say
/// where it fired. `[[ [[URL]] ]]` is what makes the whole rewrite refused.
#[test]
fn a_refused_rewrite_keeps_every_edge_and_is_counted() {
    let links = "[[id:t?rel=rests-on][the rule]] and [[id:u][it]]";
    let mut edges = Vec::new();
    for (trigger, kept) in [("", false), ("[[ [[https://example.org]] ]] ", true)] {
        let s = CozoKbStore::open_mem().unwrap();
        let org = format!(":PROPERTIES:\n:ID: n\n:END:\n#+title: N\n{trigger}{links}\n");
        for n in crate::org_ingest::parse_nodes(&org) {
            s.insert_node(&n).unwrap();
        }
        for id in ["t", "u"] {
            s.insert_node(&Node::new(id, id, NodeKind::Note, "x"))
                .unwrap();
        }
        let node = s.get_node("n").unwrap().unwrap();
        assert_eq!(node.body.contains("[[id:"), kept, "{}", node.body);
        let reason = crate::org_ingest::KEPT_OTHER_EDGES;
        let (rows, want) = if kept {
            (
                vec![("body", reason)],
                json!([{"id": "n", "text": "body", "reason": reason}]),
            )
        } else {
            (vec![], json!([]))
        };
        assert_eq!(links_kept_as_written(&node), rows);
        let mut found = Vec::new();
        for (target, spec) in [("t", "over rests-on"), ("u", "over references")] {
            let v = impact(&s, target, spec, None);
            assert_eq!(reached(&v), [("n".into(), 1)], "{spec}");
            assert_eq!(v["links_kept_as_written"], want, "{spec}");
            found.push(v["paths"].clone());
        }
        edges.push(found);
    }
    assert_eq!(edges[0], edges[1], "the same edges, refused or not");
}

/// ADR-127 D1a, the edge list: "kept byte for byte" and "gives no edge" are
/// different sets. One fixture per place a link is kept as written; `{L}` is
/// the link to `t`.
#[test]
fn each_place_a_link_is_kept_as_written_says_whether_it_is_an_edge() {
    const L: &str = "[[id:tx][the rule]]";
    let edge = |org_after_drawer: &str, drawer: &str, spec: &str| {
        let s = CozoKbStore::open_mem().unwrap();
        let org = format!(":PROPERTIES:\n:ID: n\n{drawer}:END:\n#+title: N\n{org_after_drawer}");
        for n in crate::org_ingest::parse_nodes(&org) {
            s.insert_node(&n).unwrap();
        }
        s.insert_node(&Node::new("tx", "tx", NodeKind::Note, "x"))
            .unwrap();
        let body = s.get_node("n").unwrap().unwrap().body;
        let v = impact(&s, "tx", spec, None);
        (body, reached(&v) == [("n".to_string(), 1)])
    };
    // (place, the text with the link in it, is it an edge)
    let places: &[(&str, &str, bool)] = &[
        ("table row", "| a | {L} |\n", true),
        ("indented table row", "  | {L} |\n", true),
        ("plain link", "See id:tx now.\n", true),
        ("angle link", "See <id:tx> now.\n", true),
        (
            "inside a web address",
            "x https://[[id:tx][host]]/p\n",
            false,
        ),
        ("noexport subtree", "x\n* A :noexport:\n{L}\n", false),
        ("COMMENT subtree", "x\n* COMMENT A\n{L}\n", false),
        ("comment line", "x\n# {L}\n", false),
        (
            "comment block",
            "#+begin_comment\n{L}\n#+end_comment\n",
            false,
        ),
        (
            "export block",
            "#+begin_export html\n{L}\n#+end_export\n",
            false,
        ),
        ("src block", "#+begin_src text\n{L}\n#+end_src\n", false),
        (
            "example block",
            "#+begin_example\n{L}\n#+end_example\n",
            false,
        ),
        ("fixed width", "x\n: {L}\n", false),
        ("verbatim", "x ={L}= y\n", false),
        ("code", "x ~{L}~ y\n", false),
        ("export snippet", "x @@html:{L}@@\n", false),
        ("inline source", "x src_sh{echo {L}}\n", false),
        ("macro", "x {{{m({L})}}}\n", false),
        ("latex fragment", "x ${L}$\n", false),
        ("drawer", "x\n:LOGBOOK:\n{L}\n:END:\n", false),
        ("unreferenced footnote", "x\n\n[fn:u] {L}\n", false),
        ("name value", "x\n\n#+name: {L}\ny\n", false),
        ("results value", "x\n\n#+results: {L}\n: y\n", false),
        (
            "header value",
            "x\n\n#+header: {L}\n#+begin_src sh\n#+end_src\n",
            false,
        ),
        ("export keyword value", "x\n#+html: {L}\n", false),
        ("transclude value", "x\n#+transclude: {L}\n", false),
        ("link keyword value", "x\n#+link: k {L}\n", false),
    ];
    let mut wrong = Vec::new();
    for (place, text, want) in places {
        let (body, got) = edge(&text.replace("{L}", L), "", "over references");
        let link = if text.contains("{L}") { L } else { "id:tx" };
        assert!(
            body.contains(link),
            "{place}: not kept as written: {body:?}"
        );
        if got != *want {
            wrong.push((*place, got));
        }
    }
    assert_eq!(wrong, Vec::<(&str, bool)>::new(), "(place, is an edge)");

    // A drawer value is an edge of the relation its key names, not of
    // `references`: the node's own drawer, and an id-less heading's.
    let value = format!(":rests: {L}\n");
    let under = format!("x\n* A\n:PROPERTIES:\n{value}:END:\n");
    for (text, drawer) in [("x\n", value.as_str()), (under.as_str(), "")] {
        assert!(edge(text, drawer, "over rests").1, "{text:?} {drawer:?}");
    }
    assert!(!edge("x\n", &value, "over references").1);

    // Not in the stored text: a leading-block keyword.
    let (body, got) = edge(&format!("#+author: {L}\ny\n"), "", "over references");
    assert!(!body.contains("id:tx") && !got, "{body:?}");
    // Nor in a heading node's own line.
    let s = CozoKbStore::open_mem().unwrap();
    let org = format!("* A {L}\n:PROPERTIES:\n:ID: h\n:END:\ny\n");
    for n in crate::org_ingest::parse_nodes(&org) {
        s.insert_node(&n).unwrap();
    }
    s.insert_node(&Node::new("tx", "tx", NodeKind::Note, "x"))
        .unwrap();
    assert!(reached(&impact(&s, "tx", "over references", None)).is_empty());
}

/// A shape reported as tripping the refusal: `#+title`, `#+language`,
/// headings that are no nodes, a src block, plain id links in list items and
/// prose. It does not. What keeps such a note's links as written is a heading
/// the export leaves out (ADR-112 D2), and that is no refusal.
#[test]
fn a_procedure_note_is_rewritten_unless_its_heading_is_excluded() {
    for (tag, sep) in [("", "\n"), ("", "\r\n"), (" :noexport:", "\n")] {
        let org = format!(
            ":PROPERTIES:\n:ID: n\n:END:\n#+title: Step\n#+language: es\n\n\
             * Before{tag}\n- Open [[id:a][the valve]] first.\n- Then [[id:b][the log]].\n\n\
             * Do{tag}\n#+begin_src sh\necho ok\n#+end_src\nRead [[id:c][step two]] after.\n"
        )
        .replace('\n', sep);
        let nodes = crate::org_ingest::parse_nodes(&org);
        let body = &nodes[0].body;
        let as_written = body.matches("[[id:").count();
        assert_eq!(as_written, if tag.is_empty() { 0 } else { 3 }, "{body:?}");
        assert_eq!(links_kept_as_written(&nodes[0]), vec![], "{body:?}");
    }
}

/// `--dump-inputs` writes notes' titles and text, and truncating a file is not
/// undone: the output is never inside the directory it reads, by any route,
/// and never an existing file (a hard link or symlink to a note is one).
#[test]
fn the_dump_output_is_never_in_the_notes_directory_nor_an_existing_file() {
    let tmp = tempfile::tempdir().unwrap();
    let notes = tmp.path().join("notes");
    let out = tmp.path().join("out");
    std::fs::create_dir_all(notes.join("sub")).unwrap();
    std::fs::create_dir(&out).unwrap();
    let note = notes.join("n.org");
    std::fs::write(&note, "the note").unwrap();
    std::fs::hard_link(&note, out.join("hard")).unwrap();
    let mut refused = vec![
        note.clone(),
        notes.join("new.jsonl"),
        notes.join("sub/new.jsonl"),
        out.join("../notes/new.jsonl"),
        out.join("hard"),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&notes, out.join("dirlink")).unwrap();
        std::os::unix::fs::symlink(&note, out.join("filelink")).unwrap();
        std::os::unix::fs::symlink(notes.join("later.jsonl"), out.join("dangling")).unwrap();
        refused.extend(["dirlink/new.jsonl", "filelink", "dangling"].map(|p| out.join(p)));
    }
    for path in &refused {
        assert!(create_dump_file(&notes, path).is_err(), "{path:?}");
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "the note");
    }
    for name in ["new.jsonl", "sub/new.jsonl", "later.jsonl"] {
        assert!(!notes.join(name).exists(), "{name} was created");
    }
    // Outside it, a new file is written; a sibling whose name starts like the
    // directory's is outside it.
    assert!(create_dump_file(&notes, &out.join("in.jsonl")).is_ok());
    assert!(create_dump_file(&notes, &tmp.path().join("notes-dump.jsonl")).is_ok());
}
