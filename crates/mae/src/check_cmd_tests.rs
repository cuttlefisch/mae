use super::*;

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_arguments_parse_strictly() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    let ok = parse(&args(&["--kb-dir", d])).unwrap();
    assert_eq!(ok.types, ["dangling"]);
    assert!(parse(&args(&[
        "--kb-dir",
        d,
        "--type",
        "dangling",
        "--instant",
        "2026-12-01",
        "--format",
        "jsonl"
    ]))
    .is_ok());
    assert!(parse(&args(&["--kb-dir", d, "--instant", "2026-12-01T10:00:00Z"])).is_ok());
    for bad in [
        vec!["--type", "dangling"],                     // no --kb-dir
        vec!["--kb-dir", "/no/such/dir/xyz"],           // not a directory
        vec!["--kb-dir", d, "--type", "nonsense"],      // unknown type
        vec!["--kb-dir", d, "--type", "in-vocabulary"], // waits on ADR-121 T2-T4
        vec!["--kb-dir", d, "--instant", "tomorrow"],   // not a date
        vec!["--kb-dir", d, "--format", "json"],        // only jsonl
        vec!["--kb-dir", d, "--extra"],                 // unknown argument
        vec!["--kb-dir"],                               // a flag without its value
    ] {
        assert!(parse(&args(&bad)).is_err(), "{bad:?} was accepted");
    }
    let e = parse(&args(&["--kb-dir", d, "--type", "has-heading"])).unwrap_err();
    assert!(e.contains("T2"), "{e}");
}
