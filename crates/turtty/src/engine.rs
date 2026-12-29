//! Owns every attachment on this machine and schedules their output onto the hub connection.
//!
//! The engine outlives connections: attachments survive a lost hub or browser for
//! [`Limits::retain`], so a browser can resume by offset. It is a single task that never waits on
//! a slow browser, PTY or backend command.

use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
    time::Duration,
};

use protocol::{
    Bell, BrowserMessage, ErrorCode, Frame, FrameKind, HubMessage, MAX_PAYLOAD, MachineMessage, Resume, Role,
    ServiceMessage, SessionInfo, TermSize,
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until},
};

use crate::{
    backend::{AttachPlan, BackendError, Backends, ClientState, RungWindow},
    bells::{BellScanner, Bells},
    pty::{PtyClient, PtyEvent},
    replay::Replay,
};

#[derive(Debug, Clone)]
pub struct Limits {
    /// Unacknowledged output kept per attachment. Reading the PTY pauses when it is full.
    pub buffer: usize,
    /// Output in flight to one browser.
    pub window: u64,
    /// Output in flight on the whole connection. Beyond it, each attachment is still allowed
    /// [`MAX_PAYLOAD`], so browsers that stop acknowledging cannot starve the others.
    pub total_window: u64,
    /// How long an attachment outlives its browser.
    pub retain: Duration,
    /// Shortest gap between small output frames of one attachment.
    pub flush: Duration,
    /// Shortest gap between output frames, small or not, of an attachment nobody can see. What
    /// waits longer slows down its own tmux client, as with a browser that does not keep up.
    pub hidden_flush: Duration,
    /// How often to compare attached clients with the backend's view.
    pub reconcile: Duration,
    /// How often to look for bells in sessions nobody is attached to.
    pub bells: Duration,
    /// Shortest gap between reports of the same session's bell.
    pub bell_quiet: Duration,
    pub max_attachments: usize,
    /// More than the connections a hub allows one person, so that some can wait to be resumed.
    pub max_attachments_per_principal: usize,
    /// Backend commands running at once for one browser connection.
    pub max_commands: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            buffer: 512 * 1024,
            window: 64 * 1024,
            total_window: 256 * 1024,
            retain: Duration::from_secs(120),
            flush: Duration::from_millis(33),
            hidden_flush: Duration::from_secs(5),
            reconcile: Duration::from_secs(2),
            bells: Duration::from_secs(5),
            bell_quiet: Duration::from_secs(60),
            max_attachments: 500,
            max_attachments_per_principal: 64,
            max_commands: 4,
        }
    }
}

/// From the hub to the engine.
#[derive(Debug)]
pub enum Inbound {
    Message(HubMessage),
    Frame(Frame),
}

/// One authenticated hub connection. The transport sends everything in `control` before `data`.
pub struct Connection {
    pub inbound: mpsc::Receiver<Inbound>,
    pub control: mpsc::UnboundedSender<MachineMessage>,
    pub data: mpsc::Sender<Frame>,
}

struct Attachment {
    epoch: String,
    session: String,
    scanner: BellScanner,
    principal: String,
    role: Role,
    size: TermSize,
    /// Set for viewers: the size comes from the session, never from the browser.
    follows_session: bool,
    client: PtyClient,
    replay: Replay,
    next: u64,
    /// The hub channel, or the time the browser left.
    link: Link,
    /// Whether anybody can see it.
    visible: bool,
    last_sent: Instant,
}

#[derive(Clone, Copy)]
enum Link {
    Connected(u32),
    Lost(Instant),
}

impl Attachment {
    fn channel(&self) -> Option<u32> {
        match self.link {
            Link::Connected(channel) => Some(channel),
            Link::Lost(_) => None,
        }
    }

    fn in_flight(&self) -> u64 {
        self.next - self.replay.start()
    }
}

/// An attach whose backend command has not finished yet.
struct PendingAttach {
    ticket: u64,
}

struct AttachRequest {
    generation: u64,
    ticket: u64,
    channel: u32,
    request_id: u32,
    session: String,
    principal: String,
    role: Role,
    size: TermSize,
}

/// Results of backend commands that ran outside the engine task.
enum Done {
    Reply {
        generation: u64,
        channel: u32,
        body: ServiceMessage,
    },
    Sessions {
        generation: u64,
        result: Result<Vec<SessionInfo>, BackendError>,
    },
    Attach {
        request: AttachRequest,
        plan: Result<AttachPlan, BackendError>,
    },
    ClientLeft {
        epoch: String,
        session_exists: bool,
    },
    Clients(HashMap<u32, ClientState>),
    Rung(Result<Vec<RungWindow>, BackendError>),
    /// A session heard in the output of one of its clients.
    Heard(Option<SessionInfo>),
}

pub struct Engine {
    backends: Arc<Backends>,
    limits: Limits,
    max_role: Role,
    attachments: Vec<Attachment>,
    pending: HashMap<u32, PendingAttach>,
    /// Backend commands running or waiting, by channel.
    commands: HashMap<u32, usize>,
    /// Channels and request IDs that the running `list` answers. Empty when none runs.
    listing: Vec<(u32, u32)>,
    /// Those that arrived meanwhile. They need a new `list`, as sessions may have changed since.
    list_next: Vec<(u32, u32)>,
    bells: Bells,
    /// Whether tmux is being asked about bells.
    looking: bool,
    connection: Option<Connection>,
    /// Increases with every connection, so late results never reach a newer one.
    generation: u64,
    next_ticket: u64,
    /// Round-robin position.
    cursor: usize,
    pty_tx: mpsc::Sender<PtyEvent>,
    pty_rx: mpsc::Receiver<PtyEvent>,
    done_tx: mpsc::UnboundedSender<Done>,
    done_rx: mpsc::UnboundedReceiver<Done>,
}

impl Engine {
    pub fn new(backends: Backends, limits: Limits, max_role: Role) -> Self {
        let (pty_tx, pty_rx) = mpsc::channel(256);
        let (done_tx, done_rx) = mpsc::unbounded_channel();
        Self {
            backends: Arc::new(backends),
            limits,
            max_role,
            attachments: Vec::new(),
            pending: HashMap::new(),
            commands: HashMap::new(),
            listing: Vec::new(),
            list_next: Vec::new(),
            bells: Bells::default(),
            looking: false,
            connection: None,
            generation: 0,
            next_ticket: 0,
            cursor: 0,
            pty_tx,
            pty_rx,
            done_tx,
            done_rx,
        }
    }

    /// Runs until `connections` closes. Dropping the engine detaches every client and leaves the
    /// sessions running.
    pub async fn run(mut self, mut connections: mpsc::Receiver<Connection>) {
        let mut reconcile = tokio::time::interval(self.limits.reconcile);
        reconcile.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut bells = tokio::time::interval(self.limits.bells);
        bells.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let now = Instant::now();
            let sendable = self.next_sendable(now);
            let deadline = self.next_deadline(now);
            let data = self.connection.as_ref().map(|connection| connection.data.clone());
            tokio::select! {
                connection = connections.recv() => match connection {
                    Some(connection) => self.connected(connection),
                    None => return,
                },
                inbound = receive(&mut self.connection) => match inbound {
                    Some(Inbound::Message(message)) => self.message(message),
                    Some(Inbound::Frame(frame)) => self.input(frame),
                    None => self.disconnected(),
                },
                Some(event) = self.pty_rx.recv() => self.pty_event(event),
                Some(done) = self.done_rx.recv() => self.done(done),
                // `send` completes only once the transport has room, so a slow hub delays output
                // without delaying anything else in this loop.
                Ok(permit) = reserve(data), if sendable.is_some() => {
                    if let Some(frame) = sendable.and_then(|index| self.take_frame(index)) {
                        permit.send(frame);
                    }
                }
                () = sleep_until(deadline) => self.expire(Instant::now()),
                _ = reconcile.tick() => self.start_reconcile(),
                _ = bells.tick() => self.look_for_bells(),
            }
        }
    }

    fn connected(&mut self, connection: Connection) {
        self.disconnected();
        self.generation += 1;
        self.connection = Some(connection);
    }

    fn disconnected(&mut self) {
        self.connection = None;
        self.pending.clear();
        self.commands.clear();
        self.list_next.clear();
        self.listing.clear();
        let now = Instant::now();
        for attachment in &mut self.attachments {
            if attachment.channel().is_some() {
                attachment.link = Link::Lost(now);
            }
        }
    }

    fn message(&mut self, message: HubMessage) {
        let HubMessage::Request { channel, role, principal, body } = message else {
            return tracing::debug!("ignoring unexpected hub message");
        };
        // The hub already checked the role. Checking again guards against hub bugs, and
        // `max_role` lets the machine's owner cap even a hub that lies.
        let role = role.min(self.max_role);
        if role < body.required_role() {
            let message = "this machine does not allow that for your role".to_owned();
            return self.error(channel, body.request_id(), ErrorCode::Forbidden, message);
        }
        match body {
            BrowserMessage::ListSessions { request_id } => {
                if self.start_command(channel, request_id) {
                    self.list_next.push((channel, request_id));
                    self.list();
                }
            }
            BrowserMessage::CreateSession { request_id, preset, name } => {
                self.reply(channel, request_id, move |backends| async move {
                    match backends.create(&preset, &name).await {
                        Ok(session) => created(request_id, session),
                        Err(error) => failure(request_id, &error),
                    }
                });
            }
            BrowserMessage::CloseSession { request_id, session } => {
                self.reply(channel, request_id, move |backends| async move {
                    match backends.close(&session).await {
                        Ok(()) => ServiceMessage::Closed { request_id },
                        Err(error) => failure(request_id, &error),
                    }
                });
            }
            BrowserMessage::Attach { request_id, session, size, resume } => {
                let previous = self.on_channel(channel).map(|attachment| attachment.epoch.clone());
                self.detach(channel);
                let size = size.clamped();
                if let Some(resume) = resume
                    && self.resume(channel, request_id, role, &principal, &session, size, &resume)
                {
                    return;
                }
                // Nobody will resume it, and its client would otherwise run on for `retain`.
                if let Some(epoch) = previous {
                    self.attachments.retain(|a| a.epoch != epoch);
                }
                if !self.start_command(channel, request_id) {
                    return;
                }
                self.next_ticket += 1;
                let ticket = self.next_ticket;
                self.pending.insert(channel, PendingAttach { ticket });
                let generation = self.generation;
                let request =
                    AttachRequest { generation, ticket, channel, request_id, session, principal, role, size };
                let (backends, done) = (self.backends.clone(), self.done_tx.clone());
                tokio::spawn(async move {
                    let plan = backends.plan_attach(&request.session, request.role).await;
                    let _ = done.send(Done::Attach { request, plan });
                });
            }
            BrowserMessage::Detach => self.detach(channel),
            BrowserMessage::Leave => {
                self.pending.remove(&channel);
                self.attachments.retain(|a| a.channel() != Some(channel));
            }
            BrowserMessage::Resize { size } => {
                if let Some(attachment) = self.on_channel(channel)
                    && !attachment.follows_session
                {
                    attachment.size = size.clamped();
                    attachment.client.resize(attachment.size);
                }
            }
            BrowserMessage::SetVisible { visible } => {
                if let Some(attachment) = self.on_channel(channel) {
                    attachment.visible = visible;
                }
            }
            BrowserMessage::Ack { offset } => {
                if let Some(attachment) = self.on_channel(channel) {
                    // Nothing past `next` was sent, so acknowledging it is a protocol violation.
                    let released =
                        (offset <= attachment.next).then(|| attachment.replay.release(offset)).flatten();
                    match released {
                        Some(bytes) => attachment.client.return_credit(bytes),
                        None => tracing::debug!(channel, offset, "ignoring invalid acknowledgement"),
                    }
                }
            }
        }
    }

    fn input(&mut self, frame: Frame) {
        if frame.kind != FrameKind::Input {
            return;
        }
        let channel = frame.channel;
        let Some(attachment) = self.on_channel(channel) else { return };
        if attachment.role < Role::Operator {
            return self.error(channel, None, ErrorCode::Forbidden, "viewers cannot type".into());
        }
        if attachment.client.input(frame.payload).is_err() {
            // Accepting input again later would join what comes before and after the gap.
            let epoch = attachment.epoch.clone();
            let message = "only part of your input arrived: the program is not reading".to_owned();
            self.error(channel, None, ErrorCode::InputOverflow, message);
            self.finish(&epoch, ServiceMessage::Detached);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resume(
        &mut self,
        channel: u32,
        request_id: u32,
        role: Role,
        principal: &str,
        session: &str,
        size: TermSize,
        resume: &Resume,
    ) -> bool {
        let Some(attachment) = self.attachments.iter_mut().find(|a| {
            a.epoch == resume.epoch && a.principal == principal && a.role == role && a.session == session
        }) else {
            return false;
        };
        let Some(released) = attachment.replay.release(resume.offset) else { return false };
        attachment.client.return_credit(released);
        attachment.next = resume.offset;
        attachment.link = Link::Connected(channel);
        attachment.visible = true;
        if !attachment.follows_session && attachment.size != size {
            attachment.size = size;
            attachment.client.resize(size);
        }
        let body = ServiceMessage::Attached {
            request_id,
            epoch: attachment.epoch.clone(),
            offset: resume.offset,
            live_from: attachment.replay.end(),
            reset: false,
            size: attachment.size,
        };
        self.event(channel, body);
        true
    }

    fn start_attachment(&mut self, request: AttachRequest, plan: AttachPlan) {
        let AttachRequest { channel, request_id, session, principal, role, size, .. } = request;
        if !self.make_room(&principal) {
            let message = "too many terminals are open on this machine".to_owned();
            return self.error(channel, Some(request_id), ErrorCode::Backend, message);
        }
        let epoch = new_epoch();
        let follows_session = plan.fixed_size.is_some();
        let size = plan.fixed_size.unwrap_or(size).clamped();
        let client = match PtyClient::spawn(
            &plan.command,
            size,
            epoch.clone(),
            self.limits.buffer,
            self.pty_tx.clone(),
        ) {
            Ok(client) => client,
            Err(error) => {
                tracing::warn!(%error, "could not start a terminal client");
                let message = "could not start a terminal client".to_owned();
                return self.error(channel, Some(request_id), ErrorCode::Backend, message);
            }
        };
        let now = Instant::now();
        self.attachments.push(Attachment {
            epoch: epoch.clone(),
            session,
            scanner: BellScanner::default(),
            principal,
            role,
            size,
            follows_session,
            client,
            replay: Replay::default(),
            next: 0,
            link: Link::Connected(channel),
            visible: true,
            last_sent: now.checked_sub(self.limits.flush).unwrap_or(now),
        });
        self.event(
            channel,
            ServiceMessage::Attached { request_id, epoch, offset: 0, live_from: 0, reset: true, size },
        );
    }

    /// At a limit, ends one of the same person's attachments: the one without a browser the
    /// longest, or else the quietest. Returns false if there is none, because other people's
    /// terminals are not theirs to end.
    fn make_room(&mut self, principal: &str) -> bool {
        let own = || self.attachments.iter().filter(|a| a.principal == principal);
        if self.attachments.len() < self.limits.max_attachments
            && own().count() < self.limits.max_attachments_per_principal
        {
            return true;
        }
        let oldest = own().min_by_key(|a| match a.link {
            Link::Lost(since) => (0, since),
            Link::Connected(_) => (1, a.last_sent),
        });
        let Some(epoch) = oldest.map(|a| a.epoch.clone()) else { return false };
        self.finish(&epoch, ServiceMessage::Detached);
        true
    }

    fn detach(&mut self, channel: u32) {
        self.pending.remove(&channel);
        if let Some(attachment) = self.on_channel(channel) {
            attachment.link = Link::Lost(Instant::now());
        }
    }

    fn pty_event(&mut self, event: PtyEvent) {
        match event {
            PtyEvent::Output { epoch, bytes } => {
                if let Some(attachment) = self.attachments.iter_mut().find(|a| a.epoch == epoch) {
                    attachment.replay.push(&bytes);
                    if attachment.scanner.rings(&bytes) {
                        let session = attachment.session.clone();
                        self.heard(&session);
                    }
                }
            }
            PtyEvent::Exited { epoch } => {
                let Some(attachment) = self.attachments.iter().find(|a| a.epoch == epoch) else { return };
                self.client_left(epoch, attachment.session.clone());
            }
        }
    }

    /// Ends an attachment whose client is no longer in `session`, once it is known whether the
    /// session itself still exists.
    fn client_left(&self, epoch: String, session: String) {
        let (backends, done) = (self.backends.clone(), self.done_tx.clone());
        tokio::spawn(async move {
            let session_exists = backends.exists(&session).await.unwrap_or_else(|error| {
                tracing::warn!(%error, "could not check whether a session still exists");
                true
            });
            let _ = done.send(Done::ClientLeft { epoch, session_exists });
        });
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Reply { generation, channel, body } => {
                if generation == self.generation {
                    self.command_done(channel);
                    self.event(channel, body);
                }
            }
            Done::Sessions { generation, result } => {
                if generation == self.generation {
                    self.listed(&result);
                }
            }
            Done::Attach { request, plan } => {
                if request.generation != self.generation {
                    return;
                }
                self.command_done(request.channel);
                // The browser may have left or asked for another session in the meantime.
                if self.pending.get(&request.channel).is_none_or(|p| p.ticket != request.ticket) {
                    return;
                }
                self.pending.remove(&request.channel);
                match plan {
                    Ok(plan) => self.start_attachment(request, plan),
                    Err(error) => self.event(request.channel, failure(request.request_id, &error)),
                }
            }
            Done::ClientLeft { epoch, session_exists } => {
                let body =
                    if session_exists { ServiceMessage::Detached } else { ServiceMessage::SessionEnded };
                self.finish(&epoch, body);
            }
            Done::Clients(clients) => self.reconcile(&clients),
            Done::Rung(result) => {
                self.looking = false;
                // After an error, what is known stays, or everything would count as new.
                for rung in result.map(|now| self.bells.newly_rung(now)).unwrap_or_default() {
                    if self.wants_report(&rung.session) {
                        self.report_bell(rung.session, rung.name);
                    }
                }
            }
            Done::Heard(session) => {
                if let Some(session) = session {
                    self.report_bell(session.id, session.name);
                }
            }
        }
    }

    fn finish(&mut self, epoch: &str, body: ServiceMessage) {
        if let Some(index) = self.attachments.iter().position(|a| a.epoch == epoch) {
            let removed = self.attachments.swap_remove(index);
            if let Some(channel) = removed.channel() {
                self.event(channel, body);
            }
        }
    }

    fn start_reconcile(&self) {
        if self.attachments.is_empty() {
            return;
        }
        let (backends, done) = (self.backends.clone(), self.done_tx.clone());
        tokio::spawn(async move {
            let _ = done.send(Done::Clients(backends.clients().await));
        });
    }

    /// Follows window size changes for viewers, and ends clients that are now in another session:
    /// the user switched, or the session closed with `detach-on-destroy off`.
    fn reconcile(&mut self, clients: &HashMap<u32, ClientState>) {
        let mut moved = Vec::new();
        let mut resized = Vec::new();
        for attachment in &mut self.attachments {
            let Some(state) = clients.get(&attachment.client.pid()) else { continue };
            if state.session != attachment.session {
                moved.push((attachment.epoch.clone(), attachment.session.clone()));
            } else if attachment.follows_session && state.size != attachment.size {
                attachment.size = state.size;
                attachment.client.resize(state.size);
                resized.extend(attachment.channel().map(|channel| (channel, state.size)));
            }
        }
        for (epoch, session) in moved {
            self.client_left(epoch, session);
        }
        for (channel, size) in resized {
            self.event(channel, ServiceMessage::Resized { size });
        }
    }

    /// While the hub is away, nothing is marked as known, so that bells are reported afterwards.
    fn look_for_bells(&mut self) {
        if self.connection.is_none() || self.looking {
            return;
        }
        self.looking = true;
        let (backends, done) = (self.backends.clone(), self.done_tx.clone());
        tokio::spawn(async move {
            let _ = done.send(Done::Rung(backends.rung().await));
        });
    }

    /// Reports a bell heard in the output of a client. The session's name has to be looked up.
    fn heard(&mut self, session: &str) {
        if !session.starts_with("tmux:") || !self.wants_report(session) {
            return;
        }
        let (backends, done, id) = (self.backends.clone(), self.done_tx.clone(), session.to_owned());
        tokio::spawn(async move {
            let sessions = backends.list().await.unwrap_or_default();
            let _ = done.send(Done::Heard(sessions.into_iter().find(|session| session.id == id)));
        });
    }

    fn wants_report(&mut self, session: &str) -> bool {
        let seen_by = self.watching(session);
        self.connection.is_some()
            && self.bells.should_report(session, &seen_by, Instant::now(), self.limits.bell_quiet)
    }

    /// Everyone who has `session` on their screen.
    fn watching(&self, session: &str) -> Vec<String> {
        let watching = self.attachments.iter().filter(|a| a.session == session && a.visible);
        let mut principals: Vec<_> =
            watching.filter(|a| a.channel().is_some()).map(|a| a.principal.clone()).collect();
        principals.sort_unstable();
        principals.dedup();
        principals
    }

    fn report_bell(&self, session: String, name: String) {
        if let Some(connection) = &self.connection {
            let seen_by = self.watching(&session);
            let _ = connection.control.send(MachineMessage::Bell(Bell { session, name, seen_by }));
        }
    }

    fn expire(&mut self, now: Instant) {
        let retain = self.limits.retain;
        self.attachments.retain(|a| !matches!(a.link, Link::Lost(since) if since + retain <= now));
    }

    /// Bytes `attachment` may send now, and when it may send them.
    fn allowance(&self, attachment: &Attachment, total_in_flight: u64) -> Option<(usize, Instant)> {
        attachment.channel()?;
        let window = if total_in_flight < self.limits.total_window {
            self.limits.window
        } else {
            self.limits.window.min(MAX_PAYLOAD as u64)
        };
        let room = window.saturating_sub(attachment.in_flight());
        let waiting = attachment.replay.end() - attachment.next;
        let bytes = room.min(waiting).min(MAX_PAYLOAD as u64) as usize;
        let ready = if !attachment.visible {
            attachment.last_sent + self.limits.hidden_flush
        } else if bytes == MAX_PAYLOAD {
            attachment.last_sent
        } else {
            attachment.last_sent + self.limits.flush
        };
        (bytes > 0).then_some((bytes, ready))
    }

    fn total_in_flight(&self) -> u64 {
        self.attachments.iter().filter(|a| a.channel().is_some()).map(Attachment::in_flight).sum()
    }

    fn next_sendable(&self, now: Instant) -> Option<usize> {
        let total = self.total_in_flight();
        let count = self.attachments.len();
        (0..count)
            .map(|step| (self.cursor + step) % count)
            .find(|&index| self.allowance(&self.attachments[index], total).is_some_and(|(_, at)| at <= now))
    }

    fn take_frame(&mut self, index: usize) -> Option<Frame> {
        let (bytes, _) = self.allowance(self.attachments.get(index)?, self.total_in_flight())?;
        let attachment = &mut self.attachments[index];
        let channel = attachment.channel()?;
        let payload = attachment.replay.read(attachment.next, bytes);
        let frame = Frame { kind: FrameKind::Output, channel, offset: attachment.next, payload };
        attachment.next += bytes as u64;
        attachment.last_sent = Instant::now();
        self.cursor = index + 1;
        Some(frame)
    }

    /// The next time something happens without outside input: a coalesced flush or an expiry.
    fn next_deadline(&self, now: Instant) -> Instant {
        let total = self.total_in_flight();
        let flushes = self.attachments.iter().filter_map(|a| self.allowance(a, total)).map(|(_, at)| at);
        let expiries = self.attachments.iter().filter_map(|a| match a.link {
            Link::Lost(since) => Some(since + self.limits.retain),
            Link::Connected(_) => None,
        });
        let idle = now + Duration::from_secs(3600);
        // Work that is ready now waits for the transport instead of spinning here.
        flushes.filter(|&at| at > now).chain(expiries).min().unwrap_or(idle)
    }

    fn on_channel(&mut self, channel: u32) -> Option<&mut Attachment> {
        self.attachments.iter_mut().find(|a| a.channel() == Some(channel))
    }

    /// Counts a backend command, or refuses it if the browser already has too many running.
    fn start_command(&mut self, channel: u32, request_id: u32) -> bool {
        let running = self.commands.entry(channel).or_default();
        if *running >= self.limits.max_commands {
            let message = "too many requests at once; try again in a moment".to_owned();
            self.error(channel, Some(request_id), ErrorCode::Backend, message);
            return false;
        }
        *running += 1;
        true
    }

    fn command_done(&mut self, channel: u32) {
        if let Entry::Occupied(mut running) = self.commands.entry(channel) {
            *running.get_mut() -= 1;
            if *running.get() == 0 {
                running.remove();
            }
        }
    }

    /// Answers everyone who is waiting with one `list`, unless one is still running.
    fn list(&mut self) {
        if !self.listing.is_empty() || self.list_next.is_empty() {
            return;
        }
        self.listing = std::mem::take(&mut self.list_next);
        let (backends, done, generation) = (self.backends.clone(), self.done_tx.clone(), self.generation);
        tokio::spawn(async move {
            let _ = done.send(Done::Sessions { generation, result: backends.list().await });
        });
    }

    fn listed(&mut self, result: &Result<Vec<SessionInfo>, BackendError>) {
        for (channel, request_id) in std::mem::take(&mut self.listing) {
            self.command_done(channel);
            let body = match result {
                Ok(sessions) => ServiceMessage::Sessions {
                    request_id,
                    sessions: sessions.clone(),
                    presets: self.backends.presets(),
                },
                Err(error) => failure(request_id, error),
            };
            self.event(channel, body);
        }
        self.list();
    }

    /// Runs a backend operation off the engine task and sends its result to the browser.
    fn reply<F, Fut>(&mut self, channel: u32, request_id: u32, operation: F)
    where
        F: FnOnce(Arc<Backends>) -> Fut + Send + 'static,
        Fut: Future<Output = ServiceMessage> + Send,
    {
        if !self.start_command(channel, request_id) {
            return;
        }
        let (backends, done, generation) = (self.backends.clone(), self.done_tx.clone(), self.generation);
        tokio::spawn(async move {
            let body = operation(backends).await;
            let _ = done.send(Done::Reply { generation, channel, body });
        });
    }

    fn event(&self, channel: u32, body: ServiceMessage) {
        if let Some(connection) = &self.connection {
            let _ = connection.control.send(MachineMessage::Event { channel, body });
        }
    }

    fn error(&self, channel: u32, request_id: Option<u32>, code: ErrorCode, message: String) {
        self.event(channel, ServiceMessage::Error { request_id, code, message });
    }
}

async fn receive(connection: &mut Option<Connection>) -> Option<Inbound> {
    match connection {
        Some(connection) => connection.inbound.recv().await,
        None => std::future::pending().await,
    }
}

async fn reserve(
    data: Option<mpsc::Sender<Frame>>,
) -> Result<mpsc::OwnedPermit<Frame>, mpsc::error::SendError<()>> {
    match data {
        Some(data) => data.reserve_owned().await,
        None => std::future::pending().await,
    }
}

fn created(request_id: u32, session: SessionInfo) -> ServiceMessage {
    ServiceMessage::Created { request_id, session }
}

fn failure(request_id: u32, error: &BackendError) -> ServiceMessage {
    let code = match error {
        BackendError::NotFound => ErrorCode::NotFound,
        BackendError::AlreadyExists => ErrorCode::AlreadyExists,
        BackendError::Invalid(_) => ErrorCode::Invalid,
        BackendError::Failed(_) => ErrorCode::Backend,
    };
    ServiceMessage::Error { request_id: Some(request_id), code, message: error.to_string() }
}

/// Unguessable, because knowing an epoch is part of resuming someone's attachment.
fn new_epoch() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
