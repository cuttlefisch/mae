//! A line-oriented scan of a synthetic org tree, the shape of the native ports
//! of a large KB's Python tools: read every file, split it into lines,
//! search each line, hash each line, match each line, walk characters.
//!
//! Like `scheme_benchmarks.rs`, every phase asserts its RESULT (checked against
//! the same computation done in Rust on the same tree) and only REPORTS its
//! time on stderr: no wall-clock budget gates anything (issue #947). Each
//! phase that a port can write two ways is timed both ways, the native
//! primitive and the hand-written string-ref/substring loop, so the report
//! says where the time goes.
//!
//! The tree is seeded, so every run scans the same bytes. Its size:
//! `MAE_SCAN_BENCH_FILES` files (default 60, about 300 KB, for CI); the
//! large tree is about 3,500 files and 17 MB:
//!
//! ```sh
//! MAE_SCAN_BENCH_FILES=3500 cargo test --release -p mae-scheme \
//!   --test scheme_scan_benchmark -- --nocapture --test-threads=1
//! ```

use std::path::{Path, PathBuf};
use std::time::Instant;

use mae_scheme::runtime::SchemeRuntime;
use mae_scheme::stdlib::collections::{Pcg32, STREAM};

const WORDS: [&str; 16] = [
    "procedimiento",
    "revisión",
    "copia",
    "servidor",
    "acceso",
    "registro",
    "año",
    "niño",
    "backup",
    "restore",
    "network",
    "owner",
    "policy",
    "review",
    "estado",
    "versión",
];

/// One seeded org file: a title, headings with :ID: drawers, links, body text.
fn org_file(g: &mut Pcg32, n: usize) -> String {
    let mut s = format!("#+title: Nota {n}\n\n");
    for h in 0..(3 + g.below(6)) {
        s.push_str(&format!(
            "* Sección {h} de {}\n",
            WORDS[g.below(16) as usize]
        ));
        s.push_str(&format!(":PROPERTIES:\n:ID: node-{n}-{h}\n:END:\n"));
        for _ in 0..(4 + g.below(12)) {
            let words: Vec<&str> = (0..(5 + g.below(14)))
                .map(|_| WORDS[g.below(16) as usize])
                .collect();
            let mut line = words.join(" ");
            if g.below(4) == 0 {
                line.push_str(&format!(" [[id:node-{}-0][ver]]", g.below(n as u64 + 1)));
            }
            s.push_str(&line);
            s.push('\n');
        }
    }
    s
}

fn tree(files: usize) -> (PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("mae-scan-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut g = Pcg32::new(122, STREAM);
    let mut texts = Vec::new();
    for n in 0..files {
        let sub = dir.join(format!("d{}", n % 10));
        std::fs::create_dir_all(&sub).unwrap();
        let text = org_file(&mut g, n);
        std::fs::write(sub.join(format!("n{n:04}.org")), &text).unwrap();
        texts.push(text);
    }
    (dir, texts)
}

fn files() -> usize {
    std::env::var("MAE_SCAN_BENCH_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60)
}

/// The Scheme side: load every file's text into `texts`, then the phases.
const SCHEME: &str = r#"
(define (org-files root)
  (map (lambda (e) (string-append root "/" (car e)))
       (filter (lambda (e) (and (not (cadr e)) (string-suffix? ".org" (car e))))
               (list-directory-recursive root))))

;; Lines, two ways.
(define (lines-native s) (string-split s "\n"))
(define (lines-by-hand s)
  (let ((n (string-length s)))
    (let loop ((i 0) (start 0) (acc '()))
      (cond ((= i n) (reverse (cons (substring s start n) acc)))
            ((char=? (string-ref s i) #\newline)
             (loop (+ i 1) (+ i 1) (cons (substring s start i) acc)))
            (else (loop (+ i 1) start acc))))))

;; Does LINE contain NEEDLE, two ways.
(define (contains-by-hand line needle)
  (let ((n (string-length line)) (m (string-length needle)))
    (let loop ((i 0))
      (cond ((> (+ i m) n) #f)
            ((string=? (substring line i (+ i m)) needle) #t)
            (else (loop (+ i 1)))))))

(define (count pred lst) (let loop ((l lst) (k 0)) (if (null? l) k (loop (cdr l) (if (pred (car l)) (+ k 1) k)))))
(define (sum f lst) (let loop ((l lst) (k 0)) (if (null? l) k (loop (cdr l) (+ k (f (car l)))))))
"#;

fn timed(rt: &mut SchemeRuntime, phase: &str, mb: f64, code: &str) -> String {
    let t = Instant::now();
    let out = rt.eval(code).unwrap_or_else(|e| panic!("{phase}: {e}"));
    let s = t.elapsed().as_secs_f64();
    eprintln!(
        "  {phase:<34} {:>9.1} ms  {:>8.1} ms/MB",
        s * 1e3,
        s * 1e3 / mb
    );
    out
}

#[test]
fn scan_a_synthetic_org_tree() {
    let n = files();
    let (dir, texts) = tree(n);
    let bytes: usize = texts.iter().map(String::len).sum();
    let mb = bytes as f64 / 1e6;
    eprintln!("scan benchmark: {n} files, {mb:.2} MB");
    let mut rt = SchemeRuntime::new().unwrap();
    // The tree is large; the read cap must not refuse its biggest file.
    rt.eval(SCHEME).unwrap();
    let root = dir.display().to_string();

    // What Rust says, on the same bytes.
    let lines: Vec<&str> = texts.iter().flat_map(|t| t.split('\n')).collect();
    let ids = lines.iter().filter(|l| l.contains(":ID:")).count();
    let links = lines.iter().filter(|l| l.contains("[[id:")).count();
    let chars: usize = texts.iter().map(|t| t.chars().count()).sum();

    let read = timed(
        &mut rt,
        "read (list-directory-recursive)",
        mb,
        &format!("(begin (define texts (map read-file (org-files {root:?}))) (length texts))"),
    );
    assert_eq!(read, n.to_string());
    let got = timed(
        &mut rt,
        "split lines: string-split",
        mb,
        "(begin (define all-lines (apply append (map lines-native texts))) (length all-lines))",
    );
    assert_eq!(got, lines.len().to_string());
    let got = timed(
        &mut rt,
        "split lines: by hand (string-ref)",
        mb,
        "(length (apply append (map lines-by-hand texts)))",
    );
    assert_eq!(got, lines.len().to_string());
    let got = timed(
        &mut rt,
        "search: string-contains",
        mb,
        r#"(count (lambda (l) (string-contains l ":ID:")) all-lines)"#,
    );
    assert_eq!(got, ids.to_string());
    let got = timed(
        &mut rt,
        "search: by hand (substring)",
        mb,
        r#"(count (lambda (l) (contains-by-hand l ":ID:")) all-lines)"#,
    );
    assert_eq!(got, ids.to_string());
    let got = timed(
        &mut rt,
        "search: regex-match?",
        mb,
        r#"(count (lambda (l) (regex-match? "\\[\\[id:" l)) all-lines)"#,
    );
    assert_eq!(got, links.to_string());
    let got = timed(
        &mut rt,
        "sha256 per line",
        mb,
        "(count (lambda (l) (= (string-length (sha256 l)) 64)) all-lines)",
    );
    assert_eq!(got, lines.len().to_string());
    let got = timed(
        &mut rt,
        "char loop (string-ref)",
        mb,
        "(sum (lambda (t) (let loop ((i 0) (k 0)) (if (= i (string-length t)) k \
         (loop (+ i 1) (+ k 1))))) texts)",
    );
    assert_eq!(got, chars.to_string());
    let _ = std::fs::remove_dir_all(Path::new(&dir));
}
