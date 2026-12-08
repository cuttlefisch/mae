//! Collector signatures: what a forger tries, and what a real `ssh-keygen`
//! signature does.

use std::path::PathBuf;

use serde_json::{json, Value as Json};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{HashAlg, LineEnding, PrivateKey};

use crate::assemble::{sha256_hex, Claims, Log};
use crate::assemble_fs::assemble_stores;
use crate::assemble_sig::{Collectors, NAMESPACE, SIGNED, SIG_FILE};

/// A key made from `seed`: a fresh key per seed, never a hand-picked one.
fn key(seed: u8) -> PrivateKey {
    let mut s = [0u8; 32];
    for (i, b) in s.iter_mut().enumerate() {
        *b = seed.wrapping_mul(31).wrapping_add(i as u8 * 7 + 1);
    }
    PrivateKey::from(Ed25519Keypair::from_seed(&s))
}

fn public(k: &PrivateKey) -> String {
    k.public_key().to_openssh().unwrap()
}

fn sign(k: &PrivateKey, namespace: &str, msg: &[u8]) -> String {
    k.sign(namespace, HashAlg::Sha512, msg)
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap()
}

fn list(entries: &[(&str, &PrivateKey, &[&str])]) -> Collectors {
    let collectors: serde_json::Map<String, Json> = entries
        .iter()
        .map(|(n, k, s)| (n.to_string(), json!({"key": public(k), "sources": s})))
        .collect();
    Collectors::parse(
        &json!({"format": "maeverify-collectors/1", "collectors": collectors}).to_string(),
    )
    .unwrap()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("mae-verify-sig-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const MAP: &str = r#"{"format": "maeverify/1", "instant": 1796700000,
  "schema": {"kinds": {"vm": {"attrs": {"moref": "sym"}}, "source": {"attrs": {"name": "sym"}}}},
  "closed": [],
  "objects": [
    {"id": "vm:a", "kind": "vm", "attrs": {"moref": "vm-1"}},
    {"id": "src:vc", "kind": "source", "attrs": {"name": "vc"}},
    {"id": "src:other", "kind": "source", "attrs": {"name": "other"}}
  ]}"#;

fn claims() -> Claims {
    serde_json::from_value(
        json!({"format": "maeverify-claims/1", "claims": {"version": {"value": "text"}}}),
    )
    .unwrap()
}

/// A store `store` with one capture `read-1` from `src:vc`, one record
/// about `out.txt` read out of the document `doc.txt`, its own `SHA256SUMS`
/// listing all three files, signed by `signer` in `namespace`.
struct Fixture {
    root: PathBuf,
    cap: PathBuf,
}

impl Fixture {
    fn new(name: &str, signer: &PrivateKey, namespace: &str) -> Fixture {
        let root = dir(name).join("store");
        let cap = root.join("read-1");
        std::fs::create_dir_all(&cap).unwrap();
        let manifest = json!({
            "format": "maeverify-capture/1", "source": "src:vc", "method": "observed",
            "collected_at": "2026-12-07T10:31:00Z",
            "records": [{"file": "out.txt", "document": "doc.txt", "asset_ref": {"moref": "vm-1"}, "claim": "version", "value": "8.0", "holds": true}]
        })
        .to_string();
        std::fs::write(cap.join("manifest.json"), &manifest).unwrap();
        std::fs::write(cap.join("out.txt"), b"version 8.0").unwrap();
        std::fs::write(cap.join("doc.txt"), b"release notes: 8.0").unwrap();
        let f = Fixture { root, cap };
        f.write_sums(&["manifest.json", "out.txt", "doc.txt"]);
        f.sign_with(signer, namespace);
        f
    }

    fn write_sums(&self, files: &[&str]) {
        let sums: String = files
            .iter()
            .map(|n| {
                format!(
                    "{}  {n}\n",
                    sha256_hex(&std::fs::read(self.cap.join(n)).unwrap())
                )
            })
            .collect();
        std::fs::write(self.cap.join("SHA256SUMS"), sums).unwrap();
    }

    /// List `moved` in an unsigned manifest at the store's root instead of
    /// the capture's signed one, which is signed again by key 1: each still
    /// verifies, and the signature no longer names it.
    fn move_to_root(&self, moved: &[&str]) {
        let kept: Vec<&str> = ["manifest.json", "out.txt", "doc.txt"]
            .into_iter()
            .filter(|n| !moved.contains(n))
            .collect();
        self.write_sums(&kept);
        self.sign_with(&key(1), NAMESPACE);
        let root: String = moved
            .iter()
            .map(|n| {
                let h = sha256_hex(&std::fs::read(self.cap.join(n)).unwrap());
                format!("{h}  read-1/{n}\n")
            })
            .collect();
        std::fs::write(self.root.join("SHA256SUMS"), root).unwrap();
    }

    fn sign_with(&self, k: &PrivateKey, namespace: &str) {
        let sums = std::fs::read(self.cap.join("SHA256SUMS")).unwrap();
        std::fs::write(self.cap.join(SIG_FILE), sign(k, namespace, &sums)).unwrap();
    }

    fn assemble(&self, collectors: Option<&Collectors>) -> (Json, Log) {
        assemble_stores(
            MAP,
            &claims(),
            "source",
            std::slice::from_ref(&self.root),
            collectors,
        )
        .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.root.parent().unwrap());
    }
}

fn evidence(snap: &Json) -> Vec<&Json> {
    snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"].as_str().unwrap().starts_with("evidence-"))
        .collect()
}

#[test]
fn a_listed_collector_signs_its_records() {
    let (a, b) = (key(1), key(2));
    let f = Fixture::new("good", &a, NAMESPACE);
    let both = list(&[
        ("reader@host-1", &a, &["src:vc"]),
        ("other@host-2", &b, &["src:vc"]),
    ]);
    let (snap, log) = f.assemble(Some(&both));
    let ev = evidence(&snap);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["attrs"]["integrity"], SIGNED);
    assert_eq!(
        ev[0]["attrs"]["signed_by"], "reader@host-1",
        "the signer, not any listed collector"
    );
    assert_eq!(ev[0]["attrs"]["verified"], true);
    assert_eq!((log.signed, log.verified), (1, 1));
    assert_eq!(log.signatures.len(), 1);
    assert_eq!(log.signatures[0].status, "signed");
    // The snapshot it makes loads: `signed_by` is a declared attribute.
    crate::Snapshot::from_value(&snap).unwrap();
}

type Setup = Box<dyn Fn(&Fixture)>;

/// A way to make a record look signed that must fail.
struct Forgery<'a> {
    name: &'a str,
    signer: &'a PrivateKey,
    namespace: &'a str,
    list: Option<&'a Collectors>,
    setup: Setup,
    /// What the log must say of the capture's signature, and why.
    status: &'a str,
    why: &'a str,
    /// Whether the record still verifies by its hashes.
    verified: bool,
}

/// The record stays evidence (verified where its bytes are the listed
/// ones), and no signature is claimed for it.
fn expect_unsigned(f: Forgery) {
    let name = f.name;
    let fx = Fixture::new(&name.replace(' ', "-"), f.signer, f.namespace);
    (f.setup)(&fx);
    let (snap, log) = fx.assemble(f.list);
    let ev = evidence(&snap);
    assert_eq!(ev.len(), 1, "{name}: {log:#?}");
    assert_eq!(ev[0]["attrs"]["integrity"], "manifest-sha256", "{name}");
    assert!(
        ev[0]["attrs"].get("signed_by").is_none_or(Json::is_null),
        "{name}"
    );
    assert_eq!(ev[0]["attrs"]["verified"], f.verified, "{name}: {log:#?}");
    assert_eq!(log.signed, 0, "{name}");
    assert_eq!(log.signatures.len(), 1, "{name}");
    assert_eq!(
        log.signatures[0].status, f.status,
        "{name}: {:?}",
        log.signatures[0]
    );
    let reason = log.signatures[0].reason.clone().unwrap_or_default();
    assert!(reason.contains(f.why), "{name}: {reason}");
}

/// A signature that is not a listed collector's, over this listing, in
/// the capture namespace, signs nothing, and the log says why.
#[test]
fn a_forged_signature_signs_nothing() {
    let (a, b) = (key(1), key(2));
    let listed = list(&[("reader@host-1", &a, &["src:vc"])]);
    let forgery = |name, signer, namespace, setup: Setup, status, why| Forgery {
        name,
        signer,
        namespace,
        list: Some(&listed),
        setup,
        status,
        why,
        verified: true,
    };
    for f in [
        forgery(
            "an unlisted key",
            &b,
            NAMESPACE,
            Box::new(|_| {}),
            "refused",
            "does not name",
        ),
        forgery(
            "another namespace",
            &a,
            "git",
            Box::new(|_| {}),
            "refused",
            "namespace",
        ),
        forgery(
            "SHA256SUMS changed after signing",
            &a,
            NAMESPACE,
            Box::new(|f| {
                std::fs::write(f.cap.join("extra.txt"), b"x").unwrap();
                f.write_sums(&["manifest.json", "out.txt", "doc.txt", "extra.txt"]);
            }),
            "refused",
            "does not verify",
        ),
        forgery(
            "a signature that is a link",
            &a,
            NAMESPACE,
            Box::new(|f| {
                let real = f.root.parent().unwrap().join("real.sig");
                std::fs::rename(f.cap.join(SIG_FILE), &real).unwrap();
                std::os::unix::fs::symlink(&real, f.cap.join(SIG_FILE)).unwrap();
            }),
            "refused",
            "not a regular file",
        ),
        forgery(
            "a signature that is not one",
            &a,
            NAMESPACE,
            Box::new(|f| {
                std::fs::write(
                    f.cap.join(SIG_FILE),
                    b"-----BEGIN SSH SIGNATURE-----\nAAAA\n",
                )
                .unwrap()
            }),
            "refused",
            "not an OpenSSH signature",
        ),
        forgery(
            "a signature over no SHA256SUMS of its capture",
            &a,
            NAMESPACE,
            Box::new(|f| {
                let sums = std::fs::read_to_string(f.cap.join("SHA256SUMS")).unwrap();
                std::fs::remove_file(f.cap.join("SHA256SUMS")).unwrap();
                std::fs::write(f.root.join("SHA256SUMS"), sums.replace("  ", "  read-1/")).unwrap();
            }),
            "refused",
            "signs no SHA256SUMS",
        ),
        Forgery {
            list: None,
            ..forgery(
                "no collector list",
                &a,
                NAMESPACE,
                Box::new(|_| {}),
                "unchecked",
                "no collector list",
            )
        },
    ] {
        expect_unsigned(f);
    }
}

/// A listed collector's real signature vouches only for its own sources,
/// and only for the files its listing names at the hashes they have: the
/// record's file, its manifest.json and its document.
#[test]
fn a_real_signature_over_the_wrong_things_signs_nothing() {
    let a = key(1);
    let listed = list(&[("reader@host-1", &a, &["src:vc"])]);
    let elsewhere = list(&[("reader@host-1", &a, &["src:other"])]);
    let real = |name, list, setup: Setup, verified| Forgery {
        name,
        signer: &a,
        namespace: NAMESPACE,
        list: Some(list),
        setup,
        status: "signed",
        why: "",
        verified,
    };
    for f in [
        real(
            "a source it may not sign for",
            &elsewhere,
            Box::new(|_| {}),
            true,
        ),
        real(
            "a file the listing omits",
            &listed,
            Box::new(|f| f.move_to_root(&["out.txt"])),
            true,
        ),
        real(
            "a manifest.json the listing omits",
            &listed,
            Box::new(|f| f.move_to_root(&["manifest.json"])),
            true,
        ),
        real(
            "a document the listing omits",
            &listed,
            Box::new(|f| f.move_to_root(&["doc.txt"])),
            true,
        ),
        real(
            "a file changed after signing",
            &listed,
            Box::new(|f| std::fs::write(f.cap.join("out.txt"), b"version 9.9").unwrap()),
            false,
        ),
        real(
            "a document changed after signing",
            &listed,
            Box::new(|f| std::fs::write(f.cap.join("doc.txt"), b"release notes: 9.9").unwrap()),
            false,
        ),
    ] {
        expect_unsigned(f);
    }
}

/// A signed reading copied into a second capture is one reading: neither
/// copy's signature vouches for anything, so two copies never count as two
/// signed readings.
#[test]
fn a_copied_signed_reading_signs_neither_copy() {
    let a = key(1);
    let f = Fixture::new("copied", &a, NAMESPACE);
    let copy = f.root.join("read-2");
    std::fs::create_dir_all(&copy).unwrap();
    for n in [
        "manifest.json",
        "out.txt",
        "doc.txt",
        "SHA256SUMS",
        SIG_FILE,
    ] {
        std::fs::copy(f.cap.join(n), copy.join(n)).unwrap();
    }
    let (snap, log) = f.assemble(Some(&list(&[("reader@host-1", &a, &["src:vc"])])));
    assert_eq!(evidence(&snap).len(), 2);
    assert_eq!(log.signed, 0, "{log:#?}");
    assert_eq!(log.signatures.len(), 2);
    for n in &log.signatures {
        assert_eq!(n.status, "refused");
        assert!(
            n.reason.as_deref().unwrap().contains("another capture's"),
            "{n:?}"
        );
    }
}

/// A signature that does not hold is noted even on a capture refused
/// whole, so the counts of refused signatures miss none.
#[test]
fn a_signature_on_a_capture_refused_whole_is_noted() {
    let (a, b) = (key(1), key(2));
    let f = Fixture::new("refused-whole", &b, NAMESPACE);
    std::fs::write(f.cap.join("manifest.json"), b"{\"format\": 1}").unwrap();
    f.write_sums(&["manifest.json", "out.txt", "doc.txt"]);
    f.sign_with(&b, NAMESPACE);
    let (_, log) = f.assemble(Some(&list(&[("reader@host-1", &a, &["src:vc"])])));
    assert_eq!(log.refused.len(), 1, "{log:#?}");
    assert_eq!(log.signatures.len(), 1, "{log:#?}");
    assert_eq!(log.signatures[0].status, "refused");
}

/// A signed listing that names one file at two hashes vouches for neither
/// hash, whichever the file has.
#[test]
fn a_signed_listing_naming_a_file_twice_vouches_for_neither() {
    let a = key(1);
    let collectors = list(&[("reader@host-1", &a, &["src:vc"])]);
    let (one, two, other) = ("1".repeat(64), "2".repeat(64), "3".repeat(64));
    let sums = format!("{one}  out.txt\n{two}  out.txt\n{other}  manifest.json\n");
    let sig = sign(&a, NAMESPACE, sums.as_bytes());
    let checked =
        crate::assemble_sig::check(Some(&collectors), sums.as_bytes(), Ok(sig.as_bytes()));
    assert_eq!(
        checked.vouches("src:vc", &[("manifest.json", &other)]),
        Some("reader@host-1")
    );
    assert_eq!(checked.vouches("src:vc", &[("out.txt", &one)]), None);
    assert_eq!(checked.vouches("src:vc", &[("out.txt", &two)]), None);
}

/// An unsigned capture is logged as nothing: most captures carry no
/// signature, and the log lists only those that do.
#[test]
fn an_unsigned_capture_has_no_signature_note() {
    let a = key(1);
    let f = Fixture::new("unsigned", &a, NAMESPACE);
    std::fs::remove_file(f.cap.join(SIG_FILE)).unwrap();
    let (snap, log) = f.assemble(Some(&list(&[("reader@host-1", &a, &["src:vc"])])));
    assert_eq!(evidence(&snap)[0]["attrs"]["integrity"], "manifest-sha256");
    assert!(log.signatures.is_empty());
}

/// The signature file is the collector's, not a raw output: it does not make
/// its capture unclean, so a signed capture still closes what it declares.
#[test]
fn a_signature_file_does_not_make_its_capture_unclean() {
    let a = key(1);
    let f = Fixture::new("clean", &a, NAMESPACE);
    let store = crate::assemble_fs::Store::scan(std::slice::from_ref(&f.root)).unwrap();
    assert_eq!(crate::assemble::Files::problems(&store, "store/read-1"), 0);
}

/// A real `ssh-keygen -Y sign -n maeverify-capture` signature, made once with
/// a throwaway key whose private half was deleted, verifies here; the same
/// bytes changed by one character do not. `ssh-keygen -Y verify` accepted
/// it against the line `allowed_signers` prints for this key.
#[test]
fn a_real_ssh_keygen_signature_verifies() {
    const KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFDOrmXl6ZXJUye9NR52yKtSi8UJBjwYGd//vkU+L03C fixture";
    const SUMS: &str = "0000000000000000000000000000000000000000000000000000000000000001  out.txt\n0000000000000000000000000000000000000000000000000000000000000002  manifest.json\n";
    const SIG: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAgUM6uZeXplclTJ701HnbIq1KLxQ
kGPBgZ3/++RT4vTcIAAAARbWFldmVyaWZ5LWNhcHR1cmUAAAAAAAAABnNoYTUxMgAAAFMA
AAALc3NoLWVkMjU1MTkAAABAmDsDnSXAtlJtW5i8bgMEtMeO1kRGrL1/e3HO+DSlEt+Iud
zTanQLXXFYyqNGU9oJNwlSRr4Ef6kP+XXDwP3DBA==
-----END SSH SIGNATURE-----
";
    let list = Collectors::parse(
        &json!({"format": "maeverify-collectors/1",
                "collectors": {"reader": {"key": KEY, "sources": ["src:vc"]}}})
        .to_string(),
    )
    .unwrap();
    let check =
        |sums: &str| crate::assemble_sig::check(Some(&list), sums.as_bytes(), Ok(SIG.as_bytes()));
    let signed = check(SUMS);
    let one = format!("{}1", "0".repeat(63));
    let three = format!("{}3", "0".repeat(63));
    assert_eq!(
        signed.vouches("src:vc", &[("out.txt", &three)]),
        None,
        "another hash"
    );
    assert_eq!(
        signed.vouches("src:vc", &[("out.txt", &one)]),
        Some("reader")
    );
    assert_eq!(signed.vouches("src:other", &[("out.txt", &one)]), None);
    let tampered = SUMS.replacen("01  out", "03  out", 1);
    assert_eq!(
        check(&tampered).vouches("src:vc", &[("out.txt", &one)]),
        None
    );
    assert_eq!(
        list.allowed_signers().unwrap(),
        "reader namespaces=\"maeverify-capture\" ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFDOrmXl6ZXJUye9NR52yKtSi8UJBjwYGd//vkU+L03C\n"
    );
}

/// A collector list is refused whole when any entry could make a signature
/// mean something other than what it says.
#[test]
fn a_collector_list_that_could_mislead_is_refused() {
    let (a, b) = (key(1), key(2));
    let ok = |name: &str, k: &PrivateKey| json!({name: {"key": public(k), "sources": ["src:vc"]}});
    // A real RSA public key (ssh-keygen -t rsa -b 1024; private half deleted).
    let rsa = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQCeHlXfeXRasPZyhFnl/tCnfzkoDCZgdJ6ckn61z+UhNdhtP2nkXs/HbsaH7kmFX8LH+PqrW88Onv/xpB1BkGHSOMgVLyRfwS9ICoixJ1/TdkNu1h7QxJ3+0E2L1AAYi9pnpQhlpanFSNCfby3feTTfABNNpNo5CQmHY4M1luZSBQ== rsa";
    let cases: Vec<(&str, Json, &str)> = vec![
        (
            "wrong format",
            json!({"format": "maeverify-collectors/2", "collectors": ok("r", &a)}),
            "is not maeverify-collectors/1",
        ),
        (
            "unknown field",
            json!({"format": "maeverify-collectors/1", "collectors": ok("r", &a), "x": 1}),
            "unknown field",
        ),
        (
            "unknown collector field",
            json!({"format": "maeverify-collectors/1",
                   "collectors": {"r": {"key": public(&a), "sources": ["src:vc"], "valid_before": "x"}}}),
            "unknown field",
        ),
        (
            "a name with a pattern",
            json!({"format": "maeverify-collectors/1", "collectors": ok("r*", &a)}),
            "a name is letters",
        ),
        (
            "a name with a space",
            json!({"format": "maeverify-collectors/1", "collectors": ok("r 1", &a)}),
            "a name is letters",
        ),
        (
            "a name that looks like a key",
            json!({"format": "maeverify-collectors/1", "collectors": ok("Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts", &a)}),
            "a name is letters",
        ),
        (
            "not a key",
            json!({"format": "maeverify-collectors/1",
                   "collectors": {"r": {"key": "ssh-ed25519 notbase64", "sources": ["src:vc"]}}}),
            "not an OpenSSH public key",
        ),
        (
            "not Ed25519",
            json!({"format": "maeverify-collectors/1",
                   "collectors": {"r": {"key": rsa, "sources": ["src:vc"]}}}),
            "is not Ed25519",
        ),
        (
            "one key twice",
            json!({"format": "maeverify-collectors/1",
                   "collectors": {"r": {"key": public(&a), "sources": ["src:vc"]},
                                  "s": {"key": public(&a), "sources": ["src:other"]}}}),
            "share a key",
        ),
        (
            "no source",
            json!({"format": "maeverify-collectors/1",
                   "collectors": {"r": {"key": public(&a), "sources": []}}}),
            "may sign for no source",
        ),
    ];
    for (name, v, why) in cases {
        let err = Collectors::parse(&v.to_string()).expect_err(name);
        assert!(err.contains(why), "{name}: {err}");
    }
    let two = json!({"format": "maeverify-collectors/1",
                     "collectors": {"r": {"key": public(&a), "sources": ["src:vc"]},
                                    "s": {"key": public(&b), "sources": ["src:vc"]}}});
    assert_eq!(
        Collectors::parse(&two.to_string()).unwrap().iter().count(),
        2
    );
}
