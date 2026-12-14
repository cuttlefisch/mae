//! ADR-098 Amendment 5, on the collab listener: a key revoked while its
//! session is open is refused on the session's next frame, and the session
//! ends; another key's session goes on. Through a real key handshake, as an
//! mTLS or key-auth client reaches the session loop.
//!
//! Attacker model: the agent in a person's editor holds the person's key and
//! keeps an open collab session after the person unbinds and revokes it.

use super::*;
use mae_daemon_binding::{Actor, BindingStore, BoundBy, Selector};
use mae_mcp::auth::KeyAuth;
use mae_mcp::identity::{AuthorizedKeys, HostKeyVerifier, Identity, PublicKey};
use tokio::net::{TcpListener, TcpStream};

use crate::identity_binding as mae_daemon_binding;

#[derive(Debug)]
struct AcceptAny;
impl HostKeyVerifier for AcceptAny {
    fn verify(&self, _addr: &str, _server_pub: &PublicKey) -> bool {
        true
    }
}

type Conn = (
    tokio::io::BufReader<tokio::net::tcp::OwnedReadHalf>,
    tokio::net::tcp::OwnedWriteHalf,
);

/// An open session for `client`, authenticated by a real key handshake.
async fn open(store: Arc<DocStore>, server: KeyAuth, client: Arc<Identity>) -> Conn {
    open_on(store, test_broadcaster(), server, client).await
}

/// As [`open`], on the broadcaster `bc`, so a test can send the session events.
async fn open_on(
    store: Arc<DocStore>,
    bc: mae_mcp::broadcast::SharedBroadcaster,
    server: KeyAuth,
    client: Arc<Identity>,
) -> Conn {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (r, w) = stream.into_split();
        crate::collab_handler::handle_client_with_auth(
            tokio::io::BufReader::new(r),
            w,
            &server,
            store,
            bc,
            std::time::Instant::now(),
            mae_sync::kb::Transport::Hub,
            Arc::new(crate::artifact_store::NoArtifactStore),
            Arc::new(crate::quota::NoQuota),
            crate::kb_query::KbQueryLimits::default(),
            None,
        )
        .await;
    });
    let stream = TcpStream::connect(addr).await.unwrap();
    let (r, mut w) = stream.into_split();
    let mut r = tokio::io::BufReader::new(r);
    let auth = KeyAuth::client(client, "daemon:9473".into(), Arc::new(AcceptAny));
    auth.client_handshake(&mut r, &mut w)
        .await
        .expect("handshake");
    (r, w)
}

/// One request; the reply, or `None` when the session has ended.
async fn ask(conn: &mut Conn, id: u64) -> Option<serde_json::Value> {
    let body = serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "$/ping"}).to_string();
    let t = std::time::Duration::from_secs(5);
    mae_mcp::write_framed(&mut conn.1, body.as_bytes(), t)
        .await
        .ok()?;
    let reply = tokio::time::timeout(t, mae_mcp::read_message(&mut conn.0))
        .await
        .ok()?;
    reply.ok()?.and_then(|m| serde_json::from_str(&m).ok())
}

#[tokio::test]
async fn a_key_revoked_mid_session_is_refused_on_its_next_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, bob) = (
        Arc::new(Identity::generate("alice")),
        Arc::new(Identity::generate("bob")),
    );
    let mut authorized = AuthorizedKeys::load(&dir.path().join("authorized_keys"));
    authorized.add(alice.public()).unwrap();
    authorized.add(bob.public()).unwrap();
    let authorized = Arc::new(authorized);
    let server_id = Arc::new(Identity::generate("daemon"));
    let server = || KeyAuth::server(Arc::clone(&server_id), Arc::clone(&authorized));

    let store = test_doc_store();
    let bindings = Arc::new(BindingStore::open(&dir.path().join("b.db")).unwrap());
    store.set_bindings(Arc::clone(&bindings));
    let op = Actor::Cli {
        os_user: "t".into(),
        command: "t".into(),
    };
    let alice_fp = alice.public().fingerprint();
    bindings
        .bind(
            "https://idp.example.com",
            "alice",
            &alice_fp,
            BoundBy::Proof,
            &op,
            1,
        )
        .unwrap();

    let mut a = open(Arc::clone(&store), server(), Arc::clone(&alice)).await;
    let mut b = open(Arc::clone(&store), server(), Arc::clone(&bob)).await;
    assert_eq!(ask(&mut a, 1).await.expect("answered")["result"], "pong");
    assert_eq!(ask(&mut b, 1).await.expect("answered")["result"], "pong");

    // The CLI, another connection to the same file, unbinds and so revokes.
    let cli = BindingStore::open(&dir.path().join("b.db")).unwrap();
    cli.unbind(&Selector::Fingerprint(alice_fp.clone()), &op, 2)
        .unwrap();

    let refused = ask(&mut a, 2).await.expect("the refusal is sent");
    assert_eq!(refused["error"]["data"]["kind"], "key_revoked", "{refused}");
    assert!(ask(&mut a, 3).await.is_none(), "and the session has ended");
    assert_eq!(ask(&mut b, 2).await.expect("bob goes on")["result"], "pong");

    // A new session for the revoked key is refused on its first frame.
    let mut again = open(Arc::clone(&store), server(), Arc::clone(&alice)).await;
    let refused = ask(&mut again, 1).await.expect("the refusal is sent");
    assert_eq!(refused["error"]["data"]["kind"], "key_revoked");
}

/// The next message the session sends, or `None` once it has ended.
async fn next(conn: &mut Conn) -> Option<serde_json::Value> {
    let t = std::time::Duration::from_secs(5);
    let m = tokio::time::timeout(t, mae_mcp::read_message(&mut conn.0))
        .await
        .ok()?;
    m.ok()?.and_then(|m| serde_json::from_str(&m).ok())
}

fn peer_joined(bc: &mae_mcp::broadcast::SharedBroadcaster, n: usize) {
    let event = mae_mcp::broadcast::EditorEvent::PeerJoined {
        session_id: 999_999,
        peer_count: n,
    };
    bc.lock()
        .unwrap_or_else(|e| e.into_inner())
        .broadcast(&event);
}

/// A session that subscribed and then never sends again gets nothing more
/// once its key is revoked: the next event it would have been sent ends it
/// with the refusal instead, while bob, on the same broadcaster, gets the
/// event. Kills: revocation checked on a session's inbound frames only, which
/// left a silent session reading pushed events after the unbind.
#[tokio::test]
async fn a_silent_session_gets_no_event_once_its_key_is_revoked() {
    let dir = tempfile::tempdir().unwrap();
    let (alice, bob) = (
        Arc::new(Identity::generate("alice")),
        Arc::new(Identity::generate("bob")),
    );
    let mut authorized = AuthorizedKeys::load(&dir.path().join("authorized_keys"));
    authorized.add(alice.public()).unwrap();
    authorized.add(bob.public()).unwrap();
    let authorized = Arc::new(authorized);
    let server_id = Arc::new(Identity::generate("daemon"));
    let server = || KeyAuth::server(Arc::clone(&server_id), Arc::clone(&authorized));
    let store = test_doc_store();
    let bindings = Arc::new(BindingStore::open(&dir.path().join("b.db")).unwrap());
    store.set_bindings(Arc::clone(&bindings));
    let op = Actor::Cli {
        os_user: "t".into(),
        command: "t".into(),
    };
    let alice_fp = alice.public().fingerprint();
    bindings
        .bind(
            "https://idp.example.com",
            "alice",
            &alice_fp,
            BoundBy::Proof,
            &op,
            1,
        )
        .unwrap();

    let bc = test_broadcaster();
    let mut a = open_on(Arc::clone(&store), bc.clone(), server(), Arc::clone(&alice)).await;
    let mut b = open_on(Arc::clone(&store), bc.clone(), server(), Arc::clone(&bob)).await;
    let subscribe = serde_json::json!({"jsonrpc": "2.0", "id": 1,
        "method": "notifications/subscribe", "params": {"types": ["peer_joined"]}});
    for c in [&mut a, &mut b] {
        let t = std::time::Duration::from_secs(5);
        mae_mcp::write_framed(&mut c.1, subscribe.to_string().as_bytes(), t)
            .await
            .unwrap();
        assert_eq!(next(c).await.expect("subscribed")["id"], 1);
    }
    // Before: both sessions are sent the event.
    peer_joined(&bc, 1);
    for c in [&mut a, &mut b] {
        let got = next(c).await.expect("delivered");
        assert_eq!(got["method"], "notifications/peer_joined", "{got}");
    }

    // The CLI, another connection to the same file, unbinds and so revokes.
    // Alice sends nothing from here on.
    let cli = BindingStore::open(&dir.path().join("b.db")).unwrap();
    cli.unbind(&Selector::Fingerprint(alice_fp), &op, 2)
        .unwrap();
    peer_joined(&bc, 2);

    let got = next(&mut a).await.expect("the refusal is sent");
    assert_eq!(got["error"]["data"]["kind"], "key_revoked", "{got}");
    assert!(next(&mut a).await.is_none(), "and the session has ended");
    let got = next(&mut b).await.expect("bob is still sent events");
    assert_eq!(got["method"], "notifications/peer_joined", "{got}");
    assert_eq!(got["params"]["event"]["data"]["peer_count"], 2, "{got}");
}
