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

use mae_kb::text_search::Indexed;
use sha2::{Digest, Sha256};

/// Bytes of index text the cache holds before it starts again empty. An
/// index weighs about its body's plain text, so this holds every page of a
/// 10,000-page KB of 2 KB pages three times over. Overflow empties the cache
/// (the next searches rebuild what they read), which bounds memory without
/// per-entry bookkeeping.
const MAX_BYTES: usize = 64 << 20;

#[derive(Default)]
struct Cache {
    map: HashMap<[u8; 32], Arc<Indexed>>,
    bytes: usize,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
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
    // A poisoned lock holds a map that is still whole: every write below is
    // one insert or one clear.
    let lock = || cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = lock().map.get(&k) {
        return Arc::clone(i);
    }
    let built = Arc::new(Indexed::new(title, body, tags));
    let weight = built.weight();
    let mut c = lock();
    if c.bytes + weight > MAX_BYTES {
        c.map.clear();
        c.bytes = 0;
    }
    if c.map.insert(k, Arc::clone(&built)).is_none() {
        c.bytes += weight;
    }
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
