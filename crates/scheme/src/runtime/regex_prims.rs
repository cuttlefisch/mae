//! Regular expressions for Scheme, on the `regex` crate: matching takes time
//! linear in the input whatever the pattern (no backtracking), so a hostile
//! pattern cannot hang the editor.
//!
//! `regex-match?`, `regex-find-all`, `regex-captures`, `regex-captures-all`,
//! `regex-replace`, `regex-split`. Syntax is the `regex` crate's (Perl-like,
//! Unicode-aware; `(?i)` for case-insensitive). Replacements use `$1` and
//! `${name}`. Results are strings, never byte offsets, which would not be
//! Scheme string indices.
//!
//! `\w` is Unicode's word class (UTS #18: letters, combining marks, decimal
//! digits, connector punctuation). Python's `re` reads it differently: no
//! marks, but every numeric character. So a decomposed "ñ" is one word here
//! and two there, and "m²" is "m" here and "m²" there. Text normalized first
//! (`string-normalize-nfc`, or `-nfkc` for "²" and "½") matches alike in both.
//!
//! A compiled program larger than the option `scheme_regex_size_limit` is an
//! error, so a pattern cannot exhaust memory either. Compiled patterns are
//! kept in a small bounded cache, since a Scheme loop compiles the same one
//! many times.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use parking_lot::Mutex;
use regex::{Regex, RegexBuilder};

use crate::ffi::arg_string;
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

use super::SharedState;

/// `scheme_regex_size_limit`'s default: 1 MiB of compiled program, a tenth of
/// the crate's own default, far above any pattern a tool writes by hand.
pub(crate) const DEFAULT_REGEX_SIZE_LIMIT: usize = 1_048_576;

/// How many compiled patterns are kept. Fixed (not an option): it changes
/// speed only, never a result. A checker over a knowledge base was measured
/// cycling through about 80 live patterns per pass (fixed ones plus some
/// built per item), which thrashed the 64 this used to be; 256 leaves room
/// for several such working sets. A pattern of a few hundred characters
/// compiles to tens of KB, so a full cache is a few MB; the per-pattern size
/// limit bounds the worst case.
pub(crate) const CACHE_CAPACITY: usize = 256;

/// Compiled patterns, least recently used evicted first.
#[derive(Default)]
pub(crate) struct RegexCache {
    /// Pattern → (the size limit it was compiled under, the compiled
    /// pattern, when it was last used).
    map: HashMap<String, (usize, Rc<Regex>, u64)>,
    clock: u64,
    /// Patterns compiled, over the cache's life.
    pub(crate) compiles: u64,
}

impl RegexCache {
    /// The compiled pattern, compiling it under `limit` if it is not cached
    /// under that limit.
    pub(crate) fn get(&mut self, pattern: &str, limit: usize) -> Result<Rc<Regex>, String> {
        self.clock += 1;
        if let Some((cached_limit, re, used)) = self.map.get_mut(pattern) {
            if *cached_limit == limit {
                *used = self.clock;
                return Ok(Rc::clone(re));
            }
        }
        let re = Rc::new(compile(pattern, limit)?);
        self.compiles += 1;
        if self.map.len() >= CACHE_CAPACITY && !self.map.contains_key(pattern) {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                self.map.remove(&oldest);
            }
        }
        self.map
            .insert(pattern.to_string(), (limit, Rc::clone(&re), self.clock));
        Ok(re)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }
}

/// Compile `pattern` with its program and lazy DFA bounded by `limit` bytes.
pub(crate) fn compile(pattern: &str, limit: usize) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .size_limit(limit)
        .dfa_size_limit(limit)
        .build()
        .map_err(|e| match e {
            regex::Error::CompiledTooBig(n) => format!(
                "the pattern compiles to more than {n} bytes (the option scheme_regex_size_limit)"
            ),
            other => format!("invalid pattern: {other}"),
        })
}

/// The first match's groups, group 0 first; a group that took no part is `None`.
pub(crate) fn captures(re: &Regex, text: &str) -> Option<Vec<Option<String>>> {
    re.captures(text).map(|c| groups(&c))
}

/// Every non-overlapping match's groups, in order.
pub(crate) fn captures_all(re: &Regex, text: &str) -> Vec<Vec<Option<String>>> {
    re.captures_iter(text).map(|c| groups(&c)).collect()
}

fn groups(c: &regex::Captures<'_>) -> Vec<Option<String>> {
    c.iter()
        .map(|m| m.map(|m| m.as_str().to_string()))
        .collect()
}

fn group_value(g: Vec<Option<String>>) -> Value {
    Value::list(
        g.into_iter()
            .map(|x| x.map_or(Value::Bool(false), Value::string)),
    )
}

fn strings(v: impl IntoIterator<Item = String>) -> Value {
    Value::list(v.into_iter().map(Value::string))
}

type Cache = Rc<RefCell<RegexCache>>;
type Shared = Arc<Mutex<SharedState>>;

/// The (compiled PATTERN, STRING) of a call's first two arguments, compiled
/// through the one cache under the current `scheme_regex_size_limit`.
fn compiler(
    cache: &Cache,
    shared: &Shared,
    name: &'static str,
) -> impl Fn(&[Value]) -> Result<(Rc<Regex>, String), LispError> {
    let cache = Rc::clone(cache);
    let shared = Arc::clone(shared);
    move |args: &[Value]| {
        let pattern = arg_string(args, 0, name)?;
        let text = arg_string(args, 1, name)?;
        let limit = super::io_files::size_option(
            &shared.lock().option_values,
            "scheme_regex_size_limit",
            DEFAULT_REGEX_SIZE_LIMIT,
        )
        .map_err(|e| LispError::user(format!("{name}: {e}"), vec![]))?;
        let re = cache
            .borrow_mut()
            .get(&pattern, limit)
            .map_err(|e| LispError::user(format!("{name}: {e}"), vec![pattern]))?;
        Ok((re, text))
    }
}

/// Register the regex primitives, all sharing one compiled-pattern cache.
pub(super) fn register_regex_fns(vm: &mut Vm, shared: &Arc<Mutex<SharedState>>) {
    let cache: Cache = Rc::new(RefCell::new(RegexCache::default()));
    register_matching(vm, &cache, shared);
    register_rewriting(vm, &cache, shared);
}

/// `regex-match?`, `regex-find-all`, `regex-captures`, `regex-captures-all`.
fn register_matching(vm: &mut Vm, cache: &Cache, shared: &Shared) {
    let with = |name| compiler(cache, shared, name);
    let f = with("regex-match?");
    vm.register_fn(
        "regex-match?",
        "#t if PATTERN matches anywhere in STRING (anchor with ^ and $ for the whole)",
        Arity::Fixed(2),
        tier::PURE,
        move |args| f(args).map(|(re, text)| Value::Bool(re.is_match(&text))),
    );

    let f = with("regex-find-all");
    vm.register_fn(
        "regex-find-all",
        "Every non-overlapping match of PATTERN in STRING, as strings",
        Arity::Fixed(2),
        tier::PURE,
        move |args| {
            f(args).map(|(re, text)| strings(re.find_iter(&text).map(|m| m.as_str().to_string())))
        },
    );

    let f = with("regex-captures");
    vm.register_fn(
        "regex-captures",
        "The first match's groups as a list, the whole match first; #f for a group \
         that took no part, and #f if PATTERN does not match",
        Arity::Fixed(2),
        tier::PURE,
        move |args| {
            f(args).map(|(re, text)| captures(&re, &text).map_or(Value::Bool(false), group_value))
        },
    );

    let f = with("regex-captures-all");
    vm.register_fn(
        "regex-captures-all",
        "Every non-overlapping match's groups, each as regex-captures returns them",
        Arity::Fixed(2),
        tier::PURE,
        move |args| {
            f(args).map(|(re, text)| {
                Value::list(captures_all(&re, &text).into_iter().map(group_value))
            })
        },
    );
}

/// `regex-replace`, `regex-split`.
fn register_rewriting(vm: &mut Vm, cache: &Cache, shared: &Shared) {
    let with = |name| compiler(cache, shared, name);
    let f = with("regex-replace");
    vm.register_fn(
        "regex-replace",
        "STRING with every match of PATTERN replaced by REPLACEMENT, where $1 and \
         ${name} stand for groups and $$ for a dollar sign",
        Arity::Fixed(3),
        tier::PURE,
        move |args| {
            let (re, text) = f(args)?;
            let with = arg_string(args, 2, "regex-replace")?;
            Ok(Value::string(
                re.replace_all(&text, with.as_str()).into_owned(),
            ))
        },
    );

    let f = with("regex-split");
    vm.register_fn(
        "regex-split",
        "STRING split at every match of PATTERN, as strings (empty ones kept)",
        Arity::Fixed(2),
        tier::PURE,
        move |args| f(args).map(|(re, text)| strings(re.split(&text).map(str::to_string))),
    );
}

#[cfg(test)]
#[path = "regex_prims_tests.rs"]
mod tests;
