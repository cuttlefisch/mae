use super::*;
use crate::config::Edit;

const SRC: &str = "fn f(x: i32, v: &mut Vec<i32>) -> i32 {\n    let y = x - 2 - 1;\n    \
                   if y > 0 {\n        g();\n        h();\n    }\n    v.push(y);\n    \
                   let mut n = 0;\n    n += 1;\n    y * 3 + n\n}\n";

/// The region a single edit wraps, and the region's mutated text.
fn wrap(text: &str, find: &str, replace: &str) -> Option<(String, String, Kind)> {
    wrap_at(text, find, replace).map(|(_, r, m, k)| (r, m, k))
}

/// [`wrap`], with the region's offset.
fn wrap_at(text: &str, find: &str, replace: &str) -> Option<(usize, String, String, Kind)> {
    let index = Index::of(text).expect("parses");
    let at = text.find(find).unwrap();
    let (p, s) = shared_ends(find, replace);
    let change = (at + p, at + find.len() - s);
    index
        .enclosing(text, change)
        .into_iter()
        .map(|(start, end, kind)| {
            let mutated = format!(
                "{}{}{}",
                &text[start..change.0],
                &replace[p..replace.len() - s],
                &text[change.1..end]
            );
            (start, text[start..end].to_string(), mutated, kind)
        })
        .find(|(_, _, m, k)| k.parses(m))
}

#[test]
fn the_switched_texts_are_the_original_and_the_mutant_applied_alone() {
    // The invariant every other property rests on, over every edit below:
    // the file with the region's mutated text is the classic mutant's file.
    let cases = [
        ("x - 2 - 1", "x - 2 + 1"),
        ("if y > 0 {", "if y >= 0 {"),
        ("        g();\n", ""),
        ("v.push(y);", "v.push(y + 1);"),
        ("n += 1;", "n -= 1;"),
        ("y * 3 + n", "y * 3"),
        ("let y = x - 2 - 1;", "let y = x - 2;"),
    ];
    for (find, replace) in cases {
        let (at, region, mutated, _) = wrap_at(SRC, find, replace).expect(find);
        let rebuilt = format!("{}{mutated}{}", &SRC[..at], &SRC[at + region.len()..]);
        assert_eq!(rebuilt, SRC.replacen(find, replace, 1), "{find:?}");
    }
}

#[test]
fn a_change_inside_a_fragment_wraps_the_whole_expression() {
    // `2 - 1` is text, not a node: wrapping it would compute x - (2 - 1).
    let (region, mutated, kind) = wrap(SRC, "x - 2 - 1", "x - 2 + 1").unwrap();
    assert_eq!(
        (region.as_str(), mutated.as_str(), kind),
        ("x - 2 - 1", "x - 2 + 1", Kind::Expr)
    );
}

#[test]
fn a_place_is_never_wrapped_its_parent_is() {
    // Wrapping `v` (a receiver) would push onto a copy of the reference's
    // target... here a reborrow; for a Copy value, onto a copy.
    let (region, _, _) = wrap(SRC, "v.push(y);", "w.push(y);").unwrap();
    assert_eq!(region, "v.push(y)");
    // The left of `+=` is a place: the whole assignment is wrapped.
    let (region, _, _) = wrap(SRC, "n += 1;", "m += 1;").unwrap();
    assert_eq!(region, "n += 1");
}

#[test]
fn a_statement_deleted_whole_wraps_its_statement() {
    let (region, mutated, kind) = wrap(SRC, "        g();\n", "").unwrap();
    assert_eq!(kind, Kind::Stmts);
    assert_eq!(region.trim(), "g();");
    assert!(mutated.trim().is_empty());
}

#[test]
fn a_let_that_does_not_take_its_value_whole_never_has_it_wrapped() {
    for (src, find, replace) in [
        (
            "fn f(s: S) {\n    let ref r = s.a;\n    g(r);\n}\n",
            "s.a",
            "s.b",
        ),
        ("fn f(s: S) {\n    let _ = s.a;\n}\n", "s.a", "s.b"),
        (
            "fn f(s: S) {\n    let (a, _) = s.a;\n    g(a);\n}\n",
            "s.a",
            "s.b",
        ),
    ] {
        // The initializer is a place: no wrapper, and the let declares.
        assert!(wrap(src, find, replace).is_none(), "{src}");
    }
    let src = "fn f(s: S) {\n    let a: T = s.a;\n    g(a);\n}\n";
    assert_eq!(wrap(src, "s.a", "s.b").unwrap().0, "s.a");
}

#[test]
fn a_declaration_is_never_wrapped() {
    // The change is in the pattern: no expression holds it, and the only
    // statement run that does declares `n`.
    assert!(wrap(SRC, "let mut n = 0;", "let n = 0;").is_none());
}

#[test]
fn an_expression_turned_into_a_let_wraps_its_statement() {
    let src = "fn f(c: C) -> R {\n    log(&c)?;\n    Ok(())\n}\n";
    let (region, mutated, kind) = wrap(src, "log(&c)?", "let _ = &c").unwrap();
    assert_eq!(
        (region.as_str(), mutated.as_str(), kind),
        ("log(&c)?;", "let _ = &c;", Kind::Stmts)
    );
}

#[test]
fn a_let_condition_is_never_wrapped_its_if_is() {
    let src = "fn f(o: Option<u8>) -> u8 {\n    if let Some(x) = o {\n        x\n    } else {\n        0\n    }\n}\n";
    let (region, _, kind) = wrap(src, "Some(x) = o", "Some(x) = o.filter(|_| false)").unwrap();
    assert!(
        region.starts_with("if let Some(x) = o {") && region.ends_with('}'),
        "{region}"
    );
    // The function's value: a block, which needs no `;` either.
    assert_eq!(kind, Kind::Stmts);
}

#[test]
fn a_block_like_statement_is_wrapped_as_a_block() {
    // In `({ .. })` form the loop would need a `;` before the next statement.
    let src = "fn f(n: u8) {\n    for _ in 0..n {\n        g();\n    }\n    h();\n}\n";
    let (region, _, kind) = wrap(src, "for _ in", "for _i in").unwrap();
    assert!(region.starts_with("for _ in 0..n {"), "{region}");
    assert_eq!(kind, Kind::Stmts);
}

#[test]
fn every_case_renders_a_file_that_parses() {
    let dir = std::env::temp_dir().join(format!("schemata-parse-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    let src = format!(
        "{SRC}fn k(n: u8) {{\n    for _ in 0..n {{\n        g();\n    }}\n    h();\n}}\n\
         fn j() {{\n    // note\n    g();\n}}\n"
    );
    std::fs::write(dir.join("src/lib.rs"), &src).unwrap();
    let ms: Vec<Mutant> = [
        ("x - 2 - 1", "x - 2 + 1"),
        ("if y > 0 {", "if y >= 0 {"),
        ("v.push(y);", "v.push(y + 1);"),
        ("n += 1;", "n -= 1;"),
        ("0..n", "0..n + 1"),
        ("    h();\n}\n", "}\n"),
        // The change starts where the comment's line ends.
        ("// note\n    g();", "// note"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (f, r))| mutant(&format!("m{i}"), f, r))
    .collect();
    let refs: Vec<&Mutant> = ms.iter().collect();
    let plan = plan(&dir, &refs, Path::new("/s"), &BTreeMap::new());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(plan.alone.is_empty(), "{:?}", plan.alone);
    assert_eq!(plan.wrapped.len(), ms.len());
    syn::parse_file(&plan.files[0].2).expect("parses");
}

#[test]
fn an_else_branch_and_a_match_arm_wrap_in_forms_that_parse() {
    let src = "fn f(a: bool, b: bool, m: u8) -> u8 {\n    let x = if a {\n        1\n    } else if b {\n        \
               2\n    } else {\n        3\n    };\n    match m {\n        0 => {\n            x\n        }\n        \
               _ => x + 1,\n    }\n}\n";
    let (region, _, _) = wrap(src, "} else if b {", "} else if !b {").unwrap();
    assert_eq!(region, "b", "the condition itself is wrapped");
    let (region, _, _) = wrap(src, "        3\n", "        4\n").unwrap();
    assert_eq!(region.trim(), "3");
    // An insertion at a node's end stays with that node: `b && a` is one
    // operand there.
    let (region, mutated, _) = wrap(src, "} else if b {", "} else if b && a {").unwrap();
    assert_eq!((region.trim(), mutated.trim()), ("b", "b && a"));
    // The else branch itself is never offered: `else` takes only `if` or a
    // block, and `else ({ .. })` does not parse.
    let index = Index::of(src).unwrap();
    let start = src.find("if b {").unwrap();
    let end = src.find("\n    };").unwrap() + "\n    }".len();
    assert!(src[start..end].ends_with("3\n    }"));
    assert!(!index.exprs.contains(&(start, end)));
    let (region, _, kind) = wrap(
        src,
        "        0 => {\n            x\n",
        "        0 => {\n            x + 2\n",
    )
    .unwrap();
    // The arm block's value: a block form, like any bare statement.
    assert_eq!((region.as_str(), kind), ("x", Kind::Stmts));
}

#[test]
fn switched_on_a_wrapper_groups_as_the_mutant_alone_does() {
    // Inserting `w && ` before the path `f` holds the change in the node `f`,
    // but `({ w && f })(d)` calls the conjunction: in the mutant's own file
    // `w && f(d)` is the node. The call is wrapped instead.
    let src = "fn g(w: bool, d: u8) -> bool {\n    if f(d) && !h() {\n        return true;\n    }\n    false\n}\n";
    let mut dir = std::env::temp_dir();
    dir.push(format!("schemata-group-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), src).unwrap();
    let m = mutant("m", "if f(d) &&", "if w && f(d) &&");
    let plan = plan(&dir, &[&m], Path::new("/s"), &BTreeMap::new());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(plan.alone.is_empty(), "{:?}", plan.alone);
    let text = &plan.files[0].2;
    assert!(text.contains("{\nw && f(d)\n} else {\nf(d)\n}"), "{text}");
}

#[test]
fn nothing_evaluated_at_compile_time_is_wrapped() {
    for (src, find, replace) in [
        ("const MAX: u64 = 8 * 1024;\n", "8 * 1024", "16 * 1024"),
        ("static N: u8 = 3;\n", "3", "4"),
        ("const fn f() -> u8 {\n    3\n}\n", "3", "4"),
        ("fn f() -> [u8; 4] {\n    [0; 4]\n}\n", "[u8; 4]", "[u8; 5]"),
        (
            "struct S;\nimpl S {\n    const K: u8 = 1;\n}\n",
            "= 1",
            "= 2",
        ),
    ] {
        assert!(wrap(src, find, replace).is_none(), "{src}");
    }
}

#[test]
fn a_column_counts_characters_not_bytes() {
    let text = "fn f() -> &'static str {\n    let _é = 1;\n    \"ñ\"\n}\n";
    let (region, _, _) = wrap(text, "\"ñ\"", "\"n\"").unwrap();
    assert_eq!(region, "\"ñ\"");
}

#[test]
fn shared_ends_never_overlap_and_respect_characters() {
    assert_eq!(shared_ends("aaa", "aa"), (2, 0));
    assert_eq!(shared_ends("a >= b", "a > b"), (3, 2));
    assert_eq!(shared_ends("é1", "é2"), ("é".len(), 0));
    assert_eq!(shared_ends("same", "same"), (4, 0));
}

fn mutant(id: &str, find: &str, replace: &str) -> Mutant {
    Mutant {
        id: id.into(),
        runner: "r".into(),
        filter: "f".into(),
        targets: None,
        edits: vec![Edit {
            file: "src/lib.rs".into(),
            find: find.into(),
            replace: replace.into(),
        }],
        equivalent: None,
        reference: None,
        area: "a".into(),
    }
}

#[test]
fn a_nested_mutant_is_wrapped_in_its_parents_off_branch() {
    let dir = std::env::temp_dir().join(format!("schemata-nest-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), SRC).unwrap();
    let outer = mutant("outer", "y * 3 + n", "y * 3 - n");
    let inner = mutant("inner", "y * 3 + n", "y * 4 + n");
    let plan = plan(&dir, &[&outer, &inner], Path::new("/s"), &BTreeMap::new());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(plan.alone.is_empty(), "{:?}", plan.alone);
    let text = &plan.files[0].2;
    syn::parse_file(text).expect("the schemata file parses");
    // `y * 3` lies inside `y * 3 + n`: its wrapper is in the outer's else.
    let outer_else = text.find("== \"outer\"").unwrap();
    let inner_at = text.find("== \"inner\"").unwrap();
    assert!(inner_at > outer_else);
    assert!(text.contains("y * 3 - n") && text.contains("{\n4\n}"));
}

#[test]
fn only_errors_with_a_location_are_placed() {
    let cwd = Path::new("/r/daemon");
    let out = "warning: unused\n --> src/w.rs:1:1\n\
               error[E0308]: mismatched types\n   --> src/a.rs:12:5\n    |\n\
               error: could not compile `x`\n";
    assert_eq!(
        error_locations(out, cwd),
        Some(vec![(PathBuf::from("/r/daemon/src/a.rs"), 12)])
    );
    let shared = "error[E0599]: no method\n  --> ../shared/kb/src/x.rs:3:9\n";
    assert_eq!(
        error_locations(shared, cwd),
        Some(vec![(PathBuf::from("/r/shared/kb/src/x.rs"), 3)])
    );
    assert_eq!(
        error_locations("error: linking with `cc` failed\n", cwd),
        None
    );
    // nextest's closing line after a failed build is a summary, not an error
    // with no location.
    let nextest = "error[E0716]: temporary value dropped while borrowed\n   --> src/a.rs:4:2\n\
                   error: command `/usr/bin/cargo test --no-run` exited with code 101\n";
    assert_eq!(
        error_locations(nextest, cwd),
        Some(vec![(PathBuf::from("/r/daemon/src/a.rs"), 4)])
    );
}

#[test]
fn an_error_goes_to_the_innermost_wrapper_or_to_none() {
    let plan = Plan {
        files: Vec::new(),
        wrapped: vec![
            ("outer".into(), vec![("d/a.rs".into(), 10, 20)]),
            ("inner".into(), vec![("d/a.rs".into(), 12, 14)]),
        ],
        alone: Vec::new(),
    };
    let root = Path::new("/r");
    let at = |n| vec![(PathBuf::from("/r/d/a.rs"), n)];
    assert_eq!(
        culprits(&plan, root, &at(13)),
        Some(vec!["inner".to_string()])
    );
    assert_eq!(
        culprits(&plan, root, &at(18)),
        Some(vec!["outer".to_string()])
    );
    assert_eq!(culprits(&plan, root, &at(21)), None);
}
