//! `dangling` and the report contract, against ADR-121's fixture, whose
//! expected findings give the file, line and line hash independently.

use super::*;
use crate::check::report::{absent_key, exit_code, sort, to_jsonl};

fn fixture(kb: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/kb-types")
        .join(kb)
}

fn row(f: &Finding) -> (String, Option<usize>, String, String) {
    (f.file.clone(), f.line, f.related[0].clone(), f.key.clone())
}

/// `shop` read alone. The four findings ADR-121's expected report gives for
/// `shop` match it to the line hash (`expected/findings.json`), and in a
/// one-KB run `std:ctl-2` is plain dangling (its `ambiguous-target` class
/// needs the partner KBs, D10). The `proc:*` links name `runbooks`
/// procedures: from `shop` alone they dangle, and resolving them across KBs
/// is ADR-121 T7's. Qualified links (`?kb=`, audit-links lines 9, 11, 12)
/// are never `dangling`.
#[test]
fn the_shop_fixture_reads_as_its_expected_report_says() {
    let mut got = dangling(&fixture("shop")).unwrap();
    sort(&mut got);
    let rows: Vec<_> = got.iter().map(row).collect();
    let want = [
        (
            "audit-links.org",
            8,
            "std:ctl-2",
            "b8c847473d4b54343c0e0d25d31cf7bd58694a189eeb2417e1541ee8a5f2a618",
        ),
        (
            "audit-links.org",
            10,
            "std:ctl-3",
            "a7fe4ad6b5531f1664e8b049ff5bba2f5e3d60268a4ab91060e630a2777372d0",
        ),
        (
            "note-cdn-followup.org",
            7,
            "decision:cdn",
            "5b34362529fa3820ce08856dfd75c61c7fe75f146aa341e83d57e6c17707bee1",
        ),
        (
            "vm-04.org",
            6,
            "host:rack-a9",
            "7743e700c23f7ef269dc3127ca2944fa9a4006410797dce120713432e14c9ba4",
        ),
    ];
    for (file, line, target, key) in want {
        assert!(
            rows.contains(&(file.into(), Some(line), target.into(), key.into())),
            "missing {file}:{line} {target}"
        );
    }
    let runbook: Vec<_> = rows.iter().filter(|r| r.2.starts_with("proc:")).collect();
    assert_eq!(runbook.len(), 5, "{runbook:?}");
    assert_eq!(rows.len(), want.len() + runbook.len(), "{rows:?}");
    for r in &rows {
        assert!(
            !(r.0 == "audit-links.org" && [9, 11, 12].contains(&r.1.unwrap())),
            "a qualified link: {r:?}"
        );
    }
    // Two links on one line are two findings with one key: never merged.
    let a1: Vec<_> = rows
        .iter()
        .filter(|r| r.0 == "host-rack-a1.org" && r.1 == Some(9))
        .collect();
    assert_eq!(a1.len(), 2, "{a1:?}");
}

#[test]
fn a_kb_with_no_broken_link_has_no_finding() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("a.org"),
        ":PROPERTIES:\n:ID: a\n:END:\n#+title: A\n[[id:b][B]]\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("b.org"),
        ":PROPERTIES:\n:ID: b\n:END:\n#+title: B\n[[id:a][A]]\n",
    )
    .unwrap();
    assert!(dangling(dir.path()).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_error_never_a_smaller_kb() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.org");
    std::fs::write(&f, ":PROPERTIES:\n:ID: a\n:END:\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&f).is_ok() {
        return; // running as root: permissions do not bind
    }
    assert!(dangling(dir.path()).is_err());
}

fn finding(file: &str, line: Option<usize>, check: &str, key: &str) -> Finding {
    Finding {
        check: check.into(),
        class: check.into(),
        severity: Severity::Error,
        file: file.into(),
        line,
        node_id: None,
        key: key.into(),
        message: "m".into(),
        related: vec![],
        suppressed: false,
    }
}

#[test]
fn the_key_is_the_unstripped_line_and_an_absent_key_names_its_subject() {
    let text = "first\n  second line  \nthird";
    let (line, key) = line_and_key(text, text.find("second").unwrap());
    assert_eq!(line, 2);
    assert_eq!(
        key,
        line_and_key("  second line  ", 0).1,
        "the whole line, spaces kept"
    );
    assert_ne!(key, line_and_key("second line", 0).1);
    assert_eq!(
        absent_key("missing-section", "Si falla"),
        line_and_key("missing-section:Si falla", 0).1
    );
    assert_ne!(absent_key("a", "b"), absent_key("a", "c"));
}

#[test]
fn jsonl_keeps_field_order_every_duplicate_and_the_sort() {
    let mut s = finding("b.org", Some(2), "dangling", "k");
    s.suppressed = true;
    let out = to_jsonl(&[
        finding("b.org", Some(2), "dangling", "k"),
        finding("b.org", Some(2), "dangling", "k"),
        finding("a.org", None, "has-heading", "z"),
        s,
    ]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 4, "never deduplicated:\n{out}");
    assert!(lines[0].starts_with(r#"{"check":"has-heading","class":"has-heading","severity":"error","file":"a.org","line":null,"node_id":null,"key":"z","message":"m","related":[]"#), "{}", lines[0]);
    assert!(
        !lines[1].contains("suppressed"),
        "suppressed is omitted when false"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.contains(r#""suppressed":true"#))
            .count(),
        1
    );
}

#[test]
fn the_exit_code_counts_unsuppressed_errors_only() {
    let err = finding("a.org", Some(1), "dangling", "k");
    let mut warn = err.clone();
    warn.severity = Severity::Warning;
    let mut quiet = err.clone();
    quiet.suppressed = true;
    assert_eq!(exit_code(&[]), 0);
    assert_eq!(exit_code(&[warn.clone(), quiet]), 0);
    assert_eq!(exit_code(&[warn, err]), 1);
}

/// A link to an id inside a type note (an anchor, now that a type note is
/// read whole) names that note; one two notes hold names neither and is
/// reported as such, never passed as resolved.
#[test]
fn a_link_to_an_anchor_resolves_and_one_to_a_shared_anchor_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let note = |id: &str, values: &[&str]| {
        let mut t = format!(":PROPERTIES:\n:ID: {id}\n:KIND: kb-type\n:END:\n#+title: T\n");
        for v in values {
            t.push_str(&format!("* V\n:PROPERTIES:\n:ID: {v}\n:END:\n"));
        }
        t
    };
    std::fs::write(
        dir.path().join("t1.org"),
        note("type:1", &["v:own", "v:both"]),
    )
    .unwrap();
    std::fs::write(dir.path().join("t2.org"), note("type:2", &["v:both"])).unwrap();
    std::fs::write(
        dir.path().join("n.org"),
        ":PROPERTIES:\n:ID: n:1\n:END:\n#+title: N\n[[id:v:own][o]] [[id:v:both][b]] [[id:v:none][x]]\n",
    )
    .unwrap();
    let f = dangling(dir.path()).unwrap();
    let got: Vec<(&str, &str)> = f
        .iter()
        .map(|x| (x.class.as_str(), x.related.join(",")))
        .map(|(c, r)| (c, Box::leak(r.into_boxed_str()) as &str))
        .collect();
    let mut got = got;
    got.sort();
    assert_eq!(
        got,
        vec![
            ("ambiguous-target", "type:1,type:2"),
            ("dangling", "v:none")
        ]
    );
}
