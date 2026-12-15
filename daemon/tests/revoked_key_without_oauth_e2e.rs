//! ADR-098 Amendment 5 on a daemon with no OAuth listener: a key the
//! operator revoked before the daemon started is refused on the collab
//! listener from its first frame, while another key is answered. Through the
//! real binary, the real `mae-daemon binding` CLI and a real mTLS client.
//!
//! Kills: the binding table opened only with the OAuth listener, after the
//! collab listener was already accepting. That left a daemon without OAuth
//! refusing no revoked key, while `binding unbind` told the operator the key
//! was revoked.

mod daemon_harness;

use std::path::Path;
use std::sync::Arc;

use mae_mcp::identity::{HostKeyVerifier, Identity, PublicKey};
use serde_json::{json, Value};

#[derive(Debug)]
struct AcceptAny;
impl HostKeyVerifier for AcceptAny {
    fn verify(&self, _addr: &str, _server_pub: &PublicKey) -> bool {
        true
    }
}

/// `mae-daemon binding ARGS` against the daemon's own config and data dir.
fn cli(root: &Path, args: &[&str]) -> (bool, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"))
        .arg("--config")
        .arg(root.join("daemon.toml"))
        .arg("--data-dir")
        .arg(root)
        .arg("binding")
        .args(args)
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_RUNTIME_DIR", root)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned()
        + String::from_utf8_lossy(&out.stderr).as_ref();
    (out.status.success(), text)
}

/// One `$/ping` on a fresh mTLS session (key mode's default transport)
/// presenting `who`'s key; the reply, or `None` when the daemon ended the
/// connection without one.
async fn ping_as(addr: std::net::SocketAddr, who: &Identity) -> Option<Value> {
    use mae_mcp::tls::{ServerName, TlsConnector, SNI};
    let cfg = mae_mcp::tls::client_config(who, addr.to_string(), Arc::new(AcceptAny)).unwrap();
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let tls = TlsConnector::from(cfg)
        .connect(ServerName::try_from(SNI).unwrap(), stream)
        .await
        .ok()?;
    let (r, mut w) = tokio::io::split(tls);
    let mut r = tokio::io::BufReader::new(r);
    let t = std::time::Duration::from_secs(10);
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "$/ping"}).to_string();
    mae_mcp::write_framed(&mut w, body.as_bytes(), t)
        .await
        .ok()?;
    let reply = tokio::time::timeout(t, mae_mcp::read_message(&mut r))
        .await
        .ok()?;
    reply.ok()?.and_then(|m| serde_json::from_str(&m).ok())
}

#[tokio::test]
async fn without_oauth_a_key_revoked_before_start_is_refused_from_the_first_frame() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let id_dir = root.join("identity");
    Identity::generate("daemon").save(&id_dir).unwrap();
    let (alice, bob) = (
        Arc::new(Identity::generate("alice")),
        Arc::new(Identity::generate("bob")),
    );
    let ak = id_dir.join("authorized_keys");
    std::fs::write(
        &ak,
        format!("{}\n{}\n", alice.public().to_line(), bob.public().to_line()),
    )
    .unwrap();
    let alice_fp = alice.public().fingerprint();

    let proc = daemon_harness::spawn_ready(|ports| {
        let config = format!(
            "[collab]\nenabled = true\nbind = \"127.0.0.1:{}\"\n\n[collab.auth]\nmode = \"key\"\n\
             identity_dir = \"{}\"\nauthorized_keys = \"{}\"\n",
            ports.collab,
            id_dir.display(),
            ak.display(),
        );
        std::fs::write(root.join("daemon.toml"), config).unwrap();
        // Before this start, the operator bound alice's key and unbound it.
        // (A retried launch finds both already done; `revoked` is read below.)
        let iss = "https://idp.example.com";
        let _ = cli(
            &root,
            &[
                "bind",
                "--issuer",
                iss,
                "--subject",
                "alice",
                "--fingerprint",
                &alice_fp,
            ],
        );
        let _ = cli(&root, &["unbind", "--fingerprint", &alice_fp]);
        let mut cmd = tokio::process::Command::new(env!("CARGO_BIN_EXE_mae-daemon"));
        cmd.arg("--config")
            .arg(root.join("daemon.toml"))
            .arg("--data-dir")
            .arg(&root)
            .env("XDG_RUNTIME_DIR", &root);
        daemon_harness::Launch {
            cmd,
            status_socket: root.join("mae-daemon.sock"),
            log: root.join("daemon.log"),
            collab: true,
            oauth: None,
        }
    })
    .await;
    let (ok, revoked) = cli(&root, &["revoked"]);
    assert!(ok && revoked.contains(&alice_fp), "{revoked}");

    let addr = proc.ports.collab_addr();
    // Refused at the accept: the connection ends with no answer at all.
    let refused = ping_as(addr, &alice).await;
    assert!(refused.is_none(), "a revoked key was answered: {refused:?}");
    let pong = ping_as(addr, &bob).await.expect("bob is answered");
    assert_eq!(pong["result"], "pong", "{pong}");
}
