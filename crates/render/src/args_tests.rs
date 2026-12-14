use super::*;
use crate::profile::tests::{config, doc};
use crate::profile::CopyKind;

fn args_for(d: &Document) -> Vec<String> {
    let c = config();
    pandoc_args(d, c.profile_for(d).unwrap()).unwrap()
}

/// The values after each `flag`, split at the first `=`.
fn pairs(args: &[String], flag: &str) -> Vec<(String, String)> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| {
            let (k, v) = w[1].split_once('=').unwrap();
            (k.to_string(), v.to_string())
        })
        .collect()
}

fn get(pairs: &[(String, String)], key: &str) -> Option<String> {
    pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

#[test]
fn the_document_goes_as_metadata_and_only_checked_configuration_as_variables() {
    let d = Document {
        copy: CopyKind::Draft,
        ..doc()
    };
    let a = args_for(&d);
    let mut vars: Vec<String> = pairs(&a, "-V").into_iter().map(|(k, _)| k).collect();
    vars.sort();
    assert_eq!(
        vars,
        ["draft", "fonts", "geometry", "language", "size", "style"]
    );
    let mut meta: Vec<String> = pairs(&a, "-M").into_iter().map(|(k, _)| k).collect();
    meta.sort();
    assert_eq!(meta, ["draft-mark", "header-left", "header-right", "title"]);
}

#[test]
fn furniture_and_the_draft_mark_come_from_the_profile() {
    let m = pairs(&args_for(&doc()), "-M");
    assert_eq!(get(&m, "header-left").unwrap(), "PR-7 · rev. 3");
    assert_eq!(get(&m, "header-right").unwrap(), "Internal");
    assert_eq!(
        get(&m, "footer-left").unwrap(),
        "Uncontrolled copy. In force: https://x/d/PR-7"
    );
    assert_eq!(get(&m, "draft-mark"), None);

    let draft_es = Document {
        copy: CopyKind::Draft,
        language: "es".into(),
        ..doc()
    };
    let a = args_for(&draft_es);
    assert_eq!(get(&pairs(&a, "-M"), "draft-mark").unwrap(), "BORRADOR");
    assert_eq!(get(&pairs(&a, "-V"), "language").unwrap(), "spanish");
    assert_eq!(get(&pairs(&a, "-V"), "draft").unwrap(), "true");

    let for_signature = Document {
        copy: CopyKind::ForSignature,
        ..doc()
    };
    let a = args_for(&for_signature);
    assert_eq!(get(&pairs(&a, "-M"), "draft-mark"), None);
    assert_eq!(get(&pairs(&a, "-M"), "footer-left"), None);
    assert_eq!(get(&pairs(&a, "-V"), "draft"), None);
}

#[test]
fn a_profile_without_furniture_adds_nothing_of_its_own() {
    let d = Document {
        profile: Some("sheet".into()),
        copy: CopyKind::Draft,
        ..doc()
    };
    assert_eq!(
        pairs(&args_for(&d), "-M"),
        [("title".into(), "Backup procedure".into())]
    );
}

#[test]
fn a_hostile_title_stays_one_metadata_value() {
    let d = Document {
        title: "\\input{/etc/hostname} -V x=y $x$".into(),
        ..doc()
    };
    let a = args_for(&d);
    assert_eq!(
        get(&pairs(&a, "-M"), "title").unwrap(),
        "\\input{/etc/hostname} -V x=y $x$"
    );
    assert!(!pairs(&a, "-V").iter().any(|(k, _)| k == "x"));
}

#[test]
fn pandoc_runs_sandboxed_on_the_job_files() {
    let a = args_for(&doc());
    assert_eq!(a[0], "--sandbox");
    assert!(a.contains(&"--from=json".to_string()));
    assert!(a.contains(&"--template=template.latex".to_string()));
    assert_eq!(&a[a.len() - 2..], ["--output=doc.tex", "doc.json"]);
    let r = pandoc_read_args();
    assert_eq!(r[0], "--sandbox");
    assert_eq!(
        r[1..],
        ["--from=html", "--to=json", "--output=read.json", "doc.html"]
    );
}

#[test]
fn a_language_without_hyphenation_is_refused_before_anything_runs() {
    let d = Document {
        language: "xx".into(),
        ..doc()
    };
    let c = config();
    assert!(matches!(
        pandoc_args(&d, c.profile_for(&d).unwrap()),
        Err(Failure::Config { .. })
    ));
}

#[test]
fn the_engines_write_only_in_the_job_and_print_the_revisions_date() {
    let env = engine_env(1_765_670_400, Path::new("/job/7"), "/usr/bin").unwrap();
    let v = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(v("SOURCE_DATE_EPOCH"), Some("1765670400"));
    assert_eq!(v("FORCE_SOURCE_DATE"), Some("1"));
    assert_eq!(v("shell_escape"), Some("f"));
    assert_eq!(v("openin_any"), Some("p"));
    assert_eq!(v("openout_any"), Some("p"));
    assert_eq!(v("TZ"), Some("UTC"));
    for k in ["HOME", "TEXMFVAR", "TEXMFCACHE", "XDG_CACHE_HOME"] {
        assert!(v(k).unwrap().starts_with("/job/7"), "{k}");
    }
    assert!(engine_env(-1, Path::new("/job"), "/usr/bin").is_err());
    assert!(XELATEX_ARGS.contains(&"-no-shell-escape"));
    assert!(XELATEX_ARGS.contains(&"-halt-on-error"));
}
