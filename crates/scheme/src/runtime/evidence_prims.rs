//! Filing evidence: `(append-line! PATH LINE)` and `(sha256 DATA)` /
//! `(sha256-file PATH)`. Built for the architecture-verification probes,
//! whose log must hold an attempt's line on disk before the probe runs, and
//! whose citations quote text with its hash; both are generic.
//!
//! - **append-line!** appends LINE and a newline as ONE `O_APPEND` write (so
//!   concurrent appenders never interleave within a line), then `fdatasync`s
//!   before it returns. A file it creates is `0600`, and its directory is
//!   synced so the new entry survives a crash too. It never follows a
//!   symlink at PATH (`O_NOFOLLOW`), and refuses a LINE holding a line break.
//! - **sha256** hashes a string's UTF-8 bytes or a bytevector's bytes;
//!   **sha256-file** streams a file. Both answer lower-case hex.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::lisp_error::{Arity, LispError};
use crate::permission::tier;
use crate::value::Value;
use crate::vm::Vm;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lower-case hex SHA-256 of the file at `path`, read in chunks.
pub fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

fn opts(create_new: bool) -> OpenOptions {
    // O_APPEND on BOTH paths: a creator that wrote at offset 0 could
    // overwrite a line another appender landed between its create and write.
    let mut o = OpenOptions::new();
    o.append(true).create_new(create_new);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    o
}

/// Append `line` and a newline to `path` in one write, durable on return.
pub fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if line.contains(['\n', '\r']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "LINE holds a line break",
        ));
    }
    // Created by this call (O_EXCL), or opened for append: race-free, and it
    // says whether the directory entry is new.
    let (mut f, created) = match opts(true).open(path) {
        Ok(f) => (f, true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (opts(false).open(path)?, false),
        Err(e) => return Err(e),
    };
    let mut record = Vec::with_capacity(line.len() + 1);
    record.extend_from_slice(line.as_bytes());
    record.push(b'\n');
    f.write_all(&record)?;
    f.sync_data()?;
    if created {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            File::open(dir)?.sync_all()?;
        }
    }
    Ok(())
}

fn data_bytes(v: &Value) -> Result<Vec<u8>, LispError> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        Value::Bytevector(b) => Ok(b.borrow().clone()),
        other => Err(LispError::type_error(
            "string or bytevector",
            other.type_name(),
        )),
    }
}

/// Register `append-line!`, `sha256` and `sha256-file`.
pub(super) fn register_evidence_fns(vm: &mut Vm) {
    vm.register_fn(
        "append-line!",
        "Append LINE and a newline to the file PATH as one write, durable (fdatasync) when it \
         returns: (append-line! PATH LINE) → #t. A file it creates is 0600 and its directory is \
         synced too. Never follows a symlink at PATH; refuses a LINE holding a line break.",
        Arity::Fixed(2),
        tier::WRITE,
        |args: &[Value]| {
            let path = args[0].as_str()?;
            let line = args[1].as_str()?;
            append_line(Path::new(path), line)
                .map_err(|e| LispError::internal(format!("append-line!: {path}: {e}")))?;
            Ok(Value::Bool(true))
        },
    );
    vm.register_fn(
        "sha256",
        "Lower-case hex SHA-256 of a string's UTF-8 bytes or of a bytevector: (sha256 DATA).",
        Arity::Fixed(1),
        tier::PURE,
        |args: &[Value]| Ok(Value::string(sha256_hex(&data_bytes(&args[0])?))),
    );
    vm.register_fn(
        "sha256-file",
        "Lower-case hex SHA-256 of the file at PATH, streamed: (sha256-file PATH).",
        Arity::Fixed(1),
        tier::READ,
        |args: &[Value]| {
            let path = args[0].as_str()?;
            sha256_file_hex(Path::new(path))
                .map(Value::string)
                .map_err(|e| LispError::internal(format!("sha256-file: {path}: {e}")))
        },
    );
}

#[cfg(test)]
#[path = "evidence_prims_tests.rs"]
mod tests;
