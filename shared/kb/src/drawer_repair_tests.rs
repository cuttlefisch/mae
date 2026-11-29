use super::*;
use crate::{Node, NodeKind};
use proptest::prelude::*;
use std::collections::HashMap;

fn node(id: &str, title: &str, body: &str) -> Node {
    Node::new(id, title, NodeKind::Note, body)
}

fn repaired(p: Plan) -> (String, Option<String>) {
    match p {
        Plan::Repair { body, kind } => (body, kind),
        other => panic!("expected a repair, got {other:?}"),
    }
}

#[test]
fn a_file_drawer_and_its_keywords_are_removed_and_the_rest_kept_byte_for_byte() {
    let body = ":PROPERTIES:\n:ID: n1\n:KIND: procedure\n:OWNER: ops\n:END:\n#+title: Restart\n#+filetags: :ops:\n\nStep one.\n* Child\n:PROPERTIES:\n:ID: n2\n:END:\nchild text\n* Plain heading\nmore\n";
    let mut n = node("n1", "Restart", body).with_tags(["ops", "inherited"]);
    n.properties = HashMap::from([("owner".to_string(), "ops".to_string())]);
    let (b, kind) = repaired(plan(&n));
    // Nested headlines stay: in a native KB the text after `n2` lives nowhere else.
    assert_eq!(
        b,
        "Step one.\n* Child\n:PROPERTIES:\n:ID: n2\n:END:\nchild text\n* Plain heading\nmore\n"
    );
    assert_eq!(
        kind.as_deref(),
        Some("procedure"),
        "a row holding note gets its drawer's kind"
    );
}

#[test]
fn a_headline_nodes_own_headline_and_drawer_are_removed() {
    let body =
        "** TODO Restart :ops:\n:PROPERTIES:\n:ID: h1\n:END:\n\nStep one.\n\n*** Detail\nx\n";
    let mut n = node("h1", "Restart", body).with_tags(["ops"]);
    n.todo_state = Some("TODO".into());
    let (b, kind) = repaired(plan(&n));
    // Blank lines between the drawer and the text go, as the node-buffer
    // save drops them; blank lines inside the text stay.
    assert_eq!(b, "Step one.\n\n*** Detail\nx\n");
    assert_eq!(kind, None);
    let mut fixed = n.clone();
    fixed.body = b;
    let again = crate::org::parse_org(&crate::export::node_to_org(&fixed)).unwrap();
    assert_eq!(
        again.body, fixed.body,
        "the repaired body survives an unchanged node-buffer save"
    );
}

#[test]
fn a_headline_holding_anything_its_fields_lack_is_refused() {
    let drawer = ":PROPERTIES:\n:ID: n1\n:END:\nx\n";
    let with = |head: &str, title: &str, todo: Option<&str>, pri: Option<char>, tags: &[&str]| {
        let mut n = node("n1", title, &format!("{head}\n{drawer}")).with_tags(tags.iter().copied());
        n.todo_state = todo.map(str::to_string);
        n.priority = pri;
        plan(&n)
    };
    let refused = Plan::Refuse(Refusal::HeadlineDiffers);
    // Every part of the headline is in the fields: repaired.
    assert!(matches!(
        with(
            "* DONE [#A] Fix it :ops:x:",
            "Fix it",
            Some("DONE"),
            Some('A'),
            &["ops", "x"]
        ),
        Plan::Repair { .. }
    ));
    assert!(matches!(
        with("*** Fix it", "Fix it", None, None, &[]),
        Plan::Repair { .. }
    ));
    // A part the fields lack would be lost: refused.
    assert_eq!(
        with("* DONE Fix it", "Fix it", None, None, &[]),
        refused,
        "todo keyword"
    );
    assert_eq!(
        with("* [#A] Fix it", "Fix it", None, None, &[]),
        refused,
        "priority cookie"
    );
    assert_eq!(
        with("* Fix it :ops:", "Fix it", None, None, &[]),
        refused,
        "tag"
    );
    assert_eq!(
        with("* Fix it now", "Fix it", None, None, &[]),
        refused,
        "an extra word"
    );
    assert_eq!(
        with("* Banana", "an", None, None, &[]),
        refused,
        "a substring is not the title"
    );
    assert_eq!(
        with("* Whatever", "", None, None, &[]),
        refused,
        "an empty title holds nothing"
    );
    assert_eq!(
        with("* TODO Fix it", "Fix it", Some("DONE"), None, &[]),
        refused,
        "another todo state"
    );
    // A second `:ID:` naming another node.
    let n = node("n1", "T", ":PROPERTIES:\n:ID: n1\n:ID: other\n:END:\nx\n");
    assert_eq!(plan(&n), Plan::Refuse(Refusal::MalformedDrawer));
}

#[test]
fn a_bare_title_line_before_the_drawer_is_the_headline_with_its_stars_lost() {
    let body = "Restart\n:PROPERTIES:\n:ID: h1\n:END:\nStep one.\n";
    assert_eq!(
        repaired(plan(&node("h1", "Restart", body))).0,
        "Step one.\n"
    );
    // Any other text before the drawer is not the node's: refused.
    let body = "Restart now\n:PROPERTIES:\n:ID: h1\n:END:\nStep one.\n";
    assert_eq!(
        plan(&node("h1", "Restart", body)),
        Plan::Refuse(Refusal::TextBeforeDrawer)
    );
}

#[test]
fn bodies_without_their_own_drawer_are_clean() {
    for body in [
        "",
        "Just text.\n",
        "* Heading\n:PROPERTIES:\n:ID: other\n:END:\n",
        ":PROPERTIES:\n:ID: someone-else\n:END:\ntext\n",
        "Text first\n* H\n:PROPERTIES:\n:ID: n1\n:END:\n",
    ] {
        assert_eq!(plan(&node("n1", "T", body)), Plan::Clean, "{body:?}");
    }
}

#[test]
fn each_value_no_field_holds_refuses_the_node() {
    let cases: Vec<(&str, Refusal)> = vec![
        (
            "# a comment\n:PROPERTIES:\n:ID: n1\n:END:\nx\n",
            Refusal::TextBeforeDrawer,
        ),
        (
            "words\n:PROPERTIES:\n:ID: n1\n:END:\nx\n",
            Refusal::TextBeforeDrawer,
        ),
        (
            ":PROPERTIES:\n:ID: n1\n:END:\n#+date: 2026-01-01\nx\n",
            Refusal::KeywordWithoutField("date".into()),
        ),
        (
            ":PROPERTIES:\n:ID: n1\n:END:\n#+title: Other\nx\n",
            Refusal::TitleDiffers,
        ),
        (
            ":PROPERTIES:\n:ID: n1\n:END:\n#+filetags: :missing:\nx\n",
            Refusal::TagsDiffer,
        ),
        (
            ":PROPERTIES:\n:ID: n1\n:OWNER: ops\n:END:\nx\n",
            Refusal::PropertyNotInFields("owner".into()),
        ),
        (
            ":PROPERTIES:\n:ID: n1\nnot a property\n:END:\nx\n",
            Refusal::MalformedDrawer,
        ),
        (
            "** T\nSCHEDULED: <2026-01-01>\n:PROPERTIES:\n:ID: n1\n:END:\nx\n",
            Refusal::PlanningLine,
        ),
        (
            "** Something else\n:PROPERTIES:\n:ID: n1\n:END:\nx\n",
            Refusal::HeadlineDiffers,
        ),
        (
            ":PROPERTIES:\n:ID: n1\n:END:\n:PROPERTIES:\n:ID: n1\n:END:\nx\n",
            Refusal::SecondDrawer,
        ),
    ];
    for (body, why) in cases {
        assert_eq!(
            plan(&node("n1", "T", body)),
            Plan::Refuse(why.clone()),
            "{body:?}"
        );
    }
}

#[test]
fn a_drawer_kind_never_overrides_a_different_domain_kind() {
    let body = ":PROPERTIES:\n:ID: n1\n:KIND: step\n:END:\nx\n";
    let mut n = node("n1", "T", body);
    n.set_kind_written("procedure");
    assert_eq!(plan(&n), Plan::Refuse(Refusal::KindConflict));
    // The same kind in another case is the same kind: nothing to restore.
    n.set_kind_written("STEP");
    assert_eq!(repaired(plan(&n)).1, None);
}

#[test]
fn aliases_compare_as_sets_with_quoting() {
    let body = ":PROPERTIES:\n:ID: n1\n:ALIASES: \"Big Thing\" small\n:END:\nx\n";
    let n = node("n1", "T", body).with_aliases(["small", "Big Thing"]);
    assert_eq!(repaired(plan(&n)).0, "x\n");
    let n = node("n1", "T", body).with_aliases(["small"]);
    assert_eq!(plan(&n), Plan::Refuse(Refusal::AliasesDiffer));
}

#[test]
fn a_repaired_body_plans_clean_again() {
    let body = ":PROPERTIES:\n:ID: n1\n:END:\n#+title: T\n\nx\n";
    let mut n = node("n1", "T", body);
    n.body = repaired(plan(&n)).0;
    assert_eq!(plan(&n), Plan::Clean, "idempotent");
}

// ---------------------------------------------------------------- property

fn word() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9]{0,7}"
}

/// A body line that is neither blank, a keyword, a drawer line nor a link.
fn body_line() -> impl Strategy<Value = String> {
    prop_oneof![
        "[A-Za-z][A-Za-z0-9 .,]{0,30}",
        word().prop_map(|w| format!("* {w}")),
        word().prop_map(|w| format!("** {w}")),
        word().prop_map(|w| format!("- {w}")),
    ]
}

prop_compose! {
    fn any_node()(
        id in "[a-z0-9]{4,12}",
        title in "[A-Za-z][A-Za-z0-9 ]{0,20}[A-Za-z0-9]",
        kind in prop_oneof![Just(String::new()), word()],
        tags in proptest::collection::vec(word(), 0..3),
        props in proptest::collection::hash_map(word(), word(), 0..3),
        first in "[A-Za-z][A-Za-z0-9 .,]{0,30}",
        rest in proptest::collection::vec(body_line(), 0..6),
    ) -> (Node, String) {
        let mut body = first;
        body.push('\n');
        for l in rest { body.push_str(&l); body.push('\n'); }
        let props: HashMap<String, String> =
            props.into_iter().filter(|(k, _)| k != "id" && k != "kind" && k != "aliases").collect();
        let mut n = Node::new(id, title, NodeKind::Note, body).with_tags(tags);
        n.properties = props;
        if !kind.is_empty() { n.set_kind_written(&kind); }
        let kind = n.kind_str().to_string();
        (n, kind)
    }
}

proptest! {
    /// The defect, reproduced: the old parser stored a file node's whole
    /// rendering (`node_to_org`: drawer, `#+title`, tags, blank line, body)
    /// as its body, and kept only `note` as its kind. The repair gives back
    /// exactly the body, and the kind the drawer names. Re-rendering the
    /// repaired node gives the same org text as the original minus the
    /// duplicated drawer: the export is the original's.
    #[test]
    fn the_old_parsers_body_repairs_to_the_original((orig, kind) in any_node()) {
        let mut stored = orig.clone();
        stored.body = crate::export::node_to_org(&orig);
        stored.set_kind_written("note");
        let (body, restored) = repaired(plan(&stored));
        prop_assert_eq!(&body, &orig.body);
        let want = (!is_note(&kind)).then(|| kind.clone());
        prop_assert_eq!(&restored, &want);
        let mut fixed = stored.clone();
        fixed.body = body;
        fixed.set_kind_written(restored.as_deref().unwrap_or("note"));
        prop_assert_eq!(crate::export::node_to_org(&fixed), crate::export::node_to_org(&orig));
        prop_assert_eq!(plan(&fixed), Plan::Clean);
    }

    /// Any body: a plan never panics, a repair is always a suffix of the
    /// stored body, and repairing twice changes nothing.
    #[test]
    fn a_repair_is_a_suffix_and_idempotent(
        id in "[a-z0-9]{1,6}",
        lines in proptest::collection::vec(prop_oneof![
            Just(":PROPERTIES:".to_string()), Just(":END:".to_string()),
            "[a-z0-9]{1,6}".prop_map(|v| format!(":ID: {v}")),
            word().prop_map(|w| format!(":{w}: v")),
            word().prop_map(|w| format!("#+{w}: v")),
            Just(String::new()), body_line(), Just("# c".to_string()),
        ], 0..12),
    ) {
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let n = Node::new(id, "v", NodeKind::Note, body.clone());
        if let Plan::Repair { body: b, .. } = plan(&n) {
            prop_assert!(body.ends_with(&b));
            let mut again = n.clone();
            again.body = b;
            prop_assert_eq!(plan(&again), Plan::Clean);
        }
    }
}
