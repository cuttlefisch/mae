use super::*;
use crate::config::parse_area;

fn guards() -> Vec<Guard> {
    vec![Guard {
        name: "ingest".into(),
        reason: "removes stored nodes".into(),
        paths: vec![
            "shared/kb/src/federation".into(),
            "daemon/src/doc_store".into(),
        ],
    }]
}

fn mutant(id: &str, file: &str, find: &str, equivalent: Option<&str>) -> Mutant {
    let eq = equivalent
        .map(|r| format!("equivalent = {r:?}\n"))
        .unwrap_or_default();
    let text = format!(
        "[[mutant]]\nid = {id:?}\nrunner = \"editor\"\nfilter = \"test(t)\"\n{eq}\
         [[mutant.edit]]\nfile = {file:?}\nfind = {find:?}\nreplace = \"x\"\n"
    );
    parse_area("area.toml", &text).unwrap().remove(0)
}

fn changed(files: &[&str]) -> BTreeSet<String> {
    files.iter().map(|s| s.to_string()).collect()
}

const FED: &str = "shared/kb/src/federation.rs";

fn declared(mutants: &[Mutant]) -> Declared {
    Declared {
        mutants: mutants.to_vec(),
        exemptions: Vec::new(),
    }
}

fn eval(files: &[&str], base: &[Mutant], head: &[Mutant]) -> Finding {
    evaluate(
        &guards(),
        &changed(files),
        &|_| true,
        &declared(base),
        &declared(head),
    )
}

fn exemption(file: &str, reason: &str) -> Exemption {
    Exemption {
        file: file.into(),
        reason: reason.into(),
    }
}

fn eval_ex(files: &[&str], base: &[Exemption], head: &[Exemption]) -> Finding {
    let side = |x: &[Exemption]| Declared {
        mutants: Vec::new(),
        exemptions: x.to_vec(),
    };
    evaluate(
        &guards(),
        &changed(files),
        &|_| true,
        &side(base),
        &side(head),
    )
}

/// #1216's real change: a read-only query added to a store file.
const READ_ONLY: &str =
    "adds timed_acts, a SELECT over kb_review_acts; it writes no row and changes no schema";
const DOC: &str = "daemon/src/doc_store.rs";

#[test]
fn a_guarded_change_with_no_mutant_fails_naming_the_file() {
    let f = eval(&[FED, "README.md"], &[], &[]);
    assert_eq!(f.guarded, vec![(FED.to_string(), "ingest".to_string())]);
    assert!(f.covering.is_empty());
    assert!(!f.passes());
}

#[test]
fn a_new_mutant_in_the_changed_file_passes() {
    let m = mutant("ingest/keep-seen", FED, "seen", None);
    let f = eval(&[FED], &[], &[m]);
    assert_eq!(f.covering, vec!["ingest/keep-seen".to_string()]);
    assert!(f.passes());
}

#[test]
fn an_existing_unchanged_mutant_does_not_count() {
    // The #1262 shape: a mutant already declared for the file, and a PR that
    // changes the file's behaviour without adding or changing one.
    let m = mutant("ingest/old", FED, "seen", None);
    assert!(!eval(&[FED], std::slice::from_ref(&m), std::slice::from_ref(&m)).passes());
}

#[test]
fn changing_what_a_mutant_does_counts_and_changing_its_ref_does_not() {
    let old = mutant("ingest/m", FED, "seen", None);
    let edited = mutant("ingest/m", FED, "seen_ids", None);
    assert!(eval(&[FED], std::slice::from_ref(&old), &[edited]).passes());
    let mut reffed = old.clone();
    reffed.reference = Some("#1262".into());
    reffed.area = "elsewhere".into();
    assert!(!eval(&[FED], &[old], &[reffed]).passes());
}

#[test]
fn a_mutant_in_another_file_or_marked_equivalent_does_not_count() {
    let elsewhere = mutant("other", "shared/kb/src/watch.rs", "x", None);
    assert!(!eval(&[FED], &[], &[elsewhere]).passes());
    let equivalent = mutant("eq", FED, "x", Some("cannot be caught"));
    assert!(!eval(&[FED], &[], &[equivalent]).passes());
}

#[test]
fn tests_deleted_files_unguarded_and_non_rust_files_need_nothing() {
    for file in [
        "shared/kb/src/federation_tests.rs",
        "daemon/src/doc_store/tests.rs",
        "daemon/src/doc_store/tests/case.rs",
        "shared/kb/src/watch.rs",
        "daemon/src/doc_store/README.md",
    ] {
        let f = eval(&[file], &[], &[]);
        assert!(f.guarded.is_empty(), "{file} should not be guarded");
        assert!(f.passes());
    }
    let none = Declared::default();
    let gone = evaluate(&guards(), &changed(&[FED]), &|_| false, &none, &none);
    assert!(gone.guarded.is_empty() && gone.passes());
}

#[test]
fn a_prefix_covers_the_file_and_its_directory() {
    let f = eval(
        &["daemon/src/doc_store.rs", "daemon/src/doc_store/kb.rs"],
        &[],
        &[],
    );
    assert_eq!(f.guarded.len(), 2);
}

#[test]
fn a_new_exemption_with_a_reason_passes_its_file() {
    let f = eval_ex(&[DOC], &[], &[exemption(DOC, READ_ONLY)]);
    assert!(f.exempted.contains(DOC));
    assert!(f.passes());
}

#[test]
fn an_exemption_already_on_the_base_does_not_excuse_a_new_change() {
    let x = exemption(DOC, READ_ONLY);
    assert!(!eval_ex(&[DOC], std::slice::from_ref(&x), std::slice::from_ref(&x)).passes());
}

#[test]
fn a_token_reason_does_not_count_and_is_reported() {
    let f = eval_ex(&[DOC], &[], &[exemption(DOC, "read-only")]);
    assert!(!f.passes());
    assert_eq!(f.weak, vec![exemption(DOC, "read-only")]);
    // The bar is the constant, counted in characters, not bytes.
    let at = "é".repeat(MIN_REASON_CHARS);
    assert!(eval_ex(&[DOC], &[], &[exemption(DOC, &at)]).passes());
    let under = "é".repeat(MIN_REASON_CHARS - 1);
    assert!(!eval_ex(&[DOC], &[], &[exemption(DOC, &under)]).passes());
}

#[test]
fn every_changed_guarded_file_needs_its_own_exemption() {
    let f = eval_ex(&[DOC, FED], &[], &[exemption(DOC, READ_ONLY)]);
    assert!(!f.passes());
    let other = exemption(
        FED,
        "a doc comment on import_org_dir_to_store; no code changes",
    );
    assert!(eval_ex(&[DOC, FED], &[], &[exemption(DOC, READ_ONLY), other]).passes());
}
