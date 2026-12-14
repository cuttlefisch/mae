# How `kb/query.search` scales, and the bound it sets (#1229)

**Question:** how large a KB can `kb/query.search` serve, on what hardware, and what should
`kb_query_search_max_nodes` default to?

**Answer:** the default of 10,000 nodes holds. On a 4-core server it answers a search of 10,000
average pages in under 0.3 s (p95). Past about 20,000 average pages, search stops scaling linearly:
the index cache overflows and every search rebuilds every page's index. An operator raising the
bound past that point gets about 10 s per search at 50,000 pages, not the 1.4 s a straight line
predicts. The cache is the fix, tracked in #1259. Raising the bound alone is not enough.

## Method

The bench is `daemon/benches/kb_search_scale.rs`, run by `.github/workflows/perf.yml`. It never
gates a merge.

- **KBs.** Each is generated from a seeded generator and written through the real seed path into an
  on-disk SQLite store. It is then searched from a fresh `DocStore` over that file, as a daemon
  would after a restart.
- **Shapes.** Each varies one attribute from a base (2,000 nodes, a median body of 2 KiB with a
  log-normal spread of σ = 1, 3 links per node):
  - node count: 500, 2,000, 10,000, 50,000;
  - a heavy tail: 1% of pages at 300 KB, the largest real note measured being 320 KB;
  - links per node: 0, 3, 20.
- **Queries:**
  - one accent-folded word;
  - three words;
  - a quoted phrase;
  - a word on almost every page, the worst case, where every page is a candidate and is ranked.
- **Timing:** the first query is reported apart (cold), then 20 repeats give p50 and p95. Peak heap
  is what one query adds above the level before it.
- **Document cache:** the bench's `DocStore` holds 500 documents in memory, so a larger KB is read
  from SQLite on every search. A daemon's default (`collab.sync.max_documents`) is 4,096. The
  figures below are therefore no better than a default daemon's.

## Results: GitHub-hosted runner

The runner is a 4-core AMD EPYC 9V74 with 15.6 GiB of RAM. These are release builds, from the
on-demand run of 2026-12-14.

| shape | nodes | query | matched | cold ms | p50 ms | p95 ms | peak KiB |
|---|---:|---|---:|---:|---:|---:|---:|
| n500 | 500 | word | 349 | 126 | 15 | 16 | 10,361 |
| n500 | 500 | common | 499 | 15 | 15 | 15 | 502 |
| base | 2,000 | word | 1,403 | 479 | 58 | 60 | 39,858 |
| base | 2,000 | phrase | 88 | 54 | 54 | 54 | 1,200 |
| base | 2,000 | common | 1,988 | 57 | 57 | 58 | 1,679 |
| n10000 | 10,000 | word | 6,849 | 2,308 | 279 | 287 | 195,865 |
| n10000 | 10,000 | common | 9,936 | 276 | 278 | 281 | 7,265 |
| n50000 | 50,000 | word | 34,314 | 11,882 | 9,938 | 10,192 | 785,796 |
| n50000 | 50,000 | common | 49,696 | 9,916 | 9,735 | 10,063 | 93,908 |
| tail (1% at 300 KB) | 2,000 | word | 1,424 | 844 | 82 | 84 | 26,270 |
| links0 | 2,000 | word | 1,446 | 416 | 54 | 58 | 39,063 |
| links20 | 2,000 | word | 933 | 600 | 58 | 60 | 38,517 |

**What the shape does:**
- **Linear to 10,000.** Search time is linear in node count, about 28 µs per page warm: 15 ms at 500
  pages, 58 ms at 2,000, 279 ms at 10,000.
- **The query barely matters.** A word on almost every page costs the same as a rare phrase, because
  every page is examined and its index read whatever the query.
- **Links cost nothing**, and **a heavy tail costs about 40%** (82 ms against 58 ms at 2,000).
- **The first query builds the index.** It costs about 8× the warm figure and is where the peak heap
  is. At 10,000 pages that is 2.3 s and 191 MiB.
- **From 10,000 to 50,000 pages, 35×.** Five times the pages took 35 times as long (p50 9.9 s), for
  every query.

## Why 50,000 is not linear

`daemon/src/search_index.rs` caches each page's index, keyed by content, up to `MAX_BYTES` (64 MiB).
When an insert would pass that, it empties the whole cache. An average page here indexes to about
3.3 KiB: a 2 KiB median with σ = 1 has a mean of e^0.5 times the median. So:

- **10,000 pages** come to about 33 MiB. They fit, and every warm search hits the cache.
- **50,000 pages** come to about 165 MiB. Every search overflows the cache partway through, emptying
  it, so nothing it built survives to the next search. Every page is rebuilt every time: about 0.2 ms
  each, about 10 s per search.

**The experiment.** The bench was run on the 10,000 and 50,000 shapes twice in one job, changing only
`MAX_BYTES`. It was a release build on a shared 2-core developer machine with 3 repeats, so the
absolute figures are noisier than the runner's; the comparison is within one job.

| MAX_BYTES | n10000 word p50 | n50000 word p50 | n50000 common p50 |
|---|---:|---:|---:|
| 64 MiB (as shipped) | 293 ms | 10,156 ms | 13,948 ms |
| 4 GiB (never overflows) | 423 ms | 2,357 ms | 2,281 ms |

**What this shows:**
- **The cache is the cause.** With a cache that never overflows, 50,000 pages took about a quarter of
  the time, 4.3× faster. At 10,000 pages the cache never overflows, so the setting changes nothing
  there; the 293/423 difference is load on the shared machine.
- **A smaller excess remains:** 2.36 s is 1.6× a straight line from 10,000. The bench's 500-document
  in-memory cap (re-reading every document from SQLite each search) is the likely contributor, but
  it is not measured here.

## The bound

- **`kb_query_search_max_nodes` stays at 10,000.** On the runner that is about 0.3 s p95 warm and
  2.3 s for the first search after a start. 10,000 average pages fit the index cache with room to
  spare: the cliff is near 64 MiB ÷ 3.3 KiB ≈ 20,000 average pages.
- **The cliff is in bytes, not nodes.** A KB of larger pages reaches it sooner: 10,000 pages of a
  6.5 KiB mean would.
- **For operators:** the bound may be raised only while the KB's indexed text stays well under
  64 MiB. Past that, raising it makes every search slower, not just the large ones.
- **Not decided here:** a different engine or an inverted index (ADR-102 holds the KB engine's
  maturity bar). At 10,000 pages a linear scan answers well within an interactive budget.

## Follow-up

The cache's clear-all overflow turns a too-small cache into a cache with no hits at all. That is
the textbook failure of a full scan through a cache smaller than the scan. Bounding memory needs a
different policy, or a size derived from the search bound. This is tracked as #1259, so the bound can
rise when it is fixed.
