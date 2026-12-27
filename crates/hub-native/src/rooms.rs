use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
};

use axum::extract::ws::Message;
use hub_core::{
    Grant, Live, PushRequest, Revocation,
    relay::{self, FromMachine, MAX_QUEUED, MAX_QUEUED_FOR_MACHINE},
};
use protocol::{Bell, close};
use tokio::sync::{mpsc, watch};

/// The sending side of one WebSocket. Never blocks: whoever overfills it is closed.
#[derive(Clone)]
pub struct Peer {
    messages: mpsc::UnboundedSender<Queued>,
    /// Bytes from the hub itself or, at a browser, from its machine.
    queued: Arc<AtomicUsize>,
    close: watch::Sender<Option<u16>>,
}

/// A message waiting to be written, and the count it is part of until then.
pub struct Queued {
    pub message: Message,
    count: Arc<AtomicUsize>,
}

impl Queued {
    /// Returns the message and what to call once it has been written to the network.
    pub fn take(self) -> (Message, impl FnOnce()) {
        let (bytes, count) = (size(&self.message), self.count);
        let written = move || {
            count.fetch_sub(bytes, Ordering::Relaxed);
        };
        (self.message, written)
    }
}

/// The receiving side, driven by the task that owns the WebSocket.
pub struct Outbox {
    pub messages: mpsc::UnboundedReceiver<Queued>,
    pub close: watch::Receiver<Option<u16>>,
}

fn size(message: &Message) -> usize {
    match message {
        Message::Text(text) => text.len(),
        Message::Binary(bytes) => bytes.len(),
        _ => 0,
    }
}

impl Peer {
    pub fn new() -> (Self, Outbox) {
        let (messages, receiver) = mpsc::unbounded_channel();
        let (close, closed) = watch::channel(None);
        (Self { messages, queued: Arc::default(), close }, Outbox { messages: receiver, close: closed })
    }

    pub fn send(&self, message: Message) {
        if !self.send_counted(message, &self.queued, MAX_QUEUED) {
            self.close(close::TOO_SLOW);
        }
    }

    /// Returns false, without sending, if `count` would pass `limit`.
    fn send_counted(&self, message: Message, count: &Arc<AtomicUsize>, limit: usize) -> bool {
        let bytes = size(&message);
        if count.fetch_add(bytes, Ordering::Relaxed) + bytes > limit {
            count.fetch_sub(bytes, Ordering::Relaxed);
            return false;
        }
        // The task has already ended if this fails.
        let _ = self.messages.send(Queued { message, count: count.clone() });
        true
    }

    pub fn close(&self, code: u16) {
        // The first reason wins.
        self.close.send_if_modified(|current| {
            let first = current.is_none();
            if first {
                *current = Some(code);
            }
            first
        });
    }
}

struct Machine {
    generation: u64,
    peer: Peer,
    /// Bytes waiting for this connection, by the person who sent them.
    queued: HashMap<String, Arc<AtomicUsize>>,
}

struct Browser {
    grant: Grant,
    peer: Peer,
}

#[derive(Default)]
struct Room {
    machine: Option<Machine>,
    browsers: HashMap<u32, Browser>,
}

/// A connection that still has to prove it is `machine_id`.
struct Waiting {
    id: u64,
    machine_id: String,
    client: String,
    peer: Peer,
}

/// Counts as waiting until it is dropped.
pub struct WaitingPlace {
    id: u64,
    rooms: Rooms,
}

impl Drop for WaitingPlace {
    fn drop(&mut self) {
        self.rooms.lock_waiting().retain(|waiting| waiting.id != self.id);
    }
}

/// Every live socket, grouped by machine.
#[derive(Clone, Default)]
pub struct Rooms {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    /// Oldest first.
    waiting: Arc<Mutex<Vec<Waiting>>>,
    next_channel: Arc<AtomicU32>,
    next_generation: Arc<AtomicU64>,
}

impl Rooms {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Room>> {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_waiting(&self) -> MutexGuard<'_, Vec<Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a connection that has not authenticated, and closes an older one if there are too many.
    pub fn machine_waits(&self, machine_id: &str, client: String, peer: Peer) -> WaitingPlace {
        let id = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let mut waiting = self.lock_waiting();
        let same = waiting.iter().enumerate().filter(|(_, other)| other.machine_id == machine_id);
        let (places, clients): (Vec<_>, Vec<_>) = same.map(|(place, other)| (place, &other.client)).unzip();
        if let Some(oldest) = relay::crowded_out(&clients, &client) {
            let oldest = waiting.remove(places[oldest]);
            oldest.peer.close(close::PROTOCOL);
        }
        waiting.push(Waiting { id, machine_id: machine_id.to_owned(), client, peer });
        WaitingPlace { id, rooms: self.clone() }
    }

    /// Makes `peer` the machine's connection, replacing any older one.
    pub fn machine_joined(&self, machine_id: &str, peer: Peer) -> u64 {
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let mut rooms = self.lock();
        let room = rooms.entry(machine_id.to_owned()).or_default();
        if let Some(old) = room.machine.replace(Machine { generation, peer, queued: HashMap::new() }) {
            old.peer.close(close::REPLACED);
        }
        announce(room, true);
        generation
    }

    /// Ignored if a newer connection has taken over.
    pub fn machine_left(&self, machine_id: &str, generation: u64) {
        let mut rooms = self.lock();
        if let Some(room) = rooms.get_mut(machine_id)
            && room.machine.as_ref().is_some_and(|m| m.generation == generation)
        {
            room.machine = None;
            announce(room, false);
        }
        drop_if_empty(&mut rooms, machine_id);
    }

    /// Passes a message from the machine to the browser it belongs to, or returns a bell for
    /// [`hub_core::Hub::ring`].
    pub fn from_machine(&self, machine_id: &str, generation: u64, message: Message) -> Option<Bell> {
        let routed = match message {
            Message::Text(text) => match relay::machine_text(text.as_str())? {
                FromMachine::Browser(channel, text) => Some((channel, Message::Text(text.into()))),
                FromMachine::Bell(bell) => return Some(bell),
            },
            Message::Binary(bytes) => relay::machine_binary(bytes.into())
                .map(|(channel, bytes)| (channel, Message::Binary(bytes.into()))),
            _ => None,
        };
        let (channel, message) = routed?;
        let rooms = self.lock();
        let room = rooms.get(machine_id)?;
        if room.machine.as_ref().is_some_and(|m| m.generation == generation)
            && let Some(browser) = room.browsers.get(&channel)
        {
            browser.peer.send(message);
        }
        None
    }

    /// Adds a browser and returns its channel, or `None` if there are too many.
    pub fn browser_joined(&self, grant: Grant, peer: Peer) -> Option<u32> {
        // Four billion connections per process; a channel is never reused.
        let channel = self.next_channel.fetch_add(1, Ordering::Relaxed);
        let mut rooms = self.lock();
        let room = rooms.entry(grant.machine_id.clone()).or_default();
        let open = room.browsers.values().map(|browser| &browser.grant.user_id);
        if !relay::has_place(open, &grant.user_id) {
            return None;
        }
        peer.send(Message::Text(relay::status(&grant, room.machine.is_some()).into()));
        room.browsers.insert(channel, Browser { grant, peer });
        Some(channel)
    }

    pub fn browser_left(&self, machine_id: &str, channel: u32) {
        let mut rooms = self.lock();
        if let Some(room) = rooms.get_mut(machine_id)
            && let Some(browser) = room.browsers.remove(&channel)
            && let Some(machine) = &room.machine
        {
            let left = Message::Text(relay::browser_left(&browser.grant, channel).into());
            // Uncounted, because the machine must learn of it, and it must not cost the connection.
            machine.peer.send_counted(left, &Arc::default(), usize::MAX);
        }
        drop_if_empty(&mut rooms, machine_id);
    }

    /// Passes on what a browser sent, and closes that browser if its user has too much waiting.
    /// Returns whether a machine was there.
    pub fn to_machine(&self, grant: &Grant, browser: &Peer, message: Message) -> bool {
        let mut rooms = self.lock();
        let machine = rooms.get_mut(&grant.machine_id).and_then(|room| room.machine.as_mut());
        let Some(Machine { peer, queued, .. }) = machine else { return false };
        let count = queued.entry(grant.user_id.clone()).or_default();
        if !peer.send_counted(message, count, MAX_QUEUED_FOR_MACHINE) {
            browser.close(close::TOO_SLOW);
        }
        true
    }

    pub fn close_all(&self, code: u16) {
        for room in self.lock().values() {
            room.machine.iter().for_each(|machine| machine.peer.close(code));
            room.browsers.values().for_each(|browser| browser.peer.close(code));
        }
    }
}

fn announce(room: &Room, online: bool) {
    for browser in room.browsers.values() {
        browser.peer.send(Message::Text(relay::status(&browser.grant, online).into()));
    }
}

fn drop_if_empty(rooms: &mut HashMap<String, Room>, machine_id: &str) {
    if rooms.get(machine_id).is_some_and(|room| room.machine.is_none() && room.browsers.is_empty()) {
        rooms.remove(machine_id);
    }
}

impl Live for Rooms {
    async fn online(&self, machine_ids: &[String]) -> Vec<bool> {
        let rooms = self.lock();
        machine_ids.iter().map(|id| rooms.get(id).is_some_and(|room| room.machine.is_some())).collect()
    }

    async fn revoke(&self, revocation: &Revocation) {
        let rooms = self.lock();
        for room in revocation.machine_ids.iter().filter_map(|id| rooms.get(id)) {
            for browser in room.browsers.values().filter(|b| b.grant.covered_by(revocation)) {
                browser.peer.close(close::REVOKED);
            }
            if revocation.machine_too
                && let Some(machine) = &room.machine
            {
                machine.peer.close(close::REVOKED);
            }
        }
    }

    async fn push(&self, requests: Vec<PushRequest>) -> Vec<Option<u16>> {
        crate::push::send(requests).await
    }
}
