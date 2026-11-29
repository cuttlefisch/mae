//! File-reading primitives: `read-file`, `list-directory` and
//! `list-directory-recursive`.
//!
//! Every failure raises a Scheme error. None comes back as a value a caller
//! could mistake for content: `read-file` used to return the string
//! "ERROR: file exceeds 1MB limit" as if it were the file, and
//! `list-directory` returned `'()`-like Null for a missing directory.
//!
//! The limits are options (principle #7): `scheme_read_file_max_bytes` and
//! `scheme_directory_walk_max_entries`. A limit is enforced while reading, so
//! an oversized file is never loaded into memory, and going past it is an
//! error, never a silent truncation.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;

use crate::ffi::arg_string;
use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

use super::SharedState;

/// `scheme_read_file_max_bytes`'s default: 1 MiB, the limit `read-file` always had.
pub(crate) const DEFAULT_READ_FILE_MAX_BYTES: usize = 1_048_576;
/// `scheme_directory_walk_max_entries`'s default: far above a large KB
/// (a 3,500-file tree), far below what would exhaust memory.
pub(crate) const DEFAULT_WALK_MAX_ENTRIES: usize = 100_000;

/// An option's value as a positive size, from the runtime's option snapshot.
/// Absent (a bare runtime with no editor) means the default. A value that is
/// not a positive integer is an error, never quietly replaced by the default.
pub(crate) fn size_option(
    values: &[(String, String)],
    name: &str,
    default: usize,
) -> Result<usize, String> {
    let Some((_, raw)) = values.iter().find(|(n, _)| n == name) else {
        return Ok(default);
    };
    match raw.trim().parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!(
            "the option {name} is {raw:?}; it must be a positive integer"
        )),
    }
}

/// The file as text, if it is valid UTF-8 and at most `cap` bytes. Reads at
/// most `cap + 1` bytes, whatever the file's size claims to be.
pub(crate) fn read_capped(path: &Path, cap: usize) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    read_capped_from(file, cap, &path.display().to_string())
}

/// `read_capped` over any source, so the bound on the read itself is testable
/// with a source that is never exhausted. `label` names it in errors.
pub(crate) fn read_capped_from(
    source: impl Read,
    cap: usize,
    label: &str,
) -> Result<String, String> {
    let mut bytes = Vec::new();
    source
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{label}: {e}"))?;
    if bytes.len() > cap {
        return Err(format!(
            "{label} is larger than {cap} bytes (the option scheme_read_file_max_bytes)"
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{label} is not valid UTF-8 text"))
}

/// The directory's entries as (name, is-directory), sorted by name. A
/// symbolic link is reported as itself (is-directory false), never followed.
pub(crate) fn list_sorted(dir: &Path) -> Result<Vec<(String, bool)>, String> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("{}: {e}", entry.path().display()))?;
        out.push((
            entry.file_name().to_string_lossy().into_owned(),
            kind.is_dir(),
        ));
    }
    out.sort();
    Ok(out)
}

/// Every entry under `root` as (relative path with `/` separators,
/// is-directory), in pre-order with siblings sorted by name, so a directory
/// comes just before its contents. Descends at most `max_depth` levels (1 is
/// `root`'s own entries) and never through a symbolic link, so a link cycle
/// cannot loop. More than `max_entries` entries is an error.
pub(crate) fn walk_sorted(
    root: &Path,
    max_depth: usize,
    max_entries: usize,
) -> Result<Vec<(String, bool)>, String> {
    /// One directory being walked: its path, its relative prefix, its depth,
    /// and its remaining entries in name order.
    type Frame = (PathBuf, String, usize, std::vec::IntoIter<(String, bool)>);
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = vec![(
        root.to_path_buf(),
        String::new(),
        1,
        list_sorted(root)?.into_iter(),
    )];
    // Iterative, so a deep tree cannot overflow the Rust stack.
    while let Some((dir, prefix, depth, rest)) = stack.last_mut() {
        let Some((name, is_dir)) = rest.next() else {
            stack.pop();
            continue;
        };
        if out.len() == max_entries {
            return Err(format!(
                "{} holds more than {max_entries} entries \
                 (the option scheme_directory_walk_max_entries)",
                root.display()
            ));
        }
        let rel = format!("{prefix}{name}");
        out.push((rel.clone(), is_dir));
        if is_dir && *depth < max_depth {
            let sub = dir.join(&name);
            let entries = list_sorted(&sub)?.into_iter();
            let next = *depth + 1;
            stack.push((sub, format!("{rel}/"), next, entries));
        }
    }
    Ok(out)
}

fn entries(items: Vec<(String, bool)>) -> Value {
    Value::list(
        items
            .into_iter()
            .map(|(name, is_dir)| Value::list(vec![Value::string(name), Value::Bool(is_dir)])),
    )
}

/// Register the file-reading primitives.
pub(super) fn register_file_fns(vm: &mut Vm, shared: &Arc<Mutex<SharedState>>) {
    let s = Arc::clone(shared);
    vm.register_fn(
        "read-file",
        "Read a text file; raises an error if it is missing, not UTF-8, or larger \
         than the option scheme_read_file_max_bytes",
        Arity::Fixed(1),
        tier::READ,
        move |args: &[Value]| {
            let path = PathBuf::from(arg_string(args, 0, "read-file")?);
            let cap = size_option(
                &s.lock().option_values,
                "scheme_read_file_max_bytes",
                DEFAULT_READ_FILE_MAX_BYTES,
            )
            .map_err(|e| LispError::io(format!("read-file: {e}"), None))?;
            read_capped(&path, cap)
                .map(Value::string)
                .map_err(|e| LispError::io(format!("read-file: {e}"), Some(path)))
        },
    );

    vm.register_fn(
        "list-directory",
        "List a directory's entries as (name is-directory) pairs, sorted by name; \
         raises an error if it cannot be read. Symbolic links are not followed.",
        Arity::Fixed(1),
        tier::READ,
        move |args: &[Value]| {
            let path = PathBuf::from(arg_string(args, 0, "list-directory")?);
            list_sorted(&path)
                .map(entries)
                .map_err(|e| LispError::io(format!("list-directory: {e}"), Some(path)))
        },
    );

    let s = Arc::clone(shared);
    vm.register_fn(
        "list-directory-recursive",
        "Every entry under a directory as (relative-path is-directory) pairs, a \
         directory just before its contents, siblings sorted by name. Optional \
         MAX-DEPTH (1 = the directory's own entries). Never follows symbolic \
         links; more entries than the option scheme_directory_walk_max_entries \
         is an error.",
        Arity::Multi(vec![1, 2]),
        tier::READ,
        move |args: &[Value]| {
            let path = PathBuf::from(arg_string(args, 0, "list-directory-recursive")?);
            let depth = match args.get(1) {
                None => usize::MAX,
                Some(Value::Int(n)) if *n >= 1 => *n as usize,
                Some(other) => {
                    return Err(LispError::type_error(
                        "a positive integer MAX-DEPTH",
                        other.type_name(),
                    ))
                }
            };
            let cap = size_option(
                &s.lock().option_values,
                "scheme_directory_walk_max_entries",
                DEFAULT_WALK_MAX_ENTRIES,
            )
            .map_err(|e| LispError::io(format!("list-directory-recursive: {e}"), None))?;
            walk_sorted(&path, depth, cap)
                .map(entries)
                .map_err(|e| LispError::io(format!("list-directory-recursive: {e}"), Some(path)))
        },
    );
}

#[cfg(test)]
#[path = "io_files_tests.rs"]
mod tests;
