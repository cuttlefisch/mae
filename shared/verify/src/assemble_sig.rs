//! Collector signatures (ADR-123 D7): who vouches for a capture's listing.
//!
//! `verified` (`integrity: "manifest-sha256"`) shows a record's bytes are
//! the ones a manifest lists; anyone able to write the store can rewrite a
//! manifest. A collector signs its capture's own `SHA256SUMS` with an SSH
//! key, in OpenSSH's `sshsig` format under the namespace
//! [`NAMESPACE`]:
//!
//! ```text
//! ssh-keygen -Y sign -n maeverify-capture -f KEY SHA256SUMS   # writes SHA256SUMS.sig
//! ```
//!
//! A **collector list** (`maeverify-collectors/1`) names each collector, its
//! Ed25519 public key and the sources it may sign for. A record is
//! **signed** by a collector when:
//! - its capture's `SHA256SUMS.sig` verifies over the exact bytes of that
//!   capture's `SHA256SUMS`, under a key the list names, in the namespace;
//! - the record's source is one that collector may sign for;
//! - the record verifies, and that signed `SHA256SUMS` lists its file, its
//!   capture's `manifest.json` and its document, if any, at the hashes they
//!   have.
//!
//! Such a record carries `integrity: "collector-sshsig"` and `signed_by`,
//! the collector's name; every other record keeps `manifest-sha256` and has
//! no `signed_by`. A catalogue requires signatures through `integrity`,
//! which every record states.
//!
//! **What a signature does not show.** It carries no trusted time: the
//! `collected_at` it covers is the collector's own claim. Removing a key from
//! the list therefore unsigns every record it signed, past ones included,
//! and the list refuses OpenSSH's `valid-after`/`valid-before` instead of
//! honouring them against a time the signer chose. Nor does a signature
//! name its capture's folder, so a capture copied whole would verify twice:
//! a `manifest.json` whose bytes are in two captures is one reading, and
//! the assembler refuses the signature of every copy. A key held where several
//! programs run as one user shows only that one of them signed.
//!
//! [`Collectors::allowed_signers`] prints the list as an OpenSSH
//! `allowed_signers` file, so `ssh-keygen -Y verify` can check a signature
//! independently of this code. The sources stay in the list: that format has
//! no place for them.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use ssh_key::{Algorithm, PublicKey, SshSig};

use crate::assemble::looks_secret;

/// The format tag of a collector list.
pub const COLLECTORS_FORMAT: &str = "maeverify-collectors/1";
/// The `sshsig` namespace a capture's signature is made in.
pub const NAMESPACE: &str = "maeverify-capture";
/// The integrity value of a record a listed collector signed.
pub const SIGNED: &str = "collector-sshsig";
/// The name of a capture's signature, beside its own `SHA256SUMS`.
pub const SIG_FILE: &str = "SHA256SUMS.sig";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectorsIn {
    format: String,
    collectors: BTreeMap<String, CollectorIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectorIn {
    key: String,
    sources: Vec<String>,
}

/// One collector: its key and the sources it may sign for.
#[derive(Debug, Clone)]
pub struct Collector {
    pub key: PublicKey,
    pub sources: BTreeSet<String>,
}

/// A checked collector list.
#[derive(Debug, Clone, Default)]
pub struct Collectors {
    by_name: BTreeMap<String, Collector>,
}

/// Whether `name` may name a collector: an OpenSSH principal without
/// patterns, so the printed `allowed_signers` names exactly it.
fn principal_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._@-".contains(c))
        && !looks_secret(name)
}

impl Collectors {
    /// Parse and check a collector list. Refused, whole: a wrong format tag,
    /// an unknown field, a name that is not a plain principal, a key that is
    /// not one Ed25519 public key, a key listed twice, a collector with no
    /// source.
    pub fn parse(text: &str) -> Result<Collectors, String> {
        let raw: CollectorsIn = crate::model::strict_json(text)
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
            .map_err(|e| format!("the collector list: {e}"))?;
        if raw.format != COLLECTORS_FORMAT {
            return Err(format!("the collector list is not {COLLECTORS_FORMAT}"));
        }
        let mut by_name = BTreeMap::new();
        let mut keys: BTreeMap<Vec<u8>, String> = BTreeMap::new();
        for (name, c) in raw.collectors {
            if !principal_ok(&name) {
                return Err(format!(
                    "collector {name:?}: a name is letters, digits and . _ @ -"
                ));
            }
            let key = PublicKey::from_openssh(c.key.trim())
                .map_err(|_| format!("collector {name}: its key is not an OpenSSH public key"))?;
            if key.algorithm() != Algorithm::Ed25519 {
                return Err(format!("collector {name}: its key is not Ed25519"));
            }
            let bytes = key
                .to_bytes()
                .map_err(|_| format!("collector {name}: its key cannot be encoded"))?;
            if let Some(other) = keys.insert(bytes, name.clone()) {
                return Err(format!(
                    "collectors {other} and {name} share a key: a signature would name either"
                ));
            }
            if c.sources.is_empty() {
                return Err(format!("collector {name} may sign for no source"));
            }
            let sources: BTreeSet<String> = c.sources.into_iter().collect();
            if sources.iter().any(|s| s.is_empty() || looks_secret(s)) {
                return Err(format!(
                    "collector {name}: a source is empty or not plain text"
                ));
            }
            by_name.insert(name, Collector { key, sources });
        }
        Ok(Collectors { by_name })
    }

    /// The collectors, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Collector)> {
        self.by_name.iter()
    }

    /// The list as an OpenSSH `allowed_signers` file, each key restricted to
    /// [`NAMESPACE`], for `ssh-keygen -Y verify -n maeverify-capture`.
    pub fn allowed_signers(&self) -> Result<String, String> {
        let mut out = String::new();
        for (name, c) in &self.by_name {
            let key = c
                .key
                .to_openssh()
                .map_err(|_| format!("collector {name}: its key cannot be encoded"))?;
            // The key alone, without its comment.
            let key: Vec<&str> = key.split(' ').take(2).collect();
            out.push_str(&format!(
                "{name} namespaces=\"{NAMESPACE}\" {}\n",
                key.join(" ")
            ));
        }
        Ok(out)
    }

    /// Who signed `sums` (a capture's `SHA256SUMS`, as read) with `sig`.
    fn signer(&self, sums: &[u8], sig: &[u8]) -> Result<(&String, &Collector), String> {
        let sig = std::str::from_utf8(sig)
            .ok()
            .and_then(|t| SshSig::from_pem(t.trim()).ok())
            .ok_or("its signature is not an OpenSSH signature")?;
        let (name, c) = self
            .by_name
            .iter()
            .find(|(_, c)| c.key.key_data() == sig.public_key())
            .ok_or("it is signed by a key the collector list does not name")?;
        c.key.verify(NAMESPACE, sums, &sig).map_err(|e| match e {
            ssh_key::Error::Namespace => {
                format!("its signature is not in the {NAMESPACE} namespace")
            }
            _ => "its signature does not verify over its SHA256SUMS".to_string(),
        })?;
        Ok((name, c))
    }
}

/// A capture's signature, checked: what the log says of it, and, when it
/// verified, the listing it vouches for.
#[derive(Debug, Clone)]
pub(crate) enum Signature {
    /// A listed collector signed this listing (file name → hash).
    Signed {
        by: String,
        sources: BTreeSet<String>,
        listing: BTreeMap<String, String>,
    },
    /// A signature, and no collector list to check it against.
    Unchecked,
    /// A signature that does not hold, and why.
    Refused(String),
}

/// Check a capture's signature: `sums` is its own `SHA256SUMS` as the
/// store read it, `sig` its `SHA256SUMS.sig` or why it could not be read.
pub(crate) fn check(
    collectors: Option<&Collectors>,
    sums: &[u8],
    sig: Result<&[u8], &str>,
) -> Signature {
    let sig = match sig {
        Ok(s) => s,
        Err(why) => return Signature::Refused(format!("its {SIG_FILE} {why}")),
    };
    let Some(collectors) = collectors else {
        return Signature::Unchecked;
    };
    let listing = std::str::from_utf8(sums)
        .map_err(|_| "its SHA256SUMS is not UTF-8".to_string())
        .and_then(|t| crate::assemble_fs::parse_manifest(t, ""));
    let listing = match listing {
        Ok(l) => l,
        Err(e) => return Signature::Refused(format!("its SHA256SUMS cannot be read: {e}")),
    };
    match collectors.signer(sums, sig) {
        Ok((name, c)) => {
            let mut map = BTreeMap::new();
            for (path, hash) in listing {
                // Two hashes for one name vouch for neither.
                if map
                    .insert(path.clone(), hash.clone())
                    .is_some_and(|h| h != hash)
                {
                    map.insert(path, String::new());
                }
            }
            Signature::Signed {
                by: name.clone(),
                sources: c.sources.clone(),
                listing: map,
            }
        }
        Err(e) => Signature::Refused(e),
    }
}

impl Signature {
    /// The collector that vouches for a record from `source` whose files
    /// (each a name in the capture and the hash it was verified at) the
    /// signed listing names at those hashes.
    pub(crate) fn vouches(&self, source: &str, files: &[(&str, &str)]) -> Option<&str> {
        let Signature::Signed {
            by,
            sources,
            listing,
        } = self
        else {
            return None;
        };
        let listed = files
            .iter()
            .all(|(f, h)| listing.get(*f).is_some_and(|l| !l.is_empty() && l == h));
        (sources.contains(source) && listed).then_some(by.as_str())
    }
}
