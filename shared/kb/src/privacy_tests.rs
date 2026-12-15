//! The rule that makes a node private, checked on its own.

use super::*;
use crate::{Node, NodeKind};
use std::path::Path;

fn node_with(props: &[(&str, &str)]) -> Node {
    let mut n = Node::new("n:x", "X", NodeKind::Note, "body");
    for (k, v) in props {
        n.properties.insert(k.to_string(), v.to_string());
    }
    n
}

#[test]
fn any_value_but_public_is_private_and_the_key_is_caseless() {
    for (key, value, private) in [
        ("MAE_VISIBILITY", "private", true),
        ("mae_visibility", "Private", true),
        // A typo, or a value nobody defined, fails closed.
        ("MAE_VISIBILITY", "privat", true),
        ("MAE_VISIBILITY", "", true),
        ("Mae_Visibility", " PUBLIC ", false),
        ("VISIBILITY", "private", false),
    ] {
        assert_eq!(
            is_private(&node_with(&[(key, value)])),
            private,
            "{key}: {value:?}"
        );
    }
    assert!(!is_private(&node_with(&[])));
}

#[test]
fn marking_replaces_every_spelling_of_the_key() {
    let mut n = node_with(&[("mae_visibility", "public"), ("OTHER", "kept")]);
    mark(&mut n);
    assert!(is_private(&n));
    let keys: Vec<_> = n
        .properties
        .keys()
        .filter(|k| k.eq_ignore_ascii_case(VISIBILITY_KEY))
        .collect();
    assert_eq!(keys, [VISIBILITY_KEY], "one key, the canonical one");
    assert_eq!(n.properties["OTHER"], "kept");
}

#[test]
fn only_local_audiences_see_a_private_node() {
    let private = node_with(&[(VISIBILITY_KEY, PRIVATE)]);
    let public = node_with(&[]);
    for a in [
        Audience::LocalHuman,
        Audience::LocalModel,
        Audience::RemoteModel,
        Audience::Peer,
        Audience::Site,
        Audience::ExportFile,
    ] {
        assert_eq!(visible_to(&private, a), a.is_local(), "{a:?}");
        assert!(visible_to(&public, a), "{a:?}");
    }
}

#[test]
fn a_file_is_private_by_its_name_alone() {
    for (path, private) in [
        ("/kb/notes.private.org", true),
        ("/kb/sub/NOTES.PRIVATE.ORG", true),
        ("/kb/private.org", false),
        ("/kb/private/notes.org", false),
        ("/kb/notes.private.org.bak", false),
        ("/kb/notes.org", false),
    ] {
        assert_eq!(path_is_private(Path::new(path)), private, "{path}");
    }
}

#[test]
fn from_file_sets_the_source_and_marks_only_a_private_file() {
    let mut a = node_with(&[]);
    from_file(&mut a, Path::new("/kb/a.private.org"));
    assert!(is_private(&a));
    assert_eq!(
        a.source_file.as_deref(),
        Some(Path::new("/kb/a.private.org"))
    );

    let mut b = node_with(&[]);
    from_file(&mut b, Path::new("/kb/b.org"));
    assert!(!is_private(&b));
    assert_eq!(b.source_file.as_deref(), Some(Path::new("/kb/b.org")));
}

#[test]
fn a_private_file_tag_marks_every_node_and_a_heading_tag_only_its_heading() {
    // The file's drawer comes first, or it is not the file node's.
    let tagged = ":PROPERTIES:\n:ID: n:file\n:END:\n#+filetags: :work:Private:\n#+title: F\n\n\
                  * Child\n:PROPERTIES:\n:ID: n:child\n:END:\ntext\n";
    let nodes = crate::org_ingest::parse_nodes(tagged);
    assert_eq!(nodes.len(), 2);
    assert!(nodes.iter().all(is_private), "{nodes:?}");

    // A heading's own tag makes that heading private, and not its file's node.
    let heading = ":PROPERTIES:\n:ID: n:file\n:END:\n#+title: F\n\n\
                   * Child :private:\n:PROPERTIES:\n:ID: n:child\n:END:\ntext\n";
    let private: Vec<(String, bool)> = crate::org_ingest::parse_nodes(heading)
        .iter()
        .map(|n| (n.id.clone(), is_private(n)))
        .collect();
    assert_eq!(
        private,
        [("n:file".to_string(), false), ("n:child".to_string(), true)]
    );
}

/// A `private` tag, the node's own or its file's, makes it private by itself,
/// and outranks a `public` mark: the more private reading wins.
#[test]
fn a_private_tag_makes_a_node_private_whatever_its_mark() {
    for (tags, mark, private) in [
        (vec!["PRIVATE"], None, true),
        (vec!["work", "private"], Some("public"), true),
        (vec!["privately"], None, false),
        (vec![], Some("public"), false),
    ] {
        let mut n = node_with(&[]);
        n.tags = tags.iter().map(|t| t.to_string()).collect();
        if let Some(m) = mark {
            n.properties.insert(VISIBILITY_KEY.into(), m.into());
        }
        assert_eq!(is_private(&n), private, "{tags:?} {mark:?}");
    }
}
