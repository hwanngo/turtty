//! Keeps strangers from using up the hub's connections.

use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, ready},
    time::Duration,
};

use axum_server::accept::Accept;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    time::{Sleep, sleep},
};

/// Every open terminal is a connection, and a household may share one address.
const MAX_PER_CLIENT: usize = 256;

/// How long a peer may take nothing of what is written to it. Until then, all of it is in memory.
const STALLED: Duration = Duration::from_secs(30);

/// How many connections each address has open.
#[derive(Clone, Default)]
struct Open(Arc<Mutex<HashMap<String, usize>>>);

impl Open {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enter(&self, address: IpAddr) -> Option<Place> {
        let client = hub_core::client_key(&address.to_string());
        let mut open = self.lock();
        let count = open.entry(client.clone()).or_default();
        if *count >= MAX_PER_CLIENT {
            return None;
        }
        *count += 1;
        Some(Place { client, open: self.clone() })
    }
}

/// Counts as one connection until it is dropped.
struct Place {
    client: String,
    open: Open,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut open = self.open.lock();
        if let Some(count) = open.get_mut(&self.client) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.client);
            }
        }
    }
}

/// Refuses a client's connections beyond [`MAX_PER_CLIENT`], before any TLS handshake.
#[derive(Clone)]
pub struct Limited<A> {
    inner: A,
    open: Open,
    behind_proxy: bool,
}

impl<A> Limited<A> {
    /// `behind_proxy` lifts the limit, because everyone then arrives from the same address.
    pub fn new(inner: A, behind_proxy: bool) -> Self {
        Self { inner, open: Open::default(), behind_proxy }
    }

    fn enter(&self, stream: &TcpStream) -> io::Result<Option<Place>> {
        let address = stream.peer_addr()?.ip().to_canonical();
        // A proxy on this machine, such as Tailscale Serve, also speaks for everyone.
        if self.behind_proxy || address.is_loopback() {
            return Ok(None);
        }
        self.open.enter(address).map(Some).ok_or_else(|| io::Error::other("too many connections"))
    }
}

impl<A, S> Accept<TcpStream, S> for Limited<A>
where
    A: Accept<Patient<TcpStream>, S>,
    A::Future: Send + 'static,
{
    type Stream = Counted<A::Stream>;
    type Service = A::Service;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let entered = self
            .enter(&stream)
            .map(|place| (place, self.inner.accept(Patient::new(stream, STALLED), service)));
        Box::pin(async move {
            let (place, accepted) = entered?;
            let (stream, service) = accepted.await?;
            Ok((Counted { stream, greeting: Some(0), _place: place }, service))
        })
    }
}

/// Gives up on a peer that has stopped reading, but not on a slow one: every byte the network takes
/// starts the time again, and there is none while nothing is written. It is below TLS, whose own
/// buffer would hide the progress.
pub struct Patient<S> {
    stream: S,
    limit: Duration,
    /// Runs while the network takes nothing.
    stalled: Option<Pin<Box<Sleep>>>,
}

impl<S> Patient<S> {
    fn new(stream: S, limit: Duration) -> Self {
        Self { stream, limit, stalled: None }
    }

    fn watch<T>(&mut self, cx: &mut Context, written: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if written.is_ready() {
            self.stalled = None;
            return written;
        }
        let limit = self.limit;
        ready!(self.stalled.get_or_insert_with(|| Box::pin(sleep(limit))).as_mut().poll(cx));
        Poll::Ready(Err(io::Error::new(io::ErrorKind::TimedOut, "the peer has stopped reading")))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Patient<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context, buf: &mut ReadBuf) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Patient<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context, buf: &[u8]) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.watch(cx, written)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        // A socket has nothing to flush, so this says nothing about the peer.
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        let shut = Pin::new(&mut self.stream).poll_shutdown(cx);
        self.watch(cx, shut)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        bufs: &[io::IoSlice],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.watch(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

/// How HTTP/2 without TLS begins. No HTTP/1 method does.
const HTTP2: &[u8] = b"PRI ";

/// A connection that gives its place back when it ends, also after becoming a WebSocket.
///
/// It refuses HTTP/2, which has no time limit between requests. `http1_only` of axum-server would
/// also refuse WebSockets.
pub struct Counted<S> {
    stream: S,
    /// How much of [`HTTP2`] has arrived, until something else does.
    greeting: Option<usize>,
    _place: Option<Place>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context, buf: &mut ReadBuf) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.stream).poll_read(cx, buf);
        for byte in &buf.filled()[before..] {
            let Some(matched) = self.greeting else { break };
            self.greeting = (*byte == HTTP2[matched]).then_some(matched + 1);
            if self.greeting == Some(HTTP2.len()) {
                return Poll::Ready(Err(io::Error::other("HTTP/2 is not supported")));
            }
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
        bufs: &[io::IoSlice],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, duplex};

    #[tokio::test(start_paused = true)]
    async fn only_a_peer_that_reads_nothing_is_given_up() {
        let (hub, mut peer) = duplex(10);
        let mut hub = Patient::new(hub, STALLED);
        hub.write_all(&[0; 10]).await.unwrap();
        sleep(10 * STALLED).await;

        // It needs far longer than the limit for all of it, but never as long for one byte.
        let slow = async {
            for _ in 0..50 {
                sleep(STALLED - Duration::from_secs(1)).await;
                peer.read_u8().await.unwrap();
            }
        };
        let (written, ()) = tokio::join!(hub.write_all(&[0; 50]), slow);
        written.unwrap();

        let started = tokio::time::Instant::now();
        // Flushing succeeds at any time, and must not start the time again.
        let write = tokio::time::timeout(STALLED / 2, hub.write_all(&[0; 1])).await;
        assert!(write.is_err(), "nobody reads");
        hub.flush().await.unwrap();
        let error = hub.write_all(&[0; 1]).await.unwrap_err();
        assert_eq!((error.kind(), started.elapsed().as_secs()), (io::ErrorKind::TimedOut, STALLED.as_secs()));
    }

    #[test]
    fn one_address_cannot_take_every_connection() {
        let open = Open::default();
        let stranger = "192.0.2.1".parse().unwrap();
        let mut places: Vec<_> = (0..MAX_PER_CLIENT).map(|_| open.enter(stranger).unwrap()).collect();
        assert!(open.enter(stranger).is_none());
        assert!(open.enter("192.0.2.2".parse().unwrap()).is_some(), "others still get in");
        places.pop();
        places.push(open.enter(stranger).expect("a closed connection makes room"));
        places.clear();
        assert!(open.lock().is_empty());
    }
}
