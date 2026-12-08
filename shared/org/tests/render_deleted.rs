//! An `id:` link to a node in the bin (ADR-125 D6, the browser client's
//! requirement D6): the resolver's `deleted` map holds the title it had, and
//! the link renders as an unresolved link marked `data-state="deleted"`,
//! never as a broken one. A live target, a node on this page and a fuzzy
//! link are never read as deleted.

use mae_org::{
    parse, render_hast, render_html, semantics, ParseOptions, RenderOptions, Resolved, Resolver,
    DATA_STATES,
};

fn html(doc: &str, resolver: &Resolver) -> String {
    let d = parse(doc, &ParseOptions::default());
    render_html(&d, &semantics(&d), &RenderOptions::default(), resolver)
}

const DELETED: &str = r#"<span class="org-unresolved" data-state="deleted">"#;
const UNRESOLVED: &str = r#"<span class="org-unresolved">"#;

#[test]
fn a_link_to_a_deleted_node_shows_the_title_it_had() {
    // Two ids, so a renderer that showed any entry's title would be caught.
    let r = Resolver::default()
        .with_deleted("5f0c2a9e", "Backup procedure")
        .with_deleted("7b11d4c0", "Rack layout");
    let out = html("See [[id:7b11d4c0]].\n", &r);
    assert!(
        out.contains(&format!("{DELETED}Rack layout</span>")),
        "{out}"
    );
    assert!(!out.contains("Backup procedure"), "{out}");
    assert!(
        !out.contains("7b11d4c0"),
        "never the target as written: {out}"
    );
    assert!(!out.contains("<a "), "a deleted node is no link: {out}");
}

#[test]
fn a_description_wins_and_an_empty_title_shows_the_placeholder() {
    let r = Resolver::default()
        .with_deleted("a1", "Old name")
        .with_deleted("e2e", "");
    let out = html("[[id:a1][as written]]\n\n[[id:e2e]]\n", &r);
    assert!(
        out.contains(&format!("{DELETED}as written</span>")),
        "{out}"
    );
    assert!(!out.contains("Old name"), "{out}");
    // An E2E KB's bin has no titles: the placeholder, still marked deleted.
    assert!(out.contains(&format!("{DELETED}[?]</span>")), "{out}");
}

#[test]
fn a_live_target_is_never_deleted() {
    // A stale `deleted` entry beside a live one: live wins (titles never
    // lists an id in both, but the renderer must not depend on it).
    let r = Resolver::default()
        .with_target("n1", Resolved::new("/kb/k/-/n1").with_title("Live"))
        .with_deleted("n1", "Gone");
    let out = html("[[id:n1]]\n", &r);
    assert!(out.contains(r#"href="/kb/k/-/n1""#), "{out}");
    assert!(out.contains("Live"), "{out}");
    assert!(!out.contains("data-state"), "{out}");
    assert!(!out.contains("Gone"), "{out}");
}

#[test]
fn a_live_target_with_a_refused_href_is_unresolved_not_deleted() {
    let r = Resolver::default()
        .with_target("n1", Resolved::new("javascript:alert(1)"))
        .with_deleted("n1", "Gone");
    let out = html("[[id:n1]]\n", &r);
    assert!(out.contains(UNRESOLVED), "{out}");
    assert!(!out.contains("data-state"), "{out}");
    assert!(!out.contains("javascript"), "{out}");
}

#[test]
fn a_node_on_this_page_is_never_deleted() {
    let doc = "* Here\n:PROPERTIES:\n:ID: here\n:END:\n\nSee [[id:here]].\n";
    let r = Resolver::default().with_deleted("here", "Gone");
    let out = html(doc, &r);
    assert!(!out.contains("data-state"), "{out}");
    assert!(!out.contains("Gone"), "{out}");
}

#[test]
fn only_an_id_link_is_looked_up() {
    // A fuzzy link names a target or a headline, never a node id: the same
    // string in `deleted` leaves it a plain unresolved link.
    let r = Resolver::default().with_deleted("gone", "Gone");
    let out = html("[[gone]]\n", &r);
    assert!(!out.contains("data-state"), "{out}");
    assert!(!out.contains("Gone"), "{out}");
    // And an id not in the bin is unresolved, unmarked: missing, not deleted.
    let out = html("[[id:missing]]\n", &r);
    assert!(out.contains(UNRESOLVED), "{out}");
    assert!(!out.contains("data-state"), "{out}");
}

#[test]
fn the_title_it_had_is_text_never_markup() {
    let r = Resolver::default().with_deleted("x", "<b>Bold</b> & co");
    let out = html("[[id:x]]\n", &r);
    assert!(
        out.contains(&format!("{DELETED}&lt;b&gt;Bold&lt;/b&gt; &amp; co</span>")),
        "{out}"
    );
}

#[test]
fn deleted_is_a_declared_data_state_and_reaches_the_tree() {
    assert!(DATA_STATES.contains(&"deleted"));
    let d = parse("[[id:x]]\n", &ParseOptions::default());
    let r = Resolver::default().with_deleted("x", "T");
    let hast = render_hast(&d, &semantics(&d), &RenderOptions::default(), &r);
    let v: serde_json::Value = serde_json::from_str(&hast).unwrap();
    let span = find(&v, "span").expect("a span");
    assert_eq!(span["properties"]["dataState"], "deleted", "{hast}");
    assert_eq!(
        span["properties"]["className"][0], "org-unresolved",
        "{hast}"
    );
    assert_eq!(span["children"][0]["value"], "T", "{hast}");
}

/// The first element named `tag`, depth first.
fn find<'a>(v: &'a serde_json::Value, tag: &str) -> Option<&'a serde_json::Value> {
    if v["tagName"] == tag {
        return Some(v);
    }
    let kids = v.as_array().or_else(|| v["children"].as_array())?;
    kids.iter().find_map(|k| find(k, tag))
}
