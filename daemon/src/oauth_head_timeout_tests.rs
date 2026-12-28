//! What the idle clock must NOT cut off, and the dribbled head it must.
//! Over an in-memory pipe with tokio's clock paused, so every wait is exact.
//! The stalls themselves are tested against the real listener, in
//! `tests/request_head_timeout_tests.rs`.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::Notify;

const LIMIT: Duration = Duration::from_secs(10);
/// Far beyond the limit and the close grace together.
const LONG: Duration = Duration::from_secs(1000);
const PIPE: usize = 64 * 1024;

fn connect<F, Fut>(limit: Duration, handle: F) -> DuplexStream
where
    F: Fn(Request<Incoming>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<Response<Full<Bytes>>, Infallible>> + Send + 'static,
{
    let (client, server) = tokio::io::duplex(PIPE);
    tokio::spawn(async move {
        let builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
        let _ = super::serve(&builder, server, limit, handle).await;
    });
    client
}

fn answer(body: impl Into<Bytes>) -> Result<Response<Full<Bytes>>, Infallible> {
    Ok(Response::new(Full::new(body.into())))
}

const GET: &[u8] = b"GET / HTTP/1.1\r\nhost: a\r\n\r\n";

/// Read until the peer closes; `None` if it is still open after `LONG`.
async fn until_closed(client: &mut DuplexStream) -> Option<Vec<u8>> {
    let mut got = Vec::new();
    tokio::time::timeout(LONG, client.read_to_end(&mut got))
        .await
        .ok()?
        .ok()?;
    Some(got)
}

#[tokio::test(start_paused = true)]
async fn a_request_being_handled_is_never_cut_off() {
    let release = Arc::new(Notify::new());
    let gate = Arc::clone(&release);
    let mut client = connect(LIMIT, move |_| {
        let gate = Arc::clone(&gate);
        async move {
            gate.notified().await;
            answer("done")
        }
    });
    client.write_all(GET).await.unwrap();
    tokio::time::sleep(LONG).await;
    release.notify_one();
    let got = until_closed(&mut client).await.expect("closed once idle");
    assert!(got.ends_with(b"\r\n\r\ndone"), "the answer arrived whole");
}

#[tokio::test(start_paused = true)]
async fn a_large_response_read_slowly_arrives_whole() {
    let body: Bytes = (0..4 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    let served = body.clone();
    let mut client = connect(LIMIT, move |_| {
        let served = served.clone();
        async move { answer(served) }
    });
    client.write_all(GET).await.unwrap();
    // 512 KiB a limit: the whole body takes many limits.
    let mut got = Vec::new();
    let mut piece = vec![0; 128 * 1024];
    'reading: loop {
        let mut filled = 0;
        while filled < piece.len() {
            let n = client.read(&mut piece[filled..]).await.unwrap();
            if n == 0 {
                got.extend_from_slice(&piece[..filled]);
                break 'reading;
            }
            filled += n;
        }
        got.extend_from_slice(&piece);
        tokio::time::sleep(LIMIT / 4).await;
    }
    let head = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let text = String::from_utf8_lossy(&got[..head]).to_lowercase();
    assert!(
        text.contains(&format!("content-length: {}\r\n", body.len())),
        "{text}"
    );
    assert_eq!(got.len() - head, body.len(), "truncated");
    assert!(got[head..] == body[..], "corrupted");
}

#[tokio::test(start_paused = true)]
async fn an_upgraded_connection_outlives_the_limit() {
    let mut client = connect(LIMIT, |mut req| async move {
        let upgrade = hyper::upgrade::on(&mut req);
        tokio::spawn(async move {
            let mut io = TokioIo::new(upgrade.await.unwrap());
            let mut buf = [0; 4];
            io.read_exact(&mut buf).await.unwrap();
            io.write_all(&buf).await.unwrap();
        });
        let mut r = Response::new(Full::new(Bytes::new()));
        *r.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
        r.headers_mut().insert("upgrade", "echo".parse().unwrap());
        r.headers_mut()
            .insert("connection", "upgrade".parse().unwrap());
        Ok(r)
    });
    client
        .write_all(b"GET / HTTP/1.1\r\nhost: a\r\nconnection: upgrade\r\nupgrade: echo\r\n\r\n")
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(client.read_u8().await.unwrap());
    }
    assert!(head.starts_with(b"HTTP/1.1 101"));
    tokio::time::sleep(LONG).await;
    client.write_all(b"ping").await.unwrap();
    let mut echoed = [0; 4];
    client.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"ping");
}

/// Bytes still arriving do not restart the clock.
#[tokio::test(start_paused = true)]
async fn a_head_dribbled_a_byte_at_a_time_is_cut_off() {
    let mut client = connect(LIMIT, |_| async { answer("no") });
    let started = tokio::time::Instant::now();
    let head = b"GET / HTTP/1.1\r\nx-slow: ".iter().copied();
    let mut bytes = head.chain(std::iter::repeat(b'a'));
    while client.write_all(&[bytes.next().unwrap()]).await.is_ok() {
        assert!(started.elapsed() < LONG, "a dribbled head holds on");
        tokio::time::sleep(LIMIT / 4).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_zero_limit_turns_the_clock_off() {
    let mut client = connect(Duration::ZERO, |_| async { answer("late") });
    tokio::time::sleep(LONG).await;
    client.write_all(GET).await.unwrap();
    let mut first = [0; 12];
    client.read_exact(&mut first).await.unwrap();
    assert_eq!(&first, b"HTTP/1.1 200");
}

/// The default must outlast a reverse proxy's upstream keep-alive (60 s by
/// nginx's default), or the proxy reuses connections the daemon is closing.
#[test]
fn the_default_outlasts_a_proxys_upstream_keep_alive() {
    let default = crate::oauth_config::OAuthConfig::default().request_head_timeout_secs;
    assert!(default > 60, "{default}");
}
