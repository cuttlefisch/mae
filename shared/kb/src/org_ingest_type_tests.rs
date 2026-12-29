//! A type note is ingested whole (ADR-121 D4): one node, its headline ids
//! anchors, nothing of the file lost. The oracle is the split reading every
//! other file gets (`split`), over the committed estate's real type notes and
//! a hand-written one: every line of every split body is in the whole body,
//! and every id the split made a node is still the note's or an anchor in it.

use super::*;
use std::collections::BTreeSet;

fn split_of(text: &str) -> OrgParseResult {
    let (doc, sem) = derive(text);
    let edits = checked_edits(text, &doc, &sem).unwrap_or_default();
    split(text, &sem, &edits)
}

const TYPE_NOTE: &str = ":PROPERTIES:\n:ID: type:t\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n\
#+title: T\nIntro [[id:other:1][o]].\n\
* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:END:\n\
** Physical\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\nThe bottom, see [[id:other:2][two]].\n\
** Platform\n:PROPERTIES:\n:ID: layer:platform\n:ORDER: 2\n:END:\n\
* Kind host\n:PROPERTIES:\n:DECL: kind\n:NAME: host\n:FACET_LAYER: [[id:layer:physical][p]]\n:END:\n\
Trailing text of the note.\n";

#[test]
fn a_type_note_is_one_node_whose_headline_ids_are_anchors() {
    let r = parse_file(TYPE_NOTE);
    assert_eq!(r.nodes.len(), 1);
    let n = &r.nodes[0];
    assert_eq!((n.id.as_str(), n.kind_str()), ("type:t", "kb-type"));
    let anchors = anchors_of_text(&n.body);
    for id in ["layer:physical", "layer:platform"] {
        assert!(anchors.contains(&id.to_string()), "{id}: {anchors:?}");
    }
    assert!(n.body.contains("Trailing text of the note."));
    // Every edge inside it, the nested headlines' included, is the note's.
    let dsts: BTreeSet<&str> = r
        .typed_links
        .iter()
        .map(|(_, l)| l.target.as_str())
        .collect();
    assert!(r.typed_links.iter().all(|(src, _)| src == "type:t"));
    for d in ["other:1", "other:2", "layer:physical"] {
        assert!(dsts.contains(d), "{d}: {dsts:?}");
    }
    // The split reading would have made the values nodes of their own.
    assert!(split_of(TYPE_NOTE).nodes.len() > 1);
}

/// The edges of the file: CRLF line ends kept, text before the drawer and a
/// note with nothing after its front matter.
#[test]
fn a_type_note_reads_whole_at_the_edges_of_the_file() {
    let crlf = TYPE_NOTE.replace('\n', "\r\n");
    let r = parse_file(&crlf);
    assert_eq!(r.nodes.len(), 1);
    assert!(r.nodes[0].body.contains("Trailing text of the note.\r\n"));
    assert!(anchors_of_text(&r.nodes[0].body).contains(&"layer:platform".to_string()));

    let leading = format!("# a comment first\n{TYPE_NOTE}");
    let r = parse_file(&leading);
    assert_eq!((r.nodes.len(), r.nodes[0].id.as_str()), (1, "type:t"));
    assert_eq!(r.nodes[0].body, parse_file(TYPE_NOTE).nodes[0].body);

    let empty = ":PROPERTIES:\n:ID: type:e\n:KIND: kb-type\n:END:\n#+title: E\n";
    let r = parse_file(empty);
    assert_eq!((r.nodes.len(), r.nodes[0].body.as_str()), (1, ""));
}

#[test]
fn any_other_file_is_split_as_before() {
    let text = TYPE_NOTE.replace(":KIND: kb-type", ":KIND: note");
    let r = parse_file(&text);
    assert_eq!(r.nodes.len(), split_of(&text).nodes.len());
    assert!(r.nodes.len() > 1);
}

/// Nothing vanishes: for every type note here, every line of every body (and
/// continuation) the split reading stores is a line of the whole body, and
/// every id the split made a node is the note's own or an anchor in its body.
#[test]
fn reading_a_type_note_whole_loses_no_line_and_no_id() {
    let estate =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/floor-estate");
    let mut texts = vec![TYPE_NOTE.to_string()];
    for dir in ["designs", "map", "runbooks"] {
        for e in std::fs::read_dir(estate.join(dir)).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with("type-") && name.ends_with(".org") {
                texts.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    assert!(texts.len() >= 4, "the estate's type notes were found");
    let mut split_ones = 0;
    for text in &texts {
        let whole = parse_file(text);
        assert_eq!(whole.nodes.len(), 1);
        let note = &whole.nodes[0];
        let lines: BTreeSet<&str> = note.body.lines().collect();
        let anchors: BTreeSet<String> = anchors_of_text(&note.body).into_iter().collect();
        let parts = split_of(text);
        split_ones += usize::from(parts.nodes.len() > 1);
        for n in &parts.nodes {
            for l in n.body.lines().chain(n.continuation_text().lines()) {
                assert!(
                    lines.contains(l),
                    "{}: line {l:?} of {} vanished",
                    note.id,
                    n.id
                );
            }
            // Whole, not just its lines: each part's body is a run of the
            // note's, in order.
            for piece in [n.body.as_str(), n.continuation_text()] {
                assert!(
                    note.body.contains(piece.trim_end_matches('\n')),
                    "{}: {}'s text is not one run of the note's body",
                    note.id,
                    n.id
                );
            }
            assert!(
                n.id == note.id || anchors.contains(&n.id),
                "{}: id {} vanished",
                note.id,
                n.id
            );
        }
        // And every edge the split derived is still derived, from the note.
        let edges: BTreeSet<(&str, &str)> = whole
            .typed_links
            .iter()
            .map(|(_, l)| (l.target.as_str(), l.rel_type.as_str()))
            .collect();
        for (_, l) in &parts.typed_links {
            assert!(
                edges.contains(&(l.target.as_str(), l.rel_type.as_str())),
                "{}: edge to {} vanished",
                note.id,
                l.target
            );
        }
    }
    assert!(
        split_ones >= 2,
        "the oracle compares notes the split reading did split"
    );
}
