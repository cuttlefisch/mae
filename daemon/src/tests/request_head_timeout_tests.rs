//! #1018, the attacker's case, against the real accept loop over real TLS:
//! clients that stall before or between request heads take every slot under
//! the connection cap, and must give them back.
//!
//! The limit is an hour and the clock is moved past it by hand, so nothing
//! here depends on how fast the machine is.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use crate::conn_limit::ConnLimiter;
use crate::oauth::Listener;

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const EMPTY_SETTINGS: &[u8] = &[0, 0, 0, 4, 0, 0, 0, 0, 0];
/// A HEADERS frame on stream 1 without END_HEADERS: the head never completes.
const OPEN_HEADERS: &[u8] = &[0, 0, 1, 1, 0, 0, 0, 0, 1, 0x82];
const GET: &[u8] = b"GET /nothing HTTP/1.1\r\nhost: localhost\r\n\r\n";

/// The listener's accept loop on a loopback port, and a TLS client trusting it.
async fn start(cap: usize) -> (SocketAddr, TlsConnector, ConnLimiter) {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key)
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.cert.der().clone()).unwrap();
    let client = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();

    let state = Listener::new(
        super::kb_query_error_kind_tests::config(false),
        None,
        None,
        Arc::new(mae_daemon::quota::NoQuota),
        None,
    )
    .unwrap()
    .with_request_head_timeout(Duration::from_secs(3600));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let limiter = ConnLimiter::new(cap);
    tokio::spawn(crate::oauth::accept_loop(
        state,
        tcp,
        tokio_rustls::TlsAcceptor::from(Arc::new(server)),
        limiter.clone(),
    ));
    (addr, TlsConnector::from(Arc::new(client)), limiter)
}

async fn tls(addr: SocketAddr, client: &TlsConnector) -> std::io::Result<TlsStream<TcpStream>> {
    let tcp = TcpStream::connect(addr).await?;
    let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
    client.connect(name, tcp).await
}

/// Read one bodied-or-empty HTTP/1 response head.
async fn response_head(stream: &mut TlsStream<TcpStream>) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

#[tokio::test]
async fn stalled_connections_give_their_slots_back() {
    // What each client sends after its TLS handshake, then nothing more.
    let h2_idle = [PREFACE, EMPTY_SETTINGS].concat();
    let h2_open_head = [PREFACE, EMPTY_SETTINGS, OPEN_HEADERS].concat();
    let stalls: [&[u8]; 5] = [
        b"",
        b"GET /nothing HTTP/1.1\r\nhost: loc",
        &PREFACE[..10],
        &h2_idle,
        &h2_open_head,
    ];
    // And three more: no TLS handshake at all, a keep-alive connection left
    // idle after a request, and one that starts a second head and stops.
    let cap = stalls.len() + 3;
    let (addr, client, limiter) = start(cap).await;

    let no_tls = TcpStream::connect(addr).await.unwrap();
    let mut held = Vec::new();
    for sent in stalls {
        let mut stream = tls(addr, &client).await.unwrap();
        stream.write_all(sent).await.unwrap();
        stream.flush().await.unwrap();
        held.push(stream);
    }
    for next in [&b""[..], b"GET /nothing HT"] {
        let mut stream = tls(addr, &client).await.unwrap();
        stream.write_all(GET).await.unwrap();
        assert!(response_head(&mut stream).await.starts_with("HTTP/1.1 "));
        stream.write_all(next).await.unwrap();
        stream.flush().await.unwrap();
        held.push(stream);
    }
    assert_eq!(limiter.current(), cap, "every slot is taken");
    assert!(tls(addr, &client).await.is_err(), "no room for a newcomer");

    // Move the clock past every limit until the slots are free. Repeated,
    // because a connection arms its timer only once its task has run.
    for _ in 0..500 {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(7200)).await;
        tokio::time::resume();
        tokio::time::sleep(Duration::from_millis(5)).await;
        if limiter.current() == 0 {
            break;
        }
    }
    assert_eq!(limiter.current(), 0, "stalled clients still hold slots");

    let mut newcomer = tls(addr, &client).await.unwrap();
    newcomer.write_all(GET).await.unwrap();
    assert!(response_head(&mut newcomer).await.starts_with("HTTP/1.1 "));
    drop((no_tls, held));
}
