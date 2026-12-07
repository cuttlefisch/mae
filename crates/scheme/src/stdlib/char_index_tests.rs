//! Character indexing: the same answers as walking the string, from an
//! index built once per string (see `mutants/scheme-char-index.toml`).

use super::*;
use crate::runtime::SchemeRuntime;
use crate::stdlib::collections::{Pcg32, STREAM};

/// A seeded string of `n` characters from ASCII, accents, CJK and emoji.
fn mixed(g: &mut Pcg32, n: usize) -> String {
    const POOL: [char; 10] = ['a', 'Z', ' ', '\n', 'ñ', 'ú', 'ß', '語', '🙂', '#'];
    (0..n)
        .map(|_| POOL[g.below(POOL.len() as u64) as usize])
        .collect()
}

fn lit(s: &str) -> String {
    // A Scheme string literal: escape backslash, quote and newline.
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

#[test]
fn indexing_agrees_with_walking_the_string() {
    let mut rt = SchemeRuntime::new().unwrap();
    let mut g = Pcg32::new(5, STREAM);
    for n in [0, 1, 63, 64, 65, 200] {
        let s = mixed(&mut g, n);
        let chars: Vec<char> = s.chars().collect();
        rt.eval(&format!("(define s {})", lit(&s))).unwrap();
        assert_eq!(rt.eval("(string-length s)").unwrap(), n.to_string());
        for (k, c) in chars.iter().enumerate() {
            let got = rt
                .eval(&format!("(char->integer (string-ref s {k}))"))
                .unwrap();
            assert_eq!(got, (*c as u32).to_string(), "string-ref {k} of {n}");
        }
        for (a, b) in [(0, n), (0, 0), (n / 3, n / 2), (n.saturating_sub(1), n)] {
            let got = rt
                .eval(&format!(
                    "(string=? (substring s {a} {b}) {})",
                    lit(&chars[a..b].iter().collect::<String>())
                ))
                .unwrap();
            assert_eq!(got, "#t", "substring {a} {b} of {n}");
        }
        assert!(rt.eval(&format!("(string-ref s {n})")).is_err());
    }
}

/// Many long strings of one length, all kept alive, so the cache always holds
/// other live strings' indexes: every answer is still its own string's, first
/// when each is new and again in reverse, past the cache's size. A string
/// made and dropped in turn would not test this: its entry is gone before the
/// next string is indexed, so an index matched to the wrong string would
/// never be found (#1181 made literals freed, and the mutant survived).
#[test]
fn an_index_never_answers_for_another_string() {
    let mut rt = SchemeRuntime::new().unwrap();
    let mut g = Pcg32::new(9, STREAM);
    let mut lasts = Vec::new();
    for round in 0..40 {
        let s = mixed(&mut g, 120);
        let last: char = s.chars().last().unwrap();
        rt.eval(&format!("(define s{round} {})", lit(&s))).unwrap();
        let got = rt
            .eval(&format!("(char->integer (string-ref s{round} 119))"))
            .unwrap();
        assert_eq!(got, (last as u32).to_string(), "round {round}");
        lasts.push(last);
    }
    for (round, last) in lasts.iter().enumerate().rev() {
        let got = rt
            .eval(&format!("(char->integer (string-ref s{round} 119))"))
            .unwrap();
        assert_eq!(got, (*last as u32).to_string(), "again, round {round}");
    }
    assert!(cached_entries() <= ENTRIES);
}

/// A loop over one long string builds its index once, not once per step:
/// the difference between a linear scan and a quadratic one.
#[test]
fn a_loop_over_a_long_string_builds_one_index() {
    let mut rt = SchemeRuntime::new().unwrap();
    let s = "ñandú ".repeat(400); // 2,400 characters, not ASCII
    rt.eval(&format!("(define s {})", lit(&s))).unwrap();
    let before = BUILDS.with(|b| b.get());
    rt.eval(
        "(let loop ((i 0) (n 0)) (if (= i 1000) n \
         (loop (+ i 1) (+ n (string-length (substring s i (+ i 2))) \
         (char->integer (string-ref s i))))))",
    )
    .unwrap();
    let built = BUILDS.with(|b| b.get()) - before;
    assert!(built <= 2, "{built} indexes built for one string");
}

#[test]
fn a_bad_range_is_an_error_never_a_panic() {
    let mut rt = SchemeRuntime::new().unwrap();
    for call in [
        r#"(substring "abc" 2 1)"#,
        r#"(substring "abc" 0 4)"#,
        r#"(substring "abc" -1 2)"#,
        r#"(string-copy "ñandú" 3 9)"#,
        r#"(string->list "abc" 2 1)"#,
        r#"(string->vector "abc" 0 7)"#,
        r#"(write-string "abc" (current-output-port) 2 1)"#,
    ] {
        assert!(rt.eval(call).is_err(), "{call} did not raise");
    }
    assert_eq!(rt.eval(r#"(string-copy "ñandú" 1 4)"#).unwrap(), "and");
    assert_eq!(
        rt.eval(r#"(list->string (string->list "ñandú" 3))"#)
            .unwrap(),
        "dú"
    );
}
