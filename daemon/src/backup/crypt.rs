//! age encryption of a whole-instance backup.
//!
//! A backup holds the daemon's private identity key and every store, so it is
//! sealed to age X25519 recipients (public keys only) and opened with an
//! identity read from a file or stdin, never from argv or the environment.
//!
//! @ai-caution: [secrets] Nothing here may echo a key it was given. A value
//! that is not a recipient is reported by where it came from, never by what
//! it was: an operator who pastes a secret key where a public key belongs
//! must not find it in a terminal scrollback or a job log. An identity file's
//! errors carry a line number at most (age's own parser does the same).

use std::io::{BufRead, Read, Write};
use std::path::Path;

/// The first bytes of every age file (age-encryption.org/v1).
pub(crate) const AGE_MAGIC: &[u8] = b"age-encryption.org/v1\n";

/// No recipients or identity file is this large; refusing early keeps a
/// mistaken path (a store, a device) from being read whole.
const KEY_FILE_MAX_BYTES: u64 = 1 << 20;

/// The two classes of recipient a backup can be sealed to. age seals one file
/// to one class only, so a backup's recipients are all of one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Post-quantum hybrid, ML-KEM-768 + X25519 (`age1pq1…`). Recommended for
    /// copies kept off-host for years.
    Pq,
    /// Classic X25519 (`age1…`), which every age tool opens; deprecated in age
    /// 0.13 for new keys (docs/DECISIONS_FOR_REVIEW.md §16).
    X25519,
}

impl Class {
    /// As the manifest records it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Class::Pq => "pq",
            Class::X25519 => "x25519",
        }
    }
}

/// One recipient: a public key, of either class.
/// Why a set of recipients that mixes classes is refused.
pub(crate) const MIXED: &str = "the recipients mix post-quantum (age1pq1…) and classic X25519 \
     (age1…) keys; age seals a file to one class only. Name keys of one class (post-quantum \
     is recommended)";

pub(crate) struct Recipient(Key);

enum Key {
    Pq(age::pq::Recipient),
    // @ai-caution: [crypto] Classic X25519 is kept for keys operators already
    // hold and tools older than age 1.3; age 0.13 deprecates it for new keys.
    // The allowances are exactly the X25519 uses; whether new backups must be
    // pq is open (docs/DECISIONS_FOR_REVIEW.md §16).
    #[allow(deprecated)]
    X25519(age::x25519::Recipient),
}

impl Recipient {
    pub(crate) fn class(&self) -> Class {
        match self.0 {
            Key::Pq(_) => Class::Pq,
            Key::X25519(_) => Class::X25519,
        }
    }

    fn as_dyn(&self) -> &dyn age::Recipient {
        match &self.0 {
            Key::Pq(r) => r,
            Key::X25519(r) => r,
        }
    }
}

impl std::fmt::Display for Recipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Key::Pq(r) => r.fmt(f),
            Key::X25519(r) => r.fmt(f),
        }
    }
}

#[allow(deprecated)] // X25519 only; see `Key::X25519`.
fn parse_x25519(v: &str) -> Option<Recipient> {
    v.parse::<age::x25519::Recipient>()
        .ok()
        .map(|r| Recipient(Key::X25519(r)))
}

/// One recipient, `value`, which came from `from` (for messages only).
pub(crate) fn parse_recipient(value: &str, from: &str) -> Result<Recipient, String> {
    let v = value.trim();
    if v.to_ascii_uppercase().starts_with("AGE-SECRET-KEY-") {
        return Err(format!(
            "{from}: that is an age SECRET key, not a recipient (it was not printed); \
             give the public key (age1pq1… or age1…) it belongs to"
        ));
    }
    let parsed = if v.starts_with("age1pq1") {
        v.parse::<age::pq::Recipient>()
            .ok()
            .map(|r| Recipient(Key::Pq(r)))
    } else {
        parse_x25519(v)
    };
    parsed.ok_or_else(|| {
        format!(
            "{from}: not an age recipient (age1pq1… or age1…, in lower case); \
             the value is not printed"
        )
    })
}

/// Recipients from a file: one per line, blank lines and `#` comments skipped.
pub(crate) fn read_recipients_file(path: &Path) -> Result<Vec<Recipient>, String> {
    let text = read_small(path)?;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        out.push(parse_recipient(
            line,
            &format!("{} line {}", path.display(), i + 1),
        )?);
    }
    Ok(out)
}

/// Every recipient named on the command line, in recipient files and in
/// `[backup] recipients`, once each, all of one class. All of them can open
/// the backup.
pub(crate) fn collect_recipients(
    cli: &[String],
    files: &[std::path::PathBuf],
    config: &[String],
) -> Result<Vec<Recipient>, String> {
    let mut all = Vec::new();
    for (i, r) in cli.iter().enumerate() {
        all.push(parse_recipient(r, &format!("--recipient #{}", i + 1))?);
    }
    for f in files {
        all.extend(read_recipients_file(f)?);
    }
    for (i, r) in config.iter().enumerate() {
        all.push(parse_recipient(
            r,
            &format!("[backup] recipients #{}", i + 1),
        )?);
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|r| seen.insert(r.to_string()));
    if let Some(first) = all.first() {
        if all.iter().any(|r| r.class() != first.class()) {
            return Err(MIXED.into());
        }
    }
    Ok(all)
}

/// The identities in `path`, or on stdin when `path` is `-`. A file must be
/// readable by its owner only: a key others can read is already exposed.
pub(crate) fn load_identities(
    path: &Path,
) -> Result<Vec<Box<dyn age::Identity + Send + Sync>>, String> {
    let text = if path == Path::new("-") {
        let mut buf = String::new();
        std::io::stdin()
            .take(KEY_FILE_MAX_BYTES + 1)
            .read_to_string(&mut buf)
            .map_err(|e| format!("stdin: {e}"))?;
        if buf.len() as u64 > KEY_FILE_MAX_BYTES {
            return Err("stdin: too large for an identity file".into());
        }
        buf
    } else {
        refuse_shared(path)?;
        read_small(path)?
    };
    let file = age::IdentityFile::from_buffer(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let ids = file.into_identities().map_err(|_| {
        format!(
            "{}: holds an identity this build cannot use",
            path.display()
        )
    })?;
    if ids.is_empty() {
        return Err(format!("{}: holds no identity", path.display()));
    }
    Ok(ids)
}

#[cfg(unix)]
fn refuse_shared(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{}: readable by others (mode {:o}); an identity file must be 0600",
            path.display(),
            mode & 0o777
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_shared(_: &Path) -> Result<(), String> {
    Ok(())
}

fn read_small(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut buf = String::new();
    file.take(KEY_FILE_MAX_BYTES + 1)
        .read_to_string(&mut buf)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if buf.len() as u64 > KEY_FILE_MAX_BYTES {
        return Err(format!("{}: too large for a key file", path.display()));
    }
    Ok(buf)
}

/// A writer that seals everything written to it to `recipients`. Call
/// `finish` on it, or the file is not a complete age file.
pub(crate) fn seal<W: Write>(
    out: W,
    recipients: &[Recipient],
) -> Result<age::stream::StreamWriter<W>, String> {
    let encryptor = age::Encryptor::with_recipients(recipients.iter().map(Recipient::as_dyn))
        .map_err(|e| format!("encrypt: {e}"))?;
    encryptor
        .wrap_output(out)
        .map_err(|e| format!("encrypt: {e}"))
}

/// Whether `input` starts as an age file. Reads nothing past the buffer.
pub(crate) fn is_sealed<R: BufRead>(input: &mut R) -> Result<bool, String> {
    let head = input.fill_buf().map_err(|e| format!("read archive: {e}"))?;
    Ok(head.starts_with(AGE_MAGIC))
}

/// A reader of the plaintext of the age file `input`, opened with one of
/// `identities`. Each chunk is authenticated as it is read; a reader must read
/// to the end for truncation to be detected.
pub(crate) fn open<R: BufRead>(
    input: R,
    identities: &[Box<dyn age::Identity + Send + Sync>],
) -> Result<age::stream::StreamReader<R>, String> {
    let decryptor =
        age::Decryptor::new_buffered(input).map_err(|e| format!("not a readable age file: {e}"))?;
    if decryptor.is_scrypt() {
        return Err(
            "this age file is passphrase-encrypted; a backup is sealed to recipients".into(),
        );
    }
    decryptor
        .decrypt(identities.iter().map(|i| i.as_ref() as &dyn age::Identity))
        .map_err(|e| match e {
            age::DecryptError::NoMatchingKeys => {
                "no identity given opens this backup (wrong identity file?)".to_string()
            }
            other => format!("decrypt: {other}"),
        })
}
