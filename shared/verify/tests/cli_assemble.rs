//! `mae-verify assemble`: a store on disk becomes evidence in a snapshot
//! that `run` decides; any record that is not verified evidence gives exit
//! status 2; and when nothing can be assembled the status is 3 and nothing
//! is written.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value as Json};

fn mae_verify(args: &[&Path]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mae-verify"))
        .arg("assemble")
        .args(args)
        .output()
        .expect("mae-verify runs");
    (
        out.status.code().expect("an exit status"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn sha(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "mae-verify-cli-assemble-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A map with one VM and one source, a claim registry, and a store with one
/// capture whose single record says the VM runs `version`.
fn setup(d: &Path, version: &str) -> PathBuf {
    let map = json!({
        "format": "maeverify/1", "instant": 1_796_700_000,
        "schema": {"kinds": {
            "vm": {"attrs": {"moref": "sym", "version": "sym"}},
            "source": {"attrs": {"name": "sym"}}
        }},
        "closed": [],
        "objects": [
            {"id": "vm:a", "kind": "vm", "attrs": {"moref": "vm-1", "version": "8.0"}},
            {"id": "src:vc", "kind": "source", "attrs": {"name": "vc"}}
        ]
    });
    std::fs::write(d.join("map.json"), map.to_string()).unwrap();
    let claims = json!({"format": "maeverify-claims/1", "claims": {"version": {"value": "text"}}});
    std::fs::write(d.join("claims.json"), claims.to_string()).unwrap();
    let store = d.join("store");
    let cap = store.join("read-1");
    std::fs::create_dir_all(&cap).unwrap();
    let manifest = json!({
        "format": "maeverify-capture/1", "source": "src:vc", "method": "observed",
        "collected_at": "2026-12-07T10:31:00Z",
        "records": [{"file": "out.txt", "asset_ref": {"moref": "vm-1"}, "claim": "version", "value": version, "holds": true}]
    })
    .to_string();
    std::fs::write(cap.join("manifest.json"), &manifest).unwrap();
    std::fs::write(cap.join("out.txt"), b"version 8.0").unwrap();
    std::fs::write(
        store.join("SHA256SUMS"),
        format!(
            "{}  read-1/manifest.json\n{}  read-1/out.txt\n",
            sha(manifest.as_bytes()),
            sha(b"version 8.0")
        ),
    )
    .unwrap();
    store
}

fn read(p: &Path) -> Json {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn a_clean_store_is_status_0_and_its_evidence_is_verified() {
    let d = dir("clean");
    let store = setup(&d, "8.0");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let (code, err) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &log,
        &store,
    ]);
    assert_eq!(code, 0, "{err}");
    let snap = read(&out);
    let ev: Vec<&Json> = snap["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["kind"] == "evidence-vm/version")
        .collect();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0]["attrs"]["verified"], true);
    assert_eq!(ev[0]["attrs"]["capture"], "store/read-1");
    assert_eq!(read(&log)["format"], "maeverify-assembly/1");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_changed_file_or_a_refused_record_is_status_2() {
    let d = dir("changed");
    let store = setup(&d, "8.0");
    std::fs::write(store.join("read-1/out.txt"), b"version 9.0").unwrap();
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let (code, err) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &log,
        &store,
    ]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(read(&log)["unverified"].as_array().unwrap().len(), 1);
    std::fs::remove_dir_all(&d).unwrap();

    let d = dir("refused");
    let store = setup(&d, "8.0\n");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let (code, _) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &log,
        &store,
    ]);
    assert_eq!(code, 2);
    assert_eq!(read(&log)["refused"].as_array().unwrap().len(), 1);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A link to nothing in the store may hide a capture: the run is not clean.
#[test]
fn what_may_hide_a_capture_is_status_2() {
    let d = dir("unread");
    let store = setup(&d, "8.0");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let args = || {
        mae_verify(&[
            &d.join("map.json"),
            &d.join("claims.json"),
            &out,
            &log,
            &store,
        ])
    };
    assert_eq!(args().0, 0);
    std::os::unix::fs::symlink(d.join("gone"), store.join("later")).unwrap();
    assert_eq!(args().0, 2);
    assert_eq!(read(&log)["unread"], 1);
    std::fs::remove_dir_all(&d).unwrap();
}

/// A sealed capture not yet renamed into place is unpublished: not read, so
/// its records are not counted beside its published twin's, and the run is
/// not clean while it is there.
#[test]
fn a_capture_not_yet_published_is_status_2_and_not_read() {
    let d = dir("unpublished");
    let store = setup(&d, "8.0");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let args = || {
        mae_verify(&[
            &d.join("map.json"),
            &d.join("claims.json"),
            &out,
            &log,
            &store,
        ])
    };
    let hidden = store.join(".read-1.partial");
    std::fs::create_dir_all(&hidden).unwrap();
    for f in ["manifest.json", "out.txt"] {
        std::fs::copy(store.join("read-1").join(f), hidden.join(f)).unwrap();
    }
    assert_eq!(args().0, 2);
    let l = read(&log);
    assert_eq!(
        (l["captures"].as_u64(), l["evidence"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(l["unpublished"], 1);
    std::fs::remove_dir_all(&hidden).unwrap();
    assert_eq!(args().0, 0, "once it is gone, the run is clean again");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn nothing_assembled_is_status_3_and_nothing_written() {
    let d = dir("broken");
    let store = setup(&d, "8.0");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    let args = |s: &Path| -> (i32, String) {
        mae_verify(&[&d.join("map.json"), &d.join("claims.json"), &out, &log, s])
    };
    let (code, _) = args(&d.join("no-such-store"));
    assert_eq!(code, 3);
    assert!(!out.exists() && !log.exists(), "nothing is written");
    // An error that would quote something credential-like is withheld.
    let (code, err) = args(&d.join("Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts"));
    assert_eq!(code, 3);
    assert!(
        !err.contains("Zx9Qm2Lp8Rt4Vw6Yb1Nc3Kd5Hf7Jg0Ts") && err.contains("withheld"),
        "{err}"
    );
    // The same file twice, or the snapshot overwritten: refused.
    let (code, _) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &out,
        &store,
    ]);
    assert_eq!(code, 3);
    let (code, _) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &d.join("map.json"),
        &log,
        &store,
    ]);
    assert_eq!(code, 3);
    // The same file however spelled, or a destination that is a link.
    std::fs::create_dir_all(d.join("x")).unwrap();
    let dotted = d.join("x").join("..").join("out.json");
    let (code, err) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &dotted,
        &store,
    ]);
    assert_eq!(code, 3);
    assert!(err.contains("three different files"), "{err}");
    std::os::unix::fs::symlink(d.join("elsewhere.json"), d.join("link.json")).unwrap();
    let (code, err) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &d.join("link.json"),
        &log,
        &store,
    ]);
    assert_eq!(code, 3, "{err}");
    assert!(!d.join("elsewhere.json").exists());
    std::fs::remove_file(d.join("link.json")).unwrap();
    // OUT cannot be staged (its "folder" is a file, which holds for root
    // too): LOG is not written either, nor left staged.
    let not_dir = d.join("not-a-folder");
    std::fs::write(&not_dir, b"").unwrap();
    let (code, _) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &not_dir.join("out.json"),
        &log,
        &store,
    ]);
    assert_eq!(code, 3);
    assert!(!out.exists() && !log.exists(), "nothing is written");
    let left: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains(".tmp-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(&d).unwrap();
}

/// A manifest that cannot be read does not stop the assembly: what it
/// covers does not verify.
#[test]
fn a_manifest_that_cannot_be_read_leaves_its_records_unverified() {
    let d = dir("unreadable");
    let store = setup(&d, "8.0");
    let (out, log) = (d.join("out.json"), d.join("log.json"));
    std::fs::write(store.join("SHA256SUMS"), "not a sum line\n").unwrap();
    let (code, err) = mae_verify(&[
        &d.join("map.json"),
        &d.join("claims.json"),
        &out,
        &log,
        &store,
    ]);
    assert_eq!(code, 2, "{err}");
    let log = read(&log);
    assert_eq!(log["verified"], 0, "{log}");
    assert!(
        log["unverified"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("cannot be read"),
        "{log}"
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// A capture declaring completeness closes its kind (status 0); the same
/// capture dated after the map's instant closes nothing, and the status is 2.
#[test]
fn a_kind_declared_complete_but_left_open_is_status_2() {
    for (at, code) in [("2026-12-07T10:31:00Z", 0), ("2026-12-09T00:00:00Z", 2)] {
        let d = dir(&format!("closure-{code}"));
        let store = setup(&d, "8.0");
        let manifest = json!({
            "format": "maeverify-capture/1", "source": "src:vc", "method": "observed",
            "collected_at": at, "complete_for": [{"claim": "version", "over": "vm"}],
            "records": [{"file": "out.txt", "asset_ref": {"moref": "vm-1"}, "claim": "version", "value": "8.0", "holds": true}]
        })
        .to_string();
        std::fs::write(store.join("read-1/manifest.json"), &manifest).unwrap();
        std::fs::write(
            store.join("SHA256SUMS"),
            format!(
                "{}  read-1/manifest.json\n{}  read-1/out.txt\n",
                sha(manifest.as_bytes()),
                sha(b"version 8.0")
            ),
        )
        .unwrap();
        let (out, log) = (d.join("out.json"), d.join("log.json"));
        let (got, err) = mae_verify(&[
            &d.join("map.json"),
            &d.join("claims.json"),
            &out,
            &log,
            &store,
        ]);
        assert_eq!(got, code, "{at}: {err}");
        // The log names the snapshot written with it.
        assert_eq!(
            read(&log)["snapshot_sha256"],
            mae_verify::assemble::sha256_hex(&std::fs::read(&out).unwrap()),
            "{at}"
        );
        let closed = read(&out)["closed"].as_array().unwrap().len();
        assert_eq!(closed, usize::from(code == 0), "{at}");
        assert_eq!(
            read(&log)["not_closed"].as_array().unwrap().len(),
            usize::from(code == 2)
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// Sign `read-1`'s own SHA256SUMS (written here) with a key from `seed`, in
/// `namespace`, and write a collector list naming the key from `listed`.
fn sign_capture(d: &Path, store: &Path, seed: u8, listed: u8, namespace: &str) -> PathBuf {
    use ssh_key::{private::Ed25519Keypair, HashAlg, LineEnding, PrivateKey};
    let key = |s: u8| PrivateKey::from(Ed25519Keypair::from_seed(&[s; 32]));
    let cap = store.join("read-1");
    let sums: String = ["manifest.json", "out.txt"]
        .iter()
        .map(|n| format!("{}  {n}\n", sha(&std::fs::read(cap.join(n)).unwrap())))
        .collect();
    std::fs::write(cap.join("SHA256SUMS"), &sums).unwrap();
    let sig = key(seed)
        .sign(namespace, HashAlg::Sha512, sums.as_bytes())
        .unwrap()
        .to_pem(LineEnding::LF)
        .unwrap();
    std::fs::write(cap.join("SHA256SUMS.sig"), sig).unwrap();
    let list = json!({"format": "maeverify-collectors/1", "collectors": {
        "reader@host-1": {"key": key(listed).public_key().to_openssh().unwrap(), "sources": ["src:vc"]}
    }});
    let path = d.join("collectors.json");
    std::fs::write(&path, list.to_string()).unwrap();
    path
}

/// With `--collectors`, a record a listed collector signed is
/// `collector-sshsig`, and the run is clean; a signature that does not hold
/// makes the run unclean, though the record stays verified evidence.
#[test]
fn a_signature_that_does_not_hold_is_status_2() {
    for (name, seed, ns, status, integrity) in [
        ("signed", 7, "maeverify-capture", 0, "collector-sshsig"),
        ("other-key", 8, "maeverify-capture", 2, "manifest-sha256"),
        ("other-namespace", 7, "file", 2, "manifest-sha256"),
    ] {
        let d = dir(&format!("sig-{name}"));
        let store = setup(&d, "8.0");
        let list = sign_capture(&d, &store, seed, 7, ns);
        let (out, log) = (d.join("out.json"), d.join("log.json"));
        let flag = Path::new("--collectors");
        let (code, err) = mae_verify(&[
            &d.join("map.json"),
            &d.join("claims.json"),
            &out,
            &log,
            &store,
            flag,
            &list,
        ]);
        assert_eq!(code, status, "{name}: {err}");
        let ev: Vec<Json> = read(&out)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["kind"].as_str().unwrap().starts_with("evidence-"))
            .cloned()
            .collect();
        assert_eq!(ev[0]["attrs"]["integrity"], integrity, "{name}");
        assert_eq!(ev[0]["attrs"]["verified"], true, "{name}");
        assert_eq!(
            read(&log)["signatures"].as_array().unwrap().len(),
            1,
            "{name}"
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// `signers` prints the list as an OpenSSH allowed_signers file, each key
/// restricted to the capture namespace; a list that cannot be trusted is
/// status 3 and prints nothing.
#[test]
fn signers_prints_an_allowed_signers_file() {
    let d = dir("signers");
    let store = setup(&d, "8.0");
    let list = sign_capture(&d, &store, 7, 7, "maeverify-capture");
    let run = |p: &Path| {
        Command::new(env!("CARGO_BIN_EXE_mae-verify"))
            .arg("signers")
            .arg(p)
            .output()
            .unwrap()
    };
    let out = run(&list);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.starts_with("reader@host-1 namespaces=\"maeverify-capture\" ssh-ed25519 AAAA"),
        "{text}"
    );
    assert_eq!(text.lines().count(), 1);
    std::fs::write(&list, r#"{"format": "maeverify-collectors/1", "collectors": {"a b": {"key": "x", "sources": []}}}"#).unwrap();
    let out = run(&list);
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}
