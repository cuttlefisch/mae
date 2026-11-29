//! Searching and splitting strings without a character loop: what the native
//! ports of line-oriented Python tools do by hand. Measured on a 19 MB
//! synthetic org tree (`tests/scheme_scan_benchmark.rs`), the native string
//! primitives cost 5-8 ms/MB and the equivalent string-ref/substring loops
//! 370-610 ms/MB.
//!
//! Indices are character indices, like `string-ref`'s, found through the
//! string's cached index (`char_index.rs`), never byte offsets.

use std::rc::Rc;

use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

use super::char_index::index_of;

fn string_arg<'a>(args: &'a [Value], i: usize, name: &str) -> Result<&'a Rc<str>, LispError> {
    match &args[i] {
        Value::String(s) => Ok(s),
        other => Err(LispError::type_error(
            format!("{name}: a string"),
            other.type_name(),
        )),
    }
}

/// Every character index at which `pattern` occurs in `s`, overlapping
/// occurrences included, from character `from` on.
pub(crate) fn search_all(s: &Rc<str>, pattern: &str, from: usize) -> Vec<usize> {
    let index = index_of(s);
    let Some(mut at) = index.byte(from) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    while let Some(hit) = s[at..].find(pattern) {
        let b = at + hit;
        out.push(index.char_at_byte(b));
        // Step one character, so overlapping occurrences are found too.
        at = b + s[b..].chars().next().map_or(1, char::len_utf8);
        if at > s.len() {
            break;
        }
    }
    out
}

/// The lines of `s`, split at "\n": a final newline ends the last line and
/// adds no empty one; "\r" is kept, so a line hashes as it was written.
pub(crate) fn lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let body = s.strip_suffix('\n').unwrap_or(s);
    body.split('\n').collect()
}

pub fn register(vm: &mut Vm) {
    register_search(vm);
    vm.register_fn(
        "string-prefix?",
        "#t if PREFIX begins STRING: (string-prefix? PREFIX STRING)",
        Arity::Fixed(2),
        tier::PURE,
        |a| {
            Ok(Value::Bool(
                string_arg(a, 1, "string-prefix?")?.starts_with(&**string_arg(
                    a,
                    0,
                    "string-prefix?",
                )?),
            ))
        },
    );
    vm.register_fn(
        "string-suffix?",
        "#t if SUFFIX ends STRING: (string-suffix? SUFFIX STRING)",
        Arity::Fixed(2),
        tier::PURE,
        |a| {
            Ok(Value::Bool(
                string_arg(a, 1, "string-suffix?")?.ends_with(&**string_arg(
                    a,
                    0,
                    "string-suffix?",
                )?),
            ))
        },
    );
    register_lines(vm);
}

/// `string-search-forward` and `string-search-all`.
fn register_search(vm: &mut Vm) {
    vm.register_fn(
        "string-search-forward",
        "The character index of the first PATTERN in STRING at or after START, or #f: \
         (string-search-forward PATTERN STRING START)",
        Arity::Fixed(3),
        tier::PURE,
        |a| {
            let pattern = string_arg(a, 0, "string-search-forward")?;
            let s = string_arg(a, 1, "string-search-forward")?;
            let start = a[2].as_int()?;
            let n = index_of(s).chars() as i64;
            if start < 0 || start > n {
                return Err(LispError::user(
                    "string-search-forward: start out of range",
                    vec![start.to_string()],
                ));
            }
            let index = index_of(s);
            let b = index.byte(start as usize).unwrap_or(s.len());
            Ok(s[b..].find(&**pattern).map_or(Value::Bool(false), |hit| {
                Value::Int(index.char_at_byte(b + hit) as i64)
            }))
        },
    );
    vm.register_fn(
        "string-search-all",
        "The character indices of every PATTERN in STRING, overlapping ones included: \
         (string-search-all PATTERN STRING)",
        Arity::Fixed(2),
        tier::PURE,
        |a| {
            let pattern = string_arg(a, 0, "string-search-all")?;
            if pattern.is_empty() {
                return Err(LispError::user(
                    "string-search-all: the pattern is empty",
                    vec![],
                ));
            }
            let s = string_arg(a, 1, "string-search-all")?;
            Ok(Value::list(
                search_all(s, pattern, 0)
                    .into_iter()
                    .map(|i| Value::Int(i as i64)),
            ))
        },
    );
}

/// `string-lines`.
fn register_lines(vm: &mut Vm) {
    vm.register_fn(
        "string-lines",
        "STRING's lines, split at newline; a final newline adds no empty line, and \
         a carriage return is kept: (string-lines STRING)",
        Arity::Fixed(1),
        tier::PURE,
        |a| {
            Ok(Value::list(
                lines(string_arg(a, 0, "string-lines")?)
                    .into_iter()
                    .map(|l| Value::String(Rc::from(l))),
            ))
        },
    );
}

#[cfg(test)]
#[path = "string_search_tests.rs"]
mod tests;
