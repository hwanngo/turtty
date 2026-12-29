//! Keeps one outbound WebSocket to a hub alive and feeds it to the engine.

use std::{io, net::SocketAddr, time::Duration};

use futures_util::{SinkExt, StreamExt};
use protocol::{Frame, HubMessage, PING, PONG, close};
use thiserror::Error;
use tokio::{
    net::{TcpStream, lookup_host},
    sync::mpsc,
    task::JoinSet,
    time::{Instant, MissedTickBehavior, interval, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

use crate::{
    engine::{Connection, Inbound},
    identity::Identity,
};

const HANDSHAKE: Duration = Duration::from_secs(15);
/// How long each of a hub's addresses is tried alone, before the next one joins in.
const HEAD_START: Duration = Duration::from_millis(250);
const PING_EVERY: Duration = Duration::from_secs(25);
/// Two missed pings and some slack.
const SILENCE: Duration = Duration::from_secs(60);
const FIRST_DELAY: Duration = Duration::from_millis(500);
const LONGEST_DELAY: Duration = Duration::from_secs(30);
/// A connection that lasted this long resets the delay.
const STABLE: Duration = Duration::from_secs(60);
/// Frames waiting for the network. Few, so that control messages overtake output quickly.
const DATA_QUEUE: usize = 4;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Error)]
enum Failure {
    #[error("{0}")]
    Network(Box<Error>),
    #[error("the hub did not answer in time")]
    Timeout,
    #[error("the hub closed the connection (code {0})")]
    Closed(u16),
    #[error("the hub refused this machine: {0}")]
    Refused(String),
    #[error("unexpected message from the hub")]
    Protocol,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Network(Box::new(error))
    }
}

/// Reconnects forever. `address` is where to reach the hub, which differs from its public origin
/// when the hub runs in this very process.
pub async fn run(identity: Identity, address: String, engine: mpsc::Sender<Connection>) {
    let mut ceiling = FIRST_DELAY;
    loop {
        let started = Instant::now();
        let failure = match serve(&identity, &address, &engine).await {
            Ok(()) => return,
            Err(failure) => failure,
        };
        if started.elapsed() >= STABLE {
            ceiling = FIRST_DELAY;
        }
        if matches!(failure, Failure::Refused(_) | Failure::Closed(close::REPLACED | close::REVOKED)) {
            ceiling = LONGEST_DELAY;
        }
        // Full jitter: after a hub restart, machines must not all return at once.
        let delay = ceiling.mul_f64(random_fraction()).max(Duration::from_millis(100));
        tracing::warn!(hub = %identity.hub, %failure, retry_in = ?delay, "disconnected from the hub");
        tokio::time::sleep(delay).await;
        ceiling = (ceiling * 2).min(LONGEST_DELAY);
    }
}

fn random_fraction() -> f64 {
    let mut bytes = [0; 4];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    f64::from(u32::from_ne_bytes(bytes)) / f64::from(u32::MAX)
}

/// Returns `Ok` only once the engine has stopped.
async fn serve(identity: &Identity, address: &str, engine: &mpsc::Sender<Connection>) -> Result<(), Failure> {
    let mut socket =
        timeout(HANDSHAKE, handshake(identity, address)).await.map_err(|_| Failure::Timeout)??;
    tracing::info!(hub = %identity.hub, "connected to the hub");
    let (inbound_tx, inbound) = mpsc::channel(256);
    let (control, mut control_rx) = mpsc::unbounded_channel();
    let (data, mut data_rx) = mpsc::channel::<Frame>(DATA_QUEUE);
    if engine.send(Connection { inbound, control, data }).await.is_err() {
        return Ok(());
    }

    let (mut sink, mut stream) = socket_split(&mut socket);
    let write = async {
        let mut ping = interval(PING_EVERY);
        ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            let message = tokio::select! {
                biased;
                _ = ping.tick() => Message::text(PING),
                control = control_rx.recv() => match control {
                    Some(message) => Message::text(encode(&message)),
                    None => return Ok(()),
                },
                data = data_rx.recv() => match data {
                    Some(frame) => Message::binary(frame.encode()),
                    None => return Ok(()),
                },
            };
            sink.send(message).await?;
        }
    };
    let read = async {
        loop {
            let message = timeout(SILENCE, stream.next()).await.map_err(|_| Failure::Timeout)?;
            let inbound = match message {
                Some(Ok(Message::Text(text))) if text.as_str() == PONG => continue,
                Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                    Ok(message) => Inbound::Message(message),
                    // Most likely a message type newer than this service.
                    Err(error) => {
                        tracing::debug!(%error, "ignoring an unknown hub message");
                        continue;
                    }
                },
                Some(Ok(Message::Binary(bytes))) => {
                    Inbound::Frame(Frame::decode(&bytes).map_err(|_| Failure::Protocol)?)
                }
                Some(Ok(Message::Close(frame))) => {
                    return Err(Failure::Closed(frame.map_or(1005, |frame| frame.code.into())));
                }
                Some(Ok(_)) => continue,
                Some(Err(error)) => return Err(error.into()),
                None => return Err(Failure::Closed(1006)),
            };
            if inbound_tx.send(inbound).await.is_err() {
                return Ok(());
            }
        }
    };
    tokio::select! {
        result = write => result,
        result = read => result,
    }
}

type Halves<'a> = (
    futures_util::stream::SplitSink<&'a mut Socket, Message>,
    futures_util::stream::SplitStream<&'a mut Socket>,
);

fn socket_split(socket: &mut Socket) -> Halves<'_> {
    socket.split()
}

/// Connects to whichever address answers first. A network may have IPv6 addresses but no way there,
/// and trying one after the other would use up all the time on those.
async fn reach(addresses: impl Iterator<Item = SocketAddr>) -> io::Result<TcpStream> {
    let mut attempts = JoinSet::new();
    let mut head_start = Duration::ZERO;
    for address in addresses {
        attempts.spawn(async move {
            tokio::time::sleep(head_start).await;
            TcpStream::connect(address).await
        });
        head_start += HEAD_START;
    }
    let mut failure = io::Error::new(io::ErrorKind::NotFound, "the hub's name has no address");
    while let Some(attempt) = attempts.join_next().await {
        match attempt.map_err(io::Error::other).flatten() {
            Ok(stream) => return Ok(stream),
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

async fn connect(url: &str) -> Result<Socket, Error> {
    let request = url.into_client_request()?;
    let uri = request.uri();
    let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
    let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("wss") { 443 } else { 80 });
    let stream = reach(lookup_host((host, port)).await?).await?;
    Ok(client_async_tls(request, stream).await?.0)
}

async fn handshake(identity: &Identity, address: &str) -> Result<Socket, Failure> {
    let url = format!("{}/ws/agent/{}", address.replacen("http", "ws", 1), identity.machine_id);
    let mut socket = connect(&url).await.map_err(|error| match error {
        Error::Http(response) if response.status() == 404 => {
            Failure::Refused("the hub does not know it; it may have been removed there".into())
        }
        error => error.into(),
    })?;
    let HubMessage::Challenge { nonce } = receive(&mut socket).await? else {
        return Err(Failure::Protocol);
    };
    let answer = identity.answer(&nonce).ok_or(Failure::Protocol)?;
    socket.send(Message::text(encode(&answer))).await?;
    match receive(&mut socket).await? {
        HubMessage::Welcome { .. } => Ok(socket),
        HubMessage::Refused { reason } => Err(Failure::Refused(reason)),
        _ => Err(Failure::Protocol),
    }
}

async fn receive(socket: &mut Socket) -> Result<HubMessage, Failure> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                return serde_json::from_str(&text).map_err(|_| Failure::Protocol);
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(Message::Close(frame))) => {
                return Err(Failure::Closed(frame.map_or(1005, |frame| frame.code.into())));
            }
            Some(Ok(_)) => return Err(Failure::Protocol),
            Some(Err(error)) => return Err(error.into()),
            None => return Err(Failure::Closed(1006)),
        }
    }
}

fn encode(message: &protocol::MachineMessage) -> String {
    serde_json::to_string(message).expect("protocol types serialise")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpSocket;

    /// An address where connecting takes forever: a listener whose queue is full.
    async fn dead() -> (SocketAddr, impl Sized) {
        let socket = TcpSocket::new_v4().unwrap();
        socket.bind(([127, 0, 0, 1], 0).into()).unwrap();
        let listener = socket.listen(1).unwrap();
        let address = listener.local_addr().unwrap();
        let mut queue = Vec::new();
        while let Ok(stream) = timeout(Duration::from_millis(300), TcpStream::connect(address)).await {
            queue.push(stream.unwrap());
        }
        (address, (listener, queue))
    }

    #[tokio::test]
    async fn a_dead_address_does_not_keep_a_machine_offline() {
        let (dead, _queue) = dead().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let alive = listener.local_addr().unwrap();
        let started = Instant::now();
        let stream = reach([dead, dead, alive].into_iter()).await.unwrap();
        assert_eq!(stream.peer_addr().unwrap(), alive);
        assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());

        drop(listener);
        let refused = reach([alive].into_iter()).await.unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
        assert_eq!(reach(std::iter::empty()).await.unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
