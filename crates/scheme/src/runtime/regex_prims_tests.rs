//! The regex primitives: each guarantee is written to fail when it is dropped
//! (see `mutants/scheme-regex.toml`).

use super::*;
use crate::runtime::SchemeRuntime;

/// `a{1000}` compiles to tens of KiB: refused under 4 KiB, accepted under the
/// default. The limit, not the pattern, decides.
#[test]
fn the_size_limit_decides_whether_a_pattern_compiles() {
    let e = compile("a{1000}", 4096).unwrap_err();
    assert!(e.contains("scheme_regex_size_limit"), "{e}");
    assert!(compile("a{1000}", DEFAULT_REGEX_SIZE_LIMIT).is_ok());
    assert!(compile("(", DEFAULT_REGEX_SIZE_LIMIT)
        .unwrap_err()
        .contains("invalid pattern"));
}

/// A pattern that is exponential for a backtracking engine is linear here.
/// (This confirms the engine; there is no backtracking mutant to catch.)
#[test]
fn a_backtracking_bomb_is_answered() {
    let re = compile("(a+)+b", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    assert!(!re.is_match(&"a".repeat(50_000)));
}

#[test]
fn captures_mark_groups_that_took_no_part() {
    let re = compile(r"(\d+)-(x)?(\w+)", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    assert_eq!(
        captures(&re, "id 12-ab"),
        Some(vec![
            Some("12-ab".into()),
            Some("12".into()),
            None,
            Some("ab".into())
        ])
    );
    assert_eq!(captures(&re, "no digits"), None);
    let all = captures_all(&re, "1-a 2-xb");
    assert_eq!(all.len(), 2);
    assert_eq!(
        all[1],
        vec![
            Some("2-xb".into()),
            Some("2".into()),
            Some("x".into()),
            Some("b".into())
        ]
    );
}

#[test]
fn the_cache_honours_a_changed_limit() {
    let mut c = RegexCache::default();
    assert!(c.get("a{1000}", DEFAULT_REGEX_SIZE_LIMIT).is_ok());
    // The same pattern, now under a lower limit, is refused, not served from cache.
    assert!(c.get("a{1000}", 4096).is_err());
    let a = c.get("x+", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    let b = c.get("x+", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    assert!(Rc::ptr_eq(&a, &b), "a cached pattern is reused");
}

#[test]
fn the_cache_stays_bounded() {
    let mut c = RegexCache::default();
    for i in 0..(CACHE_CAPACITY + 10) {
        c.get(&format!("p{i}"), DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    }
    assert_eq!(c.len(), CACHE_CAPACITY);
}

/// A working set the size measured in a real checker (about 80 live
/// patterns), with headroom, cycled pass after pass: each compiles once.
/// With the old 64-entry FIFO, every lookup of an 80-pattern cycle missed.
#[test]
fn a_cycled_working_set_compiles_once() {
    let mut c = RegexCache::default();
    let patterns: Vec<String> = (0..200).map(|i| format!("(?:a|b)+p{i}\\b")).collect();
    for _ in 0..3 {
        for p in &patterns {
            c.get(p, DEFAULT_REGEX_SIZE_LIMIT).unwrap();
        }
    }
    assert_eq!(c.compiles, 200);
}

/// Eviction is least recently used: a pattern used between every other
/// lookup survives any number of others passing through.
#[test]
fn a_hot_pattern_survives_a_stream_of_others() {
    let mut c = RegexCache::default();
    for i in 0..(CACHE_CAPACITY * 4) {
        c.get("hot", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
        c.get(&format!("cold{i}"), DEFAULT_REGEX_SIZE_LIMIT)
            .unwrap();
    }
    let before = c.compiles;
    c.get("hot", DEFAULT_REGEX_SIZE_LIMIT).unwrap();
    assert_eq!(c.compiles, before, "the hot pattern was evicted");
    assert_eq!(c.compiles, 1 + (CACHE_CAPACITY * 4) as u64);
    assert_eq!(c.len(), CACHE_CAPACITY);
}

#[test]
fn the_runtime_fallback_is_the_registered_option_default() {
    let reg = mae_core::options::OptionRegistry::new();
    let d = reg.find("scheme_regex_size_limit").expect("registered");
    assert_eq!(
        d.default_value.parse::<usize>().unwrap(),
        DEFAULT_REGEX_SIZE_LIMIT
    );
}

fn eval(rt: &mut SchemeRuntime, code: &str) -> String {
    rt.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_primitives_through_the_runtime() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(
        eval(&mut rt, r#"(regex-match? "(?i)ñandú" "un ÑANDÚ")"#),
        "#t"
    );
    assert_eq!(eval(&mut rt, r#"(regex-match? "^b" "ab")"#), "#f");
    assert_eq!(
        eval(&mut rt, r#"(regex-find-all "\\w+" "café, niño")"#),
        r#"("café" "niño")"#
    );
    assert_eq!(
        eval(&mut rt, r#"(regex-captures "(\\d+)-(x)?(\\w+)" "12-ab")"#),
        r#"("12-ab" "12" #f "ab")"#
    );
    assert_eq!(eval(&mut rt, r#"(regex-captures "z" "abc")"#), "#f");
    assert_eq!(
        eval(&mut rt, r#"(length (regex-captures-all "(\\d)" "1 2 3"))"#),
        "3"
    );
    assert_eq!(
        eval(
            &mut rt,
            r#"(regex-replace "(?P<k>\\w+)=(\\d+)" "a=1 b=2" "$2:${k} $$")"#
        ),
        "1:a $ 2:b $"
    );
    assert_eq!(
        eval(&mut rt, r#"(length (regex-split "," "a,,b"))"#),
        "3",
        "empty pieces are kept"
    );
    let e = rt
        .eval(r#"(regex-match? "(" "x")"#)
        .unwrap_err()
        .to_string();
    assert!(e.contains("invalid pattern"), "{e}");
    rt.set_option_values(vec![("scheme_regex_size_limit".into(), "4096".into())]);
    let e = rt
        .eval(r#"(regex-match? "a{1000}" "a")"#)
        .unwrap_err()
        .to_string();
    assert!(e.contains("scheme_regex_size_limit"), "{e}");
}

/// `\w` is Unicode's word class (UTS #18): letters, combining marks, decimal
/// digits and connector punctuation. Python's `re` differs: it leaves out
/// the marks and takes in every numeric character. The documented remedy,
/// normalizing the text first, is pinned here with the difference itself.
#[test]
fn word_characters_follow_unicode_not_python() {
    let mut rt = SchemeRuntime::new().unwrap();
    let words = |rt: &mut SchemeRuntime, text: &str| {
        eval(rt, &format!(r#"(regex-find-all "\\w+" {text})"#))
    };
    // A decomposed "ñ" (n + U+0303) stays one word; Python splits it.
    assert_eq!(words(&mut rt, "\"Pen\u{303}a\""), "(\"Pen\u{303}a\")");
    // Connector punctuation joins a word.
    assert_eq!(words(&mut rt, "\"a\u{203f}b\""), "(\"a\u{203f}b\")");
    // "²" is not a word character; Python's \w takes it.
    assert_eq!(words(&mut rt, "\"m\u{b2} \u{bd}\""), "(\"m\")");
    // Normalized, both readings agree.
    assert_eq!(
        words(&mut rt, "(string-normalize-nfkc \"m\u{b2}\")"),
        "(\"m2\")"
    );
    assert_eq!(
        words(&mut rt, "(string-normalize-nfc \"Pen\u{303}a\")"),
        "(\"Pe\u{f1}a\")"
    );
    // An explicit class means the same in every engine.
    assert_eq!(
        eval(&mut rt, r#"(regex-find-all "[A-Za-z0-9_]+" "niño_2")"#),
        r#"("ni" "o_2")"#
    );
}

/// End to end: the limit set on the editor (as `:set` does) reaches the
/// primitive through the runtime's option snapshot. A unit test that fills
/// the snapshot by hand cannot see a missing get_option arm; this one can.
#[test]
fn a_limit_set_on_the_editor_reaches_the_primitive() {
    let mut editor = mae_core::Editor::new();
    let mut rt = SchemeRuntime::new().unwrap();
    rt.inject_editor_state(&editor);
    assert!(rt.eval(r#"(regex-match? "a{1000}" "a")"#).is_ok());
    editor
        .set_option("scheme_regex_size_limit", "4096")
        .unwrap();
    rt.inject_editor_state(&editor);
    let e = rt
        .eval(r#"(regex-match? "a{1000}" "a")"#)
        .unwrap_err()
        .to_string();
    assert!(e.contains("scheme_regex_size_limit"), "{e}");
}
