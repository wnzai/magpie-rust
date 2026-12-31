//! Shared HTTP/1 accept loop for every Magpie-Rust listener.
//!
//! `axum::serve` builds hyper connections without a timer, so hyper's
//! `header_read_timeout` never fires and a client that sends half a request
//! keeps its connection (and buffers) forever. This loop installs a
//! `TokioTimer`, enforces the header read timeout, and wraps every request
//! body so a stalled upload fails after the same idle period. Only reads from
//! the client are timed: response bodies (including long SSE streams) are
//! never cut off here.

use std::{
    error::Error,
    fmt,
    future::Future,
    io,
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
    time::Duration,
};

use axum::{Router, body::Body, extract::ConnectInfo};
use bytes::Bytes;
use http_body::{Body as HttpBody, Frame, SizeHint};
use hyper::{Request, body::Incoming, server::conn::http1};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
    service::TowerToHyperService,
};
use tokio::{net::TcpListener, time::Sleep};
use tower::ServiceExt as _;

const DEFAULT_CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Idle limit for reading a client request: the whole header block, and the
/// gap between body frames. `MAGPIE_RUST_CLIENT_READ_TIMEOUT_SECS` (1-3600)
/// overrides the 30 second default.
pub(crate) fn client_read_timeout() -> Duration {
    static TIMEOUT: OnceLock<Duration> = OnceLock::new();
    *TIMEOUT.get_or_init(|| {
        std::env::var("MAGPIE_RUST_CLIENT_READ_TIMEOUT_SECS")
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .filter(|secs| (1..=3_600).contains(secs))
            .map_or(DEFAULT_CLIENT_READ_TIMEOUT, Duration::from_secs)
    })
}

/// The client stopped sending its request body for longer than the limit.
#[derive(Debug)]
pub(crate) struct ClientReadTimeout;

impl fmt::Display for ClientReadTimeout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("client stopped sending the request body")
    }
}

impl Error for ClientReadTimeout {}

pub(crate) fn is_client_read_timeout(mut err: &(dyn Error + 'static)) -> bool {
    loop {
        if err.is::<ClientReadTimeout>() {
            return true;
        }
        match err.source() {
            Some(source) => err = source,
            None => return false,
        }
    }
}

/// Request body that fails when no frame arrives within `idle`. The timer is
/// armed only while the handler is waiting for data and restarts after every
/// frame, so slow uploads that keep making progress still complete.
struct IdleBody {
    inner: Incoming,
    idle: Duration,
    sleep: Option<Pin<Box<Sleep>>>,
}

impl HttpBody for IdleBody {
    type Data = Bytes;
    type Error = Box<dyn Error + Send + Sync>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = &mut *self;
        if let Poll::Ready(frame) = Pin::new(&mut this.inner).poll_frame(cx) {
            this.sleep = None;
            return Poll::Ready(frame.map(|frame| frame.map_err(Into::into)));
        }
        let idle = this.idle;
        let sleep = this
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(idle)));
        match sleep.as_mut().poll(cx) {
            Poll::Ready(()) => {
                this.sleep = None;
                Poll::Ready(Some(Err(Box::new(ClientReadTimeout))))
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// What a non-consuming look at a client's socket shows while its request
/// waits before its body is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeerState {
    /// Nothing unread and the connection is open.
    Quiet,
    /// The client closed (FIN) or reset (RST) the connection.
    Gone,
    /// Bytes are waiting to be read. A FIN or RST behind them cannot be seen
    /// without reading them, so the connection's liveness is unknown.
    Unknown,
}

/// A request's view of its connection's socket. It can only look while the
/// connection still owns the socket: `ClientIo` marks it closed before the
/// descriptor is dropped, under the same lock, so a look never reaches a
/// reused descriptor.
#[derive(Clone)]
pub(crate) struct PeerSocket {
    #[cfg(any(unix, windows))]
    raw: Arc<std::sync::Mutex<Option<RawSocket>>>,
}

#[cfg(unix)]
type RawSocket = std::os::fd::RawFd;
#[cfg(windows)]
type RawSocket = std::os::windows::io::RawSocket;

impl PeerSocket {
    /// Peeks one byte without consuming it. Never blocks: the socket is
    /// non-blocking while tokio owns it.
    pub(crate) fn state(&self) -> PeerState {
        #[cfg(any(unix, windows))]
        {
            let raw = self.raw.lock().unwrap_or_else(|e| e.into_inner());
            let Some(raw) = *raw else {
                return PeerState::Gone;
            };
            // SAFETY: `raw` stays open while the lock is held: `ClientIo`
            // takes the lock and clears it before its socket is dropped.
            #[cfg(unix)]
            let socket = unsafe { std::os::fd::BorrowedFd::borrow_raw(raw) };
            #[cfg(windows)]
            let socket = unsafe { std::os::windows::io::BorrowedSocket::borrow_raw(raw) };
            let mut byte = [std::mem::MaybeUninit::<u8>::uninit()];
            match socket2::SockRef::from(&socket).peek(&mut byte) {
                Ok(0) => PeerState::Gone,
                Ok(_) => PeerState::Unknown,
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    PeerState::Quiet
                }
                Err(_) => PeerState::Gone,
            }
        }
        #[cfg(not(any(unix, windows)))]
        PeerState::Unknown
    }
}

/// The accepted stream, shared with its requests' `PeerSocket` by
/// descriptor only. Reads and writes are the stream's own.
struct ClientIo {
    stream: tokio::net::TcpStream,
    #[cfg(any(unix, windows))]
    raw: Arc<std::sync::Mutex<Option<RawSocket>>>,
}

impl ClientIo {
    fn new(stream: tokio::net::TcpStream) -> (Self, PeerSocket) {
        #[cfg(unix)]
        let raw = Arc::new(std::sync::Mutex::new(Some(
            std::os::fd::AsRawFd::as_raw_fd(&stream),
        )));
        #[cfg(windows)]
        let raw = Arc::new(std::sync::Mutex::new(Some(
            std::os::windows::io::AsRawSocket::as_raw_socket(&stream),
        )));
        let peer = PeerSocket {
            #[cfg(any(unix, windows))]
            raw: raw.clone(),
        };
        (
            Self {
                stream,
                #[cfg(any(unix, windows))]
                raw,
            },
            peer,
        )
    }
}

impl Drop for ClientIo {
    fn drop(&mut self) {
        // Runs before `stream` is dropped and its descriptor closed.
        #[cfg(any(unix, windows))]
        {
            *self.raw.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

impl tokio::io::AsyncRead for ClientIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for ClientIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

fn is_connection_error(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    )
}

/// Serves `router` on `listener` until `shutdown` resolves, then stops
/// accepting and waits for open connections to finish, like
/// `axum::serve(..).with_graceful_shutdown(..)`. Every request carries
/// `ConnectInfo<SocketAddr>`, matching `into_make_service_with_connect_info`.
pub(crate) async fn serve(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()>,
) -> io::Result<()> {
    let timeout = client_read_timeout();
    let mut builder = http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(timeout);
    let graceful = GracefulShutdown::new();
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (stream, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) if is_connection_error(&err) => continue,
                Err(_) => {
                    // Usually EMFILE: give open connections time to close.
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let (stream, peer_socket) = ClientIo::new(stream);
        let service = router
            .clone()
            .map_request(move |request: Request<Incoming>| {
                let mut request = request.map(|inner| {
                    Body::new(IdleBody {
                        inner,
                        idle: timeout,
                        sleep: None,
                    })
                });
                request.extensions_mut().insert(ConnectInfo(peer));
                request.extensions_mut().insert(peer_socket.clone());
                request
            });
        let connection =
            builder.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
        let connection = graceful.watch(connection);
        tokio::spawn(async move {
            let _ = connection.await;
        });
    }
    drop(listener);
    graceful.shutdown().await;
    Ok(())
}
