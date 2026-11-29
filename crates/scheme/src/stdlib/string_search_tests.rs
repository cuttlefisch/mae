//! Searching and splitting strings: character indices, overlapping matches,
//! line edges, and string-join refusing what it cannot join (see
//! `mutants/scheme-string-search.toml`).

use super::*;
use crate::runtime::SchemeRuntime;
use crate::stdlib::collections::{Pcg32, STREAM};

fn ev(rt: &mut SchemeRuntime, code: &str) -> String {
    rt.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn prefixes_and_suffixes() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(ev(&mut rt, r#"(string-prefix? "ñan" "ñandú")"#), "#t");
    assert_eq!(ev(&mut rt, r#"(string-prefix? "ñandú" "ñan")"#), "#f"); // the order matters
    assert_eq!(ev(&mut rt, r#"(string-suffix? ".org" "nota.org")"#), "#t");
    assert_eq!(ev(&mut rt, r#"(string-suffix? ".org" "nota.org~")"#), "#f");
    assert_eq!(ev(&mut rt, r#"(string-prefix? "" "x")"#), "#t");
}

#[test]
fn search_returns_character_indices() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(
        ev(&mut rt, r#"(string-search-forward "dú" "ñandú ñandú" 0)"#),
        "3"
    );
    assert_eq!(
        ev(&mut rt, r#"(string-search-forward "dú" "ñandú ñandú" 4)"#),
        "9"
    );
    assert_eq!(
        ev(&mut rt, r#"(string-search-forward "zz" "ñandú" 0)"#),
        "#f"
    );
    assert_eq!(
        ev(&mut rt, r#"(string-search-forward "a" "ñandú" 5)"#),
        "#f"
    ); // start = length
    assert!(rt.eval(r#"(string-search-forward "a" "ñandú" 6)"#).is_err());
    assert!(rt
        .eval(r#"(string-search-forward "a" "ñandú" -1)"#)
        .is_err());
    assert_eq!(ev(&mut rt, r#"(string-search-all "aa" "aaa")"#), "(0 1)"); // overlapping
    assert_eq!(ev(&mut rt, r#"(string-search-all "ú" "ñandú ú")"#), "(4 6)");
    assert_eq!(ev(&mut rt, r#"(string-search-all "x" "ñandú")"#), "()");
    assert!(rt.eval(r#"(string-search-all "" "abc")"#).is_err());
}

/// On seeded mixed text, every match a naive character scan finds, and no other.
#[test]
fn search_all_agrees_with_a_character_scan() {
    let pool = ['a', 'b', 'ñ', '語', '🙂'];
    let mut g = Pcg32::new(3, STREAM);
    for _ in 0..200 {
        let s: String = (0..(g.below(90) as usize))
            .map(|_| pool[g.below(5) as usize])
            .collect();
        let p: String = (0..(1 + g.below(2) as usize))
            .map(|_| pool[g.below(5) as usize])
            .collect();
        let chars: Vec<char> = s.chars().collect();
        let pc: Vec<char> = p.chars().collect();
        let want: Vec<usize> = (0..chars.len())
            .filter(|&i| chars[i..].starts_with(&pc))
            .collect();
        assert_eq!(
            search_all(&Rc::from(s.as_str()), &p, 0),
            want,
            "{s:?} / {p:?}"
        );
    }
}

#[test]
fn lines_split_at_newline_and_keep_carriage_returns() {
    assert_eq!(lines(""), Vec::<&str>::new());
    assert_eq!(lines("\n"), vec![""]);
    assert_eq!(lines("a\nb\n"), vec!["a", "b"]);
    assert_eq!(lines("a\nb"), vec!["a", "b"]);
    assert_eq!(lines("a\n\nb\n"), vec!["a", "", "b"]);
    assert_eq!(lines("a\r\nb\r\n"), vec!["a\r", "b\r"]);
    let mut rt = SchemeRuntime::new().unwrap();
    assert_eq!(ev(&mut rt, r#"(length (string-lines "uno\ndos\n"))"#), "2");
}

/// Through the full runtime (which used to shadow it with a copy that dropped
/// non-strings silently): a number is an error, symbols join by name.
#[test]
fn string_join_refuses_what_it_cannot_join() {
    let mut rt = SchemeRuntime::new().unwrap();
    assert!(rt.eval(r#"(string-join (list "a" 1 "b") ",")"#).is_err());
    assert_eq!(ev(&mut rt, r#"(string-join '(a "b" c) "-")"#), "a-b-c");
    assert_eq!(ev(&mut rt, r#"(string-join '() ",")"#), "");
}
