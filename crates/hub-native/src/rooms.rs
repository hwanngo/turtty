use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
};

use axum::extract::ws::Message;
use hub_core::{
    Grant, Live, Revocation,
    relay::{self, MAX_QUEUED},
};
use protocol::close;
use tokio::sync::{mpsc, watch};

/// Input waiting for one machine, over all its browsers.
const MAX_QUEUED_FOR_MACHINE: usize = 4 * 1024 * 1024;
const MAX_BROWSERS_PER_MACHINE: usize = 100;

/// The sending side of one WebSocket. Never blocks: a peer that falls behind is closed.
#[derive(Clone)]
pub struct Peer {
    messages: mpsc::UnboundedSender<Message>,
    queued: Arc<AtomicUsize>,
    limit: usize,
    close: watch::Sender<Option<u16>>,
}

/// The receiving side, driven by the task that owns the WebSocket.
pub struct Outbox {
    pub messages: mpsc::UnboundedReceiver<Message>,
    pub close: watch::Receiver<Option<u16>>,
    queued: Arc<AtomicUsize>,
}

impl Outbox {
    /// Call once a message has been written to the network.
    pub fn sent(&self, bytes: usize) {
        self.queued.fetch_sub(bytes, Ordering::Relaxed);
    }
}

pub fn size(message: &Message) -> usize {
    match message {
        Message::Text(text) => text.len(),
        Message::Binary(bytes) => bytes.len(),
        _ => 0,
    }
}

impl Peer {
    fn new(limit: usize) -> (Self, Outbox) {
        let (messages, receiver) = mpsc::unbounded_channel();
        let (close, closed) = watch::channel(None);
        let queued = Arc::new(AtomicUsize::new(0));
        let peer = Self { messages, queued: queued.clone(), limit, close };
        (peer, Outbox { messages: receiver, close: closed, queued })
    }

    pub fn browser() -> (Self, Outbox) {
        Self::new(MAX_QUEUED)
    }

    pub fn machine() -> (Self, Outbox) {
        Self::new(MAX_QUEUED_FOR_MACHINE)
    }

    pub fn send(&self, message: Message) {
        let bytes = size(&message);
        if self.queued.fetch_add(bytes, Ordering::Relaxed) + bytes > self.limit {
            return self.close(close::TOO_SLOW);
        }
        // The task has already ended if this fails.
        let _ = self.messages.send(message);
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

/// Every live socket, grouped by machine.
#[derive(Clone, Default)]
pub struct Rooms {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    next_channel: Arc<AtomicU32>,
    next_generation: Arc<AtomicU64>,
}

impl Rooms {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Room>> {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes `peer` the machine's connection, replacing any older one.
    pub fn machine_joined(&self, machine_id: &str, peer: Peer) -> u64 {
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let mut rooms = self.lock();
        let room = rooms.entry(machine_id.to_owned()).or_default();
        if let Some(old) = room.machine.replace(Machine { generation, peer }) {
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

    /// Passes a message from the machine to the browser it belongs to.
    pub fn from_machine(&self, machine_id: &str, generation: u64, message: Message) {
        let routed = match message {
            Message::Text(text) => relay::machine_text(text.as_str())
                .map(|(channel, text)| (channel, Message::Text(text.into()))),
            Message::Binary(bytes) => relay::machine_binary(bytes.into())
                .map(|(channel, bytes)| (channel, Message::Binary(bytes.into()))),
            _ => None,
        };
        let Some((channel, message)) = routed else { return };
        let rooms = self.lock();
        let Some(room) = rooms.get(machine_id) else { return };
        if room.machine.as_ref().is_some_and(|m| m.generation == generation)
            && let Some(browser) = room.browsers.get(&channel)
        {
            browser.peer.send(message);
        }
    }

    /// Adds a browser and returns its channel, or `None` if the machine has too many.
    pub fn browser_joined(&self, grant: Grant, peer: Peer) -> Option<u32> {
        // Four billion connections per process; a channel is never reused.
        let channel = self.next_channel.fetch_add(1, Ordering::Relaxed);
        let mut rooms = self.lock();
        let room = rooms.entry(grant.machine_id.clone()).or_default();
        if room.browsers.len() >= MAX_BROWSERS_PER_MACHINE {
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
            machine.peer.send(Message::Text(relay::browser_left(&browser.grant, channel).into()));
        }
        drop_if_empty(&mut rooms, machine_id);
    }

    /// Returns whether a machine was there to receive the message.
    pub fn to_machine(&self, machine_id: &str, message: Message) -> bool {
        let rooms = self.lock();
        let machine = rooms.get(machine_id).and_then(|room| room.machine.as_ref());
        if let Some(machine) = machine {
            machine.peer.send(message);
        }
        machine.is_some()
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
}
