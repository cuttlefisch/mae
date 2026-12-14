use super::*;
use crate::profile::tests::{config, doc};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn the_command_line_needs_a_config_and_takes_each_flag_once() {
    let a = parse_args(&s(&["--config", "/c.toml", "--attachments", "/a"])).unwrap();
    assert_eq!(a.config.as_deref(), Some(Path::new("/c.toml")));
    assert_eq!(a.attachments.as_deref(), Some(Path::new("/a")));
    for bad in [
        &[][..],
        &["--attachments", "/a"],
        &["--config"],
        &["--config", "/a", "--config", "/b"],
        &["--config", "/a", "--shell-escape", "x"],
        &["/c.toml"],
    ] {
        assert!(parse_args(&s(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn each_answer_has_its_exit_status_and_result() {
    let refused = Answer::Refused(vec![Refusal::EmptyLink]);
    assert_eq!(refused.exit_code(), 2);
    assert_eq!(
        refused.result_json(),
        json!({"refusals": [{"kind": "empty_link"}]})
    );
    let failed = Answer::Failed(Failure::Limit {
        what: "cpu time".into(),
    });
    assert_eq!(failed.exit_code(), 3);
    assert_eq!(failed.result_json()["failure"]["kind"], "limit");
    let pdf = Answer::Pdf {
        pdf: b"%PDF-".to_vec(),
        result: json!({"fingerprint": "f"}),
    };
    assert_eq!(pdf.exit_code(), 0);
}

fn engines() -> Engines {
    Engines {
        pandoc: "pandoc 3.7.0.2".into(),
        xelatex: "XeTeX 3.141592653".into(),
    }
}

#[test]
fn the_fingerprint_is_stable_and_moves_with_every_input() {
    let c = config();
    let d = doc();
    let p = c.profile_for(&d).unwrap();
    let a: Attachments = [("ab".repeat(32), Some("png".to_string()))].into();
    let base = fingerprint(b"<p>x</p>", &d, p, &a, &engines());
    assert_eq!(base, fingerprint(b"<p>x</p>", &d, p, &a, &engines()));
    assert_eq!(base.len(), 64);

    let mut changed = vec![
        fingerprint(b"<p>y</p>", &d, p, &a, &engines()),
        fingerprint(b"<p>x</p>", &d, p, &Attachments::new(), &engines()),
        fingerprint(
            b"<p>x</p>",
            &d,
            p,
            &a,
            &Engines {
                pandoc: "pandoc 3.8".into(),
                ..engines()
            },
        ),
    ];
    let other_title = Document {
        title: "Other".into(),
        ..doc()
    };
    changed.push(fingerprint(b"<p>x</p>", &other_title, p, &a, &engines()));
    let other_epoch = Document {
        epoch: d.epoch + 1,
        ..doc()
    };
    changed.push(fingerprint(b"<p>x</p>", &other_epoch, p, &a, &engines()));
    for edit in [
        |p: &mut Profile| p.template.sha256 = "00".repeat(32),
        |p: &mut Profile| p.style.sha256 = "00".repeat(32),
        |p: &mut Profile| p.fonts.manifest_sha256 = "00".repeat(32),
        |p: &mut Profile| p.size = "12pt".into(),
        |p: &mut Profile| p.geometry = "a5paper".into(),
        |p: &mut Profile| p.max_overfull_pt = 1.0,
        |p: &mut Profile| p.furniture.header_left = Some("x".into()),
    ] {
        let mut q = p.clone();
        edit(&mut q);
        changed.push(fingerprint(b"<p>x</p>", &d, &q, &a, &engines()));
    }
    for (i, f) in changed.iter().enumerate() {
        assert_ne!(*f, base, "change {i} did not move the fingerprint");
    }
}

#[test]
fn html_over_the_limit_is_refused_before_any_file_is_read() {
    let mut c = config();
    c.profiles.get_mut("handout").unwrap().limits.max_html_bytes = 4;
    let work = tempfile::tempdir().unwrap();
    let a = render("", &c, &doc(), b"12345".to_vec(), None, work.path());
    assert!(matches!(
        a,
        Answer::Refused(ref r) if r == &[Refusal::HtmlTooLarge { bytes: 5, max: 4 }]
    ));
    // The pins point at files that do not exist: had they been read, this
    // would be a failure, not a refusal. And no job was made.
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
}

#[test]
fn a_pin_that_does_not_match_fails_before_a_job_exists() {
    let c = config();
    let work = tempfile::tempdir().unwrap();
    let a = render("", &c, &doc(), b"<p>x</p>".to_vec(), None, work.path());
    assert_eq!(a.exit_code(), EXIT_FAILED);
    assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
}

#[test]
fn bounded_reads_refuse_one_byte_over() {
    assert_eq!(
        read_bounded(&mut &b"abcd"[..], 4).unwrap(),
        Some(b"abcd".to_vec())
    );
    assert_eq!(read_bounded(&mut &b"abcde"[..], 4).unwrap(), None);
}

#[test]
fn a_job_file_is_read_only_as_a_regular_file_of_its_own() {
    use std::os::unix::fs::symlink;
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("secret"), b"daemon key").unwrap();
    fs::write(p.join("doc.pdf"), b"%PDF-1.7").unwrap();
    assert_eq!(
        read_job_file(&p.join("doc.pdf"), 8).unwrap(),
        Some(b"%PDF-1.7".to_vec())
    );
    assert_eq!(read_job_file(&p.join("doc.pdf"), 7).unwrap(), None);

    // An engine's symlink to what the parent can read is not followed.
    symlink(p.join("secret"), p.join("link.pdf")).unwrap();
    assert!(read_job_file(&p.join("link.pdf"), 1 << 20).is_err());
    // Nor is a hard link to it read: the file is not the job's own.
    fs::hard_link(p.join("secret"), p.join("hard.pdf")).unwrap();
    assert!(read_job_file(&p.join("hard.pdf"), 1 << 20).is_err());
    // A FIFO neither blocks the parent nor is read.
    let fifo = std::ffi::CString::new(p.join("fifo.pdf").to_str().unwrap()).unwrap();
    // SAFETY: mkfifo on a path in a fresh temporary directory.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(read_job_file(&p.join("fifo.pdf"), 1 << 20).is_err());
    // A directory is not a PDF.
    fs::create_dir(p.join("dir.pdf")).unwrap();
    assert!(read_job_file(&p.join("dir.pdf"), 1 << 20).is_err());
}
