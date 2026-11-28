//! #1075: `org::parse_org` (the node-buffer save's segmentation) takes the
//! file node, and where its body starts, from mae-org.

use mae_kb::org::parse_org;

const DRAWER: &str = ":PROPERTIES:\n:ID: n1\n:KIND: widget\n:ROLE: kept\n:END:\n";
const REST: &str =
    "#+title: N\n\nBody [[id:x][x]].\n\n* Nested\n:PROPERTIES:\n:ID: n2\n:END:\nNested.\n";

fn has_own_drawer(body: &str) -> bool {
    body.lines().any(|l| l.trim() == ":ID: n1")
}

/// Every prefix Org allows before a file drawer gives the node the drawer
/// on line 1 gives it: same id, fields and body.
#[test]
fn a_prefix_org_allows_gives_the_same_node_as_none() {
    let plain = parse_org(&format!("{DRAWER}{REST}")).expect("file node");
    assert!(!has_own_drawer(&plain.body), "{:?}", plain.body);
    for prefix in ["\n", "\n\n\n", "# c\n", "\n# c\n# d\n", "  \n"] {
        let n = parse_org(&format!("{prefix}{DRAWER}{REST}"))
            .unwrap_or_else(|| panic!("prefix {prefix:?}: refused"));
        assert_eq!(n.id, "n1", "prefix {prefix:?}");
        assert_eq!(n.body, plain.body, "prefix {prefix:?}");
        assert_eq!(n.kind_str(), "widget", "prefix {prefix:?}");
        assert_eq!(n.properties, plain.properties, "prefix {prefix:?}");
        assert_eq!(n.title, "N", "prefix {prefix:?}");
    }
}

/// A drawer after a keyword or text is no file drawer (Org, mae-org): no
/// node, so no body that holds it.
#[test]
fn a_drawer_org_does_not_read_as_the_files_gives_no_node() {
    // The last two: a blank line after a comment, before the drawer. mae-org's
    // port of `org-element--current-element` reads no file drawer there.
    for prefix in [
        "#+title: N\n",
        "Prose.\n",
        "#+filetags: :a:\n\n",
        "# c\n\n# d\n",
        "# c\n\n",
    ] {
        assert!(
            parse_org(&format!("{prefix}{DRAWER}Body.\n")).is_none(),
            "prefix {prefix:?}"
        );
    }
}

/// The body keeps everything after the front matter, nested nodes included,
/// and the old cut's form: a CRLF text reads as it did (lines joined by `\n`).
#[test]
fn the_body_keeps_nested_nodes_and_the_old_line_form() {
    let n = parse_org(&format!("{DRAWER}{REST}")).unwrap();
    assert!(n.body.starts_with("Body "), "{:?}", n.body);
    assert!(n.body.contains(":ID: n2"), "{:?}", n.body);
    assert!(n.body.ends_with("Nested.\n"), "{:?}", n.body);
    let crlf = parse_org(
        &format!("\r\n{DRAWER}{REST}")
            .replace('\n', "\r\n")
            .replacen("\r\r\n", "\r\n", 1),
    )
    .expect("CRLF file node");
    assert_eq!(crlf.body, n.body, "CRLF reads as LF, as before");
}

/// Two drawers before the first headline: the old scan kept the LAST `:ID:`;
/// the file node is the first drawer's. A buffer that disagrees identifies
/// nothing rather than the wrong node.
#[test]
fn a_header_id_that_is_not_the_file_nodes_gives_no_node() {
    let text = format!("{DRAWER}Text.\n:PROPERTIES:\n:ID: other\n:END:\n");
    assert!(parse_org(&text).is_none());
}
