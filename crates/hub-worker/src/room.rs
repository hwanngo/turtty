use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Duration,
};

use futures_util::future::join_all;
use hub_core::{
    Grant, MachineChallenge, Revocation,
    relay::{self, FromMachine},
};
use protocol::{Bell, HubMessage, PING, PONG, close};
use serde::{Deserialize, Serialize};
use worker::{
    DurableObject, Env, Request, Response, Result, State, WebSocket, WebSocketIncomingMessage, WebSocketPair,
    WebSocketRequestResponsePair, durable_object, js_sys,
    wasm_bindgen::{self, JsCast, JsValue},
};

use crate::{
    App, now,
    rooms::{CLIENT, GRANT, ORIGIN},
};

/// Both kinds of peer ping every 25 seconds, so this allows two misses.
const SILENCE: i64 = 70;
const MAX_RINGING: usize = 8;
const CHECK_EVERY: Duration = Duration::from_secs(60);

const BROWSER: &str = "browser";
const MACHINE: &str = "machine";

/// Everything known about a socket. It is stored on the socket itself, because the object is
/// evicted from memory whenever it is idle while its sockets stay open.
#[derive(Serialize, Deserialize)]
enum Peer {
    /// A machine that still has to answer its challenge.
    Pending {
        challenge: MachineChallenge,
        origin: String,
        client: String,
    },
    /// A machine whose answer is being checked.
    Authenticating,
    Machine {
        since: i64,
        origin: String,
    },
    Browser {
        channel: u32,
        grant: Grant,
        origin: String,
        /// Missing on sockets from before an upgrade, which pinged long ago.
        #[serde(default)]
        since: i64,
    },
    /// A browser told to close before it took all its output, which stays in memory until it does.
    Leaving {
        user_id: String,
    },
    /// Told to close; whatever it still sends is ignored.
    Closed,
}

/// Relays between one machine and its browsers.
///
/// A machine sends each browser at most 256 KiB before it waits for an acknowledgement. A browser
/// that acknowledges what it never read is closed once twice as much is waiting for it.
#[durable_object]
pub struct Room {
    state: State,
    env: Env,
    /// How many revocations arrived. In memory, because it only matters to a request that is
    /// waiting, and that keeps the object alive.
    revocations: Cell<u64>,
    /// Bytes each user has sent since the machine last had nothing left to read. If the object is
    /// evicted, nothing was waiting.
    sent: RefCell<HashMap<String, usize>>,
    /// Bells being passed on right now.
    ringing: Cell<usize>,
}

impl DurableObject for Room {
    fn new(state: State, env: Env) -> Self {
        // Answered by the runtime without waking the object.
        if let Ok(pair) = WebSocketRequestResponsePair::new(PING, PONG) {
            state.set_websocket_auto_response(&pair);
        }
        Self { state, env, revocations: Cell::default(), sent: RefCell::default(), ringing: Cell::default() }
    }

    async fn fetch(&self, mut req: Request) -> Result<Response> {
        let header = |name| req.headers().get(name).map(Option::unwrap_or_default);
        match req.path().as_str() {
            "/online" => Response::ok(self.machine().is_some().to_string()),
            "/revoke" => {
                self.revoke(&req.json().await?);
                Response::ok("")
            }
            "/browser" => {
                let grant = serde_json::from_str(&header(GRANT)?)?;
                self.accept_browser(grant, header(ORIGIN)?).await
            }
            "/machine" => self.accept_machine(header(ORIGIN)?, header(CLIENT)?),
            _ => Response::error("not found", 404),
        }
    }

    async fn websocket_message(&self, socket: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        match peer(&socket) {
            Peer::Pending { challenge, origin, .. } => {
                self.authenticate(&socket, challenge, &origin, message).await
            }
            Peer::Machine { origin, .. } => self.relay_machine(message, &origin).await,
            Peer::Browser { channel, grant, origin, .. } => {
                self.relay_browser(&socket, channel, &grant, message);
                self.recheck(&socket, channel, grant, &origin).await;
            }
            Peer::Authenticating | Peer::Leaving { .. } | Peer::Closed => {}
        }
        Ok(())
    }

    async fn websocket_close(&self, socket: WebSocket, _: usize, _: String, _: bool) -> Result<()> {
        self.left(&socket, 1000).await;
        Ok(())
    }

    async fn websocket_error(&self, socket: WebSocket, _: worker::Error) -> Result<()> {
        self.left(&socket, 1011).await;
        Ok(())
    }

    /// Runs while browsers are watching, to notice peers that vanished without a goodbye and access
    /// that ended while nothing was sent.
    async fn alarm(&self) -> Result<Response> {
        self.drop_silent().await;
        let browsers: Vec<_> = self.state.get_websockets_with_tag(BROWSER);
        join_all(browsers.iter().map(async |socket| {
            if let Peer::Browser { channel, grant, origin, .. } = peer(socket) {
                self.recheck(socket, channel, grant, &origin).await;
            }
        }))
        .await;
        self.schedule_check().await?;
        Response::ok("")
    }
}

fn peer(socket: &WebSocket) -> Peer {
    socket.deserialize_attachment().ok().flatten().unwrap_or(Peer::Closed)
}

/// Sending fails only if the socket is already closing.
fn send(socket: &WebSocket, text: &str) {
    let _ = socket.send_with_str(text);
}

fn end(socket: &WebSocket, code: u16) {
    let left = match peer(socket) {
        Peer::Browser { grant, .. } => Peer::Leaving { user_id: grant.user_id },
        _ => Peer::Closed,
    };
    let _ = socket.serialize_attachment(left);
    let _ = socket.close(Some(code), Some(""));
}

fn tag(channel: u32) -> String {
    format!("c{channel}")
}

impl Room {
    fn hub(&self, origin: &str) -> Result<App> {
        crate::hub(&self.env, origin)
    }

    fn accept(&self, tags: &[&str], peer: &Peer) -> Result<(WebSocket, Response)> {
        let pair = WebSocketPair::new()?;
        self.state.accept_websocket_with_tags(&pair.server, tags);
        pair.server.serialize_attachment(peer)?;
        Ok((pair.server, Response::from_websocket(pair.client)?))
    }

    fn browsers(&self) -> impl Iterator<Item = (WebSocket, u32, Grant)> {
        self.state.get_websockets_with_tag(BROWSER).into_iter().filter_map(|socket| match peer(&socket) {
            Peer::Browser { channel, grant, .. } => Some((socket, channel, grant)),
            _ => None,
        })
    }

    fn machine(&self) -> Option<WebSocket> {
        self.state.get_websockets_with_tag(MACHINE).into_iter().find(
            |socket| matches!(peer(socket), Peer::Machine { since, .. } if self.is_alive(socket, since)),
        )
    }

    fn is_alive(&self, socket: &WebSocket, since: i64) -> bool {
        now() - since.max(self.last_ping(socket)) < SILENCE
    }

    /// When the runtime last answered this socket's ping, in Unix seconds.
    fn last_ping(&self, socket: &WebSocket) -> i64 {
        let state: &JsValue = self.state.as_raw().as_ref();
        js_sys::Reflect::get(state, &"getWebSocketAutoResponseTimestamp".into())
            .and_then(|method| method.dyn_into::<js_sys::Function>())
            .and_then(|method| method.call1(state, socket.as_ref().as_ref()))
            .and_then(|date| date.dyn_into::<js_sys::Date>())
            .map_or(0, |date| (date.get_time() / 1000.0) as i64)
    }

    /// Bytes sent to this socket that the network has not taken yet.
    fn waiting(socket: &WebSocket) -> usize {
        let socket: &JsValue = socket.as_ref().as_ref();
        js_sys::Reflect::get(socket, &"bufferedAmount".into()).ok().and_then(|n| n.as_f64()).unwrap_or(0.0)
            as usize
    }

    /// Ends the connections of browsers and of a machine that no longer ping. If they are only
    /// asleep, they notice when they wake and connect again.
    async fn drop_silent(&self) {
        for socket in self.state.get_websockets_with_tag(BROWSER) {
            if let Peer::Browser { channel, grant, since, .. } = peer(&socket)
                && !self.is_alive(&socket, since)
            {
                self.browser_left(&socket, channel, &grant, close::RESTART);
            }
        }
        for socket in self.state.get_websockets_with_tag(MACHINE) {
            if let Peer::Machine { since, .. } = peer(&socket)
                && !self.is_alive(&socket, since)
            {
                self.left(&socket, close::RESTART).await;
            }
        }
    }

    async fn schedule_check(&self) -> Result<()> {
        if self.browsers().next().is_none() || self.machine().is_none() {
            return Ok(());
        }
        let storage = self.state.storage();
        if storage.get_alarm().await?.is_none() {
            storage.set_alarm(CHECK_EVERY).await?;
        }
        Ok(())
    }

    fn announce(&self, online: bool) {
        for (socket, _, grant) in self.browsers() {
            send(&socket, &relay::status(&grant, online));
        }
    }

    async fn accept_browser(&self, grant: Grant, origin: String) -> Result<Response> {
        self.drop_silent().await;
        // Access may have been withdrawn since the Worker checked it. A revocation that arrives
        // during this check finds no socket to close, and the check may have read the database just
        // before it, so it has to be repeated. Nothing may be awaited between the last check and
        // accepting the socket.
        let hub = self.hub(&origin)?;
        let grant = loop {
            let revocations = self.revocations.get();
            let Some(grant) = hub.recheck(&grant, now()).await else {
                return Response::error("access withdrawn", 403);
            };
            if self.revocations.get() == revocations {
                break grant;
            }
        };
        // Someone who comes back again and again without reading must not leave more behind each time.
        let sockets = self.state.get_websockets_with_tag(BROWSER);
        let users = sockets.iter().filter_map(|socket| match peer(socket) {
            Peer::Browser { grant, .. } => Some(grant.user_id),
            Peer::Leaving { user_id } if Self::waiting(socket) > 0 => Some(user_id),
            _ => None,
        });
        if !relay::has_place(users, &grant.user_id) {
            return Response::error("too many connections", 429);
        }
        let channel = loop {
            // At random, because a counter would restart whenever the object is evicted.
            let channel = getrandom::u32().map_err(|error| error.to_string())?;
            if self.state.get_websockets_with_tag(&tag(channel)).is_empty() {
                break channel;
            }
        };
        let status = relay::status(&grant, self.machine().is_some());
        let peer = Peer::Browser { channel, grant, origin, since: now() };
        let (socket, response) = self.accept(&[BROWSER, &tag(channel)], &peer)?;
        send(&socket, &status);
        self.schedule_check().await?;
        Ok(response)
    }

    fn accept_machine(&self, origin: String, client: String) -> Result<Response> {
        let sockets = self.state.get_websockets_with_tag(MACHINE);
        let pending = sockets.iter().filter_map(|socket| match peer(socket) {
            Peer::Pending { client, .. } => Some((socket, client)),
            _ => None,
        });
        let (waiting, clients): (Vec<_>, Vec<_>) = pending.unzip();
        if let Some(oldest) = relay::crowded_out(&clients, &client) {
            end(waiting[oldest], close::PROTOCOL);
        }
        let challenge = MachineChallenge::new(now());
        let hello = relay::encode(&HubMessage::Challenge { nonce: challenge.nonce.clone() });
        let (socket, response) = self.accept(&[MACHINE], &Peer::Pending { challenge, origin, client })?;
        send(&socket, &hello);
        Ok(response)
    }

    async fn authenticate(
        &self,
        socket: &WebSocket,
        challenge: MachineChallenge,
        origin: &str,
        message: WebSocketIncomingMessage,
    ) {
        // A challenge is good for one attempt.
        if socket.serialize_attachment(Peer::Authenticating).is_err() {
            return end(socket, close::RESTART);
        }
        let id = self.state.id().name().unwrap_or_default();
        let answer = match &message {
            WebSocketIncomingMessage::String(text) => serde_json::from_str(text).ok(),
            WebSocketIncomingMessage::Binary(_) => None,
        };
        let verdict = match (self.hub(origin), answer) {
            (Ok(hub), Some(answer)) => hub.authenticate_machine(&id, challenge, &answer, now()).await,
            (Ok(_), None) => Err("expected authentication"),
            (Err(_), _) => Err("the hub is misconfigured"),
        };
        // The machine may have gone, or been removed, during the check.
        if !matches!(peer(socket), Peer::Authenticating) {
            return;
        }
        let version = match verdict {
            Ok(version) => version,
            Err(reason) => {
                send(socket, &relay::encode(&HubMessage::Refused { reason: reason.into() }));
                return end(socket, close::PROTOCOL);
            }
        };
        for old in self.state.get_websockets_with_tag(MACHINE) {
            if matches!(peer(&old), Peer::Machine { .. }) {
                end(&old, close::REPLACED);
            }
        }
        if socket.serialize_attachment(Peer::Machine { since: now(), origin: origin.to_owned() }).is_err() {
            return end(socket, close::RESTART);
        }
        send(socket, &relay::encode(&HubMessage::Welcome { version }));
        self.announce(true);
        let _ = self.schedule_check().await;
    }

    async fn relay_machine(&self, message: WebSocketIncomingMessage, origin: &str) {
        let (channel, text, bytes) = match message {
            WebSocketIncomingMessage::String(text) => match relay::machine_text(&text) {
                Some(FromMachine::Browser(channel, text)) => (channel, text, None),
                Some(FromMachine::Bell(bell)) => return self.ring(&bell, origin).await,
                None => return,
            },
            WebSocketIncomingMessage::Binary(bytes) => match relay::machine_binary(bytes) {
                Some((channel, bytes)) => (channel, String::new(), Some(bytes)),
                None => return,
            },
        };
        let Some(socket) = self.state.get_websockets_with_tag(&tag(channel)).into_iter().next() else {
            return;
        };
        let Peer::Browser { channel, grant, origin, .. } = peer(&socket) else { return };
        match bytes {
            Some(bytes) => drop(socket.send_with_bytes(bytes)),
            None => send(&socket, &text),
        }
        if Self::waiting(&socket) > 2 * relay::MAX_QUEUED {
            return self.browser_left(&socket, channel, &grant, close::TOO_SLOW);
        }
        self.recheck(&socket, channel, grant, &origin).await;
    }

    async fn ring(&self, bell: &Bell, origin: &str) {
        // A machine that sends them faster than they can be handled loses some.
        if self.ringing.get() >= MAX_RINGING {
            return;
        }
        self.ringing.set(self.ringing.get() + 1);
        if let Ok(hub) = self.hub(origin) {
            hub.ring(&self.state.id().name().unwrap_or_default(), bell, now()).await;
        }
        self.ringing.set(self.ringing.get() - 1);
    }

    fn relay_browser(
        &self,
        socket: &WebSocket,
        channel: u32,
        grant: &Grant,
        message: WebSocketIncomingMessage,
    ) {
        let size = match &message {
            WebSocketIncomingMessage::String(text) => text.len(),
            WebSocketIncomingMessage::Binary(bytes) => bytes.len(),
        };
        let (outcome, text) = match message {
            WebSocketIncomingMessage::String(text) => {
                (relay::browser_text(grant, channel, &text), Some(text))
            }
            WebSocketIncomingMessage::Binary(bytes) => (relay::browser_binary(grant, channel, bytes), None),
        };
        let machine = self.machine();
        if let (relay::FromBrowser::Text(_) | relay::FromBrowser::Binary(_), Some(machine)) =
            (&outcome, &machine)
            && !self.count(grant, machine, size)
        {
            return self.browser_left(socket, channel, grant, close::TOO_SLOW);
        }
        match (outcome, machine) {
            (relay::FromBrowser::Text(text), Some(machine)) => send(&machine, &text),
            (relay::FromBrowser::Binary(bytes), Some(machine)) => drop(machine.send_with_bytes(bytes)),
            (relay::FromBrowser::Text(_) | relay::FromBrowser::Binary(_), None) => {
                if let Some(text) = text {
                    send(socket, &relay::offline(&text));
                }
            }
            (relay::FromBrowser::Reply(reply), _) => send(socket, &relay::encode(&reply)),
            (relay::FromBrowser::Close(code), _) => self.browser_left(socket, channel, grant, code),
        }
    }

    /// Adds to what the machine still has to read. Returns false if this user has too much waiting.
    /// The runtime tells only the total, so both that and the user's own part must be too large.
    fn count(&self, grant: &Grant, machine: &WebSocket, size: usize) -> bool {
        let waiting = Self::waiting(machine);
        let mut sent = self.sent.borrow_mut();
        if waiting == 0 {
            sent.clear();
        }
        let own = sent.entry(grant.user_id.clone()).or_default();
        if waiting.min(*own) + size > relay::MAX_QUEUED_FOR_MACHINE {
            return false;
        }
        *own += size;
        true
    }

    /// Looks at the database again when a grant is a minute old. It runs after the message has been
    /// passed on, because waiting first would let later keystrokes overtake earlier ones.
    async fn recheck(&self, socket: &WebSocket, channel: u32, grant: Grant, origin: &str) {
        if !grant.is_stale(now()) {
            return;
        }
        let Peer::Browser { since, .. } = peer(socket) else { return };
        let store = |grant| {
            let origin = origin.to_owned();
            drop(socket.serialize_attachment(Peer::Browser { channel, grant, origin, since }));
        };
        // Marked as fresh meanwhile, so that a busy session starts only one check.
        store(Grant { checked_at: now(), ..grant.clone() });
        let Ok(hub) = self.hub(origin) else { return };
        let renewed = hub.recheck(&grant, now()).await;
        if matches!(peer(socket), Peer::Browser { .. }) {
            match renewed {
                Some(grant) => store(grant),
                None => self.browser_left(socket, channel, &grant, close::REVOKED),
            }
        }
    }

    fn browser_left(&self, socket: &WebSocket, channel: u32, grant: &Grant, code: u16) {
        end(socket, code);
        if let Some(machine) = self.machine() {
            send(&machine, &relay::browser_left(grant, channel));
        }
    }

    async fn left(&self, socket: &WebSocket, code: u16) {
        match peer(socket) {
            Peer::Browser { channel, grant, .. } => self.browser_left(socket, channel, &grant, code),
            Peer::Machine { .. } => {
                end(socket, code);
                self.announce(false);
                if let Ok(hub) = self.hub("https://unused.invalid") {
                    hub.machine_seen(&self.state.id().name().unwrap_or_default(), now()).await;
                }
            }
            Peer::Pending { .. } | Peer::Authenticating | Peer::Leaving { .. } | Peer::Closed => {
                end(socket, code);
            }
        }
    }

    fn revoke(&self, revocation: &Revocation) {
        self.revocations.set(self.revocations.get() + 1);
        for (socket, channel, grant) in self.browsers() {
            if grant.covered_by(revocation) {
                self.browser_left(&socket, channel, &grant, close::REVOKED);
            }
        }
        if revocation.machine_too {
            for socket in self.state.get_websockets_with_tag(MACHINE) {
                end(&socket, close::REVOKED);
            }
            self.announce(false);
        }
    }
}
