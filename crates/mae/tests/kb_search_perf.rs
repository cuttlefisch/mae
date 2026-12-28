//! Performance / scale validation for KB search & traversal.
//!
//! Complements the accuracy dipstick (`kb_search_grading.rs`) with the other
//! half of the user's ask: numerical support for *performance*. Builds a large
//! synthetic KB and asserts that results are bounded and well-ordered.
//!
//! The gating tests here assert no time. The O(n²) guard that gates a merge
//! counts work: `search_ranked_work_grows_linearly_not_quadratically` and
//! `related_work_grows_linearly_not_quadratically` in `mae-kb`. The timings are
//! `#[ignore]`d and run by `.github/workflows/perf.yml`, non-gating:
//!
//!   cargo test -p mae --test kb_search_perf -- --ignored --test-threads=1 --nocapture

use std::time::Instant;

use mae_kb::{KnowledgeBase, Node, NodeKind};

const N: usize = 5_000;

const QUERIES: [&str; 7] = [
    "buffer",
    "window command",
    "note title",
    "buffer window command",
    "alpha",
    "n1234",
    "nonexistent term here",
];

/// Sample seeds spread across the corpus.
fn seeds(n: usize) -> Vec<String> {
    (0..n)
        .step_by(n / 20)
        .map(|i| format!("note:n{i}"))
        .collect()
}

/// Build a synthetic KB of `N` interlinked, tagged nodes. Each node links to a
/// few neighbors (a ring + a hub) so the link graph is non-trivial for
/// `related`, and carries a couple of tags drawn from a small vocabulary.
fn build_synthetic_kb(n: usize) -> KnowledgeBase {
    let mut kb = KnowledgeBase::new();
    let topics = ["alpha", "beta", "gamma", "delta", "epsilon"];
    for i in 0..n {
        let id = format!("note:n{i}");
        // Link to the next two nodes (ring) and a shared hub every 50 nodes.
        let next1 = (i + 1) % n;
        let next2 = (i + 2) % n;
        let hub = (i / 50) * 50;
        let body = format!(
            "Node {i} about buffer window command. See [[note:n{next1}]] and \
             [[note:n{next2}]] and hub [[note:n{hub}]].",
        );
        let mut node = Node::new(&id, format!("Note {i} title"), NodeKind::Note, &body);
        node.tags = vec![
            topics[i % topics.len()].to_string(),
            topics[(i / 7) % topics.len()].to_string(),
        ];
        kb.insert(node);
    }
    kb
}

/// p50/p95 of a slice of millisecond timings.
fn percentiles(mut ms: Vec<f64>) -> (f64, f64) {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pick = |p: f64| ms[((ms.len() as f64 * p) as usize).min(ms.len() - 1)];
    (pick(0.50), pick(0.95))
}

#[test]
fn search_ranked_is_bounded_over_thousands_of_nodes() {
    let kb = build_synthetic_kb(N);
    assert_eq!(kb.len(), N);
    for q in QUERIES {
        // Result set is always bounded by the limit — never unbounded.
        assert!(
            kb.search_ranked(q, 20).len() <= 20,
            "search_ranked exceeded its limit"
        );
    }
}

#[test]
fn related_is_bounded_over_thousands_of_nodes() {
    let kb = build_synthetic_kb(N);
    for seed in &seeds(N) {
        let related = kb.related(seed, 10);
        assert!(!related.is_empty() && related.len() <= 10);
        // Scores are sorted descending and the seed never appears.
        let scores: Vec<f64> = related.iter().map(|(_, s)| *s).collect();
        assert!(
            scores.windows(2).all(|w| w[0] >= w[1]),
            "related not sorted"
        );
        assert!(
            related.iter().all(|(id, _)| id != seed),
            "related includes the seed itself"
        );
    }
}

// ---- Timings: non-gating, run by perf.yml ----

/// Growth is 4x from `SMALL` to `LARGE`: ~4x in time if linear, ~16x if
/// quadratic. Bound midway.
const SMALL: usize = 8_000;
const LARGE: usize = 32_000;
const MAX_RATIO: f64 = 8.0;

/// Run `op` for each input over both sizes, print p50/p95 per size, and assert
/// the best-of-3 total time grows linearly. This sees any quadratic path,
/// including one the work counters in `mae-kb` do not cover.
fn report_and_check_growth(
    name: &str,
    inputs: impl Fn(usize) -> Vec<String>,
    op: impl Fn(&KnowledgeBase, &str),
) {
    let sizes = [SMALL, LARGE].map(|n| (n, build_synthetic_kb(n), inputs(n)));
    let mut best = [f64::MAX; 2];
    let mut timings = [Vec::new(), Vec::new()];
    // Interleaved, so a load burst slows both sizes rather than one.
    for _ in 0..3 {
        for (i, (_, kb, inputs)) in sizes.iter().enumerate() {
            let mut total = 0.0;
            for input in inputs {
                let start = Instant::now();
                op(kb, input);
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                timings[i].push(ms);
                total += ms;
            }
            best[i] = best[i].min(total);
        }
    }
    for ((n, ..), ms) in sizes.iter().zip(timings) {
        let (p50, p95) = percentiles(ms);
        println!("{name} over {n} nodes: p50 = {p50:.2} ms   p95 = {p95:.2} ms");
    }
    let ratio = best[1] / best[0];
    println!("{name} growth {SMALL}->{LARGE}: {ratio:.1}x");
    assert!(
        ratio < MAX_RATIO,
        "{name} time grew {ratio:.1}x for 4x nodes; linear ~4x, quadratic ~16x"
    );
}

#[test]
#[ignore = "timing: non-gating, run by the perf workflow (.github/workflows/perf.yml)"]
fn search_ranked_time_grows_linearly_not_quadratically() {
    report_and_check_growth(
        "search_ranked",
        |_| QUERIES.map(String::from).to_vec(),
        |kb, q| {
            std::hint::black_box(kb.search_ranked(q, 20));
        },
    );
}

#[test]
#[ignore = "timing: non-gating, run by the perf workflow (.github/workflows/perf.yml)"]
fn related_time_grows_linearly_not_quadratically() {
    report_and_check_growth("related", seeds, |kb, seed| {
        std::hint::black_box(kb.related(seed, 10));
    });
}
