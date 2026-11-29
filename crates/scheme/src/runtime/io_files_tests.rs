//! `read-file`, `list-directory`, `list-directory-recursive`: each guarantee
//! is written to fail when it is dropped (see `mutants/scheme-files.toml`).

use super::*;
use crate::runtime::SchemeRuntime;
use std::path::PathBuf;

/// A per-test scratch directory (never a shared or address-derived path).
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mae-files-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn names(v: &[(String, bool)]) -> Vec<&str> {
    v.iter().map(|(n, _)| n.as_str()).collect()
}

#[test]
fn read_capped_reads_up_to_the_cap_and_refuses_one_byte_more() {
    let d = scratch("cap");
    let f = d.join("t.txt");
    std::fs::write(&f, "ñandú\n").unwrap(); // 8 bytes: ñ and ú are two each
    assert_eq!(read_capped(&f, 8).unwrap(), "ñandú\n");
    let e = read_capped(&f, 7).unwrap_err();
    assert!(e.contains("larger than 7 bytes"), "{e}");
    assert!(e.contains("scheme_read_file_max_bytes"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A source that is never exhausted, but fails once read too far: a read
/// bounded by the cap stops long before that, an unbounded one hits it (and
/// fails cleanly, rather than exhausting memory the way /dev/zero would).
struct Endless {
    given: usize,
    limit: usize,
}

impl std::io::Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.given >= self.limit {
            return Err(std::io::Error::other("read past ten times the cap"));
        }
        let n = buf.len().min(self.limit - self.given);
        buf[..n].fill(b'x');
        self.given += n;
        Ok(n)
    }
}

/// The cap bounds the read itself: an endless source is refused, not loaded.
#[test]
fn read_capped_never_reads_past_the_cap() {
    let cap = 4096;
    let e = read_capped_from(
        Endless {
            given: 0,
            limit: cap * 10,
        },
        cap,
        "endless",
    )
    .unwrap_err();
    assert!(e.contains("larger than 4096 bytes"), "{e}");
}

#[test]
fn read_capped_refuses_what_is_not_utf8_text_or_not_there() {
    let d = scratch("bad");
    let f = d.join("bin");
    std::fs::write(&f, [0x66, 0x6f, 0xff, 0xfe]).unwrap();
    assert!(read_capped(&f, 1024)
        .unwrap_err()
        .contains("not valid UTF-8"));
    assert!(read_capped(&d.join("absent"), 1024).is_err());
    assert!(read_capped(&d, 1024).is_err(), "a directory is not a file");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn size_option_uses_the_default_only_when_the_option_is_absent() {
    let v = |raw: &str| vec![("cap".to_string(), raw.to_string())];
    assert_eq!(size_option(&[], "cap", 99), Ok(99));
    assert_eq!(size_option(&v(" 42 "), "cap", 99), Ok(42));
    for bad in ["0", "-5", "abc", "", "1.5"] {
        assert!(
            size_option(&v(bad), "cap", 99).is_err(),
            "{bad:?} was accepted"
        );
    }
}

#[test]
fn list_sorted_sorts_by_name_whatever_the_creation_order() {
    let d = scratch("sort");
    for n in ["zeta", "Alpha", "10", "2", "ñu", "beta"] {
        std::fs::write(d.join(n), "").unwrap();
    }
    std::fs::create_dir(d.join("mid")).unwrap();
    let got = list_sorted(&d).unwrap();
    assert_eq!(
        names(&got),
        ["10", "2", "Alpha", "beta", "mid", "zeta", "ñu"]
    );
    assert_eq!(got.iter().filter(|(_, dir)| *dir).count(), 1);
    assert!(got.contains(&("mid".to_string(), true)));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn list_sorted_raises_on_a_missing_directory_or_a_file() {
    let d = scratch("missing");
    assert!(list_sorted(&d.join("absent")).is_err());
    std::fs::write(d.join("f"), "").unwrap();
    assert!(list_sorted(&d.join("f")).is_err());
    let _ = std::fs::remove_dir_all(&d);
}

/// A tree whose name order differs from its creation order.
fn tree(name: &str) -> PathBuf {
    let d = scratch(name);
    std::fs::create_dir_all(d.join("b/y")).unwrap();
    std::fs::create_dir_all(d.join("a-c")).unwrap();
    std::fs::create_dir_all(d.join("a")).unwrap();
    std::fs::write(d.join("b/y/deep.org"), "").unwrap();
    std::fs::write(d.join("b/x.org"), "").unwrap();
    std::fs::write(d.join("a/z.org"), "").unwrap();
    std::fs::write(d.join("top.org"), "").unwrap();
    d
}

#[test]
fn walk_sorted_is_pre_order_with_siblings_by_name() {
    let d = tree("walk");
    let got = walk_sorted(&d, usize::MAX, 100).unwrap();
    assert_eq!(
        names(&got),
        [
            "a",
            "a/z.org",
            "a-c",
            "b",
            "b/x.org",
            "b/y",
            "b/y/deep.org",
            "top.org"
        ]
    );
    let dirs: Vec<&str> = got
        .iter()
        .filter(|(_, d)| *d)
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(dirs, ["a", "a-c", "b", "b/y"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn walk_sorted_stops_at_the_depth_asked() {
    let d = tree("depth");
    assert_eq!(walk_sorted(&d, 1, 100).unwrap(), list_sorted(&d).unwrap());
    let two = walk_sorted(&d, 2, 100).unwrap();
    assert!(two.iter().any(|(n, _)| n == "b/y"));
    assert!(!two.iter().any(|(n, _)| n == "b/y/deep.org"));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn walk_sorted_refuses_one_entry_past_the_cap_and_never_truncates() {
    let d = tree("entries");
    assert_eq!(walk_sorted(&d, usize::MAX, 8).unwrap().len(), 8);
    let e = walk_sorted(&d, usize::MAX, 7).unwrap_err();
    assert!(e.contains("more than 7 entries"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A link back up the tree is listed as itself and never followed.
#[cfg(unix)]
#[test]
fn walk_sorted_does_not_follow_a_symlink_cycle() {
    let d = tree("cycle");
    std::os::unix::fs::symlink(&d, d.join("b/loop")).unwrap();
    let got = walk_sorted(&d, usize::MAX, 1000).unwrap();
    assert!(got.contains(&("b/loop".to_string(), false)));
    assert!(!got.iter().any(|(n, _)| n.starts_with("b/loop/")));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_runtime_fallbacks_are_the_registered_option_defaults() {
    let reg = mae_core::options::OptionRegistry::new();
    let default = |name: &str| {
        reg.find(name)
            .unwrap_or_else(|| panic!("{name} is not registered"))
            .default_value
            .parse::<usize>()
            .unwrap()
    };
    assert_eq!(
        default("scheme_read_file_max_bytes"),
        DEFAULT_READ_FILE_MAX_BYTES
    );
    assert_eq!(
        default("scheme_directory_walk_max_entries"),
        DEFAULT_WALK_MAX_ENTRIES
    );
}

fn lit(p: &Path) -> String {
    format!("{:?}", p.display().to_string())
}

/// Through the runtime: failures are raised errors, never values.
#[test]
fn the_primitives_raise_instead_of_returning_error_text() {
    let d = tree("runtime");
    let big = d.join("big.txt");
    std::fs::write(&big, "x".repeat(64)).unwrap();
    let mut rt = SchemeRuntime::new().unwrap();
    rt.set_option_values(vec![("scheme_read_file_max_bytes".into(), "16".into())]);
    let e = rt
        .eval(&format!("(read-file {})", lit(&big)))
        .unwrap_err()
        .to_string();
    assert!(e.contains("larger than 16 bytes"), "{e}");
    std::fs::write(d.join("small.txt"), "Ñandú").unwrap();
    assert_eq!(
        rt.eval(&format!("(read-file {})", lit(&d.join("small.txt"))))
            .unwrap(),
        "Ñandú"
    );
    assert!(rt
        .eval(&format!("(list-directory {})", lit(&d.join("absent"))))
        .is_err());
    assert_eq!(
        rt.eval(&format!("(length (list-directory {}))", lit(&d)))
            .unwrap(),
        "6"
    );
    assert_eq!(
        rt.eval(&format!(
            "(car (list-ref (list-directory-recursive {}) 6))",
            lit(&d)
        ))
        .unwrap(),
        "b/y/deep.org"
    );
    assert_eq!(
        rt.eval(&format!(
            "(length (list-directory-recursive {} 1))",
            lit(&d)
        ))
        .unwrap(),
        "6"
    );
    assert!(rt
        .eval(&format!("(list-directory-recursive {} 0)", lit(&d)))
        .is_err());
    rt.set_option_values(vec![(
        "scheme_directory_walk_max_entries".into(),
        "3".into(),
    )]);
    let e = rt
        .eval(&format!("(list-directory-recursive {})", lit(&d)))
        .unwrap_err()
        .to_string();
    assert!(e.contains("more than 3 entries"), "{e}");
    rt.set_option_values(vec![("scheme_read_file_max_bytes".into(), "0".into())]);
    assert!(rt
        .eval(&format!("(read-file {})", lit(&d.join("top.org"))))
        .is_err());
    let _ = std::fs::remove_dir_all(&d);
}
