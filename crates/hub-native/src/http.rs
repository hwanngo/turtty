use std::{
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, DefaultBodyLimit, Path, Request, State, WebSocketUpgrade,
        ws::{CloseFrame, Message, WebSocket},
    },
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use hub_core::{Grant, Hub, MachineChallenge, relay};
use protocol::{Bell, HubMessage, PING, PONG, close};
use rust_embed::RustEmbed;
use tokio::{
    sync::{mpsc, watch},
    time::Sleep,
};
use tower_http::compression::{
    CompressionLayer,
    predicate::{DefaultPredicate, NotForContentType, Predicate},
};

use crate::{
    Rooms, Sqlite,
    rooms::{Outbox, Peer},
};

pub type App = Arc<Hub<Sqlite, Rooms>>;

const MAX_BODY: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Both kinds of peer ping every 25 seconds, so this allows two misses.
const SILENCE: Duration = Duration::from_secs(70);

/// The built web app. It may be absent in development, where Vite serves it instead.
#[derive(RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Assets;

pub fn router(hub: App, client_address_header: Option<HeaderName>) -> Router {
    let csp = hub_core::content_security_policy(hub.origin());
    let csp = HeaderValue::from_str(&csp).expect("an origin is a valid header value");
    // Only for the app's own files. Answers of the API may hold secrets next to text that somebody
    // else chose, whose compressed size would give them away. Fonts are compressed already.
    let compression = CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("font/")));
    let secure = hub.origin().starts_with("https://");
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/{*path}", any(api))
        .route("/ws/machines/{id}", get(browser_socket))
        .route("/ws/agent/{id}", get(machine_socket))
        .fallback_service(get(asset).layer(compression))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(axum::middleware::from_fn(give_up))
        .layer(axum::middleware::map_response(move |mut response: Response| {
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_SECURITY_POLICY, csp.clone());
            for (name, value) in hub_core::SECURITY_HEADERS {
                headers.insert(*name, HeaderValue::from_static(value));
            }
            if secure {
                headers.insert(
                    header::STRICT_TRANSPORT_SECURITY,
                    HeaderValue::from_static(hub_core::STRICT_TRANSPORT_SECURITY),
                );
            }
            std::future::ready(response)
        }))
        .layer(axum::middleware::map_request(move |mut request: Request| {
            let address = client_address_header.as_ref().and_then(|name| forwarded(request.headers(), name));
            let client = request.extensions_mut().get_mut::<ConnectInfo<SocketAddr>>();
            if let (Some(address), Some(ConnectInfo(client))) = (address, client) {
                client.set_ip(address);
            }
            std::future::ready(request)
        }))
        .with_state(hub)
}

/// The address the nearest proxy added, which is the last one. The others are what the client
/// claims. Without an address, everyone shares the allowance of the proxy.
fn forwarded(headers: &HeaderMap, name: &HeaderName) -> Option<IpAddr> {
    let last = headers.get_all(name).iter().next_back()?.to_str().ok()?.rsplit(',').next()?.trim();
    let with_port = last.parse().map(|address: SocketAddr| address.ip());
    with_port.or_else(|_| last.trim_matches(['[', ']']).parse()).ok()
}

/// Ends requests whose body never arrives. A WebSocket's request is over once it is accepted.
async fn give_up(request: Request, next: axum::middleware::Next) -> Response {
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as i64)
}

fn request(
    method: hub_core::Method,
    path: &str,
    headers: &HeaderMap,
    client: SocketAddr,
    body: Vec<u8>,
) -> hub_core::Request {
    let text = |name| headers.get(name).and_then(|v: &HeaderValue| v.to_str().ok()).map(str::to_owned);
    hub_core::Request {
        method,
        path: path.to_owned(),
        origin: text(header::ORIGIN),
        cookie: text(header::COOKIE),
        body,
        client: client.ip().to_string(),
        now: now(),
    }
}

fn respond(response: hub_core::Response) -> Response {
    let mut out = (
        StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")],
        response.body,
    )
        .into_response();
    for cookie in response.set_cookies {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            out.headers_mut().append(header::SET_COOKIE, value);
        }
    }
    out
}

async fn api(
    State(hub): State<App>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let method = match method {
        Method::GET => hub_core::Method::Get,
        Method::POST => hub_core::Method::Post,
        Method::PATCH => hub_core::Method::Patch,
        Method::DELETE => hub_core::Method::Delete,
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    };
    respond(hub.handle(&request(method, uri.path(), &headers, client, body.into())).await)
}

async fn asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // Unknown paths are routes of the single-page app; unknown files are errors.
    let (path, file) = match Assets::get(path) {
        Some(file) => (path, Some(file)),
        None if path.starts_with("assets/") => (path, None),
        None => ("index.html", Assets::get("index.html")),
    };
    let Some(file) = file else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let cache = if path.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mut kind = mime_guess::from_path(path).first_or_octet_stream().to_string();
    if kind.starts_with("text/") {
        kind.push_str("; charset=utf-8");
    }
    let headers = [(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, cache.to_owned())];
    (headers, Body::from(file.data)).into_response()
}

async fn browser_socket(
    State(hub): State<App>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    Path(machine_id): Path<String>,
    uri: Uri,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let request = request(hub_core::Method::Get, uri.path(), &headers, client, Vec::new());
    match hub.authorize_socket(&request, &machine_id).await {
        Ok(grant) => {
            // Room for the largest input frame; text has a lower limit.
            let largest = protocol::HEADER_LEN + protocol::MAX_PAYLOAD;
            // Without its own limit, a frame is buffered whole before the message is measured.
            let upgrade = upgrade.max_message_size(largest).max_frame_size(largest);
            upgrade.on_upgrade(move |socket| browser(hub, grant, socket))
        }
        Err(error) => respond(error.into()),
    }
}

async fn machine_socket(
    State(hub): State<App>,
    ConnectInfo(client): ConnectInfo<SocketAddr>,
    Path(machine_id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    match hub.has_machine(&machine_id).await {
        Ok(true) => {}
        Ok(false) => return (StatusCode::NOT_FOUND, "unknown machine").into_response(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
    let client = hub_core::client_key(&client.ip().to_string());
    upgrade
        .max_message_size(relay::MAX_TEXT)
        .max_frame_size(relay::MAX_TEXT)
        .on_upgrade(move |socket| machine(hub, machine_id, client, socket))
}

/// What the socket's owner should do next.
enum Next {
    Received(Message),
    Ended,
}

async fn closed(order: &mut watch::Receiver<Option<u16>>) -> u16 {
    let code = order.wait_for(Option::is_some).await.ok().and_then(|code| *code);
    code.unwrap_or(close::RESTART)
}

/// Returns whether the message was sent. A peer that stops reading must not hold the task beyond its
/// close order.
async fn write(
    socket: &mut WebSocket,
    message: Message,
    close: &mut watch::Receiver<Option<u16>>,
    silence: Pin<&mut Sleep>,
) -> bool {
    tokio::select! {
        sent = socket.send(message) => sent.is_ok(),
        _ = closed(close) => false,
        () = silence => false,
    }
}

/// Writes queued messages until the peer says something, goes silent or must be closed.
/// Not cancel safe: a message being written would be lost.
async fn next(socket: &mut WebSocket, outbox: &mut Outbox) -> Next {
    let silence = tokio::time::sleep(SILENCE);
    tokio::pin!(silence);
    loop {
        tokio::select! {
            biased;
            code = closed(&mut outbox.close) => {
                end(socket, code).await;
                return Next::Ended;
            }
            received = socket.recv() => match received {
                Some(Ok(Message::Text(text))) if text.as_str() == PING => {
                    silence.as_mut().reset(tokio::time::Instant::now() + SILENCE);
                    let pong = Message::Text(PONG.into());
                    if !write(socket, pong, &mut outbox.close, silence.as_mut()).await {
                        return Next::Ended;
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Next::Ended,
                Some(Ok(message)) => return Next::Received(message),
            },
            Some(queued) = outbox.messages.recv() => {
                let (message, written) = queued.take();
                if !write(socket, message, &mut outbox.close, silence.as_mut()).await {
                    return Next::Ended;
                }
                written();
            }
            () = &mut silence => return Next::Ended,
        }
    }
}

async fn end(socket: &mut WebSocket, code: u16) {
    let frame = Message::Close(Some(CloseFrame { code, reason: "".into() }));
    let _ = tokio::time::timeout(Duration::from_secs(1), socket.send(frame)).await;
}

async fn browser(hub: App, grant: Grant, mut socket: WebSocket) {
    let rooms = hub.live.clone();
    let (peer, mut outbox) = Peer::new();
    let Some(channel) = rooms.browser_joined(grant.clone(), peer.clone()) else {
        return end(&mut socket, close::TOO_SLOW).await;
    };
    let rechecks = tokio::spawn(recheck(hub, grant.clone(), peer.clone()));
    while let Next::Received(message) = next(&mut socket, &mut outbox).await {
        let (outcome, text) = match message {
            Message::Text(text) => (relay::browser_text(&grant, channel, &text), Some(text)),
            Message::Binary(bytes) => (relay::browser_binary(&grant, channel, bytes.into()), None),
            _ => continue,
        };
        let delivered = match outcome {
            relay::FromBrowser::Text(text) => rooms.to_machine(&grant, &peer, Message::Text(text.into())),
            relay::FromBrowser::Binary(bytes) => {
                rooms.to_machine(&grant, &peer, Message::Binary(bytes.into()))
            }
            relay::FromBrowser::Reply(reply) => {
                peer.send(Message::Text(relay::encode(&reply).into()));
                true
            }
            relay::FromBrowser::Close(code) => {
                peer.close(code);
                true
            }
        };
        if !delivered && let Some(text) = text {
            peer.send(Message::Text(relay::offline(&text).into()));
        }
    }
    rechecks.abort();
    rooms.browser_left(&grant.machine_id, channel);
    tracing::debug!(channel, machine = %grant.machine_id, "browser left");
}

/// Closes the browser once its access is gone. The first check runs at once, because access may
/// have been withdrawn between authorising the socket and joining the room.
async fn recheck(hub: App, mut grant: Grant, peer: Peer) {
    loop {
        match hub.recheck(&grant, now()).await {
            Some(renewed) => grant = renewed,
            None => return peer.close(close::REVOKED),
        }
        tokio::time::sleep(Duration::from_secs(Grant::MAX_AGE as u64)).await;
    }
}

/// Passes on one machine's bells, one at a time, for as long as the returned sender lives.
fn ring(hub: App, machine_id: String) -> mpsc::Sender<Bell> {
    let (sender, mut bells) = mpsc::channel(16);
    tokio::spawn(async move {
        while let Some(bell) = bells.recv().await {
            hub.ring(&machine_id, &bell, now()).await;
        }
    });
    sender
}

async fn machine(hub: App, machine_id: String, client: String, mut socket: WebSocket) {
    let (peer, mut outbox) = Peer::new();
    let waiting = hub.live.machine_waits(&machine_id, client, peer.clone());
    let challenge = MachineChallenge::new(now());
    let hello = relay::encode(&HubMessage::Challenge { nonce: challenge.nonce.clone() });
    if socket.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    let answer = tokio::select! {
        answer = tokio::time::timeout(Duration::from_secs(10), socket.recv()) => answer,
        code = closed(&mut outbox.close) => return end(&mut socket, code).await,
    };
    drop(waiting);
    let Ok(Some(Ok(Message::Text(answer)))) = answer else { return };
    let verdict = match serde_json::from_str(&answer) {
        Ok(answer) => hub.authenticate_machine(&machine_id, challenge, &answer, now()).await,
        Err(_) => Err("expected authentication"),
    };
    let version = match verdict {
        Ok(version) => version,
        Err(reason) => {
            tracing::warn!(machine = %machine_id, reason, "refused a machine");
            let refusal = relay::encode(&HubMessage::Refused { reason: reason.into() });
            let _ = socket.send(Message::Text(refusal.into())).await;
            return end(&mut socket, close::PROTOCOL).await;
        }
    };
    peer.send(Message::Text(relay::encode(&HubMessage::Welcome { version }).into()));
    let rooms = hub.live.clone();
    let generation = rooms.machine_joined(&machine_id, peer);
    tracing::info!(machine = %machine_id, generation, "machine connected");
    let bells = ring(hub.clone(), machine_id.clone());
    while let Next::Received(message) = next(&mut socket, &mut outbox).await {
        if let Some(bell) = rooms.from_machine(&machine_id, generation, message) {
            // A machine that sends them faster than they can be handled loses some.
            let _ = bells.try_send(bell);
        }
    }
    rooms.machine_left(&machine_id, generation);
    hub.machine_seen(&machine_id, now()).await;
    tracing::info!(machine = %machine_id, generation, "machine disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_nearest_proxy_is_believed() {
        let name = HeaderName::from_static("x-forwarded-for");
        let client = |values: &[&'static str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(&name, HeaderValue::from_static(value));
            }
            forwarded(&headers, &name).map(|address| address.to_string())
        };
        assert_eq!(client(&["192.0.2.1"]).as_deref(), Some("192.0.2.1"));
        assert_eq!(client(&["10.0.0.1, 192.0.2.1"]).as_deref(), Some("192.0.2.1"));
        assert_eq!(client(&["10.0.0.1", "10.0.0.2,2001:db8::1"]).as_deref(), Some("2001:db8::1"));
        assert_eq!(client(&["192.0.2.1:5000"]).as_deref(), Some("192.0.2.1"));
        assert_eq!(client(&["[2001:db8::1]:5000"]).as_deref(), Some("2001:db8::1"));
        assert_eq!(client(&["[2001:db8::1]"]).as_deref(), Some("2001:db8::1"));
        for useless in [&[] as &[&str], &[""], &["unknown"], &["192.0.2.1, "], &["192.0.2.1", "_hidden"]] {
            assert_eq!(client(useless), None, "{useless:?}");
        }
    }
}
