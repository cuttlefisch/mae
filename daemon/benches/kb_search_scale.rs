//! How `kb/query.search` scales with the shape of a KB and the machine it runs
//! on (#1229): the measurements behind `kb_query::DEFAULT_SEARCH_MAX_NODES`.
//!
//! Each shape varies ONE attribute from a base (2,000 nodes, bodies of median
//! size, 3 links per node): the node count (500, 2,000, 10,000, 50,000), the
//! body sizes (a heavy tail: 1% of pages at 300 KB, the largest real note
//! measured being 320 KB), and the links per node (0, 3, 20). The pages are
//! generated from a seeded generator, so every run searches the same KBs.
//!
//! A KB is written through the real seed path (`seed::plan_entries` then
//! `seed::apply`) into an on-disk SQLite store, then searched through
//! `kb_query::dispatch` from a FRESH `DocStore` over that file, as a daemon
//! after a restart: the first query is reported apart (`cold`), then
//! `MAE_SEARCH_SCALE_REPEATS` (default 20) more give p50 and p95. The search
//! bound is lifted, so every query examines the whole KB.
//!
//! Queries: one word (accent-folded: the pages write it with an accent), three
//! words, a quoted phrase, and a word on almost every page ("la"), the worst
//! case: every page is a candidate and every candidate is ranked.
//!
//! Memory: a counting allocator records the peak heap above the level before
//! each query (`peak_kib`): what one query adds, not the process's size.
//!
//! The machine (cores, RAM, CPU model) is printed first: a figure without it
//! means nothing. Output is one JSON object per line, then a table.
//!
//! Run: `cargo bench --bench kb_search_scale` (in `daemon/`). Optional:
//! `MAE_SEARCH_SCALE_SHAPES=n500,base` to run some shapes only. It asserts
//! nothing; it runs in `.github/workflows/perf.yml`, which never gates a merge.

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use mae_daemon::collab_handler::Caller;
use mae_daemon::doc_store::DocStore;
use mae_daemon::kb_query::{self, KbQueryLimits};
use mae_daemon::seed::{self, History, PlanInput, PlanOptions, Source, TreeEntry};
use mae_daemon::storage::SqliteBackend;
use mae_mcp::identity::Identity;
use serde_json::json;

// ---------------------------------------------------------------- allocator

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = CURRENT.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, new_size) };
        if !q.is_null() {
            if new_size > layout.size() {
                let grow = new_size - layout.size();
                let now = CURRENT.fetch_add(grow, Ordering::Relaxed) + grow;
                PEAK.fetch_max(now, Ordering::Relaxed);
            } else {
                CURRENT.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Start measuring: the peak is reset to the current level.
fn mark() -> usize {
    let now = CURRENT.load(Ordering::Relaxed);
    PEAK.store(now, Ordering::Relaxed);
    now
}

// ---------------------------------------------------------------- generator

/// splitmix64: small, seeded, and the same on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Words by frequency rank: function words first (so "la" is on nearly every
/// page), then accented and plain content words, then generated ones.
fn vocabulary() -> Vec<String> {
    let fixed = [
        "la",
        "de",
        "el",
        "y",
        "a",
        "que",
        "en",
        "los",
        "se",
        "del",
        "las",
        "por",
        "un",
        "para",
        "con",
        "una",
        "su",
        "al",
        "es",
        "lo",
        "servidor",
        "red",
        "copia",
        "acceso",
        "control",
        "configuración",
        "módulo",
        "índice",
        "política",
        "revisión",
        "documento",
        "sistema",
        "usuario",
        "registro",
        "versión",
        "seguridad",
        "the",
        "of",
        "and",
        "to",
        "server",
        "backup",
        "network",
        "policy",
    ];
    let mut v: Vec<String> = fixed.iter().map(|s| s.to_string()).collect();
    let syll = [
        "ba", "ce", "di", "fo", "gu", "la", "me", "ni", "po", "ru", "sa", "te",
    ];
    let mut rng = Rng(7);
    while v.len() < 6_000 {
        let n = 2 + rng.below(3);
        let w: String = (0..n).map(|_| syll[rng.below(syll.len())]).collect();
        v.push(w);
    }
    v
}

/// Zipf (s = 1) sampling over the vocabulary's ranks.
struct Zipf {
    cumulative: Vec<f64>,
}

impl Zipf {
    fn new(n: usize) -> Zipf {
        let mut acc = 0.0;
        let cumulative = (1..=n)
            .map(|r| {
                acc += 1.0 / r as f64;
                acc
            })
            .collect();
        Zipf { cumulative }
    }
    fn sample(&self, rng: &mut Rng) -> usize {
        let x = rng.unit() * self.cumulative.last().unwrap();
        self.cumulative.partition_point(|c| *c < x)
    }
}

#[derive(Clone, Copy)]
struct Shape {
    name: &'static str,
    nodes: usize,
    /// Fraction of pages given a 300 KB body.
    tail: f64,
    links: usize,
}

const SHAPES: [Shape; 7] = [
    Shape {
        name: "n500",
        nodes: 500,
        tail: 0.0,
        links: 3,
    },
    Shape {
        name: "base",
        nodes: 2_000,
        tail: 0.0,
        links: 3,
    },
    Shape {
        name: "n10000",
        nodes: 10_000,
        tail: 0.0,
        links: 3,
    },
    Shape {
        name: "n50000",
        nodes: 50_000,
        tail: 0.0,
        links: 3,
    },
    Shape {
        name: "tail",
        nodes: 2_000,
        tail: 0.01,
        links: 3,
    },
    Shape {
        name: "links0",
        nodes: 2_000,
        tail: 0.0,
        links: 0,
    },
    Shape {
        name: "links20",
        nodes: 2_000,
        tail: 0.0,
        links: 20,
    },
];

const TAIL_BYTES: usize = 300 * 1024;

fn node_id(i: usize) -> String {
    format!("5ea0c000-0000-4000-8000-{i:012x}")
}

/// A body of about `bytes`: Zipf words in paragraphs, `links` id links, and
/// the phrase "control de acceso" on about 5% of pages.
fn body(
    rng: &mut Rng,
    vocab: &[String],
    zipf: &Zipf,
    bytes: usize,
    links: usize,
    n: usize,
) -> String {
    let mut out = String::with_capacity(bytes + 256);
    if rng.unit() < 0.05 {
        out.push_str("Sobre el control de acceso.\n");
    }
    for _ in 0..links {
        let to = node_id(rng.below(n));
        out.push_str(&format!("Ver [[id:{to}][otra página]].\n"));
    }
    let mut words = 0;
    while out.len() < bytes {
        out.push_str(&vocab[zipf.sample(rng)]);
        words += 1;
        out.push(if words % 80 == 0 { '\n' } else { ' ' });
    }
    out.push('\n');
    out
}

/// A body size of median 2 KiB with a log-normal spread (σ = 1), clamped.
fn median_size(rng: &mut Rng) -> usize {
    let (u1, u2) = (rng.unit().max(1e-12), rng.unit());
    let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
    (2048.0 * z.exp()).clamp(200.0, 40_960.0) as usize
}

fn pages(shape: Shape) -> Vec<(String, Vec<u8>)> {
    let vocab = vocabulary();
    let zipf = Zipf::new(vocab.len());
    let mut rng = Rng(1229);
    (0..shape.nodes)
        .map(|i| {
            let bytes = if rng.unit() < shape.tail {
                TAIL_BYTES
            } else {
                median_size(&mut rng)
            };
            let title = format!("Página {i} {}", vocab[zipf.sample(&mut rng)]);
            let text = format!(
                ":PROPERTIES:\n:ID: {}\n:END:\n#+title: {title}\n{}",
                node_id(i),
                body(&mut rng, &vocab, &zipf, bytes, shape.links, shape.nodes)
            );
            (format!("notes/{i:05}.org"), text.into_bytes())
        })
        .collect()
}

// ---------------------------------------------------------------- the KB

const KB: &str = "search-scale";
const T0: i64 = 1_700_000_000;

fn plan(files: Vec<(String, Vec<u8>)>) -> seed::SeedPlan {
    let mut entries = Vec::new();
    let mut blobs = HashMap::new();
    let mut history = History::default();
    for (i, (path, bytes)) in files.into_iter().enumerate() {
        let sha = format!("{:040x}", i + 1);
        history.modified.insert(path.clone(), T0 + i as i64);
        if let Some(id) = seed::drawer_id(&String::from_utf8_lossy(&bytes)) {
            history.ids.insert(id, T0);
        }
        entries.push(TreeEntry {
            mode: "100644".into(),
            kind: "blob".into(),
            sha: sha.clone(),
            path: Ok(path),
        });
        blobs.insert(sha, bytes);
    }
    let input = PlanInput {
        reader: None,
        source: Source {
            repo: "/generated".into(),
            rev: "v1".into(),
            commit: "c".repeat(40),
            tree: "t".repeat(40),
        },
        entries,
        blobs,
        sizes: HashMap::new(),
        attrs: Vec::new(),
        history,
        objects_verified: 0,
        received_at: T0,
        attachments_manifest: None,
    };
    let opts = PlanOptions {
        repo: "/generated".into(),
        rev: "v1".into(),
        include: Vec::new(),
        exclude: Vec::new(),
        max_body_bytes: 1024 * 1024,
        require_canonical: false,
        code_property: None,
        allow_received_times: false,
        attachment_limits: seed::AttachmentLimits::default(),
        attachments_manifest: None,
    };
    let plan = seed::plan_entries(input, &opts).expect("the generated tree plans");
    assert!(
        plan.ok(),
        "generated pages refused: {:?}",
        plan.refusals.first()
    );
    plan
}

async fn seeded(db: &std::path::Path, shape: Shape, owner: &Identity) -> f64 {
    let started = Instant::now();
    let plan = plan(pages(shape));
    let hash = plan.plan_hash().expect("a clean plan has a hash");
    let store = DocStore::new(Arc::new(SqliteBackend::open(db).unwrap()), 500);
    let target = seed::ApplyTarget {
        kb_id: KB,
        title: None,
        plan_hash: &hash,
        owner,
        now: T0,
        author: None,
        operator: "bench",
        attach: None,
    };
    let out = seed::apply(&store, &plan, &target)
        .await
        .expect("seed applies");
    assert!(matches!(out, seed::ApplyOutcome::Applied { .. }), "{out:?}");
    started.elapsed().as_secs_f64()
}

// ---------------------------------------------------------------- measuring

const QUERIES: [(&str, &str); 4] = [
    ("word", "configuracion"),
    ("words", "servidor red copia"),
    ("phrase", "\"control de acceso\""),
    ("common", "la"),
];

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    sorted[rank - 1]
}

fn machine() -> serde_json::Value {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let cpu = read("/proc/cpuinfo")
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split(':').nth(1))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into());
    let ram_kib: Option<u64> = read("/proc/meminfo")
        .lines()
        .find(|l| l.starts_with("MemTotal:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok());
    json!({
        "machine": {
            "cores": std::thread::available_parallelism().map(|n| n.get()).ok(),
            "ram_gib": ram_kib.map(|k| (k as f64 / 1_048_576.0 * 10.0).round() / 10.0),
            "cpu": cpu,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        }
    })
}

async fn measure(shape: Shape, repeats: usize) -> Vec<serde_json::Value> {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("collab.db");
    let owner = Identity::generate("bench");
    let seed_s = seeded(&db, shape, &owner).await;
    // A fresh store over the same file: the daemon after a restart.
    let store = DocStore::new(Arc::new(SqliteBackend::open(&db).unwrap()), 500);
    let fp = owner.fingerprint();
    let limits = KbQueryLimits {
        search_max_nodes: usize::MAX,
        ..KbQueryLimits::default()
    };
    let mut rows = Vec::new();
    for (label, query) in QUERIES {
        let params = json!({"kb_id": KB, "query": query});
        let mut times = Vec::with_capacity(repeats + 1);
        let mut peak = 0usize;
        let mut matched = 0u64;
        for _ in 0..=repeats {
            let base = mark();
            let t = Instant::now();
            let got = kb_query::dispatch(
                "kb/query.search",
                &params,
                &store,
                Caller::keyed(Some(&fp)),
                limits,
            )
            .await
            .expect("search answers");
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            peak = peak.max(PEAK.load(Ordering::Relaxed).saturating_sub(base));
            assert_eq!(
                got["scanned"],
                json!(shape.nodes),
                "the whole KB is examined"
            );
            matched = got["matched"].as_u64().unwrap_or(0);
        }
        let cold = times[0];
        let mut warm = times[1..].to_vec();
        warm.sort_by(f64::total_cmp);
        rows.push(json!({
            "shape": shape.name,
            "nodes": shape.nodes,
            "tail": shape.tail,
            "links": shape.links,
            "seed_s": (seed_s * 10.0).round() / 10.0,
            "query": label,
            "matched": matched,
            "cold_ms": cold.round(),
            "p50_ms": percentile(&warm, 0.50).round(),
            "p95_ms": percentile(&warm, 0.95).round(),
            "peak_kib": peak / 1024,
            "repeats": repeats,
        }));
    }
    rows
}

fn main() {
    let repeats: usize = std::env::var("MAE_SEARCH_SCALE_REPEATS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20)
        .max(1);
    let only: Option<Vec<String>> = std::env::var("MAE_SEARCH_SCALE_SHAPES")
        .ok()
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect());
    // One thread: the allocator's peak is this query's, not a neighbour's.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    println!("{}", machine());
    let mut all = Vec::new();
    for shape in SHAPES {
        if only
            .as_ref()
            .is_some_and(|o| !o.iter().any(|s| s == shape.name))
        {
            continue;
        }
        for row in rt.block_on(measure(shape, repeats)) {
            println!("{row}");
            all.push(row);
        }
    }
    println!("\n| shape | nodes | query | matched | cold ms | p50 ms | p95 ms | peak KiB |");
    println!("|---|---:|---|---:|---:|---:|---:|---:|");
    for r in &all {
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            r["shape"].as_str().unwrap(),
            r["nodes"],
            r["query"].as_str().unwrap(),
            r["matched"],
            r["cold_ms"],
            r["p50_ms"],
            r["p95_ms"],
            r["peak_kib"]
        );
    }
}
