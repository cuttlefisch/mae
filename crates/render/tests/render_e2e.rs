//! The `mae-render` command end to end, with the real pandoc and xelatex,
//! under the real sandbox (ADR-126 R1/R2).
//!
//! `#[ignore]`d, never skipped silently: they need the engines and fonts the
//! container image carries. Run them with `cargo test -p mae-render --test
//! render_e2e -- --ignored` where those exist, and in the image.

#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const BIN: &str = env!("CARGO_BIN_EXE_mae-render");
/// MAE's shipped default profile files (ADR-126 D2).
const DEFAULTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/render");
const FONTS: &[(&str, &str)] = &[
    (
        "DejaVuSans.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
    ),
    (
        "NotoSansMono-Regular.ttf",
        "/usr/share/fonts/google-noto/NotoSansMono-Regular.ttf",
    ),
];

/// What the engines read on this machine, measured by running them under
/// the sandbox; the image will have its own list.
const READ_ONLY: &[&str] = &[
    "/usr",
    "/var/lib/texmf",
    "/etc/fonts",
    "/etc/texlive",
    // libpaper 2's table of paper sizes: without it xdvipdfmx refuses "a4".
    "/etc/paperspecs",
];

fn sha(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// A profile in a fresh directory: MAE's shipped template and a style, the
/// fonts with their manifest, and a config pinning them all.
struct Setup {
    root: tempfile::TempDir,
}

impl Setup {
    fn new() -> Setup {
        Setup::with_style(&fs::read(format!("{DEFAULTS}/mae-default.sty")).unwrap())
    }

    /// The shipped template with the given style package as `mae-default`.
    fn with_style(style: &[u8]) -> Setup {
        let root = tempfile::tempdir().unwrap();
        let p = root.path();
        let fonts = p.join("fonts");
        fs::create_dir(&fonts).unwrap();
        let mut sums = String::new();
        for (name, src) in FONTS {
            let bytes = fs::read(src).unwrap();
            sums.push_str(&format!("{}  {name}\n", sha(&bytes)));
            fs::write(fonts.join(name), bytes).unwrap();
        }
        fs::write(fonts.join("SHA256SUMS"), &sums).unwrap();
        let template = fs::read(format!("{DEFAULTS}/template.latex")).unwrap();
        fs::write(p.join("template.latex"), &template).unwrap();
        fs::write(p.join("mae-default.sty"), style).unwrap();
        fs::create_dir(p.join("work")).unwrap();
        fs::create_dir(p.join("attachments")).unwrap();
        let config = format!(
            r#"
default_profile = "a4"

[sandbox]
read_only = [{ro}]
cpu_seconds = 120
wall_seconds = 240

[profiles.a4]
template = {{ path = "{p}/template.latex", sha256 = "{t}" }}
style = {{ path = "{p}/mae-default.sty", sha256 = "{s}" }}
fonts = {{ dir = "{p}/fonts", manifest_sha256 = "{f}" }}
size = "11pt"
geometry = "a4paper,margin=2cm"

[profiles.a4.furniture]
header_left = "{{code}} rev. {{revision}}"
footer_left = {{ uncontrolled = "Uncontrolled copy" }}
draft_mark = {{ en = "DRAFT", es = "BORRADOR" }}
"#,
            p = p.display(),
            t = sha(&template),
            s = sha(style),
            f = sha(sums.as_bytes()),
            ro = READ_ONLY
                .iter()
                .filter(|d| Path::new(d).exists())
                .map(|d| format!("{d:?}"))
                .collect::<Vec<_>>()
                .join(", "),
        );
        fs::write(p.join("export.toml"), config).unwrap();
        Setup { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.path().join(rel)
    }

    fn attach(&self, bytes: &[u8]) -> String {
        let h = sha(bytes);
        fs::write(self.path("attachments").join(&h), bytes).unwrap();
        h
    }
}

struct Run {
    code: i32,
    pdf: Vec<u8>,
    result: Value,
    stderr: String,
}

fn metadata(title: &str, language: &str, copy: &str) -> Value {
    json!({
        "title": title,
        "fields": {"code": "PR-7", "revision": "3"},
        "copy": copy,
        "language": language,
        "epoch": 1_765_670_400,
    })
}

fn render(s: &Setup, html: &str, meta: &Value) -> Run {
    render_with(s, html, meta, None)
}

/// As [`render`], with `leak` left open as fd 5, as a careless caller would.
fn render_with(s: &Setup, html: &str, meta: &Value, leak: Option<&fs::File>) -> Run {
    let meta_path = s.path("meta.json");
    let result_path = s.path("result.json");
    fs::write(&meta_path, meta.to_string()).unwrap();
    let meta_file = fs::File::open(&meta_path).unwrap();
    let result_file = fs::File::create(&result_path).unwrap();
    use std::os::fd::AsRawFd;
    let (m, r) = (meta_file.as_raw_fd(), result_file.as_raw_fd());
    let l = leak.map_or(-1, |f| f.as_raw_fd());
    let mut cmd = Command::new(BIN);
    cmd.arg("--config")
        .arg(s.path("export.toml"))
        .arg("--attachments")
        .arg(s.path("attachments"))
        .arg("--work")
        .arg(s.path("work"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: dup2 onto 3 and 4 in the child before exec; async-signal-safe.
    unsafe {
        cmd.pre_exec(move || {
            // Either may already be 3 or 4, where dup2 onto itself is a
            // no-op that keeps close-on-exec: move both clear of them first.
            let hm = libc::fcntl(m, libc::F_DUPFD, 100);
            let hr = libc::fcntl(r, libc::F_DUPFD, 100);
            let hl = if l >= 0 {
                libc::fcntl(l, libc::F_DUPFD, 100)
            } else {
                -1
            };
            if hm < 0 || hr < 0 || libc::dup2(hm, 3) < 0 || libc::dup2(hr, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // dup2 leaves the new descriptor open across exec.
            if l >= 0 && (hl < 0 || libc::dup2(hl, 5) < 0) {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(html.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    drop(result_file);
    let result = serde_json::from_slice(&fs::read(&result_path).unwrap()).unwrap_or(Value::Null);
    Run {
        code: out.status.code().unwrap_or(-1),
        pdf: out.stdout,
        result,
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn png() -> Vec<u8> {
    fn chunk(t: &[u8], d: &[u8]) -> Vec<u8> {
        let mut c = (d.len() as u32).to_be_bytes().to_vec();
        c.extend_from_slice(t);
        c.extend_from_slice(d);
        let mut crc = crc32(t);
        crc = crc32_more(crc, d);
        c.extend_from_slice(&(!crc).to_be_bytes());
        c
    }
    fn crc32(b: &[u8]) -> u32 {
        crc32_more(0xffff_ffff, b)
    }
    fn crc32_more(mut c: u32, b: &[u8]) -> u32 {
        for &x in b {
            c ^= u32::from(x);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        c
    }
    // One red pixel, stored (uncompressed) zlib.
    let raw = [0u8, 255, 0, 0];
    let mut z = vec![0x78, 0x01, 0x01, 4, 0, !4u8, 0xff];
    z.extend_from_slice(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut ihdr = 1u32.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&1u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &ihdr));
    out.extend(chunk(b"IDAT", &z));
    out.extend(chunk(b"IEND", b""));
    out
}

const BODY: &str = "<h1>Purpose</h1><p>How backups are made and checked.</p>\
    <table><thead><tr><th>Role</th><th>Duty</th></tr></thead>\
    <tbody><tr><td>Operator</td><td>Runs it.</td></tr></tbody></table>\
    <pre><code>restic check</code></pre>";

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn a_document_renders_in_the_sandbox_to_the_same_bytes_twice() {
    let s = Setup::new();
    let a = render(
        &s,
        BODY,
        &metadata("Backup procedure", "en", "uncontrolled"),
    );
    assert_eq!(a.code, 0, "{}\n{}", a.result, a.stderr);
    assert!(a.pdf.starts_with(b"%PDF-"), "{}", a.stderr);
    assert_eq!(a.result["bytes"], a.pdf.len());
    assert_eq!(a.result["sandbox"]["socket_filter"], true);
    assert!(a.result["engine_versions"]["pandoc"]
        .as_str()
        .unwrap()
        .starts_with("pandoc"));
    let b = render(
        &s,
        BODY,
        &metadata("Backup procedure", "en", "uncontrolled"),
    );
    assert_eq!(
        sha(&a.pdf),
        sha(&b.pdf),
        "the same input gave different bytes"
    );
    assert_eq!(a.result["fingerprint"], b.result["fingerprint"]);
    // And the bytes are this document's: another title is another PDF and
    // another fingerprint, and a real page is not a few bytes.
    assert!(a.pdf.len() > 5_000, "{} bytes", a.pdf.len());
    let c = render(
        &s,
        BODY,
        &metadata("Restore procedure", "en", "uncontrolled"),
    );
    assert_eq!(c.code, 0, "{}\n{}", c.result, c.stderr);
    assert_ne!(sha(&a.pdf), sha(&c.pdf));
    assert_ne!(a.result["fingerprint"], c.result["fingerprint"]);
    // Nothing is left behind in the work directory.
    assert_eq!(fs::read_dir(s.path("work")).unwrap().count(), 0);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn the_shipped_template_alone_carries_what_pandoc_emits() {
    // An empty style: the template must define everything pandoc writes
    // for an image, a table, a list and code, or this fails to compile.
    let s = Setup::with_style(b"\\ProvidesPackage{mae-default}\n");
    let h = s.attach(&png());
    let body =
        format!("{BODY}<ul><li>one</li><li>two</li></ul><p><img src=\"/b/{h}\" alt=\"x\"></p>");
    let r = render(&s, &body, &metadata("Empty style", "es", "draft"));
    assert_eq!(r.code, 0, "{}\n{}", r.result, r.stderr);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn hostile_text_is_printed_not_run() {
    let s = Setup::new();
    let title = r"\input{/etc/hostname} \immediate\write18{touch /tmp/x} $x$ #&%";
    // The HTML's own metadata is where pandoc would look for furniture the
    // profile leaves empty (this profile has no right-hand header). Had it
    // been read, its placeholder would refuse the document.
    let body = r#"<html><head><meta name="header-right" content="[TODO: forged]">
        <meta name="draft" content="true"></head><body>
        <p>\input{/etc/passwd} \csname @@input\endcsname /etc/passwd</p></body></html>"#;
    let r = render(&s, body, &metadata(title, "en", "uncontrolled"));
    assert_eq!(r.code, 0, "{}\n{}", r.result, r.stderr);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn nothing_an_engine_starts_outlives_the_render() {
    let s = Setup::new();
    // A pandoc that leaves a process behind, says which, and fails.
    fake_pandoc(
        &s,
        "sleep 300 </dev/null >/dev/null 2>&1 &\necho \"orphan:$!\" >&2\nexit 1\n",
    );
    let r = render(&s, BODY, &metadata("Orphans", "en", "uncontrolled"));
    assert_eq!(r.code, 3, "{}\n{}", r.result, r.stderr);
    let pid: i32 = r
        .stderr
        .lines()
        .find_map(|l| l.strip_prefix("orphan:"))
        .unwrap_or_else(|| panic!("no orphan reported: {}", r.stderr))
        .trim()
        .parse()
        .unwrap();
    // The orphan holds none of the command's pipes (or the command's answer
    // would wait for it): it must be gone because it was killed. It is
    // reaped by whoever inherited it, so a zombie counts as gone.
    let gone = (0..100).any(|_| {
        // SAFETY: signal 0 only checks whether the process exists.
        let dead = unsafe { libc::kill(pid, 0) } != 0
            || fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
                s.rsplit(')')
                    .next()
                    .is_some_and(|t| t.trim_start().starts_with('Z'))
            });
        if !dead {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        dead
    });
    assert!(gone, "the engine's process {pid} outlived the render");
}

/// Replaces pandoc with a shell script whose body runs after `--version`.
fn fake_pandoc(s: &Setup, body: &str) {
    let bin = s.path("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(
        bin.join("pandoc"),
        format!("#!/bin/sh\n[ \"$1\" = --version ] && {{ echo 'pandoc 0'; exit 0; }}\n{body}"),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("pandoc"), fs::Permissions::from_mode(0o755)).unwrap();
    let config = fs::read_to_string(s.path("export.toml")).unwrap().replace(
        "cpu_seconds = 120",
        &format!(
            "path = \"{b}:/usr/bin:/bin\"\ncpu_seconds = 120",
            b = bin.display()
        ),
    );
    let config = config.replacen(
        "read_only = [",
        &format!("read_only = [{:?}, ", bin.display().to_string()),
        1,
    );
    fs::write(s.path("export.toml"), config).unwrap();
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn a_descriptor_the_caller_leaves_open_is_not_the_engines() {
    let s = Setup::new();
    fake_pandoc(&s, "echo leaked >&5 && echo 'fd5:written' >&2\nexit 1\n");
    let leak = fs::File::create(s.path("leak")).unwrap();
    let r = render_with(
        &s,
        BODY,
        &metadata("Fds", "en", "uncontrolled"),
        Some(&leak),
    );
    assert_eq!(r.code, 3, "{}\n{}", r.result, r.stderr);
    assert_eq!(fs::read(s.path("leak")).unwrap(), b"", "{}", r.stderr);
    // Closed, not merely unwritable: the shell finds no descriptor 5.
    assert!(!r.stderr.contains("write error"), "{}", r.stderr);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn an_attachment_prints_and_any_other_image_is_refused() {
    let s = Setup::new();
    let h = s.attach(&png());
    let ok = render(
        &s,
        &format!("<p>Figure: <img src=\"/_/kb/k/blobs/{h}\" alt=\"one\"></p>"),
        &metadata("Images", "en", "uncontrolled"),
    );
    assert_eq!(ok.code, 0, "{}\n{}", ok.result, ok.stderr);
    let refused = render(
        &s,
        "<p><img src=\"https://example.invalid/x.png\"><img src=\"../../etc/passwd\"></p>",
        &metadata("Images", "en", "uncontrolled"),
    );
    assert_eq!(refused.code, 2, "{}", refused.stderr);
    let kinds: Vec<&str> = refused.result["refusals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["image", "image"]);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn a_placeholder_refuses_unless_draft() {
    let s = Setup::new();
    let body = "<p>Owner: [TODO: name the owner]</p>";
    let r = render(&s, body, &metadata("Placeholder", "en", "uncontrolled"));
    assert_eq!(r.code, 2, "{}", r.stderr);
    assert_eq!(r.result["refusals"][0]["kind"], "placeholder");
    let d = render(&s, body, &metadata("Placeholder", "en", "draft"));
    assert_eq!(d.code, 0, "{}\n{}", d.result, d.stderr);
}

#[test]
#[ignore = "needs pandoc, xelatex and the fonts: run with --ignored"]
fn a_pinned_file_changed_on_disk_fails_and_renders_nothing() {
    let s = Setup::new();
    fs::write(
        s.path("mae-default.sty"),
        "\\ProvidesPackage{mae-default}\n",
    )
    .unwrap();
    let r = render(&s, BODY, &metadata("Pins", "en", "uncontrolled"));
    assert_eq!(r.code, 3);
    assert_eq!(r.result["failure"]["kind"], "pin_mismatch");
    assert!(r.pdf.is_empty());
}
