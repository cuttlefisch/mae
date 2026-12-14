use super::*;
use std::path::PathBuf;

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, bytes).unwrap();
    p
}

fn manifest(entries: &[(&str, &[u8])]) -> String {
    entries
        .iter()
        .map(|(n, b)| format!("{}  {n}\n", sha256_hex(b)))
        .collect()
}

/// A fonts directory with two fonts and its manifest; returns the pin.
fn fonts_dir(dir: &Path) -> Fonts {
    let fonts: [(&str, &[u8]); 2] = [("Sans-Regular.otf", b"sans"), ("Mono.otf", b"mono")];
    for (n, b) in fonts {
        write(dir, n, b);
    }
    let m = manifest(&fonts);
    write(dir, FONTS_MANIFEST, m.as_bytes());
    Fonts {
        dir: dir.to_path_buf(),
        manifest_sha256: sha256_hex(m.as_bytes()),
    }
}

fn is_mismatch<T>(r: Result<T, Failure>) -> bool {
    matches!(r, Err(Failure::PinMismatch { .. }))
}

#[test]
fn a_pinned_file_is_used_only_with_its_hash() {
    let d = tempfile::tempdir().unwrap();
    let path = write(
        d.path(),
        "house-style.sty",
        b"\\ProvidesPackage{house-style}",
    );
    let good = Pinned {
        path: path.clone(),
        sha256: sha256_hex(b"\\ProvidesPackage{house-style}"),
    };
    verify_pinned(&good).unwrap();
    fs::write(&path, b"\\ProvidesPackage{house-style}\\input{/etc/passwd}").unwrap();
    assert!(is_mismatch(verify_pinned(&good)));
    let upper = Pinned {
        path,
        sha256: good.sha256.to_uppercase(),
    };
    assert!(matches!(verify_pinned(&upper), Err(Failure::Config { .. })));
}

#[test]
fn a_fonts_directory_matching_its_pinned_manifest_passes() {
    let d = tempfile::tempdir().unwrap();
    verify_fonts(&fonts_dir(d.path())).unwrap();
}

#[test]
fn an_unpinned_font_beside_the_listed_ones_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let pin = fonts_dir(d.path());
    write(d.path(), "Extra.otf", b"unpinned");
    assert!(is_mismatch(verify_fonts(&pin)));
}

#[test]
fn a_changed_or_missing_font_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let pin = fonts_dir(d.path());
    fs::write(d.path().join("Mono.otf"), b"other").unwrap();
    assert!(is_mismatch(verify_fonts(&pin)));

    let d = tempfile::tempdir().unwrap();
    let pin = fonts_dir(d.path());
    fs::remove_file(d.path().join("Mono.otf")).unwrap();
    assert!(matches!(verify_fonts(&pin), Err(Failure::Config { .. })));
}

#[test]
fn a_manifest_rewritten_to_vouch_for_other_fonts_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let pin = fonts_dir(d.path());
    fs::write(d.path().join("Mono.otf"), b"other").unwrap();
    let rewritten = manifest(&[("Sans-Regular.otf", b"sans"), ("Mono.otf", b"other")]);
    write(d.path(), FONTS_MANIFEST, rewritten.as_bytes());
    assert!(is_mismatch(verify_fonts(&pin)));
}

#[test]
fn a_subdirectory_in_the_fonts_directory_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let pin = fonts_dir(d.path());
    fs::create_dir(d.path().join("more")).unwrap();
    assert!(is_mismatch(verify_fonts(&pin)));
}

#[test]
fn manifest_names_are_flat_and_listed_once() {
    let h = sha256_hex(b"x");
    assert_eq!(
        parse_manifest(&format!("{h}  a.otf\n{h} *b.otf\n"))
            .unwrap()
            .len(),
        2
    );
    for bad in [
        format!("{h}  ../a.otf"),
        format!("{h}  sub/a.otf"),
        format!("{h}  .hidden"),
        format!("{h}  {FONTS_MANIFEST}"),
        format!("{h}  a.otf\n{h}  a.otf"),
        format!("{}  a.otf", h.to_uppercase()),
        format!("{h} a.otf"),
        "abc  a.otf".to_string(),
        String::new(),
    ] {
        assert!(parse_manifest(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn attachments_are_named_by_their_hash_and_nothing_else_is_accepted() {
    let d = tempfile::tempdir().unwrap();
    let png = b"\x89PNG\r\n\x1a\n";
    write(d.path(), &sha256_hex(png), png);
    write(d.path(), &sha256_hex(b"<svg/>"), b"<svg/>");
    let (names, total) = verify_attachments(d.path(), u64::MAX).unwrap();
    assert_eq!(names.len(), 2);
    assert_eq!(total, 14);
    assert_eq!(names.get(&sha256_hex(png)), Some(&Some("png".to_string())));
    assert_eq!(names.get(&sha256_hex(b"<svg/>")), Some(&None));

    // Over the limit, reading stops and the total says so.
    let (_, over) = verify_attachments(d.path(), 13).unwrap();
    assert!(over > 13);
    assert_eq!(verify_attachments(d.path(), 14).unwrap().1, 14);

    // Nothing past the limit is read: a file it would have to read to fail
    // on is never opened.
    let big = tempfile::tempdir().unwrap();
    let unreadable = big.path().join(sha256_hex(b"0123456789"));
    write(big.path(), &sha256_hex(b"0123456789"), b"0123456789");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&unreadable).is_err() {
        assert_eq!(verify_attachments(big.path(), 9).unwrap().1, 10);
    }

    write(d.path(), &sha256_hex(b"claimed"), b"actual");
    assert!(matches!(
        verify_attachments(d.path(), u64::MAX),
        Err(Failure::PinMismatch { .. })
    ));

    let d = tempfile::tempdir().unwrap();
    write(d.path(), "logo.png", b"png");
    assert!(matches!(
        verify_attachments(d.path(), u64::MAX),
        Err(Failure::PinMismatch { .. })
    ));
}
