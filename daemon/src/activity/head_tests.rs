//! Signed heads (ADR-120 P2): what a head commits to, what a verifier accepts
//! under which key, what a kept head shows that the record's own heads cannot,
//! and when the writer signs.
//!
//! Every key here is freshly generated; no test reuses a fixed seed.

use std::io::Write;
use std::sync::{Arc, Mutex};

use mae_mcp::identity::{Identity, PublicKey};
use serde_json::Value;

use super::event::*;
use super::export::{self, Filter, Keys, Options};
use super::head::{self, Head, HeadLine, SignedHead, HEAD_SIG_DOMAIN, LINE_PREFIX};
use super::session::SessionKey;
use super::store::{ActivityDb, Entry};
use super::writer::{self, ActivityRecord, Signing, Sink, SINK_QUEUE_BATCHES};
use super::ActivitySettings;

const T0: i64 = 1_780_000_000_000_000;

fn key(id: &Identity) -> PublicKey {
    id.public()
}

/// An event of each chain in turn, with a kb that tells them apart.
fn event(i: usize) -> Event {
    let kind = if i.is_multiple_of(3) {
        EventKind::Upload
    } else {
        EventKind::Read
    };
    let mut ev = Event::new(kind, T0 + i as i64, Transport::Https);
    ev.kb_id = Some(format!("kb{}", i % 4));
    ev.principal.id = Some(format!("p{}", i % 2));
    ev
}

fn open(dir: &tempfile::TempDir) -> ActivityDb {
    ActivityDb::open(&dir.path().join(super::DB_FILE)).unwrap()
}

/// Append events `from..to`, one entry each, signing a head after the last
/// when `signer` is given.
fn append(db: &ActivityDb, from: usize, to: usize, signer: Option<&Identity>) {
    for i in from..to {
        let sign = (i + 1 == to).then_some(signer).flatten();
        db.append_signed(
            || vec![Entry::of(event(i))],
            sign.map(|s| (s, T0 + i as i64)),
        )
        .unwrap()
        .1
        .unwrap();
    }
}

fn export_text(db: &ActivityDb, filter: &Filter, daemon_key: Option<[u8; 32]>) -> String {
    let mut out = Vec::new();
    let opts = Options {
        daemon_key,
        ..Options::default()
    };
    export::export_with(db, filter, &opts, &mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn verify_text(text: &str, k: &PublicKey) -> Result<export::Verified, export::VerifyError> {
    export::verify_export(&mut text.as_bytes(), Some(Keys { key: k, kept: None }))
}

fn lines_of(text: &str) -> Vec<Value> {
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn b64(v: &Value) -> Vec<u8> {
    data_encoding::BASE64
        .decode(v.as_str().unwrap().as_bytes())
        .unwrap()
}

// --- the head --------------------------------------------------------------

/// A head is signed over exactly D7's bytes: the domain prefix, then the JCS
/// of `{format, gseq, long, short, signed_at}`; it opens under its key and
/// names both chains' tips and the global position.
#[test]
fn a_head_is_signed_and_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let id = Identity::generate("daemon");
    append(&db, 0, 7, Some(&id));
    let stored = db.latest_head().unwrap().expect("a head was signed");
    let (long, short) = db.tips().unwrap();
    let signed = SignedHead::open(&stored.canonical, &stored.sig, &key(&id)).unwrap();
    assert_eq!(signed.head.gseq, 7);
    assert_eq!(stored.gseq, 7);
    assert_eq!((&signed.head.long, &signed.head.short), (&long, &short));
    assert!(long.seq > 0 && short.seq > 0, "both chains are named");
    // The message is D7's, independently of the module's own helper.
    let mut msg = b"maeactivity-head-sig/v1\n".to_vec();
    msg.extend_from_slice(&stored.canonical);
    assert!(key(&id).verify(&msg, &stored.sig));
    assert_eq!(HEAD_SIG_DOMAIN, b"maeactivity-head-sig/v1\n");
    let v: Value = serde_json::from_slice(&stored.canonical).unwrap();
    let mut fields: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    fields.sort();
    assert_eq!(fields, ["format", "gseq", "long", "short", "signed_at"]);
    assert_eq!(v["format"], "maeactivity-head/v1");
    assert_eq!(v["short"]["seq"], short.seq);
    assert_eq!(v["short"]["entry_hash"], short.entry_hash.as_str());
    assert_eq!(v["long"]["entry_hash"], long.entry_hash.as_str());
    let stored_export = export_text(&db, &Filter::default(), Some(key(&id).to_bytes()));
    let verified = verify_text(&stored_export, &key(&id)).unwrap();
    assert_eq!((verified.heads, verified.last_head_gseq), (1, Some(7)));
}

/// A head whose bytes or signature changed does not open; a head whose
/// canonical bytes were rebuilt to drop a field does not either.
#[test]
fn a_forged_head_fails() {
    let id = Identity::generate("daemon");
    let head = Head {
        gseq: 9,
        long: super::store::Tip {
            seq: 4,
            entry_hash: "ab".repeat(32),
        },
        short: super::store::Tip {
            seq: 5,
            entry_hash: "cd".repeat(32),
        },
        signed_at: head::signed_at(T0),
    };
    let signed = head.sign(&id).unwrap();
    assert_eq!(
        SignedHead::open(&signed.canonical, &signed.sig, &key(&id))
            .unwrap()
            .head,
        head
    );
    for i in 0..signed.canonical.len() {
        let mut c = signed.canonical.clone();
        c[i] ^= 0x01;
        assert!(
            SignedHead::open(&c, &signed.sig, &key(&id)).is_err(),
            "byte {i}"
        );
    }
    let mut sig = signed.sig.clone();
    sig[17] ^= 0x80;
    assert!(SignedHead::open(&signed.canonical, &sig, &key(&id)).is_err());
    // Signed correctly, but not a whole head: without `short`.
    let mut v: Value = serde_json::from_slice(&signed.canonical).unwrap();
    v.as_object_mut().unwrap().remove("short");
    let partial = crate::review::chain::canonical(&v).unwrap();
    let sig = id.sign(&[HEAD_SIG_DOMAIN, &partial].concat());
    assert!(SignedHead::open(&partial, &sig, &key(&id)).is_err());
}

/// A head signed by another key is refused: in an export (whatever the
/// header claims) and as a kept line.
#[test]
fn a_head_signed_by_another_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let ours = Identity::generate("daemon");
    let theirs = Identity::generate("other");
    append(&db, 0, 5, Some(&theirs));
    // The header claims their key, which is never what verifies.
    let text = export_text(&db, &Filter::default(), Some(key(&theirs).to_bytes()));
    assert!(verify_text(&text, &key(&theirs)).is_ok());
    assert!(verify_text(&text, &key(&ours)).is_err());
    // The header claims ours, the heads are theirs.
    let text = export_text(&db, &Filter::default(), Some(key(&ours).to_bytes()));
    assert!(verify_text(&text, &key(&ours)).is_err());
    // No claim at all.
    let text = export_text(&db, &Filter::default(), None);
    assert!(verify_text(&text, &key(&ours)).is_err());
    assert!(export::verify_db(
        &db,
        Some(Keys {
            key: &key(&ours),
            kept: None
        })
    )
    .is_err());
    // A kept line under their key is refused, not skipped.
    let stored = db.latest_head().unwrap().unwrap();
    let signed = SignedHead::open(&stored.canonical, &stored.sig, &key(&theirs)).unwrap();
    let line = signed.lines(&[Chain::Long], &theirs).remove(0);
    assert!(HeadLine::open(&line, &key(&ours)).is_err());
    let kept = format!(
        "{}\n",
        signed.lines(&[Chain::Long, Chain::Short], &ours).join("\n")
    );
    let mixed = format!("{kept}{line}\n");
    assert!(head::read_kept(&kept, &key(&ours)).is_ok());
    assert!(head::read_kept(&mixed, &key(&ours)).is_err());
}

/// A chain rebuilt from a changed event, with every later hash recomputed,
/// passes the chain check alone and fails against the head signed over the
/// original.
#[test]
fn a_tampered_chain_fails_verify_against_its_signed_head() {
    let id = Identity::generate("daemon");
    let (real, forged) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (real_db, forged_db) = (open(&real), open(&forged));
    append(&real_db, 0, 8, Some(&id));
    // The same events but the fifth, as someone without the key would rebuild.
    for i in 0..8 {
        let mut ev = event(i);
        if i == 4 {
            ev.kb_id = Some("elsewhere".into());
        }
        forged_db.append(&[Entry::of(ev)]).unwrap();
    }
    let real_text = export_text(&real_db, &Filter::default(), None);
    let forged_text = export_text(&forged_db, &Filter::default(), None);
    let head_line = real_text
        .lines()
        .find(|l| l.contains("\"type\":\"head\""))
        .unwrap();
    let spliced = format!("{}\n{head_line}\n", forged_text.trim_end());
    // The chain alone cannot tell.
    assert!(export::verify_export(&mut spliced.as_bytes(), None).is_ok());
    assert!(verify_text(&real_text, &key(&id)).is_ok());
    let err = verify_text(&spliced, &key(&id)).unwrap_err();
    assert!(err.to_string().contains("gseq 8"), "{err}");
}

/// D7's honest limit, and the P2 test: a record rewritten and re-signed with
/// the right key passes `--key`, and fails `--against` a head kept before.
#[test]
fn a_rewritten_and_re_signed_record_passes_key_and_fails_against_a_kept_head() {
    let id = Identity::generate("daemon");
    let (real, forged) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (real_db, forged_db) = (open(&real), open(&forged));
    append(&real_db, 0, 6, Some(&id));
    let kept_text = kept_lines(&real_db, &id);
    for i in 0..6 {
        let mut ev = event(i);
        ev.principal.id = Some("someone else".into());
        forged_db.append(&[Entry::of(ev)]).unwrap();
    }
    forged_db
        .append_signed(Vec::new, Some((&id, T0 + 99)))
        .unwrap()
        .1
        .unwrap();
    let k = key(&id);
    let kept = head::read_kept(&kept_text, &k).unwrap();
    assert_eq!(kept.lines, 2);
    let text = export_text(&forged_db, &Filter::default(), Some(k.to_bytes()));
    assert!(
        verify_text(&text, &k).is_ok(),
        "re-signed with the right key"
    );
    let against = |text: &str| {
        export::verify_export(
            &mut text.as_bytes(),
            Some(Keys {
                key: &k,
                kept: Some(&kept),
            }),
        )
    };
    assert!(against(&text).is_err());
    assert!(export::verify_db(
        &forged_db,
        Some(Keys {
            key: &k,
            kept: Some(&kept)
        })
    )
    .is_err());
    let honest = export_text(&real_db, &Filter::default(), None);
    assert!(against(&honest).is_ok());
}

/// A restored older copy of the record verifies alone and fails against the
/// latest kept head; the live record passes it.
#[test]
fn a_restored_older_backup_fails_against_the_latest_kept_head() {
    let id = Identity::generate("daemon");
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    append(&db, 0, 4, Some(&id));
    let old = dir.path().join("older.db");
    db.connection()
        .execute(format!("VACUUM INTO '{}'", old.display()))
        .unwrap();
    append(&db, 4, 9, Some(&id));
    let k = key(&id);
    let kept = head::read_kept(&kept_lines(&db, &id), &k).unwrap();
    let restored = ActivityDb::open_read_only(&old).unwrap();
    let keys = |kept| Some(Keys { key: &k, kept });
    assert!(export::verify_db(&restored, keys(None)).is_ok());
    let err = export::verify_db(&restored, keys(Some(&kept))).unwrap_err();
    assert!(err.to_string().contains("kept head"), "{err}");
    assert!(export::verify_db(&db, keys(Some(&kept))).is_ok());
}

/// Both chains' lines of the latest head, as a collector would keep them.
fn kept_lines(db: &ActivityDb, id: &Identity) -> String {
    let stored = db.latest_head().unwrap().unwrap();
    let signed = SignedHead::open(&stored.canonical, &stored.sig, &key(id)).unwrap();
    let mut text = String::from("an unrelated log line\n");
    for l in signed.lines(&[Chain::Long, Chain::Short], id) {
        text.push_str(&l);
        text.push('\n');
    }
    text
}

// --- the head line (D13) -----------------------------------------------------

/// The line's pinned shape: its prefix, its fields, `at` in milliseconds and
/// `key_id` the key's SHA-256; one copied from the log verifies with
/// `--against`, and the same line with any one byte changed does not.
#[test]
fn a_head_line_from_the_log_verifies_and_one_with_a_byte_changed_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let id = Identity::generate("daemon");
    append(&db, 0, 5, Some(&id));
    let k = key(&id);
    let text = kept_lines(&db, &id);
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with(LINE_PREFIX))
        .collect();
    assert_eq!(lines.len(), 2);
    let (long, short) = db.tips().unwrap();
    for (line, (chain, tip)) in lines.iter().zip([("long", &long), ("short", &short)]) {
        let v: Value = serde_json::from_str(line).unwrap();
        let mut fields: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        fields.sort();
        assert_eq!(
            fields,
            [
                "at",
                "chain",
                "entry_hash",
                "key_id",
                "mae_activity_head",
                "seq",
                "sig"
            ]
        );
        assert_eq!(v["chain"], chain);
        assert_eq!(v["seq"], tip.seq);
        assert_eq!(v["entry_hash"], tip.entry_hash.as_str());
        assert_eq!(v["at"].as_str().unwrap().len(), 24, "milliseconds");
        use sha2::Digest;
        assert_eq!(
            v["key_id"],
            hex::encode(sha2::Sha256::digest(k.to_bytes())).as_str()
        );
        let read = HeadLine::open(line, &k).unwrap();
        assert_eq!((read.seq, &read.entry_hash), (tip.seq, &tip.entry_hash));
        for i in 0..line.len() {
            let mut b = line.as_bytes().to_vec();
            b[i] = if b[i] == b'1' { b'2' } else { b'1' };
            let Ok(changed) = String::from_utf8(b) else {
                continue;
            };
            assert!(HeadLine::open(&changed, &k).is_err(), "byte {i} of {line}");
        }
    }
    let kept = head::read_kept(&text, &k).unwrap();
    assert!(export::verify_db(
        &db,
        Some(Keys {
            key: &k,
            kept: Some(&kept)
        })
    )
    .is_ok());
    assert!(head::read_kept("no head lines here\n", &k).is_err());
}

/// A key is read from the `.pub` file the identity writes, from a bare
/// base64 file, or from the argument itself.
#[test]
fn a_key_is_read_from_its_pub_file_or_base64() {
    let dir = tempfile::tempdir().unwrap();
    let id = Identity::generate("daemon");
    id.save(dir.path()).unwrap();
    let pub_file = dir.path().join("id_ed25519.pub");
    let want = key(&id).to_bytes();
    let got = head::parse_key(pub_file.to_str().unwrap()).unwrap();
    assert_eq!(got.to_bytes(), want);
    assert_eq!(
        head::parse_key(&key(&id).encoded()).unwrap().to_bytes(),
        want
    );
    let bare = dir.path().join("bare");
    std::fs::write(&bare, format!("{}\n", key(&id).encoded())).unwrap();
    assert_eq!(
        head::parse_key(bare.to_str().unwrap()).unwrap().to_bytes(),
        want
    );
    assert!(head::parse_key("not a key").is_err());
}

// --- the export --------------------------------------------------------------

/// An export carries every head where it falls and ends at one; a filtered
/// export, whose omitted events are links only, still verifies against those
/// heads (the salted body hash, D7). Without its last head it does not.
#[test]
fn an_export_carries_the_heads_and_a_filtered_export_still_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let id = Identity::generate("daemon");
    append(&db, 0, 6, Some(&id));
    append(&db, 6, 13, Some(&id));
    append(&db, 13, 20, Some(&id));
    let k = key(&id);
    let filter = Filter {
        principal: Some("p1".into()),
        ..Filter::default()
    };
    let text = export_text(&db, &filter, Some(k.to_bytes()));
    let lines = lines_of(&text);
    let heads: Vec<&Value> = lines.iter().filter(|l| l["type"] == "head").collect();
    assert_eq!(heads.len(), 3);
    assert_eq!(lines.last().unwrap()["type"], "head", "a head last");
    assert!(lines.iter().any(|l| l["type"] == "omitted"));
    // Each head sits right after the event at its gseq.
    for (i, l) in lines.iter().enumerate() {
        if l["type"] == "head" {
            let h: Value = serde_json::from_slice(&b64(&l["canonical"])).unwrap();
            let link: Value = serde_json::from_slice(&b64(&lines[i - 1]["link"])).unwrap();
            assert_eq!(h["gseq"], link["gseq"]);
        }
    }
    assert_eq!(lines[0]["daemon_key"], k.encoded().as_str());
    let v = verify_text(&text, &k).unwrap();
    assert_eq!((v.heads, v.last_head_gseq, v.last_gseq), (3, Some(20), 20));
    // A head moved off its position fails.
    let mut moved: Vec<String> = text.lines().map(str::to_string).collect();
    let at = moved
        .iter()
        .position(|l| l.contains("\"type\":\"head\""))
        .unwrap();
    moved.swap(at, at + 1);
    assert!(verify_text(&moved.join("\n"), &k).is_err());
    // Without its last head, the tail is the chain's word only: refused.
    let cut: Vec<&str> = text.lines().collect();
    let cut = cut[..cut.len() - 1].join("\n");
    assert!(verify_text(&cut, &k).is_err());
    // An export ending before the latest events, at the head given.
    let mut out = Vec::new();
    let opts = Options {
        through: Some(13),
        ..Options::default()
    };
    export::export_with(&db, &Filter::default(), &opts, &mut out).unwrap();
    let v = verify_text(std::str::from_utf8(&out).unwrap(), &k).unwrap();
    assert_eq!((v.last_gseq, v.heads), (13, 2));
    // `--no-proof` carries no heads.
    let mut out = Vec::new();
    let opts = Options {
        no_proof: true,
        ..Options::default()
    };
    export::export_with(&db, &Filter::default(), &opts, &mut out).unwrap();
    assert!(!String::from_utf8(out).unwrap().contains("\"head\""));
}

// --- the writer ----------------------------------------------------------------

/// A sink a test can read back.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

fn settings(interval: u64) -> ActivitySettings {
    ActivitySettings {
        enabled: true,
        commit_timeout_ms: 60_000,
        head_interval_secs: interval,
        ..ActivitySettings::default()
    }
}

fn read_entry() -> Entry {
    Entry::of(Event::new(
        EventKind::Read,
        super::now_us(),
        Transport::Https,
    ))
}

fn start(
    path: &std::path::Path,
    interval: u64,
    id: Option<&Arc<Identity>>,
    lines: &Captured,
) -> Arc<ActivityRecord> {
    ActivityRecord::start_with(
        path,
        settings(interval),
        SessionKey::generate(),
        None,
        SINK_QUEUE_BATCHES,
        id.map(|id| Signing {
            identity: Arc::clone(id),
            lines: Box::new(lines.clone()) as Sink,
        }),
    )
}

/// D7 and D13's cadence with an interval nothing reaches: a head with both
/// chains' lines on the first batch and at shutdown, none between, and none
/// on a tick with nothing new. The record verifies under the key and against
/// the lines it printed.
#[tokio::test]
async fn the_writer_signs_at_start_and_at_shutdown_and_not_within_the_interval() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let id = Arc::new(Identity::generate("daemon"));
    let lines = Captured::default();
    let rec = start(&path, 3600, Some(&id), &lines);
    for _ in 0..5 {
        rec.commit(read_entry()).await.unwrap();
    }
    rec.tick();
    rec.commit(read_entry()).await.unwrap();
    assert!(rec.status().last_head_age_s.is_some());
    let mut stop = Event::daemon(EventKind::DaemonStop, super::now_us());
    stop.detail = serde_json::json!({});
    rec.shutdown(stop).await;
    let db = ActivityDb::open_read_only(&path).unwrap();
    let heads = db.heads_between(1, u64::MAX >> 2).unwrap();
    assert_eq!(heads.len(), 2, "one at the first batch, one at shutdown");
    assert_eq!(heads[0].gseq, 1);
    assert_eq!(heads[1].gseq, db.last_gseq().unwrap());
    let text = lines.text();
    let printed: Vec<HeadLine> = text
        .lines()
        .map(|l| HeadLine::open(l, &key(&id)).unwrap())
        .collect();
    assert_eq!(printed.len(), 4, "both chains, at start and at shutdown");
    let k = key(&id);
    let kept = head::read_kept(&text, &k).unwrap();
    let keys = Some(Keys {
        key: &k,
        kept: Some(&kept),
    });
    let v = export::verify_db(&db, keys).unwrap();
    assert_eq!(v.last_head_gseq, Some(v.last_gseq));
}

/// Past the interval a batch is signed, and a tick signs only a chain that
/// advanced: each head line names a chain that moved since the last line.
#[tokio::test]
async fn past_the_interval_each_batch_and_tick_signs_only_what_advanced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let id = Arc::new(Identity::generate("daemon"));
    let lines = Captured::default();
    let rec = start(&path, 3600, Some(&id), &lines);
    rec.commit(read_entry()).await.unwrap();
    rec.set_head_due_for_test();
    rec.commit(read_entry()).await.unwrap();
    // A tick alone, with nothing new since the last head: taken by the
    // writer as its own batch before the next commit is sent.
    rec.set_head_due_for_test();
    rec.tick();
    for _ in 0..2400 {
        if !rec.head_due_pending() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert!(!rec.head_due_pending(), "the writer took the tick");
    rec.commit(read_entry()).await.unwrap();
    let db = ActivityDb::open_read_only(&path).unwrap();
    let heads = db.heads_between(1, 100).unwrap();
    assert_eq!(
        heads.iter().map(|h| h.gseq).collect::<Vec<_>>(),
        [1, 2],
        "the idle tick signed nothing"
    );
    let printed: Vec<HeadLine> = lines
        .text()
        .lines()
        .map(|l| HeadLine::open(l, &key(&id)).unwrap())
        .collect();
    let chains: Vec<&str> = printed.iter().map(|l| l.chain.as_str()).collect();
    assert_eq!(chains, ["long", "short", "short"]);
}

/// The interval is a setting: D11's default is 10 seconds (CloudTrail's
/// hourly digest is the precedent; D7 accepts one interval plus a batch as
/// the window the chain alone protects), and zero is refused, since a zero
/// tick would sign on every batch and stall the tick task.
#[test]
fn the_head_interval_is_a_setting_with_a_pinned_default() {
    assert_eq!(ActivitySettings::default().head_interval_secs, 10);
    let parsed: ActivitySettings = toml::from_str("enabled = true").unwrap();
    assert_eq!(parsed.head_interval_secs, 10);
    let parsed: ActivitySettings = toml::from_str("head_interval_secs = 30").unwrap();
    assert_eq!(parsed.head_interval_secs, 30);
    let zero = ActivitySettings {
        head_interval_secs: 0,
        ..ActivitySettings::default()
    };
    assert_eq!(zero.problems().len(), 1);
    let s = 1_000_000;
    assert!(writer::head_due(T0, None, 10, false), "the first batch");
    assert!(!writer::head_due(T0 + 10 * s - 1, Some(T0), 10, false));
    assert!(writer::head_due(T0 + 10 * s, Some(T0), 10, false));
    assert!(!writer::head_due(T0 + 29 * s, Some(T0), 30, false));
    assert!(writer::head_due(T0 + 1, Some(T0), 10, true), "at shutdown");
}

/// With no key the record still records every event, as P1 did, and signs
/// nothing; a verifier given a key refuses it as unsigned.
#[tokio::test]
async fn a_daemon_with_no_key_records_and_signs_no_head() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let lines = Captured::default();
    let rec = start(&path, 3600, None, &lines);
    for _ in 0..3 {
        rec.commit(read_entry()).await.unwrap();
    }
    assert_eq!(rec.status().last_head_age_s, None);
    rec.shutdown(Event::daemon(EventKind::DaemonStop, super::now_us()))
        .await;
    let db = ActivityDb::open_read_only(&path).unwrap();
    assert_eq!(db.last_gseq().unwrap(), 4);
    assert!(db.heads_between(1, 100).unwrap().is_empty());
    assert!(lines.text().is_empty());
    assert!(
        export::verify_db(&db, None).is_ok(),
        "the chain still holds"
    );
    let k = key(&Identity::generate("daemon"));
    let err = export::verify_db(
        &db,
        Some(Keys {
            key: &k,
            kept: None,
        }),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no signed head"), "{err}");
    let refused = Err(err);
    assert_eq!(export::exit_code(&refused, true), export::NOT_VERIFIED);
}

// --- what a head's failure or absence does ---------------------------------------

/// A head is derived from the events, so a head that cannot be stored (here
/// SQLite refusing every insert into `heads`, as a full disk or a damaged
/// table would) never fails or delays them: each batch commits its events and
/// its request is answered, the record stays healthy, and the failure is
/// counted. A failed head leaves one due, so the next batch, unforced, tries
/// again and, the fault cleared, signs over everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_head_that_cannot_be_stored_never_fails_the_events() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let id = Arc::new(Identity::generate("daemon"));
    let lines = Captured::default();
    // A batch that waited on its head would be refused at this timeout.
    let settings = ActivitySettings {
        commit_timeout_ms: 5_000,
        ..settings(3600)
    };
    let rec = ActivityRecord::start_with(
        &path,
        settings,
        SessionKey::generate(),
        None,
        SINK_QUEUE_BATCHES,
        Some(Signing {
            identity: Arc::clone(&id),
            lines: Box::new(lines.clone()) as Sink,
        }),
    );
    rec.commit(read_entry()).await.unwrap();
    let saboteur = ActivityDb::open(&path).unwrap();
    saboteur
        .connection()
        .execute(
            "CREATE TRIGGER fail BEFORE INSERT ON heads \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
        )
        .unwrap();
    for _ in 0..3 {
        rec.set_head_due_for_test();
        rec.commit(read_entry())
            .await
            .expect("the events commit without their head");
    }
    let s = rec.status();
    assert!(s.healthy);
    assert_eq!((s.heads_failed, s.unavailable_total), (3, 0));
    let db = ActivityDb::open_read_only(&path).unwrap();
    assert_eq!(db.last_gseq().unwrap(), 4, "every event is in the record");
    assert_eq!(db.latest_head().unwrap().unwrap().gseq, 1);
    saboteur.connection().execute("DROP TRIGGER fail").unwrap();
    rec.commit(read_entry()).await.unwrap();
    assert_eq!(db.latest_head().unwrap().unwrap().gseq, 5, "signed again");
    assert_eq!(rec.status().heads_failed, 3);
    let k = key(&id);
    let v = export::verify_db(
        &db,
        Some(Keys {
            key: &k,
            kept: None,
        }),
    )
    .unwrap();
    assert_eq!(v.last_head_gseq, Some(v.last_gseq));
}

/// What the status says of a batch is settled before its request is
/// answered: a caller that reads the status once its commit returns sees that
/// batch's head, signed or failed. The writer pauses after each answer here,
/// so anything left until after it is what the caller misses. Kills a writer
/// that answers first and counts afterwards (CI saw 2 failed heads of 3).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_status_counts_a_batchs_head_before_its_request_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::DB_FILE);
    let id = Arc::new(Identity::generate("daemon"));
    let rec = ActivityRecord::start_with(
        &path,
        settings(3600),
        SessionKey::generate(),
        None,
        SINK_QUEUE_BATCHES,
        Some(Signing {
            identity: Arc::clone(&id),
            lines: Box::new(Captured::default()) as Sink,
        }),
    );
    rec.commit(read_entry()).await.unwrap();
    let signed_at = rec.status().last_head_age_s;
    assert!(signed_at.is_some(), "the first batch signs a head");
    rec.pause_after_answer_for_test(300);
    let saboteur = ActivityDb::open(&path).unwrap();
    saboteur
        .connection()
        .execute(
            "CREATE TRIGGER fail BEFORE INSERT ON heads \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
        )
        .unwrap();
    for n in 1..=3 {
        rec.set_head_due_for_test();
        rec.commit(read_entry()).await.unwrap();
        assert_eq!(
            rec.status().heads_failed,
            n,
            "the head of batch {n} is counted when it is answered"
        );
    }
}

/// The heads are append-only, as the events are (D3): an `UPDATE` or a
/// `DELETE` of a head is refused, so no stray path removes the heads after a
/// point and leaves the events past it to the chain's word alone. A head may
/// go only where D9 lets events go: once both chains' anchors have passed it.
#[test]
fn the_heads_are_append_only() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let id = Identity::generate("daemon");
    append(&db, 0, 3, Some(&id));
    append(&db, 3, 6, Some(&id));
    let c = db.connection();
    let gseqs = |db: &ActivityDb| -> Vec<u64> {
        db.heads_between(1, 100)
            .unwrap()
            .iter()
            .map(|h| h.gseq)
            .collect()
    };
    assert!(c.execute("DELETE FROM heads WHERE gseq = 6").is_err());
    assert!(c.execute("DELETE FROM heads").is_err());
    assert!(c
        .execute("UPDATE heads SET sig = X'00' WHERE gseq = 3")
        .is_err());
    assert!(c
        .execute("UPDATE heads SET gseq = 7 WHERE gseq = 6")
        .is_err());
    assert_eq!(gseqs(&db), [3, 6]);
    let anchor = |chain: &str, gseq: u64| {
        c.execute(format!(
            "INSERT OR REPLACE INTO anchors VALUES ('{chain}', 1, {gseq}, '{}', {gseq})",
            "0".repeat(64)
        ))
        .unwrap()
    };
    // One chain's anchor past it is not enough: the head names both.
    anchor("long", 4);
    assert!(c.execute("DELETE FROM heads WHERE gseq = 3").is_err());
    anchor("short", 3);
    c.execute("DELETE FROM heads WHERE gseq = 3").unwrap();
    assert!(c.execute("DELETE FROM heads WHERE gseq = 6").is_err());
    assert_eq!(gseqs(&db), [6]);
}

/// `event(i)` at `at_us`.
fn event_at(i: usize, at_us: i64) -> Event {
    let mut ev = event(i);
    ev.at_us = at_us;
    ev
}

/// D7 accepts the events after the latest head, on the chain's word alone,
/// for one interval and a batch. Past twice the interval, by the events' own
/// times or by the verifier's clock, the stored record is not verified: that
/// tail is what deleting the heads after a point and rewriting the events
/// past it would leave, with no key. A tail within it passes, and so does an
/// old head with nothing after it (an idle daemon).
#[test]
fn an_unsigned_tail_past_twice_the_interval_is_not_verified() {
    const S: i64 = 1_000_000;
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    let id = Identity::generate("daemon");
    let k = key(&id);
    let keys = Some(Keys {
        key: &k,
        kept: None,
    });
    let within = |now_us: i64| {
        let w = export::Window {
            interval_secs: 10,
            now_us,
        };
        export::verify_db_within(&db, keys, w)
    };
    append(&db, 0, 4, Some(&id));
    for (i, at) in [(4, T0 + 5 * S), (5, T0 + 15 * S)] {
        db.append(&[Entry::of(event_at(i, at))]).unwrap();
    }
    let v = within(T0 + 19 * S).expect("a tail within twice the interval");
    assert_eq!((v.last_head_gseq, v.last_gseq), (Some(4), 6));
    assert_eq!(export::exit_code(&Ok(v), true), export::VERIFIED);
    let late = within(T0 + 21 * S);
    assert!(
        matches!(
            late,
            Err(export::VerifyError::UnsignedTail {
                after_gseq: 4,
                to_gseq: 6,
                ..
            })
        ),
        "the verifier's clock: {late:?}"
    );
    assert_eq!(export::exit_code(&late, true), export::NOT_VERIFIED);
    // The events' own times, with a clock that has not got there.
    db.append(&[Entry::of(event_at(6, T0 + 30 * S))]).unwrap();
    let spread = within(T0 + 19 * S);
    assert!(
        matches!(spread, Err(export::VerifyError::UnsignedTail { .. })),
        "{spread:?}"
    );
    // Chain only, without a key: not a failure, and not verified.
    let w = export::Window {
        interval_secs: 10,
        now_us: T0 + 99 * S,
    };
    let chain_only = export::verify_db_within(&db, None, w);
    assert!(chain_only.is_ok());
    assert_eq!(export::exit_code(&chain_only, false), export::NOT_VERIFIED);
    // A head over the tail, then a year of nothing: an idle record passes.
    db.append_signed(Vec::new, Some((&id, T0 + 31 * S)))
        .unwrap()
        .1
        .unwrap();
    assert!(within(T0 + 365 * 86_400 * S).is_ok());
    // A head deleted past the guard (the trigger dropped, as only someone
    // writing the file can) leaves the tail after the one before it.
    let c = db.connection();
    c.execute("DROP TRIGGER heads_no_delete").unwrap();
    c.execute("DELETE FROM heads WHERE gseq = 7").unwrap();
    assert!(matches!(
        within(T0 + 32 * S),
        Err(export::VerifyError::UnsignedTail { after_gseq: 4, .. })
    ));
}

/// The verdict's exit codes: 0 verified, 1 a failure, 3 not verified (no
/// key, or an unsigned tail); 2 is the command's usage error.
#[test]
fn verify_exit_codes_tell_a_failure_from_no_verdict() {
    use export::{exit_code, VerifyError as E};
    let ok = Ok(export::Verified::default());
    assert_eq!(
        (
            export::VERIFIED,
            export::VERIFY_FAILED,
            export::VERIFY_USAGE
        ),
        (0, 1, 2)
    );
    assert_eq!(export::NOT_VERIFIED, 3);
    assert_eq!(exit_code(&ok, true), 0);
    assert_eq!(exit_code(&ok, false), 3);
    let tail = E::UnsignedTail {
        after_gseq: 1,
        to_gseq: 2,
        why: String::new(),
    };
    assert_eq!(exit_code(&Err(tail), true), 3);
    for e in [
        E::At {
            gseq: 1,
            why: String::new(),
        },
        E::Missing { from: 1, to: 2 },
        E::File(String::new()),
    ] {
        assert_eq!(exit_code(&Err(e.clone()), true), 1, "{e}");
        assert_eq!(exit_code(&Err(e), false), 1);
    }
}

/// A failure always wins over "not verified": a stored record with an
/// unsigned tail (no head at all) that also ends before a kept head is
/// rolled back or truncated, exit 1, never 3.
#[test]
fn a_kept_head_past_the_record_fails_even_with_an_unsigned_tail() {
    let id = Identity::generate("daemon");
    let k = key(&id);
    let dir = tempfile::tempdir().unwrap();
    let long = open(&dir);
    append(&long, 0, 9, Some(&id));
    let kept = head::read_kept(&kept_lines(&long, &id), &k).unwrap();
    let short_dir = tempfile::tempdir().unwrap();
    let short = open(&short_dir);
    append(&short, 0, 4, None);
    let keys = |kept| Some(Keys { key: &k, kept });
    // Without the kept head the tail alone is not verified.
    let alone = export::verify_db(&short, keys(None));
    assert!(matches!(
        alone,
        Err(export::VerifyError::UnsignedTail { .. })
    ));
    assert_eq!(export::exit_code(&alone, true), export::NOT_VERIFIED);
    let r = export::verify_db(&short, keys(Some(&kept)));
    assert!(matches!(r, Err(export::VerifyError::File(_))), "{r:?}");
    assert_eq!(export::exit_code(&r, true), export::VERIFY_FAILED);
}

/// A keyed export ends at a fresh head (D8). Two heads, then the file cut:
/// the last head and the last event gone leaves a tail with no head after it.
fn cut_export(text: &str, drop_from: impl Fn(usize, &[Value]) -> bool) -> String {
    let lines = lines_of(text);
    let mut kept: Vec<Value> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !drop_from(*i, &lines))
        .map(|(_, l)| l.clone())
        .collect();
    // Even the header's `to_gseq` rewritten to the new end: only the heads
    // can show the cut.
    let last = kept
        .iter()
        .filter(|l| l["type"] == "event" || l["type"] == "omitted")
        .count() as u64;
    kept[0]["to_gseq"] = Value::from(last);
    kept.iter()
        .map(|l| serde_json::to_string(l).unwrap() + "\n")
        .collect()
}

#[test]
fn a_keyed_export_cut_after_its_last_head_fails() {
    let id = Identity::generate("daemon");
    let k = key(&id);
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    append(&db, 0, 4, Some(&id));
    append(&db, 4, 8, Some(&id));
    let text = export_text(&db, &Filter::default(), Some(k.to_bytes()));
    assert!(verify_text(&text, &k).is_ok());
    let n = lines_of(&text).len();
    // The last head line and the last event line removed: events after the
    // previous head, with no head over them.
    let cut = cut_export(&text, |i, _| i + 1 == n || i + 2 == n);
    let r = verify_text(&cut, &k);
    assert!(matches!(r, Err(export::VerifyError::File(_))), "{r:?}");
    assert_eq!(export::exit_code(&r, true), export::VERIFY_FAILED);
    // Every head line removed.
    let bare = cut_export(&text, |i, l| l[i]["type"] == "head");
    let r = verify_text(&bare, &k);
    assert!(matches!(r, Err(export::VerifyError::File(_))), "{r:?}");
    assert_eq!(export::exit_code(&r, true), export::VERIFY_FAILED);
}

/// An export written without a key carries no claim to end at a head: cut,
/// and verified with --key, it is not verified (3), not a failure.
#[test]
fn an_unkeyed_export_cut_after_its_last_head_is_not_verified() {
    let id = Identity::generate("daemon");
    let k = key(&id);
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir);
    append(&db, 0, 4, Some(&id));
    append(&db, 4, 8, Some(&id));
    let text = export_text(&db, &Filter::default(), None);
    let n = lines_of(&text).len();
    let cut = cut_export(&text, |i, _| i + 1 == n || i + 2 == n);
    let r = verify_text(&cut, &k);
    assert!(
        matches!(r, Err(export::VerifyError::UnsignedTail { .. })),
        "{r:?}"
    );
    assert_eq!(export::exit_code(&r, true), export::NOT_VERIFIED);
    let bare = cut_export(&text, |i, l| l[i]["type"] == "head");
    let r = verify_text(&bare, &k);
    assert_eq!(export::exit_code(&r, true), export::NOT_VERIFIED, "{r:?}");
}
