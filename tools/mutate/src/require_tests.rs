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

fn eval(files: &[&str], base: &[Mutant], head: &[Mutant]) -> Finding {
    evaluate(&guards(), &changed(files), &|_| true, base, head)
}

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
    let gone = evaluate(&guards(), &changed(&[FED]), &|_| false, &[], &[]);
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
