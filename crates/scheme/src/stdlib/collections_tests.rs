//! Hash tables, sorting, default-compare, the random generator, and the
//! Unicode string procedures: each guarantee written to fail when dropped
//! (see `mutants/scheme-collections.toml`).

use super::*;
use crate::runtime::SchemeRuntime;

fn rt() -> SchemeRuntime {
    SchemeRuntime::new().unwrap()
}

fn ev(rt: &mut SchemeRuntime, code: &str) -> String {
    rt.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

// --------------------------------------------------------------------- random

/// pcg-random.org's pcg32 demo (seed 42, stream 54), as rand_pcg's own test pins it.
#[test]
fn pcg32_matches_the_published_reference_vectors() {
    let mut g = Pcg32::new(42, 54);
    let got: Vec<u32> = (0..6).map(|_| g.next_u32()).collect();
    assert_eq!(
        got,
        [0xa15c02b7, 0x7b47f409, 0xba1d3330, 0x83d2f293, 0xbfa4784b, 0xcbed606e]
    );
}

/// 60,000 seeded draws of a die: every face within 3% of its share. Seeded,
/// so the outcome is fixed; a biased `below` (plain modulo of a narrow draw,
/// or an off-by-one bound) moves the counts or the range.
#[test]
fn below_stays_in_range_and_is_even() {
    let mut g = Pcg32::new(7, STREAM);
    let mut counts = [0u32; 6];
    for _ in 0..60_000 {
        let x = g.below(6);
        assert!(x < 6);
        counts[x as usize] += 1;
    }
    for c in counts {
        assert!((9_700..=10_300).contains(&c), "{counts:?}");
    }
    // Plain modulo is biased only for a bound near the draw's range. With n
    // two thirds of 2^64, the top third of draws would fold onto the bottom
    // half of [0, n): two thirds of results below the middle, not half.
    let big = u64::MAX / 3 * 2;
    let mut low = 0;
    for _ in 0..3_000 {
        let x = g.below(big);
        assert!(x < big);
        if x < big / 2 {
            low += 1;
        }
    }
    assert!(
        (1_400..=1_600).contains(&low),
        "{low} of 3000 below the middle"
    );
    for _ in 0..1_000 {
        let f = g.next_f64();
        assert!((0.0..1.0).contains(&f));
    }
}

#[test]
fn a_seed_gives_the_same_sequence_and_another_seed_another() {
    let mut r = rt();
    let draw = |r: &mut SchemeRuntime, seed: i64| {
        ev(
            r,
            &format!(
                "(let ((g (make-random-generator {seed}))) (list (g 1000) (g 1000) (g 1000) (g)))"
            ),
        )
    };
    assert_eq!(draw(&mut r, 42), draw(&mut r, 42));
    assert_ne!(draw(&mut r, 42), draw(&mut r, 43));
    assert!(r.eval("((make-random-generator 1) 0)").is_err());
    assert!(r.eval("(make-random-generator 1.5)").is_err());
}

// ---------------------------------------------------------------- hash tables

#[test]
fn a_table_iterates_in_insertion_order_through_updates_and_deletes() {
    let mut r = rt();
    ev(&mut r, "(define t (make-hash-table))");
    ev(
        &mut r,
        r#"(for-each (lambda (k) (hash-table-set! t k (string-length k))) '("zeta" "alpha" "mid" "beta"))"#,
    );
    ev(&mut r, r#"(hash-table-set! t "alpha" 99)"#); // an update keeps its place
                                                     // Deleting the FIRST key: a swap-remove would move the last key into its
                                                     // place; the rest must keep their order.
    ev(&mut r, r#"(hash-table-delete! t "zeta")"#);
    assert_eq!(
        ev(&mut r, "(hash-table-keys t)"),
        r#"("alpha" "mid" "beta")"#
    );
    ev(&mut r, r#"(hash-table-set! t "zeta" 0)"#); // re-inserted: goes last
    assert_eq!(
        ev(&mut r, "(hash-table-keys t)"),
        r#"("alpha" "mid" "beta" "zeta")"#
    );
    assert_eq!(ev(&mut r, "(hash-table-values t)"), "(99 3 4 0)");
    assert_eq!(ev(&mut r, "(hash-table-size t)"), "4");
}

#[test]
fn keys_compare_with_equal_and_odd_keys_are_refused() {
    let mut r = rt();
    ev(&mut r, "(define t (make-hash-table))");
    ev(&mut r, r#"(hash-table-set! t (string-append "ke" "y") 1)"#);
    ev(&mut r, r#"(hash-table-set! t (list "file.org" 12) 'tuple)"#);
    ev(
        &mut r,
        r#"(hash-table-set! t (vector "file.org" 12) 'vector)"#,
    );
    assert_eq!(ev(&mut r, r#"(hash-table-ref/default t "key" #f)"#), "1");
    assert_eq!(
        ev(&mut r, r#"(hash-table-ref t '("file.org" 12))"#),
        "tuple"
    );
    assert_eq!(
        ev(&mut r, r#"(hash-table-ref t #("file.org" 12))"#),
        "vector"
    );
    assert_eq!(ev(&mut r, "(hash-table-contains? t 'key)"), "#f"); // a symbol is not a string
    for bad in ["1.5", "car", "(make-hash-table)", "'(1 . 2)"] {
        assert!(
            r.eval(&format!("(hash-table-set! t {bad} 0)")).is_err(),
            "{bad} was accepted"
        );
    }
    assert!(r.eval(r#"(hash-table-ref t "absent")"#).is_err());
    assert_eq!(
        ev(&mut r, r#"(hash-table-ref t "absent" (lambda () 'none))"#),
        "none"
    );
}

#[test]
fn the_srfi_69_helpers() {
    let mut r = rt();
    ev(&mut r, "(define t (make-hash-table))");
    ev(
        &mut r,
        r#"(for-each (lambda (w) (hash-table-update!/default t w (lambda (n) (+ n 1)) 0)) '("a" "b" "a" "c" "a"))"#,
    );
    assert_eq!(
        ev(&mut r, "(hash-table->alist t)"),
        r#"(("a" . 3) ("b" . 1) ("c" . 1))"#
    );
    ev(&mut r, "(define seen '())");
    ev(
        &mut r,
        "(hash-table-walk t (lambda (k v) (set! seen (cons k seen)) (hash-table-delete! t k)))",
    );
    assert_eq!(ev(&mut r, "seen"), r#"("c" "b" "a")"#);
    assert_eq!(ev(&mut r, "(hash-table-size t)"), "0");
    ev(
        &mut r,
        r#"(define u (alist->hash-table '(("x" . 1) ("x" . 2) ("y" . 3))))"#,
    );
    assert_eq!(ev(&mut r, r#"(hash-table-ref u "x")"#), "1"); // the first association wins
    ev(&mut r, "(define c (hash-table-copy u))");
    ev(&mut r, r#"(hash-table-set! c "x" 100)"#);
    assert_eq!(ev(&mut r, r#"(hash-table-ref u "x")"#), "1"); // the copy is independent
    assert_eq!(
        ev(&mut r, "(equal? (make-hash-table) (make-hash-table))"),
        "#f"
    );
    assert_eq!(ev(&mut r, "(eq? u u)"), "#t");
    assert_eq!(ev(&mut r, "(hash-table? u)"), "#t");
}

// -------------------------------------------------------------------- sorting

/// Seeded lists with many ties: the Scheme sort must equal Rust's stable sort.
#[test]
fn list_sort_is_sorted_and_stable() {
    let mut r = rt();
    let mut g = Pcg32::new(122, STREAM);
    for case in 0..60 {
        let n = (case * 7) % 90;
        let items: Vec<(u64, usize)> = (0..n).map(|i| (g.below(8), i)).collect();
        let lit: String = items.iter().map(|(k, i)| format!("({k} . {i}) ")).collect();
        let got = ev(
            &mut r,
            &format!("(list-sort (lambda (a b) (< (car a) (car b))) '({lit}))"),
        );
        let mut want = items.clone();
        want.sort_by_key(|(k, _)| *k);
        let want: String = want
            .iter()
            .map(|(k, i)| format!("({k} . {i})"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(got, format!("({want})"), "case {case}");
    }
}

#[test]
fn sort_and_sort_by() {
    let mut r = rt();
    assert_eq!(ev(&mut r, "(sort #(3 1 2) <)"), "#(1 2 3)");
    assert_eq!(ev(&mut r, "(sort '() <)"), "()");
    // By a computed key, compared with default-compare: tuples, then strings.
    assert_eq!(
        ev(
            &mut r,
            r#"(sort-by (lambda (p) (list (cdr p) (car p))) '(("b" . 2) ("a" . 2) ("c" . 1)))"#
        ),
        r#"(("c" . 1) ("a" . 2) ("b" . 2))"#
    );
    assert_eq!(
        ev(&mut r, r#"(sort-by string-length '("ccc" "a" "bb") >)"#),
        r#"("ccc" "bb" "a")"#
    );
}

#[test]
fn default_compare_orders_values_totally() {
    let mut r = rt();
    let cmp =
        |r: &mut SchemeRuntime, a: &str, b: &str| ev(r, &format!("(default-compare {a} {b})"));
    assert_eq!(cmp(&mut r, "2", "10"), "-1"); // numbers by value, not text
    assert_eq!(cmp(&mut r, "2", "2.0"), "0");
    assert_eq!(cmp(&mut r, "1.5", "1"), "1");
    assert_eq!(cmp(&mut r, r#""B""#, r#""a""#), "-1"); // code point
    assert_eq!(cmp(&mut r, "'(1 2)", "'(1 2 0)"), "-1"); // shorter on a common prefix
    assert_eq!(cmp(&mut r, "'(1 3)", "'(1 2 9)"), "1");
    assert_eq!(cmp(&mut r, "#t", "0"), "-1"); // type order: boolean before number
    assert_eq!(cmp(&mut r, r#""z""#, "'zebra"), "-1"); // string before symbol
    assert!(r.eval("(default-compare car 1)").is_err());
    assert!(r.eval("(default-compare (/ 0. 0.) 1)").is_err());
}

// -------------------------------------------------------------------- unicode

#[test]
fn case_folding_is_full_unicode_folding() {
    let mut r = rt();
    assert_eq!(ev(&mut r, r#"(string-foldcase "Straße")"#), "strasse");
    assert_eq!(ev(&mut r, r#"(string-foldcase "ΣΑΣ")"#), "σασ");
    assert_eq!(ev(&mut r, r#"(string-ci=? "STRASSE" "straße")"#), "#t");
    assert_eq!(ev(&mut r, r#"(string-ci<? "straße" "STRASSEN")"#), "#t");
    assert_eq!(ev(&mut r, r#"(string-ci>? "Ñandú" "nandu")"#), "#t");
}

#[test]
fn compatibility_normalization_replaces_variants_and_composes() {
    let mut r = rt();
    let cases = [
        // Superscript and subscript digits, a fraction, a ligature: the
        // compatibility forms replace them; the canonical forms keep them.
        ("m\u{b2}", "m2", "m2", "m\u{b2}"),
        ("x\u{2081}", "x1", "x1", "x\u{2081}"),
        ("\u{bd}", "1\u{2044}2", "1\u{2044}2", "\u{bd}"),
        ("\u{fb01}n", "fin", "fin", "\u{fb01}n"),
        // KC composes, KD decomposes, as C and D do.
        ("Pen\u{303}a", "Pe\u{f1}a", "Pen\u{303}a", "Pe\u{f1}a"),
        ("Pe\u{f1}a", "Pe\u{f1}a", "Pen\u{303}a", "Pe\u{f1}a"),
    ];
    for (input, nfkc, nfkd, nfc) in cases {
        for (f, want) in [
            ("string-normalize-nfkc", nfkc),
            ("string-normalize-nfkd", nfkd),
            ("string-normalize-nfc", nfc),
        ] {
            let src = format!("(string=? ({f} \"{input}\") \"{want}\")");
            assert_eq!(
                ev(&mut r, &src),
                "#t",
                "{f} of {input:?} should be {want:?}"
            );
        }
    }
    // The manual's example, character for character.
    assert_eq!(
        ev(
            &mut r,
            r#"(string=? (string-normalize-nfkc "m\xb2;") "m2")"#
        ),
        "#t"
    );
}

#[test]
fn normalization_composes_and_decomposes() {
    let mut r = rt();
    // "é" written as e + combining acute (U+0301), and precomposed (U+00E9).
    assert_eq!(
        ev(
            &mut r,
            "(string-length (string-normalize-nfc \"e\u{301}\"))"
        ),
        "1"
    );
    assert_eq!(
        ev(&mut r, "(string-length (string-normalize-nfd \"\u{e9}\"))"),
        "2"
    );
    assert_eq!(
        ev(
            &mut r,
            "(string=? (string-normalize-nfc \"e\u{301}\") \"\u{e9}\")"
        ),
        "#t"
    );
    // The manual's example, character for character (R7RS \x escapes).
    assert_eq!(
        ev(
            &mut r,
            r#"(string=? (string-normalize-nfc "e\x301;") "\xe9;")"#
        ),
        "#t"
    );
}
