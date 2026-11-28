//! `append-line!`, `sha256`, `sha256-file`: each guarantee written to fail
//! when it is dropped (see `mutants/evidence-prims.toml`).

use super::*;
use std::path::PathBuf;

/// A per-test scratch directory (never a shared or address-derived path).
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mae-evidence-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The published vectors (FIPS 180-2 / NIST CSRC examples).
#[test]
fn sha256_matches_the_published_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

/// A file is hashed whole, across many read chunks.
#[test]
fn sha256_file_streams_the_whole_file() {
    let d = scratch("hash");
    let f = d.join("big");
    // 200 KiB of varied bytes: several 64 KiB chunks plus a partial one.
    let data: Vec<u8> = (0..200 * 1024).map(|i| (i * 31 % 251) as u8).collect();
    std::fs::write(&f, &data).unwrap();
    assert_eq!(sha256_file_hex(&f).unwrap(), sha256_hex(&data));
    assert!(sha256_file_hex(&d.join("absent")).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// Lines are appended, each with its newline, to a file created 0600.
#[test]
fn append_line_appends_each_line_to_a_private_file() {
    let d = scratch("append");
    let f = d.join("log.jsonl");
    append_line(&f, r#"{"n":1,"t":"Ñandú"}"#).unwrap();
    append_line(&f, r#"{"n":2}"#).unwrap();
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "{\"n\":1,\"t\":\"Ñandú\"}\n{\"n\":2}\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A line break in LINE is refused and nothing is written.
#[test]
fn a_line_break_is_refused() {
    let d = scratch("break");
    let f = d.join("log");
    for line in ["a\nb", "a\r", "\n"] {
        assert!(append_line(&f, line).is_err(), "{line:?}");
    }
    assert!(!f.exists(), "nothing was created");
    let _ = std::fs::remove_dir_all(&d);
}

/// A symlink at PATH is never followed: the target is untouched.
#[cfg(unix)]
#[test]
fn a_symlink_at_the_path_is_never_followed() {
    let d = scratch("symlink");
    let target = d.join("target");
    std::fs::write(&target, "untouched\n").unwrap();
    let link = d.join("log");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(append_line(&link, "x").is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "untouched\n");
    // Nor a dangling one: no file is created at its target.
    let dangling = d.join("dangling");
    std::os::unix::fs::symlink(d.join("nowhere"), &dangling).unwrap();
    assert!(append_line(&dangling, "x").is_err());
    assert!(!d.join("nowhere").exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// Concurrent appenders, the first of which creates the file, never tear or
/// lose a line: every line arrives whole.
#[test]
fn concurrent_appenders_never_tear_or_lose_a_line() {
    let d = scratch("concurrent");
    let f = d.join("log");
    let line =
        |w: usize, i: usize| format!("{{\"w\":{w},\"i\":{i},\"pad\":\"{}\"}}", "x".repeat(200));
    std::thread::scope(|s| {
        for w in 0..4 {
            let f = f.clone();
            s.spawn(move || {
                for i in 0..200 {
                    append_line(&f, &line(w, i)).unwrap();
                }
            });
        }
    });
    let text = std::fs::read_to_string(&f).unwrap();
    let mut got: Vec<&str> = text.lines().collect();
    assert_eq!(got.len(), 800, "no line lost");
    got.sort_unstable();
    let mut want: Vec<String> = (0..4)
        .flat_map(|w| (0..200).map(move |i| line(w, i)))
        .collect();
    want.sort_unstable();
    assert_eq!(got, want, "every line whole");
    let _ = std::fs::remove_dir_all(&d);
}

/// Through Scheme: the three primitives, and a non-data argument refused.
#[test]
fn the_scheme_primitives_answer_as_documented() {
    let mut rt = crate::runtime::SchemeRuntime::new().unwrap();
    assert_eq!(
        rt.eval(r#"(sha256 "abc")"#).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        rt.eval("(sha256 (bytevector 97 98 99))").unwrap(),
        rt.eval(r#"(sha256 "abc")"#).unwrap()
    );
    assert!(rt.eval("(sha256 42)").is_err());
    let d = scratch("scheme");
    let f = d.join("log");
    let p = f.display().to_string();
    rt.eval(&format!(r#"(append-line! "{p}" "one")"#)).unwrap();
    assert_eq!(
        rt.eval(&format!(r#"(sha256-file "{p}")"#)).unwrap(),
        sha256_hex(b"one\n")
    );
    assert!(rt.eval(&format!(r#"(append-line! "{p}" "a\nb")"#)).is_err());
    let _ = std::fs::remove_dir_all(&d);
}
