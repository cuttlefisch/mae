//! Signed heads (ADR-120 D7, D13): the daemon's identity key signs where both
//! chains stand, at an interval, at start-up and shutdown, before every export
//! and before a backup.
//!
//! - **The head (D7)** names the global position and each chain's tip:
//!   `{format: "maeactivity-head/v1", gseq, long: {seq, entry_hash},
//!   short: {seq, entry_hash}, signed_at}`, signed as
//!   `Ed25519(identity key, "maeactivity-head-sig/v1\n" ‖ JCS(head))`. It is
//!   stored in `heads` and carried by an export where it falls.
//! - **The head line (D13)** is one chain's part of a head, one JSON object on
//!   stdout for the deployment's log collector to carry off the host:
//!   `{"mae_activity_head":1,"chain","seq","entry_hash","at","key_id","sig"}`,
//!   signed with the same domain over the JCS of the object without `sig`.
//!   `verify --against` reads these lines back.
//!
//! The signing is ADR-113 E10's (`review::chain::head_line`): the same key, a
//! domain prefix, the JCS bytes, pure Ed25519 (principle #8).
//!
//! @ai-caution: [security] A head is checked only under a key the verifier
//! brings from outside the record (`--key`), never the export's own
//! `daemon_key`, and a head line under a different key is refused, never
//! skipped. Whoever holds the key and the files can re-sign a rewritten
//! record; only a head kept off the host (`--against`) shows it (D7).

use mae_mcp::identity::{Identity, PublicKey};
use serde_json::{json, Value};

use super::event::Chain;
use super::store::Tip;
use crate::review::chain::{canonical, CanonError};

pub const HEAD_FORMAT: &str = "maeactivity-head/v1";
/// D7's signature domain, shared by the head and its lines (D13).
pub const HEAD_SIG_DOMAIN: &[u8] = b"maeactivity-head-sig/v1\n";
/// D13: how a collector selects a head line.
pub const LINE_PREFIX: &str = "{\"mae_activity_head\":1,";

/// Where both chains stood when a head was signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub gseq: u64,
    pub long: Tip,
    pub short: Tip,
    /// RFC 3339 UTC with milliseconds: D13's `at`, so every line a head
    /// yields is derived from it alone.
    pub signed_at: String,
}

/// A head with its canonical bytes and signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHead {
    pub head: Head,
    pub canonical: Vec<u8>,
    pub sig: Vec<u8>,
}

/// One chain's head line (D13), as read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadLine {
    pub chain: Chain,
    pub seq: u64,
    pub entry_hash: String,
    pub at: String,
    pub key_id: String,
}

/// The latest head line of each chain in a kept file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub long: Option<Tip>,
    pub short: Option<Tip>,
    /// Head lines read, all verified.
    pub lines: usize,
}

impl Head {
    pub fn to_value(&self) -> Value {
        let tip = |t: &Tip| json!({"seq": t.seq, "entry_hash": t.entry_hash});
        json!({
            "format": HEAD_FORMAT,
            "gseq": self.gseq,
            "long": tip(&self.long),
            "short": tip(&self.short),
            "signed_at": self.signed_at,
        })
    }

    /// Sign this head with the daemon's identity.
    pub fn sign(&self, signer: &Identity) -> Result<SignedHead, CanonError> {
        let canonical = canonical(&self.to_value())?;
        let sig = signer.sign(&message(&canonical));
        Ok(SignedHead {
            head: self.clone(),
            canonical,
            sig,
        })
    }

    /// The tip it names for `chain`.
    pub fn tip(&self, chain: Chain) -> &Tip {
        match chain {
            Chain::Long => &self.long,
            Chain::Short => &self.short,
        }
    }

    /// Read a head from its canonical bytes, refusing anything not exactly in
    /// [`Self::to_value`]'s form.
    fn parse(bytes: &[u8]) -> Result<Head, String> {
        let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        if canonical(&v).map_err(|e| e.to_string())? != bytes {
            return Err("not in canonical form".into());
        }
        let keys = ["format", "gseq", "long", "short", "signed_at"];
        exactly(&v, &keys)?;
        if v["format"] != HEAD_FORMAT {
            return Err(format!("not a {HEAD_FORMAT} head"));
        }
        let tip = |k: &str| -> Result<Tip, String> {
            let t = &v[k];
            exactly(t, &["entry_hash", "seq"]).map_err(|e| format!("{k}: {e}"))?;
            Ok(Tip {
                seq: t["seq"].as_u64().ok_or(format!("{k}: bad seq"))?,
                entry_hash: hex64(&t["entry_hash"]).ok_or(format!("{k}: bad entry_hash"))?,
            })
        };
        let signed_at = v["signed_at"].as_str().ok_or("bad signed_at")?;
        if parse_signed_at(signed_at).is_none() {
            return Err("signed_at is not RFC 3339 UTC with milliseconds".into());
        }
        Ok(Head {
            gseq: v["gseq"].as_u64().filter(|g| *g >= 1).ok_or("bad gseq")?,
            long: tip("long")?,
            short: tip("short")?,
            signed_at: signed_at.to_string(),
        })
    }
}

/// D7's signed message: the domain prefix, then the canonical bytes.
fn message(canonical: &[u8]) -> Vec<u8> {
    [HEAD_SIG_DOMAIN, canonical].concat()
}

/// `v` is an object with exactly `keys` (sorted), no more and no fewer.
fn exactly(v: &Value, keys: &[&str]) -> Result<(), String> {
    let obj = v.as_object().ok_or("not an object")?;
    let mut got: Vec<&str> = obj.keys().map(String::as_str).collect();
    got.sort_unstable();
    let mut want = keys.to_vec();
    want.sort_unstable();
    (got == want)
        .then_some(())
        .ok_or_else(|| format!("its fields are {got:?}, not {want:?}"))
}

fn hex64(v: &Value) -> Option<String> {
    let s = v.as_str()?;
    (s.len() == 64 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| s.to_string())
}

impl SignedHead {
    /// Check `sig` over `canonical` under `key`, then read the head, refusing
    /// anything not exactly in [`Head::to_value`]'s form.
    pub fn open(canonical: &[u8], sig: &[u8], key: &PublicKey) -> Result<SignedHead, String> {
        if !key.verify(&message(canonical), sig) {
            return Err("the head's signature does not verify under the given key".into());
        }
        let head = Head::parse(canonical)?;
        Ok(SignedHead {
            head,
            canonical: canonical.to_vec(),
            sig: sig.to_vec(),
        })
    }

    /// The export's `head` line (D8).
    pub fn export_line(&self) -> Value {
        let b64 = |b: &[u8]| data_encoding::BASE64.encode(b);
        json!({"type": "head", "canonical": b64(&self.canonical), "sig": b64(&self.sig)})
    }

    /// D13's line for each of `chains`, signed by `signer`.
    pub fn lines(&self, chains: &[Chain], signer: &Identity) -> Vec<String> {
        let id = key_id(&signer.public().to_bytes());
        chains
            .iter()
            .map(|c| {
                let t = self.head.tip(*c);
                line_for(c.as_str(), t, &self.head.signed_at, &id, signer)
            })
            .collect()
    }
}

/// The object a head line signs: every field but `sig`.
fn line_object(chain: &str, tip: &Tip, at: &str, key_id: &str) -> Value {
    json!({
        "mae_activity_head": 1, "chain": chain, "seq": tip.seq,
        "entry_hash": tip.entry_hash, "at": at, "key_id": key_id,
    })
}

/// One head line, its fields in D13's order so it begins with
/// [`LINE_PREFIX`]. Every value is JSON-encoded by serde, so the line is
/// one JSON object whatever a field holds.
fn line_for(chain: &str, tip: &Tip, at: &str, key_id: &str, signer: &Identity) -> String {
    let obj = line_object(chain, tip, at, key_id);
    let bytes = canonical(&obj).expect("a head line holds strings and a small integer");
    let sig = data_encoding::BASE64.encode(&signer.sign(&message(&bytes)));
    let s = |v: &str| Value::from(v).to_string();
    format!(
        "{LINE_PREFIX}\"chain\":{},\"seq\":{},\"entry_hash\":{},\"at\":{},\"key_id\":{},\"sig\":{}}}",
        s(chain),
        tip.seq,
        s(&tip.entry_hash),
        s(at),
        s(key_id),
        s(&sig)
    )
}

impl HeadLine {
    /// Read one head line, refusing it unless it verifies under `key` and
    /// names that key.
    pub fn open(line: &str, key: &PublicKey) -> Result<HeadLine, String> {
        if !line.starts_with(LINE_PREFIX) {
            return Err("not a head line".into());
        }
        let mut v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
        let keys = [
            "at",
            "chain",
            "entry_hash",
            "key_id",
            "mae_activity_head",
            "seq",
            "sig",
        ];
        exactly(&v, &keys)?;
        let sig = v
            .as_object_mut()
            .and_then(|o| o.remove("sig"))
            .and_then(|s| s.as_str().map(str::to_string))
            .and_then(|s| data_encoding::BASE64.decode(s.as_bytes()).ok())
            .ok_or("sig is not base64")?;
        let bytes = canonical(&v).map_err(|e| e.to_string())?;
        if !key.verify(&message(&bytes), &sig) {
            return Err("the head line's signature does not verify under the given key".into());
        }
        if v["mae_activity_head"] != json!(1) {
            return Err("not a version 1 head line".into());
        }
        let line = HeadLine {
            chain: v["chain"]
                .as_str()
                .and_then(Chain::parse)
                .ok_or("bad chain")?,
            seq: v["seq"].as_u64().ok_or("bad seq")?,
            entry_hash: hex64(&v["entry_hash"]).ok_or("bad entry_hash")?,
            at: v["at"].as_str().ok_or("bad at")?.to_string(),
            key_id: v["key_id"].as_str().ok_or("bad key_id")?.to_string(),
        };
        if line.key_id != key_id(&key.to_bytes()) {
            return Err("the head line names another key".into());
        }
        if parse_signed_at(&line.at).is_none() {
            return Err("at is not RFC 3339 UTC with milliseconds".into());
        }
        Ok(line)
    }
}

/// D13's `key_id`: SHA-256 of the public key, lowercase hex.
pub fn key_id(key: &[u8; 32]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(key))
}

/// D13's `at` for unix microseconds `us`: RFC 3339 UTC with milliseconds.
pub fn signed_at(us: i64) -> String {
    crate::rfc3339::utc_millis(us.div_euclid(1000))
}

/// [`signed_at`] read back, as unix milliseconds.
pub fn parse_signed_at(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 24 || b[19] != b'.' || b[23] != b'Z' {
        return None;
    }
    let us = super::parse_at(&format!("{}000Z", &s[..23]))?;
    (signed_at(us) == s).then_some(us / 1000)
}

/// Read a kept file: every line that begins with [`LINE_PREFIX`] must verify
/// under `key`; every other line is ignored (D13). The latest per chain wins.
pub fn read_kept(text: &str, key: &PublicKey) -> Result<Kept, String> {
    let mut kept = Kept::default();
    for (i, l) in text.lines().enumerate() {
        if !l.starts_with(LINE_PREFIX) {
            continue;
        }
        let line = HeadLine::open(l, key).map_err(|e| format!("line {}: {e}", i + 1))?;
        let slot = match line.chain {
            Chain::Long => &mut kept.long,
            Chain::Short => &mut kept.short,
        };
        if slot.as_ref().is_none_or(|t| line.seq > t.seq) {
            *slot = Some(Tip {
                seq: line.seq,
                entry_hash: line.entry_hash,
            });
        }
        kept.lines += 1;
    }
    if kept.lines == 0 {
        return Err("the file holds no head line".into());
    }
    Ok(kept)
}

/// A `--key` argument: a file holding the key (its `.pub` line, an OpenSSH
/// line or bare base64), or the base64 key itself.
pub fn parse_key(arg: &str) -> Result<PublicKey, String> {
    let path = std::path::Path::new(arg);
    let text = if path.is_file() {
        std::fs::read_to_string(path).map_err(|e| format!("{arg}: {e}"))?
    } else {
        arg.to_string()
    };
    let first = text.lines().map(str::trim).find(|l| !l.is_empty());
    first
        .and_then(|l| {
            PublicKey::from_line(l)
                .or_else(|| PublicKey::from_ssh_line(l, None))
                .or_else(|| PublicKey::from_encoded(l, None))
        })
        .ok_or_else(|| format!("{arg:?} is not an Ed25519 public key, nor a file holding one"))
}
