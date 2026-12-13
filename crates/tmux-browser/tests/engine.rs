//! Drives the engine against a real tmux server on a private socket.

use std::{process::Command, time::Duration};

use protocol::{
    BrowserMessage, ErrorCode, Frame, FrameKind, HubMessage, MachineMessage, Resume, Role, ServiceMessage,
    TermSize,
};
use tmux_browser::{
    backend::{Backends, Preset, PresetKind, Tmux},
    engine::{Connection, Engine, Inbound, Limits},
};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout, timeout_at},
};

const WAIT: Duration = Duration::from_secs(10);
const SIZE: TermSize = TermSize { cols: 100, rows: 30 };

struct Server {
    socket: String,
}

impl Server {
    fn new(test: &str) -> Self {
        let server = Self { socket: format!("tbtest-{test}-{}", std::process::id()) };
        server.tmux(&[
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            "-s",
            "work-long",
            "-x",
            "100",
            "-y",
            "29",
            "sh",
        ]);
        server
    }

    fn tmux(&self, args: &[&str]) -> String {
        let output = Command::new("tmux")
            .args(["-L", &self.socket])
            .args(args)
            .env_remove("TMUX")
            .env("PS1", "$ ")
            .output()
            .expect("tmux is installed");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn id(&self, name: &str) -> String {
        format!(
            "tmux:{}",
            self.tmux(&[
                "display-message",
                "-p",
                "-t",
                &format!("={name}:"),
                "#{session_id}@#{session_created}"
            ])
        )
    }

    fn window(&self) -> String {
        self.tmux(&["display-message", "-p", "-t", "=work-long:", "#{window_width}x#{window_height}"])
    }

    fn screen(&self) -> String {
        self.tmux(&["capture-pane", "-p", "-t", "=work-long:"])
    }

    fn engine(&self, limits: Limits, max_role: Role) -> mpsc::Sender<Connection> {
        let tmux = Tmux {
            server_args: ["-f", "/dev/null", "-L", &self.socket].map(Into::into).into(),
            ..Tmux::default()
        };
        let presets = vec![Preset {
            name: "tmux".into(),
            kind: PresetKind::Tmux { command: Vec::new(), directory: None },
        }];
        let (connections, rx) = mpsc::channel(1);
        tokio::spawn(Engine::new(Backends { tmux, herdr: None, presets }, limits, max_role).run(rx));
        connections
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let path = self.tmux(&["display-message", "-p", "#{socket_path}"]);
        self.tmux(&["kill-server"]);
        let _ = std::fs::remove_file(path);
    }
}

/// Stands in for the hub.
struct Hub {
    inbound: mpsc::Sender<Inbound>,
    control: mpsc::UnboundedReceiver<MachineMessage>,
    data: mpsc::Receiver<Frame>,
    /// The engine stops when the last sender goes away.
    _engine: mpsc::Sender<Connection>,
}

impl Hub {
    async fn connect(engine: &mpsc::Sender<Connection>) -> Self {
        let (inbound, inbound_rx) = mpsc::channel(64);
        let (control_tx, control) = mpsc::unbounded_channel();
        let (data_tx, data) = mpsc::channel(4);
        engine.send(Connection { inbound: inbound_rx, control: control_tx, data: data_tx }).await.unwrap();
        Self { inbound, control, data, _engine: engine.clone() }
    }

    async fn send_as(&self, channel: u32, role: Role, principal: &str, body: BrowserMessage) {
        let message = HubMessage::Request { channel, role, principal: principal.into(), body };
        self.inbound.send(Inbound::Message(message)).await.unwrap();
    }

    async fn send(&self, channel: u32, body: BrowserMessage) {
        self.send_as(channel, Role::Operator, "owner", body).await;
    }

    async fn event(&mut self) -> (u32, ServiceMessage) {
        match timeout(WAIT, self.control.recv()).await.expect("an event in time").expect("engine is running")
        {
            MachineMessage::Event { channel, body } => (channel, body),
            other => panic!("unexpected {other:?}"),
        }
    }

    async fn attach_as(
        &mut self,
        channel: u32,
        role: Role,
        principal: &str,
        session: &str,
        resume: Option<Resume>,
    ) -> Attached {
        let size = if role == Role::Viewer { TermSize { cols: 40, rows: 10 } } else { SIZE };
        let body = BrowserMessage::Attach { request_id: 1, session: session.into(), size, resume };
        self.send_as(channel, role, principal, body).await;
        match self.event().await {
            (at, ServiceMessage::Attached { epoch, offset, reset, size, live_from, .. }) if at == channel => {
                Attached { epoch, offset, reset, size, live_from }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    async fn attach(&mut self, channel: u32, session: &str, resume: Option<Resume>) -> Attached {
        self.attach_as(channel, Role::Operator, "owner", session, resume).await
    }

    async fn input(&self, channel: u32, text: &str) {
        let frame = Frame { kind: FrameKind::Input, channel, offset: 0, payload: text.into() };
        self.inbound.send(Inbound::Frame(frame)).await.unwrap();
    }

    /// Collects output on `channel` until it contains `needle`, checking offsets are contiguous.
    async fn read_until(&mut self, channel: u32, offset: &mut u64, needle: &str, ack: bool) -> Vec<u8> {
        let deadline = Instant::now() + WAIT;
        let mut seen = Vec::new();
        while !contains(&seen, needle) {
            let frame = match timeout_at(deadline, self.data.recv()).await {
                Ok(frame) => frame.expect("engine is running"),
                Err(_) => panic!("never saw {needle:?} in {:?}", String::from_utf8_lossy(&seen)),
            };
            if frame.channel != channel {
                continue;
            }
            assert_eq!(frame.offset, *offset, "output must be contiguous");
            *offset += frame.payload.len() as u64;
            seen.extend(frame.payload);
            if ack {
                self.send(channel, BrowserMessage::Ack { offset: *offset }).await;
            }
        }
        seen
    }
}

#[derive(Debug)]
struct Attached {
    epoch: String,
    offset: u64,
    reset: bool,
    size: TermSize,
    live_from: u64,
}

fn contains(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle.as_bytes())
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn lists_creates_and_closes_exactly_the_named_session() {
    let server = Server::new("manage");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;

    let create = |name: &str| BrowserMessage::CreateSession {
        request_id: 1,
        preset: "tmux".into(),
        name: name.into(),
    };
    hub.send(1, create("work")).await;
    let (_, ServiceMessage::Created { session, .. }) = hub.event().await else { panic!() };
    assert_eq!(session.name, "work");

    hub.send(1, create("work")).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::Error { code: ErrorCode::AlreadyExists, .. }));
    hub.send(1, create("a.b:c")).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::Error { code: ErrorCode::Invalid, .. }));

    let close = BrowserMessage::CloseSession { request_id: 2, session: session.id.clone() };
    hub.send(1, close.clone()).await;
    assert_eq!(hub.event().await.1, ServiceMessage::Closed { request_id: 2 });
    // tmux would match "work-long" by prefix if names were used.
    hub.send(1, close).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::Error { code: ErrorCode::NotFound, .. }));

    hub.send(1, BrowserMessage::ListSessions { request_id: 3 }).await;
    let (_, ServiceMessage::Sessions { sessions, presets, .. }) = hub.event().await else { panic!() };
    assert_eq!(sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["work-long"]);
    assert_eq!(presets.len(), 1);
}

#[tokio::test]
async fn resumes_after_a_lost_connection_without_losing_or_repeating_output() {
    let server = Server::new("resume");
    let engine = server.engine(Limits::default(), Role::Operator);
    let session = server.id("work-long");
    let mut hub = Hub::connect(&engine).await;

    let first = hub.attach(1, &session, None).await;
    assert!(first.reset);
    assert_eq!((first.offset, first.size), (0, SIZE));
    let mut offset = 0;
    hub.input(1, "echo be''fore\r").await;
    let seen = hub.read_until(1, &mut offset, "before", true).await;
    assert!(contains(&seen, "\x1b[?1049h"), "a fresh attach sets up the alternate screen");

    // The browser rendered up to `offset`; everything after that is produced while it is away.
    drop(hub);
    server.tmux(&["send-keys", "-t", "=work-long:", "echo while''away", "Enter"]);
    eventually("the command to run", || server.screen().contains("whileaway")).await;

    let mut hub = Hub::connect(&engine).await;
    let resume = Resume { epoch: first.epoch.clone(), offset };
    let second = hub.attach(9, &session, Some(resume)).await;
    assert!(!second.reset);
    assert_eq!((second.epoch.as_str(), second.offset), (first.epoch.as_str(), offset));
    assert!(second.live_from >= offset);
    hub.read_until(9, &mut offset, "whileaway", true).await;
}

#[tokio::test]
async fn resets_when_the_resume_point_is_not_the_callers() {
    let server = Server::new("reset");
    let limits = Limits { retain: Duration::from_millis(300), ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    let session = server.id("work-long");
    let first = hub.attach(1, &session, None).await;
    let resume = |offset| Some(Resume { epoch: first.epoch.clone(), offset });

    assert!(hub.attach_as(2, Role::Operator, "someone-else", &session, resume(0)).await.reset);
    assert!(hub.attach_as(3, Role::Viewer, "owner", &session, resume(0)).await.reset);
    assert!(hub.attach(4, &session, resume(u64::MAX)).await.reset);

    hub.send(1, BrowserMessage::Detach).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(hub.attach(5, &session, resume(0)).await.reset, "retention has expired");
}

#[tokio::test]
async fn viewers_watch_without_typing_resizing_or_managing() {
    let server = Server::new("viewer");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    let before = server.window();

    // The only attached client is a viewer in a much smaller browser.
    let attached = hub.attach_as(1, Role::Viewer, "guest", &session, None).await;
    assert_eq!(attached.size, SIZE, "29 rows plus the status line");
    hub.input(1, "echo intruder\r").await;
    assert!(matches!(hub.event().await, (1, ServiceMessage::Error { code: ErrorCode::Forbidden, .. })));
    for body in [
        BrowserMessage::Resize { size: TermSize { cols: 20, rows: 5 } },
        BrowserMessage::CloseSession { request_id: 1, session: session.clone() },
        BrowserMessage::CreateSession { request_id: 1, preset: "tmux".into(), name: "x".into() },
    ] {
        hub.send_as(1, Role::Viewer, "guest", body).await;
        assert!(matches!(hub.event().await, (1, ServiceMessage::Error { code: ErrorCode::Forbidden, .. })));
    }
    let mut offset = 0;
    server.tmux(&["send-keys", "-t", "=work-long:", "echo vis''ible", "Enter"]);
    hub.read_until(1, &mut offset, "visible", false).await;
    assert_eq!(server.window(), before);
    assert!(!server.screen().contains("intruder"));

    // An operator resizes the session, and the viewer follows.
    hub.attach(2, &session, None).await;
    hub.send(2, BrowserMessage::Resize { size: TermSize { cols: 70, rows: 20 } }).await;
    loop {
        if let (1, ServiceMessage::Resized { size }) = hub.event().await
            && size == (TermSize { cols: 70, rows: 20 })
        {
            break;
        }
    }
}

#[tokio::test]
async fn a_machine_can_cap_the_role_whatever_the_hub_claims() {
    let server = Server::new("maxrole");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Viewer)).await;
    let session = server.id("work-long");
    hub.attach(1, &session, None).await;
    hub.input(1, "echo intruder\r").await;
    assert!(matches!(hub.event().await, (1, ServiceMessage::Error { code: ErrorCode::Forbidden, .. })));
    assert!(!server.screen().contains("intruder"));
}

#[tokio::test]
async fn a_flooding_silent_browser_does_not_delay_another() {
    let server = Server::new("flood");
    server.tmux(&["new-session", "-d", "-s", "quiet", "-x", "100", "-y", "29", "sh"]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let (loud, quiet) = (server.id("work-long"), server.id("quiet"));
    for channel in 1..=6 {
        hub.attach(channel, &loud, None).await; // never acknowledges
    }
    hub.input(1, "yes 0123456789012345678901234567890123456789012345678901234567890123456789\r").await;
    hub.attach(7, &quiet, None).await;
    let mut offset = 0;
    tokio::time::sleep(Duration::from_secs(1)).await;

    let started = Instant::now();
    hub.input(7, "echo qu''ick\r").await;
    hub.read_until(7, &mut offset, "quick", true).await;
    assert!(started.elapsed() < Duration::from_secs(1), "took {:?}", started.elapsed());

    // The flood itself keeps running: a slow browser must not stall the program.
    hub.input(1, "\x03").await;
    hub.input(1, "clear; echo sur''vived\r").await;
    eventually("the flooded shell to recover", || server.screen().contains("survived")).await;
}

#[tokio::test]
async fn reports_whether_a_session_ended_or_only_its_client() {
    let server = Server::new("end");
    server.tmux(&["set-option", "-g", "detach-on-destroy", "off"]);
    server.tmux(&["new-session", "-d", "-s", "other", "sh"]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");

    hub.attach(1, &session, None).await;
    // The attach is confirmed when the client starts, slightly before tmux registers it.
    eventually("the client to register", || !server.tmux(&["list-clients"]).is_empty()).await;
    server.tmux(&["detach-client", "-s", "=work-long"]);
    assert_eq!(hub.event().await, (1, ServiceMessage::Detached));

    // With `detach-on-destroy off`, tmux moves the client to `other` instead of ending it.
    hub.attach(1, &session, None).await;
    eventually("the client to register", || !server.tmux(&["list-clients"]).is_empty()).await;
    server.tmux(&["kill-session", "-t", "=work-long"]);
    assert_eq!(hub.event().await, (1, ServiceMessage::SessionEnded));
}

#[tokio::test]
async fn rejects_acknowledging_output_that_was_never_sent() {
    let server = Server::new("ack");
    let limits = Limits { window: 1024, total_window: 1024, ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    let session = server.id("work-long");
    hub.attach(1, &session, None).await;
    hub.send(1, BrowserMessage::Ack { offset: 1 << 40 }).await;
    hub.input(1, "yes\r").await;
    let mut received = 0;
    while let Ok(Some(frame)) = timeout(Duration::from_millis(700), hub.data.recv()).await {
        received += frame.payload.len();
    }
    assert!(received <= 1024, "sent {received} bytes past the window");
}
