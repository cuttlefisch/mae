//! Each page's search index (`mae_kb::text_search::Indexed`: its folded
//! title, body text and tags), cached across searches. Building one renders
//! the body through mae-org and folds it, about 0.2 ms for a 2 KB body, so
//! without the cache a search of 10,000 pages spends seconds on it every time.
//!
//! The key is a SHA-256 of exactly what the index is built from (title, body,
//! tags), and of the KB it is in, so a hit is the same content by
//! construction: an edit is a new key, never a stale answer. The KB is in the
//! key so a search's timing never tells a caller that identical content was
//! indexed in a KB they cannot read. Nothing invalidates; an old key just stops being
//! asked for. That is why it is not keyed by the document's state vector,
//! which a yrs delete does not advance.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use mae_kb::text_search::Indexed;
use sha2::{Digest, Sha256};

/// Bytes of index text the cache holds. An index weighs about its body's
/// plain text, so this holds every page of a 10,000-page KB of 2 KB pages
/// three times over.
const MAX_BYTES: usize = 64 << 20;

/// A byte-bounded cache for a cyclic workload: a search reads every page of
/// a KB, in the same order, every time.
///
/// For that workload the usual policies hold nothing. Emptying on overflow
/// (what this was, #1259) and least-recently-used both evict each page just
/// before the next search asks for it again, so a KB larger than the cache
/// gets no hits at all: measured, 10 s a search at 50,000 pages against
/// 2.4 s with a cache that fits.
///
/// So a full cache refuses new entries and keeps the ones it has: a KB
/// larger than the cache gets the share of hits the cache can hold. What
/// stops being asked for (an edited page's old key, a KB no one searches)
/// is swept out: each entry records whether it was used since the last
/// sweep, and a full cache sweeps at most once per [`SWEEP_INTERVAL`].
///
/// Sweeps are spaced by time, not by misses: a sweep must never fall inside
/// one search, or it drops the pages that search has not reached yet
/// (counting misses did exactly that, whenever a search missed more pages
/// than the cache holds).
struct Cache<V> {
    map: HashMap<[u8; 32], Entry<V>>,
    bytes: usize,
    capacity: usize,
    last_sweep: Instant,
}

/// How long a full cache waits between sweeps. Longer than any one search
/// by a wide margin (the slowest measured, 50,000 pages with no hits, took
/// 10 s), so a KB being searched keeps its pages; short enough that one no
/// one searches gives its memory up within two intervals.
const SWEEP_INTERVAL: Duration = Duration::from_secs(5 * 60);

struct Entry<V> {
    value: Arc<V>,
    weight: usize,
    used: bool,
}

impl<V> Cache<V> {
    fn new(capacity: usize, now: Instant) -> Self {
        Cache {
            map: HashMap::new(),
            bytes: 0,
            capacity,
            last_sweep: now,
        }
    }

    fn get(&mut self, k: &[u8; 32]) -> Option<Arc<V>> {
        let e = self.map.get_mut(k)?;
        e.used = true;
        Some(Arc::clone(&e.value))
    }

    /// Caches `value` if it fits, or once a sweep has made room (an entry
    /// heavier than the whole cache never does). A new entry counts as
    /// used, so it survives the next sweep.
    fn insert(&mut self, k: [u8; 32], value: Arc<V>, weight: usize, now: Instant) {
        if self.map.contains_key(&k) {
            return;
        }
        if self.bytes + weight > self.capacity {
            if now.saturating_duration_since(self.last_sweep) < SWEEP_INTERVAL {
                return;
            }
            self.sweep(now);
            if self.bytes + weight > self.capacity {
                return;
            }
        }
        self.bytes += weight;
        let used = true;
        self.map.insert(
            k,
            Entry {
                value,
                weight,
                used,
            },
        );
    }

    /// Drops what was not used since the last sweep.
    fn sweep(&mut self, now: Instant) {
        self.map
            .retain(|_, e| std::mem::replace(&mut e.used, false));
        self.bytes = self.map.values().map(|e| e.weight).sum();
        self.last_sweep = now;
    }
}

fn cache() -> &'static Mutex<Cache<Indexed>> {
    static CACHE: OnceLock<Mutex<Cache<Indexed>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::new(MAX_BYTES, Instant::now())))
}

fn key(kb_id: &str, title: &str, body: &str, tags: &[String]) -> [u8; 32] {
    let mut h = Sha256::new();
    // Length-prefixed, so no two different inputs hash the same bytes.
    let parts = [kb_id, title, body]
        .into_iter()
        .chain(tags.iter().map(String::as_str));
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.update((tags.len() as u64).to_le_bytes());
    h.finalize().into()
}

/// The index of a page of KB `kb_id` with this `title`, `body` (org source)
/// and `tags`.
pub fn indexed(kb_id: &str, title: &str, body: &str, tags: &[String]) -> Arc<Indexed> {
    let k = key(kb_id, title, body, tags);
    // A poisoned lock holds a cache that is still whole: a panic inside one
    // of its methods leaves at worst a byte count off by one entry, which
    // the next sweep recomputes.
    let lock = || cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = lock().get(&k) {
        return i;
    }
    // Built outside the lock: building is the slow part.
    let built = Arc::new(Indexed::new(title, body, tags));
    let weight = built.weight();
    lock().insert(k, Arc::clone(&built), weight, Instant::now());
    built
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_content_is_one_entry_and_an_edit_is_another() {
        let tags = vec!["t".to_string()];
        let body = "Un cuerpo único 7f3a.";
        let a = indexed("kb", "Título", body, &tags);
        let b = indexed("kb", "Título", body, &tags);
        assert!(
            Arc::ptr_eq(&a, &b),
            "the same content is served from the cache"
        );
        let other_kb = indexed("kb2", "Título", body, &tags);
        assert!(
            !Arc::ptr_eq(&a, &other_kb),
            "another KB never shares an entry"
        );
        let edited = indexed("kb", "Título", "Un cuerpo único 7f3b.", &tags);
        assert_eq!(edited.body_key, "un cuerpo unico 7f3b.");
        let retagged = indexed("kb", "Título", body, &["u".to_string()]);
        assert_eq!(retagged.tags, ["u"]);
    }

    fn k(i: usize) -> [u8; 32] {
        let mut k = [0u8; 32];
        k[..8].copy_from_slice(&(i as u64).to_le_bytes());
        k
    }

    /// One search at `at`: every page in order, built and cached on a
    /// miss, the clock moving by `step` per page. Returns the hits.
    fn scan(
        c: &mut Cache<usize>,
        pages: std::ops::Range<usize>,
        at: Instant,
        step: Duration,
    ) -> usize {
        let mut hits = 0;
        for (n, i) in pages.enumerate() {
            let now = at + step * n as u32;
            match c.get(&k(i)) {
                Some(v) => {
                    assert_eq!(*v, i);
                    hits += 1
                }
                None => c.insert(k(i), Arc::new(i), 1, now),
            }
        }
        hits
    }

    #[test]
    fn a_kb_larger_than_the_cache_gets_the_hits_the_cache_can_hold() {
        // 25 pages, room for 10, a search a minute, each taking 25 s: a
        // sweep falls inside some searches. Emptying on overflow, evicting
        // the least recently used, or sweeping on a count of misses all
        // give (nearly) no hits.
        let t0 = Instant::now();
        let mut c = Cache::new(10, t0);
        let minute = Duration::from_secs(60);
        scan(&mut c, 0..25, t0, Duration::from_secs(1));
        for n in 1..40 {
            let hits = scan(&mut c, 0..25, t0 + minute * n, Duration::from_secs(1));
            assert_eq!(hits, 10, "search {n}");
        }
        assert!(c.bytes <= c.capacity);
    }

    #[test]
    fn what_is_no_longer_asked_for_makes_way() {
        // A KB searched for a while, then only another: the first's pages
        // (as an edited page's old keys would be) are swept out within two
        // intervals, and the second gets the cache.
        let t0 = Instant::now();
        let mut c = Cache::new(10, t0);
        let ms = Duration::from_millis(1);
        assert_eq!(scan(&mut c, 0..10, t0, ms), 0);
        assert_eq!(scan(&mut c, 0..10, t0 + ms * 100, ms), 10);
        let later = |n: u32| t0 + SWEEP_INTERVAL / 2 * n;
        assert_eq!(scan(&mut c, 100..125, later(1), ms), 0, "still full");
        for n in 2..6 {
            scan(&mut c, 100..125, later(n), ms);
        }
        assert_eq!(scan(&mut c, 100..125, later(6), ms), 10);
        assert_eq!(
            scan(&mut c, 0..10, later(7), ms),
            0,
            "the first KB was swept"
        );
    }

    #[test]
    fn a_page_cached_just_before_a_sweep_survives_it() {
        // A KB searched every six minutes: a sweep falls between two of its
        // searches, just after its pages were cached.
        let t0 = Instant::now();
        let mut c = Cache::new(10, t0);
        let ms = Duration::from_millis(1);
        assert_eq!(scan(&mut c, 0..10, t0 + SWEEP_INTERVAL - ms * 50, ms), 0);
        // Another KB's miss, after the interval, sweeps the full cache.
        c.insert(k(500), Arc::new(500), 1, t0 + SWEEP_INTERVAL + ms);
        assert_eq!(c.last_sweep, t0 + SWEEP_INTERVAL + ms, "a sweep ran");
        assert_eq!(scan(&mut c, 0..10, t0 + SWEEP_INTERVAL * 6 / 5, ms), 10);
    }

    #[test]
    fn the_sweep_interval_outlasts_any_search() {
        // The slowest search measured (#1229: 50,000 pages, no cache hits)
        // took 10 s. An interval near that would sweep inside searches.
        assert!(SWEEP_INTERVAL >= Duration::from_secs(10) * 10);
    }

    #[test]
    fn the_bytes_held_are_bounded_and_counted_exactly() {
        let t0 = Instant::now();
        let mut c = Cache::new(1000, t0);
        // Varied weights, some larger than the cache, a seeded order.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for round in 0..2000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let page = (x % 300) as usize;
            let weight = 1 + (x >> 32) as usize % 120 + usize::from(round % 97 == 0) * 2000;
            if c.get(&k(page)).is_none() {
                // Ten seconds a round: sweeps happen along the way.
                c.insert(
                    k(page),
                    Arc::new(page),
                    weight,
                    t0 + Duration::from_secs(10 * round),
                );
            }
            assert!(c.bytes <= c.capacity, "over capacity at round {round}");
            let held: usize = c.map.values().map(|e| e.weight).sum();
            assert_eq!(c.bytes, held, "miscounted at round {round}");
            assert!(c.map.values().all(|e| e.weight <= c.capacity));
        }
    }

    #[test]
    fn fields_do_not_run_into_each_other() {
        let none: [String; 0] = [];
        assert_ne!(key("k", "ab", "c", &none), key("k", "a", "bc", &none));
        assert_ne!(
            key("k", "a", "b", &["c".into()]),
            key("k", "a", "bc", &none)
        );
        assert_ne!(key("ka", "b", "c", &none), key("k", "ab", "c", &none));
    }
}
