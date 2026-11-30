//! #1137: a declaration (or a vocabulary value's `:ID:`) in a drawer that
//! is not its headline's, because text comes first, is refused by a located
//! error naming the headline and the line. It is never read (Org reads such
//! a drawer as a plain one) and never dropped in silence.

use crate::{read, DeclErrorKind};

const HEAD: &str =
    ":PROPERTIES:\n:ID: type:x\n:KIND: kb-type\n:TYPE_VERSION: 1\n:END:\n#+title: X\n\n";

fn misplaced(text: &str) -> Vec<(String, String)> {
    let r = read(text);
    r.errors
        .iter()
        .filter(|e| e.kind == DeclErrorKind::MisplacedDrawer)
        .map(|e| {
            (
                e.detail.clone(),
                text[e.span.start as usize..e.span.end as usize].to_string(),
            )
        })
        .collect()
}

#[test]
fn a_declaration_drawer_after_text_is_refused_where_it_is() {
    for class in ["Kind lost", "Relation lost-rel"] {
        let decl = if class.starts_with("Kind") {
            "kind"
        } else {
            "relation"
        };
        let text = format!(
            "{HEAD}* {class}\nProse first.\n:PROPERTIES:\n:DECL: {decl}\n:NAME: lost\n:END:\n"
        );
        let r = read(&text);
        assert!(
            r.ty.kinds.is_empty() && r.ty.relations.is_empty(),
            "never read"
        );
        let m = misplaced(&text);
        assert_eq!(m.len(), 1, "{:?}", r.errors);
        let (detail, at) = &m[0];
        assert!(detail.starts_with("line 10:"), "{detail}");
        assert!(detail.contains(&format!("\"{class}\"")), "{detail}");
        assert!(
            at.starts_with(":PROPERTIES:") && at.contains(":DECL:"),
            "{at:?}"
        );
    }
}

#[test]
fn near_miss_the_same_text_after_the_drawer_reads_cleanly() {
    let text =
        format!("{HEAD}* Kind kept\n:PROPERTIES:\n:DECL: kind\n:NAME: kept\n:END:\nProse after.\n");
    let r = read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!(r.ty.kinds.len(), 1);
}

#[test]
fn a_vocabulary_value_drawer_after_text_is_refused_not_read_as_id_less() {
    let text = format!(
        "{HEAD}* Vocabulary layer\n:PROPERTIES:\n:DECL: kind\n:NAME: layer\n:VOCABULARY: closed\n:END:\n\
         ** Physical\nThe ground floor.\n:PROPERTIES:\n:ID: layer:physical\n:ORDER: 1\n:END:\n\
         ** Platform\n:PROPERTIES:\n:ID: layer:platform\n:ORDER: 2\n:END:\n"
    );
    let r = read(&text);
    let kinds: Vec<DeclErrorKind> = r.errors.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [DeclErrorKind::MisplacedDrawer], "{:?}", r.errors);
    assert!(misplaced(&text)[0].0.contains("\"Physical\""));
    let values: Vec<&str> = r.ty.kinds[0].values.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(
        values,
        ["layer:platform"],
        "the misplaced value is not read"
    );
}

#[test]
fn prose_and_other_drawers_stay_silent() {
    let text = format!(
        "{HEAD}* Notes\nJust prose.\n\n* More notes\nText.\n:LOGBOOK:\n- a note\n:END:\n\
         * A drawer with no declaration\nText.\n:PROPERTIES:\n:COLOR: blue\n:END:\n"
    );
    let r = read(&text);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
}
