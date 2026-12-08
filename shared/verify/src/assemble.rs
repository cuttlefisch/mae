//! The snapshot assembler (ADR-123 D7): evidence records from a store of
//! captures, added to a snapshot as evidence edges.
//!
//! A capture is a folder of raw outputs with a `manifest.json`
//! (`maeverify-capture/1`) describing what each output says about which
//! asset, and sha256sum-format manifests listing every file's hash. This
//! module turns one snapshot (typically a system map's projection) plus a set
//! of captures into the same snapshot with evidence added. It decides no
//! verdict; formulas decide trust, freshness and precedence.
//!
//! **What `verified` means here, and what it does not.** A record is
//! `verified` when its raw file, and the capture's `manifest.json`, hash to
//! the values a store manifest lists for them. Each record also carries
//! `integrity: "manifest-sha256"`, naming that check. It shows the bytes are
//! the ones listed; it does not show who listed them, since anyone able to
//! write the store can rewrite a manifest. A collector's signature over the
//! record is a later step, with its own `integrity` value, so a catalogue can
//! require it once it exists.
//!
//! **Refused, never guessed.** A record is refused (reported, never evidence)
//! when a field is missing or malformed, when its claim is not registered,
//! when its value is not in its claim's registered form, or when its value
//! or file name looks like a credential. An asset that resolves to no map
//! object, or to several, is reported as unresolved. Nothing is dropped
//! silently: every record is evidence, refused or unresolved, and the log
//! counts each.
//!
//! **One evidence kind per asset kind and claim.** An edge's ends are each
//! one kind, and the kernel closes a whole kind, so the evidence about a
//! `vm`'s `version` is of kind `evidence-vm/version`, from the source kind
//! to `vm`. A definition takes the evidence kind as a parameter where it
//! needs one. Which kinds are closed is `assemble_close`'s.
//!
//! File access is behind [`Files`], so this module does no I/O and its tests
//! state every integrity case exactly; `assemble_fs` reads a real store.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};

use crate::assemble_close::{
    closures, evidence_kind, CaptureFacts, Closed, Closures, NotClosed, Pair, Reading, Scope,
    Trouble, CHECK_ATTRS, CHECK_KIND,
};
use crate::assemble_domain::{check_domains, DomainCount, DomainDecl, Partition};
use crate::assemble_provenance::{
    contradictions, party, Contradiction, Provenance, Resolved, UNKNOWN,
};
use crate::model::{nfc, strict_json};

/// The format tag of a capture's `manifest.json`.
pub const CAPTURE_FORMAT: &str = "maeverify-capture/1";
/// The format tag of a claim registry.
pub const CLAIMS_FORMAT: &str = "maeverify-claims/1";
/// The format tag of an assembly log.
pub const LOG_FORMAT: &str = "maeverify-assembly/1";
/// What `verified` checked, recorded on every evidence record.
pub const INTEGRITY: &str = "manifest-sha256";
/// The map's kind for sources when none is named: the documented model's
/// (docs/verification/evidence-requirements.md). The command line and the
/// daemon's periodic checks both default to it, so a check reads a map the
/// way `mae-verify assemble` does.
pub const DEFAULT_SOURCE_KIND: &str = "source";
/// The prefix of an evidence kind: `evidence-<asset kind>`.
pub const EVIDENCE_KIND_PREFIX: &str = "evidence-";
/// The methods a record may state (docs/verification/evidence-requirements.md).
pub const METHODS: [&str; 4] = ["observed", "declared", "attested", "inferred"];

/// The form a claim's value takes. A record whose value is not in its
/// claim's form is refused, never compared: a malformed value read as a
/// mismatch would be a silent contradiction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Form {
    /// A boolean claim: no value; `holds` is the fact.
    None,
    /// A non-negative integer in canonical decimal: `30`, never `030` or `VLAN 30`.
    Decimal,
    /// One word: no whitespace, at most 128 characters.
    Token,
    /// Free text: no control characters, no surrounding whitespace, at most 256 characters.
    Text,
    /// A map object, given by id or resolved from a vendor id (`value_ref`).
    Node,
}

/// How many values of a claim may hold for one asset at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Values {
    /// One: two values said to hold for one asset disagree (a machine's
    /// version, an access port's VLAN).
    #[default]
    One,
    /// Several at once (the VLANs a trunk allows): two values holding is
    /// normal, and only one value said both to hold and not to hold
    /// disagrees. Declared per claim, never per asset kind.
    Many,
}

impl Values {
    fn is_one(&self) -> bool {
        *self == Values::One
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimDecl {
    pub value: Form,
    /// Whether several values may hold at once (`Values::Many`); one when
    /// not given. It changes only which records the log lists as
    /// contradictions, never a record or a verdict.
    #[serde(default, skip_serializing_if = "Values::is_one")]
    pub values: Values,
    /// How old a reading of this claim may be, in seconds. A closure of the
    /// claim's evidence (an absence read by a complete capture) older than
    /// this is not made: an absence ages like a reading.
    #[serde(default)]
    pub max_age: Option<i64>,
}

/// The claims captures may make, and the form of each one's value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claims {
    pub format: String,
    pub claims: BTreeMap<String, ClaimDecl>,
    /// Parts of map kinds a source may read alone (`assemble_domain`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub domains: BTreeMap<String, DomainDecl>,
}

impl Claims {
    /// The claims that may hold several values at once.
    pub fn many_valued(&self) -> BTreeSet<&str> {
        self.claims
            .iter()
            .filter(|(_, d)| d.values == Values::Many)
            .map(|(k, _)| k.as_str())
            .collect()
    }
}

/// One record as a capture states it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordIn {
    file: String,
    #[serde(default)]
    asset: Option<String>,
    #[serde(default)]
    asset_ref: Option<BTreeMap<String, String>>,
    claim: String,
    holds: bool,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    value_ref: Option<BTreeMap<String, String>>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    collected_at: Option<String>,
    #[serde(default)]
    collector: Option<String>,
    #[serde(default)]
    step: Option<String>,
    /// Who asserted it, and the account it was read through
    /// (`assemble_provenance`).
    #[serde(default)]
    asserted_by: Option<String>,
    #[serde(default)]
    asserted_by_ref: Option<BTreeMap<String, String>>,
    #[serde(default)]
    collector_account: Option<String>,
    #[serde(default)]
    collector_account_ref: Option<BTreeMap<String, String>>,
    /// The file, in the capture, it was read out of.
    #[serde(default)]
    document: Option<String>,
}

/// A capture's `manifest.json`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureIn {
    format: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    collected_at: Option<String>,
    #[serde(default)]
    collector: Option<String>,
    #[serde(default)]
    asserted_by: Option<String>,
    #[serde(default)]
    collector_account: Option<String>,
    records: Vec<Json>,
    /// Ids the capture itself could not parse: reported, never evidence.
    #[serde(default)]
    unresolved: Vec<Json>,
    /// What the collector enumerated completely (`assemble_close`).
    #[serde(default)]
    complete_for: Vec<CompleteFor>,
}

/// A capture's declaration that it read `claim` for every object of the map
/// kind `over` at its source.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompleteFor {
    claim: String,
    over: String,
}

/// What the store's manifests say about one file, and what it holds now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileState {
    pub listed: Listed,
    pub actual: Actual,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    /// No manifest lists the file.
    No,
    /// Every manifest that lists it gives this hash.
    Once(String),
    /// Two manifests list it with different hashes.
    Conflict,
    /// A manifest whose folder holds it cannot be read, so what it lists
    /// there is unknown.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actual {
    Sha256(String),
    Missing,
    /// A symbolic link, a directory or anything but a regular file.
    NotRegular,
    /// In another capture's folder, nested in this one's: a capture cites
    /// its own outputs.
    InOtherCapture,
}

/// Access to a store's files, by capture label and a file name relative to
/// the capture's folder. Names reaching it have been checked by
/// [`safe_name`].
pub trait Files {
    fn state(&self, capture: &str, file: &str) -> FileState;
    /// How many things in the capture's folder (outside any capture nested
    /// in it) keep it from being clean: a file (or link) no manifest lists,
    /// a listed file that is missing, changed or not regular, a file two
    /// manifests disagree on, an unreadable manifest over or in it. Its
    /// manifests are not themselves counted.
    fn problems(&self, capture: &str) -> usize;
    /// How many things in the store may be a capture but cannot be read as
    /// one: a `manifest.json` that is not a regular file, a link to a folder
    /// (or to nothing that can be read). What it holds may be a later record
    /// of any pair.
    fn unread(&self) -> usize;
    /// How many hidden folders in the store hold a capture not yet
    /// published (see `assemble_fs`). What they hold may be a later record
    /// of any pair.
    fn unpublished(&self) -> usize {
        0
    }
    /// A capture's signature (see `assemble_sig`): the bytes of its own
    /// `SHA256SUMS` as its listing was read, and its `SHA256SUMS.sig` or why
    /// that cannot be read. `None` when the capture has no signature.
    fn signature(&self, _capture: &str) -> Option<SignatureRead> {
        None
    }
}

/// One capture to assemble: its label (unique in the store) and the bytes of
/// its `manifest.json`.
pub struct Capture<'a> {
    pub label: &'a str,
    pub manifest: &'a [u8],
}

/// A capture's signature as the store read it: the bytes of its own
/// `SHA256SUMS`, and its `SHA256SUMS.sig` or why that cannot be read.
pub type SignatureRead = (Vec<u8>, Result<Vec<u8>, String>);

/// What a capture's signature came to (see `assemble_sig`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SignatureNote {
    pub capture: String,
    /// `signed`, `unchecked` (no collector list given) or `refused`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Why a record is not evidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub capture: String,
    /// The record's index in the capture, or `None` for the whole capture.
    pub record: Option<usize>,
    pub reason: String,
}

/// An asset or value that resolved to no map object, or to several.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unresolved {
    pub capture: String,
    pub record: Option<usize>,
    /// What was looked up, e.g. `vcenter_moref=vm-1001`, or what the
    /// capture listed as unparsed.
    pub what: String,
    pub matches: usize,
}

/// An evidence record that did not verify, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Unverified {
    pub id: String,
    pub reason: String,
}

/// What an assembly did, record by record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Log {
    pub format: String,
    pub integrity: String,
    pub captures: usize,
    /// Records stated in the captures that were read (a capture refused
    /// whole is one entry of `refused`, its records uncounted): each is
    /// counted in exactly one of `evidence`, `refused` and `unresolved`.
    pub records: usize,
    pub evidence: usize,
    pub verified: usize,
    pub unverified: Vec<Unverified>,
    pub refused: Vec<Refusal>,
    pub unresolved: Vec<Unresolved>,
    /// Entries of the captures' own `unresolved` lists.
    pub capture_unresolved: Vec<Unresolved>,
    /// What the store holds that may be a capture but could not be read
    /// as one (see [`Files::unread`]). Any voids every closure.
    pub unread: usize,
    /// Hidden folders holding a capture not yet published (see
    /// [`Files::unpublished`]). Never read; any voids every closure.
    pub unpublished: usize,
    /// Evidence records a listed collector signed (`integrity:
    /// "collector-sshsig"`).
    pub signed: usize,
    /// Every capture that carries a signature, and what it came to.
    pub signatures: Vec<SignatureNote>,
    /// Every part of every kind that has domains, with how many map
    /// objects it holds; `domain` null counts those in no domain.
    pub domains: Vec<DomainCount>,
    /// Every asset and claim whose records disagree.
    pub contradictions: Vec<Contradiction>,
    /// Evidence kinds closed, and the declared ones left open with why.
    pub closed: Vec<Closed>,
    pub not_closed: Vec<NotClosed>,
    /// The SHA-256 of the snapshot written with this log, set by whoever
    /// writes the pair, so a reader can tell the two belong together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot_sha256: Option<String>,
}

impl Log {
    /// A log of `captures` captures, none read yet.
    fn empty(captures: usize, unread: usize, unpublished: usize) -> Log {
        Log {
            format: LOG_FORMAT.to_string(),
            integrity: INTEGRITY.to_string(),
            captures,
            records: 0,
            evidence: 0,
            verified: 0,
            unverified: Vec::new(),
            refused: Vec::new(),
            unresolved: Vec::new(),
            capture_unresolved: Vec::new(),
            unread,
            unpublished,
            signed: 0,
            signatures: Vec::new(),
            domains: Vec::new(),
            contradictions: Vec::new(),
            closed: Vec::new(),
            not_closed: Vec::new(),
            snapshot_sha256: None,
        }
    }
}

/// The attributes of every evidence kind, and their types.
const EVIDENCE_ATTRS: [(&str, &str); 17] = [
    ("claim", "sym"),
    ("holds", "bool"),
    ("value", "sym"),
    ("method", "sym"),
    ("collected_at", "int"),
    ("verified", "bool"),
    ("integrity", "sym"),
    ("raw_sha256", "sym"),
    ("collector", "sym"),
    ("step", "sym"),
    ("capture", "sym"),
    ("file", "sym"),
    ("asserted_by", "sym"),
    ("collector_account", "sym"),
    ("document", "sym"),
    ("document_sha256", "sym"),
    ("signed_by", "sym"),
];

/// The map side: which objects exist, their kinds, and which kinds are
/// relations (evidence may not be about an edge).
pub(crate) struct MapIndex<'m> {
    kind_of: BTreeMap<&'m str, &'m str>,
    relation: BTreeSet<&'m str>,
    /// The schema's kinds that are not relations.
    entity_kinds: BTreeSet<&'m str>,
    objects: &'m [Json],
    /// Each entity's part of its kind (`assemble_domain`).
    part: Partition,
}

impl<'m> MapIndex<'m> {
    fn new(snap: &'m Json) -> Result<MapIndex<'m>, String> {
        let kinds = snap
            .pointer("/schema/kinds")
            .and_then(Json::as_object)
            .ok_or("the snapshot has no schema.kinds")?;
        let relation: BTreeSet<&str> = kinds
            .iter()
            .filter(|(_, d)| d.get("from").is_some())
            .map(|(k, _)| k.as_str())
            .collect();
        let objects = snap
            .get("objects")
            .and_then(Json::as_array)
            .ok_or("the snapshot has no objects")?;
        let mut kind_of = BTreeMap::new();
        for o in objects {
            if let (Some(id), Some(k)) = (o["id"].as_str(), o["kind"].as_str()) {
                kind_of.insert(id, k);
            }
        }
        let entity_kinds = kinds
            .keys()
            .map(String::as_str)
            .filter(|k| !relation.contains(k))
            .collect();
        Ok(MapIndex {
            kind_of,
            relation,
            entity_kinds,
            objects,
            part: Partition::default(),
        })
    }

    /// Place every entity in its part of its kind.
    fn partition(&mut self, domains: &BTreeMap<String, DomainDecl>) -> Result<(), String> {
        self.part = Partition::new(domains, self.objects, &self.entity_kinds)?;
        Ok(())
    }

    /// An entity's part of its kind: the kind, or `kind@domain`.
    fn scope(&self, id: &str) -> &str {
        self.part.scope(id).unwrap_or(self.kind_of[id])
    }

    /// The one entity whose attribute `attr` is the symbol `value`: `Ok`
    /// with its id, or `Err` with how many matched.
    fn resolve(&self, attr: &str, value: &str) -> Result<&'m str, usize> {
        let hits: Vec<&str> = self
            .objects
            .iter()
            .filter(|o| o["attrs"][attr].as_str() == Some(value))
            .filter_map(|o| o["id"].as_str())
            .filter(|id| {
                self.kind_of
                    .get(id)
                    .is_some_and(|k| !self.relation.contains(k))
            })
            .collect();
        match hits.as_slice() {
            [one] => Ok(one),
            _ => Err(hits.len()),
        }
    }

    /// An entity id, or how many entities it names (0).
    pub(crate) fn entity(&self, id: &str) -> Result<&'m str, usize> {
        match self.kind_of.get_key_value(id) {
            Some((id, k)) if !self.relation.contains(k) => Ok(id),
            _ => Err(0),
        }
    }
}

/// A file name a record may name: relative to its capture's folder, inside
/// it, and plain.
pub fn safe_name(name: &str) -> Result<(), String> {
    let bad = name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || name
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..");
    if bad {
        return Err(format!(
            "the file name {name:?} is not a plain path inside the capture"
        ));
    }
    Ok(())
}

/// Words that mark a value or a file name as a credential. Lower case;
/// matched against the lower-cased text.
const SECRET_WORDS: [&str; 9] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "private key",
    "private_key",
    "-----begin",
];

/// Whether `text` holds a marker word of a credential.
fn has_secret_word(text: &str) -> bool {
    let lower = text.to_lowercase();
    SECRET_WORDS.iter().any(|w| lower.contains(w))
}

/// The maximal runs of characters satisfying `ok`.
fn runs(text: &str, ok: fn(char) -> bool) -> impl Iterator<Item = &str> {
    text.split(move |c: char| !ok(c)).filter(|r| !r.is_empty())
}

/// Whether `text` looks like a credential: a marker word, a long run of
/// base64 mixing digits with upper- and lower-case letters (20 bytes of
/// base64 is 28 characters; a name in snake_case is not a key), or a run of
/// 40 or more hex digits. A credential in evidence would be copied into every
/// snapshot, report and export made from it.
pub fn looks_secret(text: &str) -> bool {
    let b64 = |c: char| c.is_ascii_alphanumeric() || "+/=_-".contains(c);
    let mixed = |r: &str| {
        r.chars().count() >= 28
            && r.chars().any(|c| c.is_ascii_digit())
            && r.chars().any(|c| c.is_ascii_uppercase())
            && r.chars().any(|c| c.is_ascii_lowercase())
    };
    has_secret_word(text)
        || runs(text, b64).any(mixed)
        || runs(text, |c| c.is_ascii_hexdigit()).any(|r| r.len() >= 40)
}

/// A file name that suggests key material: a marker word, or a key file's
/// usual name.
fn secret_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    has_secret_word(name)
        || [
            "clave",
            "llave",
            ".pem",
            ".p12",
            ".pfx",
            ".key",
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

/// `value` in `form`, or why not.
fn check_form(form: Form, value: &str) -> Result<(), String> {
    let n = value.chars().count();
    let ok = match form {
        Form::None => false,
        Form::Decimal => {
            !value.is_empty()
                && value.len() <= 18
                && value.bytes().all(|b| b.is_ascii_digit())
                && (value == "0" || !value.starts_with('0'))
        }
        Form::Token => {
            (1..=128).contains(&n) && !value.chars().any(|c| c.is_whitespace() || c.is_control())
        }
        Form::Text => {
            (1..=256).contains(&n) && !value.chars().any(char::is_control) && value.trim() == value
        }
        Form::Node => !value.is_empty(),
    };
    if !ok || nfc(value) != value {
        return Err(format!("its value is not in the claim's form ({form:?})"));
    }
    Ok(())
}

/// Seconds since the epoch for an RFC 3339 timestamp in UTC
/// (`2026-12-07T10:31:00Z`, optionally with fractional seconds, which are
/// dropped, or with `+00:00`). Any other offset is refused: a capture's
/// times are UTC.
pub fn parse_utc(s: &str) -> Result<i64, String> {
    let err = || format!("{s:?} is not an RFC 3339 time in UTC");
    let (body, rest) = s.split_at_checked(19).ok_or_else(err)?;
    let rest = match rest.strip_prefix('.') {
        Some(r) => {
            let digits = r.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return Err(err());
            }
            &r[digits..]
        }
        None => rest,
    };
    if rest != "Z" && rest != "+00:00" {
        return Err(err());
    }
    let b = body.as_bytes();
    let shape = b.len() == 19
        && [4, 7].iter().all(|&i| b[i] == b'-')
        && b[10] == b'T'
        && [13, 16].iter().all(|&i| b[i] == b':')
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|&i| b[i].is_ascii_digit());
    if !shape {
        return Err(err());
    }
    let num = |a: usize, z: usize| body[a..z].parse::<i64>().map_err(|_| err());
    let (y, mo, d, h, mi, se) = (
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
        num(17, 19)?,
    );
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&mo)
        || d < 1
        || d > days_in[(mo - 1) as usize]
        || h > 23
        || mi > 59
        || se > 59
    {
        return Err(err());
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + h * 3_600 + mi * 60 + se)
}

/// What the log says in place of a text that looks like a credential.
pub const WITHHELD: &str = "(withheld: it looks like a credential)";

/// `text` for the log, or [`WITHHELD`]. Every reason and every looked-up
/// value passes through here, since a reason may quote what a record said.
pub fn shown(text: String) -> String {
    if looks_secret(&text) {
        WITHHELD.to_string()
    } else {
        text
    }
}

/// A deserialisation error, without the value serde may quote
/// (`invalid type: string "…"`): only a missing or unknown field is named.
fn parse_error(e: &serde_json::Error) -> String {
    let m = e.to_string();
    if m.starts_with("missing field") || m.starts_with("unknown field") {
        m
    } else {
        "a field has the wrong type".to_string()
    }
}

/// A capture-level default, overridden by the record.
fn pick<'a>(record: &'a Option<String>, default: &'a Option<String>) -> Option<&'a str> {
    record.as_deref().or(default.as_deref())
}

/// One record, checked and resolved: the evidence object, or why not.
enum Outcome {
    Evidence(Json, Option<String>),
    Refused(String),
    Unresolved(String, usize),
}

struct Ctx<'a, 'm> {
    map: &'a MapIndex<'m>,
    claims: &'a Claims,
    source_kind: &'a str,
    files: &'a dyn Files,
    label: &'a str,
    /// Why the capture's own `manifest.json` does not verify, if it does not.
    manifest_problem: Option<String>,
    /// The SHA-256 of the capture's own `manifest.json`.
    manifest_sha256: String,
    /// The capture's signature, checked, if it has one.
    signature: Option<crate::assemble_sig::Signature>,
}

/// Resolve `asset`/`asset_ref` (or `value`/`value_ref`): exactly one of the
/// two, naming exactly one entity.
pub(crate) fn resolve_one(
    map: &MapIndex,
    direct: &Option<String>,
    by_ref: &Option<BTreeMap<String, String>>,
    what: &str,
) -> Result<Result<String, (String, usize)>, String> {
    match (direct, by_ref) {
        (Some(id), None) => Ok(map
            .entity(id)
            .map(str::to_string)
            .map_err(|n| (format!("{what}={id}"), n))),
        (None, Some(r)) if r.len() == 1 => {
            let (attr, v) = r.iter().next().expect("one entry");
            if looks_secret(v) {
                return Err(format!("its {what}_ref looks like a credential"));
            }
            Ok(map
                .resolve(attr, v)
                .map(str::to_string)
                .map_err(|n| (format!("{attr}={v}"), n)))
        }
        (None, Some(_)) => Err(format!("its {what}_ref must name exactly one property")),
        (Some(_), Some(_)) => Err(format!("it names both {what} and {what}_ref")),
        (None, None) => Err(format!("it names no {what}")),
    }
}

impl Ctx<'_, '_> {
    fn record(&self, cap: &CaptureIn, i: usize, raw: &Json) -> Outcome {
        let r: RecordIn = match serde_json::from_value(raw.clone()) {
            Ok(r) => r,
            Err(e) => return Outcome::Refused(format!("it is not a record: {}", parse_error(&e))),
        };
        match self.checked(cap, i, &r) {
            Ok(o) => o,
            Err(e) => Outcome::Refused(e),
        }
    }

    fn checked(&self, cap: &CaptureIn, i: usize, r: &RecordIn) -> Result<Outcome, String> {
        safe_name(&r.file)?;
        if secret_file(&r.file) || looks_secret(&r.file) {
            return Err("its file's name suggests key material".to_string());
        }
        let decl = self
            .claims
            .claims
            .get(&r.claim)
            .ok_or_else(|| format!("its claim {:?} is not registered", r.claim))?;
        if r.value.as_deref().is_some_and(looks_secret) {
            return Err("its value looks like a credential".to_string());
        }
        let value = self.value(decl.value, r)?;
        let value = match value {
            Ok(v) => v,
            Err((what, n)) => return Ok(Outcome::Unresolved(what, n)),
        };
        let asset = match resolve_one(self.map, &r.asset, &r.asset_ref, "asset")? {
            Ok(a) => a,
            Err((what, n)) => return Ok(Outcome::Unresolved(what, n)),
        };
        let p = match self.provenance(cap, r)? {
            Ok(p) => p,
            Err((what, n)) => return Ok(Outcome::Unresolved(what, n)),
        };
        let source = pick(&r.source, &cap.source).ok_or("it names no source")?;
        if self.map.kind_of.get(source) != Some(&self.source_kind) {
            return Err(format!(
                "its source {source:?} is not a {} object",
                self.source_kind
            ));
        }
        let method = pick(&r.method, &cap.method).ok_or("it states no method")?;
        if !METHODS.contains(&method) {
            return Err(format!("its method {method:?} is not one of {METHODS:?}"));
        }
        let at = parse_utc(
            pick(&r.collected_at, &cap.collected_at).ok_or("it states no collected_at")?,
        )?;
        let collector = pick(&r.collector, &cap.collector);
        for (name, v) in [("collector", collector), ("step", r.step.as_deref())] {
            if v.is_some_and(|v| check_form(Form::Text, v).is_err() || looks_secret(v)) {
                return Err(format!("its {name} is not plain text"));
            }
        }
        if nfc(&r.claim) != r.claim {
            return Err("its claim is not in NFC".to_string());
        }
        let (verified, why, sha) = self.integrity(&r.file);
        let verified = verified && p.doc_why.is_none();
        let signed_by = self.signed_by(verified, source, r, sha.as_deref(), p.doc_sha.as_deref());
        let why = why.or(p.doc_why);
        let integrity = if signed_by.is_some() {
            crate::assemble_sig::SIGNED
        } else {
            INTEGRITY
        };
        let id = format!("evidence:{}/{i}", self.label);
        let kind = evidence_kind(self.map.scope(&asset), &r.claim);
        let attrs = json!({
            "claim": r.claim, "holds": r.holds, "value": value, "method": method,
            "collected_at": at, "verified": verified, "integrity": integrity,
            "raw_sha256": sha, "collector": collector, "step": r.step,
            "capture": self.label, "file": r.file,
            "asserted_by": p.asserted_by, "collector_account": p.account,
            "document": r.document, "document_sha256": p.doc_sha,
            "signed_by": signed_by,
        });
        let mut obj = json!({"id": id, "kind": kind, "from": source, "to": asset, "attrs": attrs});
        if p.asserted_by.as_deref() == Some(UNKNOWN) {
            // Unknown, not absent: the kernel then counts it as possibly
            // any asserter, so it never makes two sources out of one.
            if let Some(a) = obj["attrs"].as_object_mut() {
                a.remove("asserted_by");
            }
        }
        Ok(Outcome::Evidence(obj, why))
    }

    /// The record's value in its claim's form, resolved for a node claim.
    fn value(
        &self,
        form: Form,
        r: &RecordIn,
    ) -> Result<Result<Option<String>, (String, usize)>, String> {
        match form {
            Form::None => {
                if r.value.is_some() || r.value_ref.is_some() {
                    return Err("its claim takes no value".to_string());
                }
                Ok(Ok(None))
            }
            Form::Node => Ok(resolve_one(self.map, &r.value, &r.value_ref, "value")?.map(Some)),
            _ => {
                if r.value_ref.is_some() {
                    return Err("only a node claim takes a value_ref".to_string());
                }
                let v = r.value.as_deref().ok_or("its claim needs a value")?;
                check_form(form, v)?;
                Ok(Ok(Some(v.to_string())))
            }
        }
    }

    /// Who asserted the record, the account it was read through, and
    /// whether its document verifies (`assemble_provenance`).
    fn provenance(&self, cap: &CaptureIn, r: &RecordIn) -> Result<Resolved<Provenance>, String> {
        let m = self.map;
        let asserted_by = party(
            m,
            &r.asserted_by,
            &r.asserted_by_ref,
            &cap.asserted_by,
            "asserted_by",
        )?;
        let account = party(
            m,
            &r.collector_account,
            &r.collector_account_ref,
            &cap.collector_account,
            "collector_account",
        )?;
        let (asserted_by, account) = match (asserted_by, account) {
            (Ok(a), Ok(c)) => (a, c),
            (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
        };
        let (doc_why, doc_sha) = match &r.document {
            Some(d) => {
                safe_name(d)?;
                if secret_file(d) || looks_secret(d) {
                    return Err("its document's name suggests key material".to_string());
                }
                let (_, why, sha) = self.integrity(d);
                (why, sha)
            }
            None => (None, None),
        };
        Ok(Ok(Provenance {
            asserted_by,
            account,
            doc_why,
            doc_sha,
        }))
    }

    /// The collector whose signature vouches for a verified record: its
    /// source, its file, its capture's `manifest.json` and its document,
    /// each at the hash it was verified at.
    fn signed_by(
        &self,
        verified: bool,
        source: &str,
        r: &RecordIn,
        sha: Option<&str>,
        doc_sha: Option<&str>,
    ) -> Option<String> {
        let sig = self.signature.as_ref().filter(|_| verified)?;
        let mut files = vec![
            (r.file.as_str(), sha?),
            ("manifest.json", self.manifest_sha256.as_str()),
        ];
        if let Some(d) = &r.document {
            files.push((d.as_str(), doc_sha?));
        }
        sig.vouches(source, &files).map(str::to_string)
    }

    /// Whether the record's file verifies, why not, and the listed hash.
    fn integrity(&self, file: &str) -> (bool, Option<String>, Option<String>) {
        let st = self.files.state(self.label, file);
        let listed = match &st.listed {
            Listed::Once(h) => Some(h.clone()),
            _ => None,
        };
        let why = match (&st.listed, &st.actual) {
            (Listed::No, _) => Some(format!("{file} is listed in no manifest")),
            (Listed::Conflict, _) => Some(format!("manifests disagree on {file}'s hash")),
            (Listed::Unreadable, _) => Some(format!("a manifest over {file} cannot be read")),
            (_, Actual::Missing) => Some(format!("{file} is missing")),
            (_, Actual::NotRegular) => Some(format!("{file} is not a regular file")),
            (_, Actual::InOtherCapture) => Some(format!("{file} is in another capture's folder")),
            (Listed::Once(l), Actual::Sha256(a)) if l != a => {
                Some(format!("{file} no longer hashes to its listed value"))
            }
            _ => None,
        };
        let why = why.or_else(|| self.manifest_problem.clone());
        // A hash is recorded only for a file it was checked against.
        let listed = listed.filter(|_| why.is_none());
        (why.is_none(), why, listed)
    }
}

/// The lower-case hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Why a capture's `manifest.json` does not verify, if it does not. The
/// bytes compared are the ones parsed, never a second read of the file, so
/// the records assembled are the records that verified.
fn manifest_problem(files: &dyn Files, label: &str, bytes: &[u8]) -> Option<String> {
    match files.state(label, "manifest.json").listed {
        Listed::Once(l) if l == sha256_hex(bytes) => None,
        Listed::Once(_) => Some("manifest.json no longer hashes to its listed value".to_string()),
        Listed::Conflict => Some("manifests disagree on manifest.json's hash".to_string()),
        Listed::No => Some("manifest.json is listed in no manifest".to_string()),
        Listed::Unreadable => Some("a manifest over manifest.json cannot be read".to_string()),
    }
}

/// Add every capture's evidence to `snapshot` (a snapshot's JSON form),
/// with the closure claims its captures support (`assemble_close`). The
/// source kind names the map's kind for sources (`source` in the documented
/// model); `map_sha256` names the snapshot's bytes, recorded on every
/// closure's basis. An `Err` means nothing could be assembled; a record's
/// problem is reported in the log, never as an `Err`. No collector list is
/// given, so a signature is logged as unchecked and signs nothing.
pub fn assemble(
    snapshot: &Json,
    claims: &Claims,
    source_kind: &str,
    captures: &[Capture],
    files: &dyn Files,
    map_sha256: &str,
) -> Result<(Json, Log), String> {
    assemble_signed(
        snapshot,
        claims,
        source_kind,
        captures,
        files,
        map_sha256,
        None,
    )
}

/// [`assemble`], checking each capture's signature against `collectors`
/// (`assemble_sig`).
pub fn assemble_signed(
    snapshot: &Json,
    claims: &Claims,
    source_kind: &str,
    captures: &[Capture],
    files: &dyn Files,
    map_sha256: &str,
    collectors: Option<&crate::assemble_sig::Collectors>,
) -> Result<(Json, Log), String> {
    check_claims(claims)?;
    let mut map = MapIndex::new(snapshot)?;
    map.partition(&claims.domains)?;
    let instant = snapshot
        .get("instant")
        .and_then(Json::as_i64)
        .ok_or("the snapshot has no integer instant")?;
    let mut a = Assembly {
        map: &map,
        claims,
        source_kind,
        files,
        collectors,
        copied: BTreeSet::new(),
        log: Log::empty(captures.len(), files.unread(), files.unpublished()),
        added: Vec::new(),
        facts: Vec::new(),
        readings: Vec::new(),
    };
    // A signed manifest.json in two captures is one reading copied: a
    // reading's own date makes a second one's bytes differ.
    let mut seen = BTreeSet::new();
    a.copied = captures
        .iter()
        .map(|c| sha256_hex(c.manifest))
        .filter(|h| !seen.insert(h.clone()))
        .collect();
    let mut labels = BTreeSet::new();
    for c in captures {
        // A label is a store-relative path, its parts joined by the `/` the
        // store adds: a part is a name, and the join is not a credential.
        if c.label.split('/').any(looks_secret) {
            a.withheld_label(c);
            continue;
        }
        if !labels.insert(c.label) {
            return Err(format!("the capture label {:?} is used twice", c.label));
        }
        a.capture(c);
    }
    let in_scope = map.part.in_scope();
    a.log.domains = map.part.counts();
    let max_age = claims
        .claims
        .iter()
        .filter_map(|(k, d)| d.max_age.map(|m| (k.clone(), m)))
        .collect();
    let scope = Scope {
        instant,
        map_sha256,
        in_scope: &in_scope,
        max_age: &max_age,
        unread: a.log.unread,
        unpublished: a.log.unpublished,
    };
    let closing = closures(&scope, &a.facts, &a.readings);
    a.log.contradictions = contradictions(&a.added, &claims.many_valued());
    // Every part of a kind that has domains is declared for every claim,
    // read or not: a family (`crate::family`) reaches the parts the
    // snapshot declares, and must not skip one nobody read.
    let parts: Vec<Pair> = map
        .part
        .parts()
        .into_iter()
        .flat_map(|p| claims.claims.keys().map(move |c| (p.clone(), c.clone())))
        .collect();
    let snapshot = with_evidence(
        snapshot,
        source_kind,
        a.added,
        &a.readings,
        &closing,
        &parts,
    )?;
    a.log.closed = closing.closed;
    a.log.not_closed = closing.not_closed;
    Ok((snapshot, a.log))
}

/// The registry is usable: its format, claim names that can be part of a
/// kind name, and positive ages.
fn check_claims(claims: &Claims) -> Result<(), String> {
    if claims.format != CLAIMS_FORMAT {
        return Err(format!(
            "the claim registry's format is not {CLAIMS_FORMAT}"
        ));
    }
    for (name, d) in &claims.claims {
        if !plain_name(name) {
            return Err(format!(
                "the claim name {name:?} is not lower-case letters, digits and _"
            ));
        }
        if d.max_age.is_some_and(|m| m <= 0) {
            return Err(format!(
                "the claim {name:?} has a max_age that is not positive"
            ));
        }
        if d.values == Values::Many && d.value == Form::None {
            return Err(format!(
                "the claim {name:?} has no value, so it cannot have many"
            ));
        }
    }
    check_domains(&claims.domains)
}

/// A name that can be part of a kind name: lower-case letters, digits and
/// `_`, starting with a letter, at most 64 bytes.
pub(crate) fn plain_name(name: &str) -> bool {
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Why a record that became evidence is not clean.
const UNVERIFIED: &str = "is not verified";

/// A record's date, its own or its capture's, if it can be read.
fn record_time(cap: &CaptureIn, raw: &Json) -> Option<i64> {
    let text = match raw.get("collected_at") {
        None | Some(Json::Null) => cap.collected_at.as_deref()?,
        Some(v) => v.as_str()?,
    };
    parse_utc(text).ok()
}

/// The work of one assembly, capture by capture.
struct Assembly<'a, 'm> {
    map: &'a MapIndex<'m>,
    claims: &'a Claims,
    source_kind: &'a str,
    files: &'a dyn Files,
    collectors: Option<&'a crate::assemble_sig::Collectors>,
    /// The hashes of manifest.json files that more than one capture holds.
    copied: BTreeSet<String>,
    log: Log,
    added: Vec<Json>,
    facts: Vec<CaptureFacts>,
    readings: Vec<Reading>,
}

impl Assembly<'_, '_> {
    fn refuse(&mut self, label: &str, record: Option<usize>, reason: String) {
        self.log.refused.push(Refusal {
            capture: label.to_string(),
            record,
            reason: shown(reason),
        });
    }

    /// Read one capture's manifest.json, or refuse it whole.
    fn parse(&mut self, c: &Capture) -> Option<CaptureIn> {
        let parsed = std::str::from_utf8(c.manifest)
            .map_err(|e| e.to_string())
            .and_then(strict_json)
            .and_then(|v| serde_json::from_value::<CaptureIn>(v).map_err(|e| parse_error(&e)));
        match parsed {
            Err(e) => self.refuse(
                c.label,
                None,
                format!("manifest.json is not a capture: {e}"),
            ),
            Ok(cap) if cap.format != CAPTURE_FORMAT => self.refuse(
                c.label,
                None,
                format!("manifest.json's format is not {CAPTURE_FORMAT}"),
            ),
            Ok(cap) => return Some(cap),
        }
        None
    }

    /// A capture's signature, checked, and noted in the log. A signed
    /// manifest.json that another capture also holds is a copy, and its
    /// signature vouches for neither.
    fn signature(&mut self, c: &Capture) -> Option<crate::assemble_sig::Signature> {
        use crate::assemble_sig::{check, Signature};
        let label = c.label;
        let (sums, sig) = self.files.signature(label)?;
        let mut checked = check(
            self.collectors,
            &sums,
            sig.as_deref().map_err(String::as_str),
        );
        if matches!(checked, Signature::Signed { .. })
            && self.copied.contains(&sha256_hex(c.manifest))
        {
            checked = Signature::Refused(
                "its manifest.json is also another capture's: a signed reading is one capture"
                    .to_string(),
            );
        }
        let (status, signed_by, reason) = match &checked {
            Signature::Signed { by, .. } => ("signed", Some(by.clone()), None),
            Signature::Unchecked => (
                "unchecked",
                None,
                Some("no collector list was given to check it".to_string()),
            ),
            Signature::Refused(why) => ("refused", None, Some(shown(why.clone()))),
        };
        self.log.signatures.push(SignatureNote {
            capture: label.to_string(),
            status: status.to_string(),
            signed_by,
            reason,
        });
        Some(checked)
    }

    /// A capture whose label looks like a credential: refused whole, its
    /// label withheld everywhere, and, like any capture refused whole, it
    /// may hold a later record of any pair.
    fn withheld_label(&mut self, c: &Capture) {
        self.log.refused.push(Refusal {
            capture: WITHHELD.to_string(),
            record: None,
            reason: "its label looks like a credential".to_string(),
        });
        self.facts.push(CaptureFacts {
            label: WITHHELD.to_string(),
            at: None,
            complete_for: BTreeSet::new(),
            unclean: Some("it was refused whole".to_string()),
            manifest_sha256: sha256_hex(c.manifest),
            trouble: Trouble::Unknown,
        });
    }

    fn capture(&mut self, c: &Capture) {
        // Checked first, so a signature that does not hold is noted even on
        // a capture refused whole.
        let signature = self.signature(c);
        let Some(cap) = self.parse(c) else {
            self.facts.push(CaptureFacts {
                label: c.label.to_string(),
                at: None,
                complete_for: BTreeSet::new(),
                unclean: Some("it was refused whole".to_string()),
                manifest_sha256: sha256_hex(c.manifest),
                trouble: Trouble::Unknown,
            });
            return;
        };
        let mut trouble = Trouble::None;
        for u in &cap.unresolved {
            self.log.capture_unresolved.push(Unresolved {
                capture: c.label.to_string(),
                record: None,
                what: shown(u.to_string()),
                matches: 0,
            });
        }
        let ctx = Ctx {
            map: self.map,
            claims: self.claims,
            source_kind: self.source_kind,
            files: self.files,
            label: c.label,
            manifest_problem: manifest_problem(self.files, c.label, c.manifest),
            manifest_sha256: sha256_hex(c.manifest),
            signature,
        };
        let mut unclean = ctx.manifest_problem.clone();
        let problems = self.files.problems(c.label);
        if problems > 0 {
            unclean.get_or_insert(format!(
                "{problems} file(s) in its folder do not match its manifests"
            ));
        }
        if !cap.unresolved.is_empty() {
            unclean.get_or_insert("it lists ids it could not parse".to_string());
            trouble.add(record_time(&cap, &Json::Null));
        }
        for (i, raw) in cap.records.iter().enumerate() {
            if let Some(why) = self.record(&ctx, &cap, i, raw) {
                if why != UNVERIFIED {
                    trouble.add(record_time(&cap, raw));
                }
                unclean.get_or_insert(format!("record {i} {why}"));
            }
        }
        let refused = self.log.refused.len();
        let (at, complete_for) = self.declared(c.label, &cap);
        if self.log.refused.len() > refused {
            trouble.add(at);
        }
        self.facts.push(CaptureFacts {
            label: c.label.to_string(),
            at,
            complete_for,
            unclean,
            manifest_sha256: sha256_hex(c.manifest),
            trouble,
        });
    }

    /// One record into the log; why it is not verified evidence, if it is not.
    fn record(&mut self, ctx: &Ctx, cap: &CaptureIn, i: usize, raw: &Json) -> Option<&'static str> {
        self.log.records += 1;
        match ctx.record(cap, i, raw) {
            Outcome::Evidence(obj, why) => {
                self.log.evidence += 1;
                let a = &obj["attrs"];
                let to = obj["to"].as_str().unwrap_or_default();
                self.readings.push(Reading {
                    pair: (
                        self.map.scope(to).to_string(),
                        a["claim"].as_str().unwrap_or_default().to_string(),
                    ),
                    asset: to.to_string(),
                    at: a["collected_at"].as_i64().unwrap_or_default(),
                    capture: ctx.label.to_string(),
                    verified: why.is_none(),
                });
                let unverified = why.is_some();
                if a["integrity"] == crate::assemble_sig::SIGNED {
                    self.log.signed += 1;
                }
                match why {
                    None => self.log.verified += 1,
                    Some(reason) => self.log.unverified.push(Unverified {
                        id: obj["id"].as_str().unwrap_or_default().to_string(),
                        reason,
                    }),
                }
                self.added.push(obj);
                unverified.then_some(UNVERIFIED)
            }
            Outcome::Refused(reason) => {
                self.refuse(ctx.label, Some(i), reason);
                Some("was refused")
            }
            Outcome::Unresolved(what, matches) => {
                self.log.unresolved.push(Unresolved {
                    capture: ctx.label.to_string(),
                    record: Some(i),
                    what: shown(what),
                    matches,
                });
                Some("is unresolved")
            }
        }
    }

    /// The capture's own time, and the pairs it declares complete. A
    /// declaration naming an unregistered claim or a kind the map does not
    /// have, or made without the capture's own `collected_at`, is refused
    /// whole: the capture then closes nothing.
    fn declared(&mut self, label: &str, cap: &CaptureIn) -> (Option<i64>, BTreeSet<Pair>) {
        let at = cap.collected_at.as_deref().and_then(|t| parse_utc(t).ok());
        if cap.complete_for.is_empty() {
            return (at, BTreeSet::new());
        }
        let mut pairs = BTreeSet::new();
        for d in &cap.complete_for {
            let parts = self.map.part.over(&d.over, &self.map.entity_kinds);
            let why = if !self.claims.claims.contains_key(&d.claim) {
                Some(format!(
                    "its complete_for names the unregistered claim {:?}",
                    d.claim
                ))
            } else if parts.is_none() {
                Some(format!(
                    "its complete_for names {:?}, neither an entity kind of the map nor a domain",
                    d.over
                ))
            } else if at.is_none() {
                Some("its complete_for needs the capture's own collected_at".to_string())
            } else {
                None
            };
            if let Some(why) = why {
                self.refuse(label, None, why);
                return (at, BTreeSet::new());
            }
            for part in parts.into_iter().flatten() {
                pairs.insert((part, d.claim.clone()));
            }
        }
        (at, pairs)
    }
}

/// `snapshot` with `evidence` added, an evidence kind declared for each
/// (asset kind, claim) it is about or a capture declared complete, and the
/// closures made.
fn with_evidence(
    snapshot: &Json,
    source_kind: &str,
    evidence: Vec<Json>,
    readings: &[Reading],
    closing: &Closures,
    parts: &[Pair],
) -> Result<Json, String> {
    let mut out = snapshot.clone();
    let kinds = out
        .pointer_mut("/schema/kinds")
        .and_then(Json::as_object_mut)
        .ok_or("the snapshot has no schema.kinds")?;
    if !kinds.contains_key(source_kind) {
        return Err(format!(
            "the snapshot declares no source kind {source_kind:?}"
        ));
    }
    let attrs = |list: &[(&str, &str)]| -> Map<String, Json> {
        list.iter()
            .map(|(k, t)| (k.to_string(), json!(t)))
            .collect()
    };
    let pairs: BTreeSet<&Pair> = readings
        .iter()
        .map(|r| &r.pair)
        .chain(&closing.declared)
        .chain(parts)
        .collect();
    let mut new_kinds: Vec<(String, Json)> = pairs
        .into_iter()
        .map(|(part, claim)| {
            // A part (`kind@domain`) is of its kind; no entity kind's own
            // name holds `@` (`Partition::new`).
            let asset = part.split_once('@').map_or(part.as_str(), |(k, _)| k);
            let decl = json!({"from": source_kind, "to": asset, "attrs": attrs(&EVIDENCE_ATTRS)});
            (evidence_kind(part, claim), decl)
        })
        .collect();
    if !closing.checks.is_empty() {
        new_kinds.push((
            CHECK_KIND.to_string(),
            json!({"attrs": attrs(&CHECK_ATTRS)}),
        ));
    }
    for (kind, decl) in new_kinds {
        if kinds.contains_key(&kind) {
            return Err(format!("the snapshot already declares the kind {kind:?}"));
        }
        kinds.insert(kind, decl);
    }
    let objects = out
        .get_mut("objects")
        .and_then(Json::as_array_mut)
        .ok_or("the snapshot has no objects")?;
    let ids: BTreeSet<&str> = objects.iter().filter_map(|o| o["id"].as_str()).collect();
    if let Some(clash) = evidence
        .iter()
        .chain(&closing.checks)
        .find(|e| ids.contains(e["id"].as_str().unwrap_or_default()))
    {
        return Err(format!(
            "an assembled id is already a map object's: {}",
            clash["id"]
        ));
    }
    objects.extend(evidence);
    objects.extend(closing.checks.iter().cloned());
    let closed = out
        .as_object_mut()
        .ok_or("the snapshot is not an object")?
        .entry("closed")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or("the snapshot's closed is not a list")?;
    closed.extend(closing.claims.iter().cloned());
    Ok(out)
}
