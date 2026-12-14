use super::*;

fn kinds(r: &[Refusal]) -> Vec<String> {
    r.iter()
        .map(|r| {
            serde_json::to_value(r).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[test]
fn a_placeholder_refuses_unless_the_copy_is_a_draft() {
    for (tex, word) in [
        ("a [TODO: x] b", "TODO"),
        ("{[}REVIEW: y{]}", "REVIEW"),
        ("[X1: z]", "X1"),
    ] {
        assert_eq!(
            check_tex(tex, false),
            [Refusal::Placeholder { text: word.into() }],
            "{tex}"
        );
        assert_eq!(check_tex(tex, true), [], "{tex}");
    }
}

#[test]
fn what_is_not_a_placeholder_does_not_refuse() {
    for tex in [
        "TODO: nothing in brackets",
        "[[id:x][y]] [todo: lowercase] [A: one letter]",
        "[TODO no colon]",
        "[[TODO: after a bracket]",
        "{[}x: lowercase{]}",
        "",
        "[",
        "{[}",
    ] {
        assert_eq!(check_tex(tex, false), [], "{tex:?}");
    }
}

#[test]
fn placeholders_are_reported_each_and_bounded() {
    let many = "[TODO: x] ".repeat(MAX_REPORTED + 5);
    assert_eq!(check_tex(&many, false).len(), MAX_REPORTED);
    assert_eq!(check_tex("[A1: x] {[}B-2: y{]}", false).len(), 2);
}

#[test]
fn a_link_with_no_target_refuses_even_in_a_draft() {
    assert_eq!(kinds(&check_tex("\\href{}{x}", true)), ["empty_link"]);
    assert_eq!(check_tex("\\href{https://x}{x}", false), []);
}

fn overfull(pt: &str, line: u32) -> String {
    format!(
        "Overfull \\hbox ({pt}pt too wide) in paragraph at lines {line}--{}\n",
        line + 1
    )
}

#[test]
fn a_line_overflowing_past_the_limit_refuses_with_its_size_and_line() {
    assert_eq!(check_log(&overfull("3.0", 9), 3.0), []);
    assert_eq!(
        check_log(&overfull("3.01", 9), 3.0),
        [Refusal::Overfull {
            line: Some(9),
            pt: 3.01
        }]
    );
    let log = format!(
        "{}{}{}",
        overfull("0.5", 4),
        overfull("12.25", 34),
        overfull("7", 50)
    );
    assert_eq!(
        check_log(&log, 3.0),
        [Refusal::Overfull {
            line: Some(34),
            pt: 12.25
        }]
    );
    assert_eq!(check_log(&overfull("2", 1), 1.5).len(), 1);
}

#[test]
fn an_overfull_line_in_an_alignment_or_without_a_line_still_counts() {
    let log = "Overfull \\hbox (5.5pt too wide) in alignment at lines 12--40\n\
               Overfull \\hbox (6pt too wide) detected at line 77\n\
               Overfull \\hbox (junkpt too wide)\n";
    assert_eq!(
        check_log(log, 3.0),
        [Refusal::Overfull {
            line: None,
            pt: 6.0
        }]
    );
}

/// babel's old warning: no longer what decides (see the next test).
const NO_SPANISH: &str = "Package babel Warning: No hyphenation patterns were preloaded for\n\
                          (babel)                the language `Spanish' into the format.";

fn marker(rules: &str) -> String {
    format!("(babel) Info: something\n{HYPHENATION_MARKER}{rules}\n[1] (./doc.aux)\n")
}

fn hyphenation_found(r: Result<(), Failure>) -> Option<Option<String>> {
    match r {
        Ok(()) => None,
        Err(Failure::Hyphenation { found, .. }) => Some(found),
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn a_language_hyphenated_by_its_own_rules_passes() {
    for lang in ["es", "ca", "fr", "de", "it", "pt", "en"] {
        assert_eq!(
            hyphenation_found(check_hyphenation(&marker("own"), lang)),
            None,
            "{lang}"
        );
    }
    assert_eq!(
        hyphenation_found(check_hyphenation(&marker("english"), "en")),
        None
    );
}

#[test]
fn english_rules_for_another_language_fail_closed() {
    // What babel does under provide=* when the image lacks a language's
    // patterns: it falls back to English silently.
    for lang in ["es", "ca", "fr", "de", "it", "pt"] {
        assert_eq!(
            hyphenation_found(check_hyphenation(&marker("english"), lang)),
            Some(Some("english".into())),
            "{lang}"
        );
    }
}

#[test]
fn no_marker_fails_closed_even_without_any_warning() {
    for log in ["", "This is XeTeX\nOutput written on doc.pdf", NO_SPANISH] {
        assert_eq!(
            hyphenation_found(check_hyphenation(log, "es")),
            Some(None),
            "{log:?}"
        );
    }
    assert_eq!(hyphenation_found(check_hyphenation("", "en")), Some(None));
}

#[test]
fn any_marker_saying_otherwise_fails_and_an_unknown_value_is_not_own() {
    let log = format!("{}{}", marker("own"), marker("english"));
    assert!(check_hyphenation(&log, "fr").is_err());
    assert!(check_hyphenation(&marker("ownish"), "fr").is_err());
    assert!(check_hyphenation(&marker(""), "fr").is_err());
    assert!(check_hyphenation(&format!("x {HYPHENATION_MARKER}own"), "fr").is_err());
}

#[test]
fn refusals_serialize_as_a_closed_kind_with_fields() {
    let r = Refusal::Overfull {
        line: Some(3),
        pt: 4.5,
    };
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        serde_json::json!({"kind": "overfull", "line": 3, "pt": 4.5})
    );
    assert_eq!(
        serde_json::to_value(Refusal::HtmlTooLarge { bytes: 2, max: 1 }).unwrap(),
        serde_json::json!({"kind": "html_too_large", "bytes": 2, "max": 1})
    );
}
