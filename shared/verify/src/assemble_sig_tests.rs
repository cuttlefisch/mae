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
/// about `out.txt`, its own `SHA256SUMS` listing both files, signed by
/// `signer` in `namespace`.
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
            "records": [{"file": "out.txt", "asset_ref": {"moref": "vm-1"}, "claim": "version", "value": "8.0", "holds": true}]
        })
        .to_string();
        std::fs::write(cap.join("manifest.json"), &manifest).unwrap();
        std::fs::write(cap.join("out.txt"), b"version 8.0").unwrap();
        let f = Fixture { root, cap };
        f.write_sums(&["manifest.json", "out.txt"]);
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

/// Every way to make a record look signed that must fail: the record stays
/// evidence (verified where its bytes are the listed ones), and no
/// signature is claimed for it.
#[test]
fn every_forgery_leaves_its_records_unsigned() {
    type Setup = Box<dyn Fn(&Fixture)>;
    // (name, signer, namespace, list, setup, signature status, verified,
    // a fragment of the signature's reason)
    type Case<'a> = (
        &'a str,
        &'a PrivateKey,
        &'a str,
        Option<&'a Collectors>,
        Setup,
        &'a str,
        bool,
        &'a str,
    );
    let (a, b) = (key(1), key(2));
    let listed = list(&[("reader@host-1", &a, &["src:vc"])]);
    let elsewhere = list(&[("reader@host-1", &a, &["src:other"])]);
    let none: Setup = Box::new(|_| {});
    let cases: Vec<Case> = vec![
        (
            "an unlisted key",
            &b,
            NAMESPACE,
            Some(&listed),
            none,
            "refused",
            true,
            "does not name",
        ),
        (
            "another namespace",
            &a,
            "git",
            Some(&listed),
            Box::new(|_| {}),
            "refused",
            true,
            "namespace",
        ),
        (
            "SHA256SUMS changed after signing",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                std::fs::write(f.cap.join("extra.txt"), b"x").unwrap();
                f.write_sums(&["manifest.json", "out.txt", "extra.txt"]);
            }),
            "refused",
            true,
            "does not verify",
        ),
        (
            "a source the collector may not sign for",
            &a,
            NAMESPACE,
            Some(&elsewhere),
            Box::new(|_| {}),
            "signed",
            true,
            "",
        ),
        (
            "a file the signed listing omits",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                // out.txt listed only by a manifest outside the capture,
                // which no signature covers.
                f.write_sums(&["manifest.json"]);
                let sums = std::fs::read(f.cap.join("SHA256SUMS")).unwrap();
                std::fs::write(f.cap.join(SIG_FILE), sign(&key(1), NAMESPACE, &sums)).unwrap();
                let h = sha256_hex(&std::fs::read(f.cap.join("out.txt")).unwrap());
                std::fs::write(f.root.join("SHA256SUMS"), format!("{h}  read-1/out.txt\n"))
                    .unwrap();
            }),
            "signed",
            true,
            "",
        ),
        (
            "a manifest.json the signed listing omits",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                // What the record says is in manifest.json, which only an
                // unsigned manifest outside the capture lists.
                f.write_sums(&["out.txt"]);
                let sums = std::fs::read(f.cap.join("SHA256SUMS")).unwrap();
                std::fs::write(f.cap.join(SIG_FILE), sign(&key(1), NAMESPACE, &sums)).unwrap();
                let h = sha256_hex(&std::fs::read(f.cap.join("manifest.json")).unwrap());
                std::fs::write(
                    f.root.join("SHA256SUMS"),
                    format!("{h}  read-1/manifest.json\n"),
                )
                .unwrap();
            }),
            "signed",
            true,
            "",
        ),
        (
            "a file changed after signing",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| std::fs::write(f.cap.join("out.txt"), b"version 9.9").unwrap()),
            "signed",
            false,
            "",
        ),
        (
            "a signature that is a link",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                let real = f.root.parent().unwrap().join("real.sig");
                std::fs::rename(f.cap.join(SIG_FILE), &real).unwrap();
                std::os::unix::fs::symlink(&real, f.cap.join(SIG_FILE)).unwrap();
            }),
            "refused",
            true,
            "not a regular file",
        ),
        (
            "a signature that is not one",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                std::fs::write(
                    f.cap.join(SIG_FILE),
                    b"-----BEGIN SSH SIGNATURE-----\nAAAA\n",
                )
                .unwrap()
            }),
            "refused",
            true,
            "not an OpenSSH signature",
        ),
        (
            "a signature over no SHA256SUMS of its capture",
            &a,
            NAMESPACE,
            Some(&listed),
            Box::new(|f| {
                let sums = std::fs::read(f.cap.join("SHA256SUMS")).unwrap();
                std::fs::remove_file(f.cap.join("SHA256SUMS")).unwrap();
                let fixed = String::from_utf8(sums).unwrap().replace("  ", "  read-1/");
                std::fs::write(f.root.join("SHA256SUMS"), fixed).unwrap();
            }),
            "refused",
            true,
            "signs no SHA256SUMS",
        ),
        (
            "no collector list",
            &a,
            NAMESPACE,
            None,
            Box::new(|_| {}),
            "unchecked",
            true,
            "no collector list",
        ),
    ];
    for (name, signer, ns, collectors, setup, status, verified, why) in cases {
        let f = Fixture::new(&name.replace(' ', "-"), signer, ns);
        setup(&f);
        let (snap, log) = f.assemble(collectors);
        let ev = evidence(&snap);
        assert_eq!(ev.len(), 1, "{name}: {log:#?}");
        assert_eq!(ev[0]["attrs"]["integrity"], "manifest-sha256", "{name}");
        assert!(
            ev[0]["attrs"].get("signed_by").is_none_or(Json::is_null),
            "{name}"
        );
        assert_eq!(ev[0]["attrs"]["verified"], verified, "{name}: {log:#?}");
        assert_eq!(log.signed, 0, "{name}");
        assert_eq!(log.signatures.len(), 1, "{name}");
        assert_eq!(
            log.signatures[0].status, status,
            "{name}: {:?}",
            log.signatures[0]
        );
        let reason = log.signatures[0].reason.clone().unwrap_or_default();
        assert!(reason.contains(why), "{name}: {reason}");
    }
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
