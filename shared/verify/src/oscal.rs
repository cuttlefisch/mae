//! A report exported in the shape of OSCAL assessment results, version
//! 1.1.3 (ADR-123 D8), so verdicts can travel to tools that read that
//! format.
//!
//! What the export says, and what it does not:
//! - One finding per requirement decided, targeting the requirement's id as
//!   an objective. Its state is `satisfied` **only** for a pass the kernel
//!   checked; a fail, an unknown, a refusal and a requirement that is not
//!   machine-checkable are all `not-satisfied`, with the verdict itself in a
//!   `verdict` property, so a reader that looks only at the state never
//!   reads "not shown to fail" as "holds". A vacuous pass is `satisfied` and
//!   carries `vacuous = true`.
//! - One observation per requirement the prover actually examined (a pass,
//!   a fail or an unknown), with method `TEST`, collected at the snapshot's
//!   instant. A refusal and a requirement with no formula observed nothing,
//!   so they get no observation.
//! - No assessment plan exists: `import-ap` names the catalogue by its
//!   SHA-256 and says so. The snapshot, the catalogue and the report's own
//!   SHA-256 are properties of the result, so the export can be tied back
//!   to inputs anyone can re-decide. `report-sha256` is the SHA-256 of the
//!   report file `mae-verify run` writes for the same inputs.
//! - Every UUID is name-based (version 5) over those hashes, so the same
//!   inputs always export the same document, and a different report never
//!   shares a document UUID with it.
//!
//! Certificates are not copied: they are in the report, which the
//! `report-sha256` property names. Free text (blockers, closure claims)
//! goes in `remarks`, never in a property, because a property value must be
//! one line with no surrounding whitespace.

use serde_json::{json, Map, Value as Json};
use sha1::{Digest as _, Sha1};
use sha2::Sha256;

use crate::report::{Catalogue, Report, Result1, Verdict};

/// The OSCAL version the export conforms to.
pub const OSCAL_VERSION: &str = "1.1.3";
/// The namespace of every property the export adds.
pub const PROP_NS: &str = "urn:mae:verify";

/// RFC 9562's namespace for URLs.
const NAMESPACE_URL: [u8; 16] = [
    0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8,
];

/// A name-based UUID, version 5 (SHA-1), as RFC 9562 section 5.5 defines it.
pub fn uuid_v5(namespace: &[u8; 16], name: &[u8]) -> [u8; 16] {
    let mut h = Sha1::new();
    h.update(namespace);
    h.update(name);
    let digest = h.finalize();
    let mut b = [0u8; 16];
    b.copy_from_slice(&digest[..16]);
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    b
}

/// The hyphenated, lower-case text form of a UUID.
pub fn uuid_text(b: &[u8; 16]) -> String {
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// The SHA-256 of some text, as lower-case hex.
pub fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// An OSCAL token restricted to ASCII: a letter or `_`, then letters,
/// digits, `.`, `-` or `_`. OSCAL's own pattern admits any Unicode letter,
/// which needs general-category tables the standard library does not have;
/// ASCII is the subset checked exactly, so nothing exported can fail it.
pub fn is_token(s: &str) -> bool {
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// OSCAL's string type: not empty, no whitespace at either end, and (since
/// its pattern's `.` stops at a line end) one line.
pub fn is_oscal_string(s: &str) -> bool {
    // ECMAScript's `\s`, which the schema's pattern uses, also matches
    // U+FEFF; Rust's `is_whitespace` does not.
    let ws = |c: char| c.is_whitespace() || c == '\u{feff}';
    let line_end = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    match (s.chars().next(), s.chars().last()) {
        (Some(a), Some(z)) => !ws(a) && !ws(z) && !s.chars().any(line_end),
        _ => false,
    }
}

/// Seconds since the epoch, UTC, as an OSCAL date-time. OSCAL's pattern
/// accepts the years 1900 to 2999 only; any other instant is refused.
pub fn date_time(instant: i64) -> Result<String, String> {
    let days = instant.div_euclid(86_400);
    let secs = instant.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    if !(1900..=2999).contains(&y) {
        return Err(format!(
            "the instant {instant} falls in the year {y}; OSCAL dates run from 1900 to 2999"
        ));
    }
    Ok(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    ))
}

/// The proleptic Gregorian date of a day count from 1970-01-01 (Howard
/// Hinnant's `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// What the export is tied to.
pub struct Inputs<'a> {
    pub report: &'a Report,
    pub catalogue: &'a Catalogue,
    /// The SHA-256 of the snapshot text decided.
    pub snapshot_sha256: &'a str,
    /// The SHA-256 of the catalogue text decided.
    pub catalogue_sha256: &'a str,
}

fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Pass => "pass",
        Verdict::Fail => "fail",
        Verdict::Unknown => "unknown",
        Verdict::Refused => "refused",
        Verdict::NotCheckable => "not-checkable",
    }
}

fn prop(name: &str, value: &str) -> Result<Json, String> {
    if !is_token(name) || !is_oscal_string(value) {
        return Err(format!(
            "the property {name:?} = {value:?} is not a valid OSCAL property"
        ));
    }
    Ok(json!({"name": name, "ns": PROP_NS, "value": value}))
}

struct Ids {
    ns: [u8; 16],
    doc: [u8; 16],
}

impl Ids {
    fn new(report_sha256: &str, inp: &Inputs) -> Ids {
        let ns = uuid_v5(&NAMESPACE_URL, PROP_NS.as_bytes());
        let name = format!(
            "assessment-results\n{report_sha256}\n{}\n{}",
            inp.snapshot_sha256, inp.catalogue_sha256
        );
        let doc = uuid_v5(&ns, name.as_bytes());
        Ids { ns, doc }
    }

    /// The UUID of the part `what` of requirement `id` (or of the document
    /// when `id` is empty). The id is the last field, so no two pairs share
    /// a name.
    fn of(&self, what: &str, id: &str) -> String {
        let mut name = self.doc.to_vec();
        name.extend_from_slice(format!("{what}\n{id}").as_bytes());
        uuid_text(&uuid_v5(&self.ns, &name))
    }
}

fn examined(v: Verdict) -> bool {
    matches!(v, Verdict::Pass | Verdict::Fail | Verdict::Unknown)
}

fn observation(r: &Result1, ids: &Ids, collected: &str) -> Result<Json, String> {
    let description = match r.verdict {
        Verdict::Pass => "The kernel accepted a certificate that the requirement holds.",
        Verdict::Fail => "The kernel accepted a certificate that the requirement does not hold.",
        _ => "The prover could neither show that the requirement holds nor that it does not.",
    };
    let mut props = vec![prop("verdict", verdict_name(r.verdict))?];
    if let Some(h) = &r.formula_sha256 {
        props.push(prop("formula-sha256", h)?);
    }
    if r.vacuous {
        props.push(prop("vacuous", "true")?);
    }
    let mut o = Map::new();
    o.insert("uuid".into(), json!(ids.of("observation", &r.id)));
    o.insert("title".into(), json!(r.id));
    o.insert("description".into(), json!(description));
    o.insert("props".into(), Json::Array(props));
    o.insert("methods".into(), json!(["TEST"]));
    o.insert("collected".into(), json!(collected));
    let mut remarks = Vec::new();
    if !r.closures.is_empty() {
        remarks.push(format!(
            "Closure claims relied on: {}.",
            r.closures.join(", ")
        ));
    }
    for b in &r.blockers {
        remarks.push(format!("Blocked by: {b}"));
    }
    if !remarks.is_empty() {
        o.insert("remarks".into(), json!(remarks.join("\n\n")));
    }
    Ok(Json::Object(o))
}

fn finding(r: &Result1, ids: &Ids, cat: &Catalogue) -> Result<Json, String> {
    let (state, reason) = match r.verdict {
        Verdict::Pass => ("satisfied", "pass"),
        Verdict::Fail => ("not-satisfied", "fail"),
        _ => ("not-satisfied", "other"),
    };
    let quote = cat
        .requirements
        .iter()
        .find(|q| q.id == r.id)
        .map(|q| q.quote.trim())
        .filter(|q| !q.is_empty());
    let mut props = vec![prop("verdict", verdict_name(r.verdict))?];
    if r.vacuous {
        props.push(prop("vacuous", "true")?);
    }
    for (name, id) in [
        ("refines", &r.refines),
        ("replaces", &r.replaces),
        ("replaced-by", &r.replaced_by),
        ("alternative-of", &r.alternative_of),
    ] {
        if let Some(id) = id {
            props.push(prop(name, id)?);
        }
    }
    for id in &r.any_of {
        props.push(prop("any-of", id)?);
    }
    let mut f = Map::new();
    f.insert("uuid".into(), json!(ids.of("finding", &r.id)));
    f.insert("title".into(), json!(r.id));
    f.insert(
        "description".into(),
        json!(quote.map_or_else(|| format!("Requirement {}.", r.id), str::to_string)),
    );
    f.insert("props".into(), Json::Array(props));
    f.insert(
        "target".into(),
        json!({
            "type": "objective-id",
            "target-id": r.id,
            "status": {"state": state, "reason": reason}
        }),
    );
    if examined(r.verdict) {
        f.insert(
            "related-observations".into(),
            json!([{"observation-uuid": ids.of("observation", &r.id)}]),
        );
    }
    Ok(Json::Object(f))
}

/// The result's properties: what it was decided from, and its counts.
fn result_props(inp: &Inputs, report_sha256: &str) -> Result<Vec<Json>, String> {
    let report = inp.report;
    let n = &report.counts;
    let mut props = vec![
        prop("report-format", &report.format)?,
        prop("report-sha256", report_sha256)?,
        prop("snapshot-sha256", inp.snapshot_sha256)?,
        prop("catalogue-sha256", inp.catalogue_sha256)?,
    ];
    if let Some(l) = &report.level {
        props.push(prop("level", l)?);
    }
    props.push(prop("kernels", &report.gate.kernels.join(" "))?);
    if let Some(h) = &report.gate.lean_checker_sha256 {
        props.push(prop("lean-checker-sha256", h)?);
    }
    for (name, k) in [
        ("pass-count", n.pass),
        ("fail-count", n.fail),
        ("unknown-count", n.unknown),
        ("refused-count", n.refused),
        ("not-checkable-count", n.not_checkable),
        ("not-applicable-count", n.not_applicable),
        ("replaced-count", n.replaced),
        ("alternative-count", n.alternatives),
        ("kernel-disagreement-count", n.kernel_disagreements),
    ] {
        props.push(prop(name, &k.to_string())?);
    }
    Ok(props)
}

/// The requirements decided, as the controls reviewed. With none, it names
/// none: `include-all` would claim every control of a plan that does not
/// exist.
fn selection(report: &Report) -> Json {
    if report.results.is_empty() {
        return json!({"description": "No requirement applied at the level decided."});
    }
    let controls: Vec<Json> = report
        .results
        .iter()
        .map(|r| json!({"control-id": r.id}))
        .collect();
    json!({"include-controls": controls})
}

/// The report as an OSCAL assessment-results document.
///
/// Refused when an id the export must use as an OSCAL token is not one (see
/// [`is_token`]), when the level is not an OSCAL string, or when the
/// instant falls outside the years OSCAL can state.
pub fn assessment_results(inp: &Inputs) -> Result<Json, String> {
    let report = inp.report;
    for r in &report.results {
        if !is_token(&r.id) {
            return Err(format!(
                "the requirement id {:?} is not an OSCAL token (an ASCII letter or `_`, then letters, digits, `.`, `-` or `_`)",
                r.id
            ));
        }
    }
    // The bytes of the report file `mae-verify run` writes, so `sha256sum`
    // on that file reproduces it.
    let report_text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())? + "\n";
    let report_sha256 = sha256_hex(&report_text);
    let ids = Ids::new(&report_sha256, inp);
    let when = date_time(report.instant)?;

    let props = result_props(inp, &report_sha256)?;
    let mut observations = Vec::new();
    let mut findings = Vec::new();
    for r in &report.results {
        if examined(r.verdict) {
            observations.push(observation(r, &ids, &when)?);
        }
        findings.push(finding(r, &ids, inp.catalogue)?);
    }
    let mut result = Map::new();
    result.insert("uuid".into(), json!(ids.of("result", "")));
    result.insert("title".into(), json!("Verdicts checked by the kernel"));
    result.insert(
        "description".into(),
        json!("One finding per requirement decided. A finding is satisfied only when the kernel accepted a certificate that the requirement holds; every other verdict is not-satisfied, and the verdict property says which."),
    );
    result.insert("start".into(), json!(when));
    result.insert("end".into(), json!(when));
    result.insert("props".into(), Json::Array(props));
    result.insert(
        "reviewed-controls".into(),
        json!({"control-selections": [selection(report)]}),
    );
    if !observations.is_empty() {
        result.insert("observations".into(), Json::Array(observations));
    }
    if !findings.is_empty() {
        result.insert("findings".into(), Json::Array(findings));
    }

    Ok(json!({"assessment-results": {
        "uuid": uuid_text(&ids.doc),
        "metadata": {
            "title": "Verified assessment results",
            "last-modified": when,
            "version": concat!("mae-verify ", env!("CARGO_PKG_VERSION")),
            "oscal-version": OSCAL_VERSION
        },
        "import-ap": {
            "href": format!("urn:mae:verify:catalogue:sha256:{}", inp.catalogue_sha256),
            "remarks": format!(
                "No OSCAL assessment plan was used. The requirements decided are those of the catalogue with this SHA-256, against the snapshot with SHA-256 {}.",
                inp.snapshot_sha256
            )
        },
        "results": [Json::Object(result)]
    }}))
}
