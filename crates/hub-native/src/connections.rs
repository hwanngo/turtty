//! Keeps strangers from using up the hub's connections.

use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll},
};

use axum_server::accept::Accept;
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};

/// Every open terminal is a connection, and a household may share one address.
const MAX_PER_CLIENT: usize = 256;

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
    A: Accept<TcpStream, S>,
    A::Future: Send + 'static,
{
    type Stream = Counted<A::Stream>;
    type Service = A::Service;
    type Future = Pin<Box<dyn Future<Output = io::Result<(Self::Stream, Self::Service)>> + Send>>;

    fn accept(&self, stream: TcpStream, service: S) -> Self::Future {
        let entered = self.enter(&stream).map(|place| (place, self.inner.accept(stream, service)));
        Box::pin(async move {
            let (place, accepted) = entered?;
            let (stream, service) = accepted.await?;
            Ok((Counted { stream, greeting: Some(0), _place: place }, service))
        })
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
