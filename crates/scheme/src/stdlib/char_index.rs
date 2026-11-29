//! Constant-time character indexing for Scheme strings.
//!
//! Strings are UTF-8 (`Rc<str>`), so the k-th character is not at byte k.
//! Found by walking, `string-ref` cost O(k) and `substring` O(n) per call,
//! which made the ordinary loop over a string's characters quadratic: a
//! Python-style scan of a few MB of org text took minutes (measured: an
//! 8,000-character substring loop took 44 ms, four to five times more per
//! doubling of the length).
//!
//! The fix: per string, find once whether it is ASCII (then char index and
//! byte index coincide) or else record each character's byte offset, and keep
//! that in a small per-thread cache keyed by the string's allocation. The key
//! is a `Weak` to the `Rc<str>`, so the allocation cannot be reused while the
//! entry lives and an entry is never applied to another string; strings are
//! immutable, so a table never goes stale.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Strings shorter than this, in bytes, are walked directly: indexing them
/// is already cheap, and caching them would evict the long ones that matter.
const SHORT: usize = 64;

/// How many strings' indexes are kept (a loop typically walks one or two).
const ENTRIES: usize = 4;

/// Where each character of one string starts.
pub(crate) enum CharIndex {
    /// Every character is one byte: char index = byte index.
    Ascii(usize),
    /// Byte offset of each character, plus the string's length at the end.
    Offsets(Vec<u32>),
}

impl CharIndex {
    fn build(s: &str) -> CharIndex {
        if s.is_ascii() {
            return CharIndex::Ascii(s.len());
        }
        let mut offsets: Vec<u32> = s.char_indices().map(|(b, _)| b as u32).collect();
        offsets.push(s.len() as u32);
        CharIndex::Offsets(offsets)
    }

    /// The number of characters.
    pub(crate) fn chars(&self) -> usize {
        match self {
            CharIndex::Ascii(n) => *n,
            CharIndex::Offsets(o) => o.len() - 1,
        }
    }

    /// The character index of a character boundary at byte `b`.
    pub(crate) fn char_at_byte(&self, b: usize) -> usize {
        match self {
            CharIndex::Ascii(_) => b,
            CharIndex::Offsets(o) => o.partition_point(|&x| (x as usize) < b),
        }
    }

    /// The byte offset of character `k` (k may equal the length: the end).
    pub(crate) fn byte(&self, k: usize) -> Option<usize> {
        match self {
            CharIndex::Ascii(n) => (k <= *n).then_some(k),
            CharIndex::Offsets(o) => o.get(k).map(|&b| b as usize),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many long strings' indexes were built (cache misses): a loop over
    /// one long string builds one.
    pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

thread_local! {
    static CACHE: RefCell<Vec<(Weak<str>, Rc<CharIndex>)>> = const { RefCell::new(Vec::new()) };
}

/// The character index of `s`, from the cache or built now.
pub(crate) fn index_of(s: &Rc<str>) -> Rc<CharIndex> {
    if s.len() < SHORT {
        return Rc::new(CharIndex::build(s));
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Forget entries whose strings are gone.
        cache.retain(|(w, _)| w.strong_count() > 0);
        if let Some(pos) = cache
            .iter()
            .position(|(w, _)| w.upgrade().is_some_and(|live| Rc::ptr_eq(&live, s)))
        {
            let hit = cache.remove(pos);
            let index = Rc::clone(&hit.1);
            cache.push(hit); // most recently used last
            return index;
        }
        #[cfg(test)]
        BUILDS.with(|b| b.set(b.get() + 1));
        let index = Rc::new(CharIndex::build(s));
        if cache.len() == ENTRIES {
            cache.remove(0);
        }
        cache.push((Rc::downgrade(s), Rc::clone(&index)));
        index
    })
}

#[cfg(test)]
pub(crate) fn cached_entries() -> usize {
    CACHE.with(|c| {
        c.borrow()
            .iter()
            .filter(|(w, _)| w.strong_count() > 0)
            .count()
    })
}

/// The `[start, end)` character range of the string `v`, as a `&str`, with
/// `start` and `end` read from `args[from]` and `args[from + 1]` when present
/// (else the whole string). An inverted, negative or out-of-range range is an
/// error naming `name`, never a panic. It costs the range's length, not the
/// string's.
pub(crate) fn char_range<'a>(
    v: &'a crate::value::Value,
    args: &[crate::value::Value],
    from: usize,
    name: &str,
) -> Result<&'a str, crate::lisp_error::LispError> {
    use crate::lisp_error::LispError;
    use crate::value::Value;
    let s = match v {
        Value::String(s) => s,
        other => return Err(LispError::type_error("string", other.type_name())),
    };
    let index = index_of(s);
    let n = index.chars() as i64;
    let start = args.get(from).map(|a| a.as_int()).transpose()?.unwrap_or(0);
    let end = args
        .get(from + 1)
        .map(|a| a.as_int())
        .transpose()?
        .unwrap_or(n);
    if start < 0 || end < start || end > n {
        return Err(LispError::user(
            format!("{name}: index out of range"),
            vec![start.to_string(), end.to_string()],
        ));
    }
    let (a, b) = (index.byte(start as usize), index.byte(end as usize));
    Ok(&s[a.unwrap_or(0)..b.unwrap_or(s.len())])
}

#[cfg(test)]
#[path = "char_index_tests.rs"]
mod tests;
