//! ADR-127 M1 through Scheme: `kb-impact`, `kb-claim-hash`, `kb-suggestions`
//! over a small KB with a known chain, a rests-on b rests-on c, and d that
//! only mentions c. Each returns the MCP tool's payload as an alist.

use crate::runtime::SchemeRuntime;
use mae_core::Editor;
use mae_kb::{CozoKbStore, KbStore, Node, NodeKind};
use std::sync::Arc;

fn setup() -> (SchemeRuntime, Arc<CozoKbStore>) {
    let s = Arc::new(CozoKbStore::open_mem().unwrap());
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
    let mut editor = Editor::new();
    editor.kb.store = Some(s.clone());
    let mut rt = SchemeRuntime::new().unwrap();
    rt.inject_editor_state(&editor);
    (rt, s)
}

fn eval(rt: &mut SchemeRuntime, code: &str) -> String {
    rt.eval(code).unwrap_or_else(|e| panic!("{code}: {e:?}"))
}

const FIELD: &str = "(define (field r k) (cdr (assoc k r)))
(define (ids r) (map (lambda (x) (field x \"id\")) (vector->list (field r \"reached\"))))
(define (hops r) (map (lambda (x) (field x \"hops\")) (vector->list (field r \"reached\"))))";

#[test]
fn kb_impact_returns_the_chain_within_depth_and_reports_truncation() {
    let (mut rt, _) = setup();
    eval(&mut rt, FIELD);
    eval(
        &mut rt,
        "(define r (kb-impact \"c\" \"over rests-on depth 3\"))",
    );
    assert_eq!(eval(&mut rt, "(equal? (ids r) '(\"b\" \"a\"))"), "#t");
    assert_eq!(eval(&mut rt, "(hops r)"), "(1 2)");
    assert_eq!(eval(&mut rt, "(field r \"truncated\")"), "#f");
    assert_eq!(eval(&mut rt, "(field r \"depth\")"), "3");
    assert_eq!(eval(&mut rt, "(vector-length (field r \"paths\"))"), "2");
    // Depth 1: only the direct dependent.
    eval(&mut rt, "(define r1 (kb-impact \"c\" \"over rests-on\"))");
    assert_eq!(eval(&mut rt, "(equal? (ids r1) '(\"b\"))"), "#t");
    // A budget of one node: truncated, and said.
    eval(
        &mut rt,
        "(define rt1 (kb-impact \"c\" \"over rests-on depth 3\" 1))",
    );
    assert_eq!(eval(&mut rt, "(equal? (ids rt1) '(\"b\"))"), "#t");
    assert_eq!(eval(&mut rt, "(field rt1 \"truncated\")"), "#t");
    // The plain mention is `references`, never `rests-on`.
    eval(&mut rt, "(define rr (kb-impact \"c\" \"over references\"))");
    assert_eq!(eval(&mut rt, "(equal? (ids rr) '(\"d\"))"), "#t");
}

#[test]
fn kb_impact_refuses_a_missing_node_and_a_bad_spec() {
    let (mut rt, _) = setup();
    assert!(rt.eval("(kb-impact \"nope\" \"over rests-on\")").is_err());
    assert!(rt.eval("(kb-impact \"c\" \"rests-on\")").is_err());
    assert!(rt.eval("(kb-impact \"c\" \"over rests-on\" -1)").is_err());
}

#[test]
fn kb_claim_hash_returns_the_shared_definition() {
    let (mut rt, s) = setup();
    let node = s.get_node("b").unwrap().unwrap();
    let expected = mae_kb::claim::claim_hash(&node, &Default::default()).unwrap();
    eval(&mut rt, FIELD);
    eval(&mut rt, "(define h (kb-claim-hash \"b\"))");
    assert_eq!(
        eval(
            &mut rt,
            &format!("(equal? (field h \"claim_hash\") \"{expected}\")")
        ),
        "#t"
    );
    assert_eq!(eval(&mut rt, "(field h \"scheme\")"), "mae-claim/1");
    assert!(rt.eval("(kb-claim-hash \"nope\")").is_err());
}

#[test]
fn kb_suggestions_returns_the_queue_bounded() {
    let (mut rt, s) = setup();
    for (n, cat) in [("a", "orphan"), ("b", "orphan"), ("c", "broken_link")] {
        s.insert_suggestion(n, cat, "m", "{}", 1.0).unwrap();
    }
    eval(&mut rt, FIELD);
    let nodes = "(define (nodes r) (map (lambda (x) (field x \"node_id\")) (vector->list (field r \"suggestions\"))))";
    eval(&mut rt, nodes);
    eval(&mut rt, "(define q (kb-suggestions))");
    assert_eq!(
        eval(&mut rt, "(equal? (nodes q) '(\"a\" \"b\" \"c\"))"),
        "#t"
    );
    assert_eq!(eval(&mut rt, "(field q \"total\")"), "3");
    eval(&mut rt, "(define q1 (kb-suggestions \"orphan\" #f 1))");
    assert_eq!(eval(&mut rt, "(equal? (nodes q1) '(\"a\"))"), "#t");
    assert_eq!(eval(&mut rt, "(field q1 \"truncated\")"), "#t");
    eval(&mut rt, "(define q2 (kb-suggestions #f \"dismissed\"))");
    assert_eq!(eval(&mut rt, "(nodes q2)"), "()");
}

#[test]
fn without_a_store_each_primitive_is_an_error_not_an_empty_answer() {
    let mut rt = SchemeRuntime::new().unwrap();
    rt.inject_editor_state(&Editor::new());
    for code in [
        "(kb-impact \"c\" \"over rests-on\")",
        "(kb-claim-hash \"c\")",
        "(kb-suggestions)",
    ] {
        assert!(rt.eval(code).is_err(), "{code}");
    }
}
