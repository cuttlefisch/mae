//! The bound on how long a connection to the HTTPS listener may hold a slot
//! with no request in progress (ADR-054's connection cap, #1018).
//!
//! A connection is *idle* whenever no request is being served on it: before
//! the protocol is known, while a request head is arriving (HTTP/1 header
//! lines; the HTTP/2 preface, SETTINGS, HEADERS and CONTINUATION frames) and
//! between requests. Idle for longer than the limit, it is asked to shut down
//! and then dropped. Bytes arriving do not restart the clock, only a whole
//! request head does, so a head sent one byte at a time is cut off too.
//!
//! One clock here rather than hyper's `header_read_timeout`, which starts only
//! after the protocol has been detected (a silent client is never timed) and
//! has no HTTP/2 counterpart.
//!
//! A request is in progress from the moment its head is complete until hyper
//! has taken the last of its response body, so this never cuts off a handler
//! at work or an upgraded WebSocket, and a download only once its last bytes
//! are with the transport (it then has the limit to drain). It does not bound a
//! request body that stops arriving, or a response the client stops reading.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use hyper::body::{Body, Frame, Incoming, SizeHint};
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use tokio::sync::watch;

/// `[oauth] request_head_timeout_secs`'s default. This one clock is also the
/// idle keep-alive timeout, so it has to outlast the 60 s for which a reverse
/// proxy commonly keeps an upstream connection (nginx's upstream
/// `keepalive_timeout`): the proxy then closes first, and never sends a
/// request into a connection the daemon is closing. 75 s is nginx's own
/// client keep-alive default.
pub(crate) const DEFAULT_REQUEST_HEAD_TIMEOUT_SECS: u64 = 75;

/// How long an expired connection has to take its GOAWAY or TLS close and go,
/// before it is dropped: a few slow round trips. A peer that never answers
/// HTTP/2's shutdown ping would otherwise keep its slot.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

/// The largest piece of a response body handed to hyper at once. hyper stops
/// asking for more while its write buffer or the HTTP/2 window is full, so in
/// pieces a large body stays in progress while a slow client reads it, and
/// only hyper's buffer is left to drain once it is not. One HTTP/2 frame.
const BODY_CHUNK: usize = 16 * 1024;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// One request in progress on a connection, until dropped.
struct InFlight(Arc<watch::Sender<usize>>);

impl InFlight {
    fn new(busy: &Arc<watch::Sender<usize>>) -> Self {
        busy.send_modify(|n| *n += 1);
        InFlight(Arc::clone(busy))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

/// A response body that keeps its request in progress until it is dropped.
struct TrackedBody<B> {
    inner: B,
    /// What is left of a data frame larger than [`BODY_CHUNK`].
    rest: Bytes,
    _request: InFlight,
}

impl<B: Body<Data = Bytes> + Unpin> Body for TrackedBody<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        if self.rest.is_empty() {
            match ready!(Pin::new(&mut self.inner).poll_frame(cx)) {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => self.rest = data,
                    Err(trailers) => return Poll::Ready(Some(Ok(trailers))),
                },
                other => return Poll::Ready(other),
            }
        }
        let n = self.rest.len().min(BODY_CHUNK);
        Poll::Ready(Some(Ok(Frame::data(self.rest.split_to(n)))))
    }

    fn is_end_stream(&self) -> bool {
        self.rest.is_empty() && self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let held = self.rest.len() as u64;
        let inner = self.inner.size_hint();
        let mut hint = SizeHint::new();
        hint.set_lower(inner.lower() + held);
        if let Some(upper) = inner.upper() {
            hint.set_upper(upper + held);
        }
        hint
    }
}

/// Serve `io` with `handle` (HTTP/1.1, or HTTP/2 with prior knowledge, with
/// upgrades), closing it once it has been idle for `limit`. Zero: no limit.
pub(crate) async fn serve<I, F, Fut, B>(
    builder: &Builder<TokioExecutor>,
    io: I,
    limit: Duration,
    handle: F,
) -> Result<(), BoxError>
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    F: Fn(Request<Incoming>) -> Fut,
    Fut: Future<Output = Result<Response<B>, Infallible>> + Send + 'static,
    B: Body<Data = Bytes> + Send + Unpin + 'static,
    B::Error: Into<BoxError>,
{
    let busy = Arc::new(watch::Sender::new(0usize));
    let mut changes = busy.subscribe();
    let counter = Arc::clone(&busy);
    let service = hyper::service::service_fn(move |req| {
        let request = InFlight::new(&counter);
        let response = handle(req);
        async move {
            response.await.map(|r| {
                r.map(|inner| TrackedBody {
                    inner,
                    rest: Bytes::new(),
                    _request: request,
                })
            })
        }
    });
    let conn = builder.serve_connection_with_upgrades(TokioIo::new(io), service);
    tokio::pin!(conn);
    if limit.is_zero() {
        return conn.await;
    }
    let mut allowed = limit;
    let mut closing = false;
    loop {
        let idle = *changes.borrow_and_update() == 0;
        tokio::select! {
            biased;
            done = conn.as_mut() => return done,
            // A request started or ended: restart the clock.
            _ = changes.changed() => {}
            () = tokio::time::sleep(allowed), if idle => {
                if closing {
                    return Ok(());
                }
                closing = true;
                allowed = limit.min(CLOSE_GRACE);
                conn.as_mut().graceful_shutdown();
            }
        }
    }
}

#[cfg(test)]
#[path = "oauth_head_timeout_tests.rs"]
mod tests;
