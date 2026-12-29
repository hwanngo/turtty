//! Drives the engine against a real tmux server on a private socket.

use std::{ffi::OsString, os::unix::fs::PermissionsExt, process::Command, time::Duration};

use protocol::{
    Bell, BrowserMessage, ErrorCode, Features, Frame, FrameKind, HubMessage, MachineMessage, Resume, Role,
    ServiceMessage, TermSize, UPLOAD_WINDOW,
};
use tempfile::TempDir;
use tokio::{
    sync::mpsc,
    time::{Instant, timeout, timeout_at},
};
use turtty::{
    backend::{Backends, Preset, PresetKind, Tmux},
    engine::{Connection, Engine, Inbound, Limits},
    uploads::Uploads,
};

const WAIT: Duration = Duration::from_secs(10);
const SIZE: TermSize = TermSize { cols: 100, rows: 30 };

struct Server {
    socket: String,
    uploads: TempDir,
}

impl Server {
    fn new(test: &str) -> Self {
        let socket = format!("tbtest-{test}-{}", std::process::id());
        let server = Self { socket, uploads: tempfile::tempdir().unwrap() };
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
        self.engine_with("tmux".into(), limits, max_role)
    }

    fn backend(&self) -> Tmux {
        let server_args = ["-f", "/dev/null", "-L", &self.socket].map(Into::into).into();
        Tmux { server_args, ..Tmux::default() }
    }

    fn engine_with(&self, program: OsString, limits: Limits, max_role: Role) -> mpsc::Sender<Connection> {
        let tmux = Tmux { program, ..self.backend() };
        let presets = vec![Preset {
            name: "tmux".into(),
            kind: PresetKind::Tmux { command: Vec::new(), directory: None },
        }];
        let (connections, rx) = mpsc::channel(1);
        let uploads = Uploads { directory: self.uploads.path().join("uploads"), max_size: 1 << 20 };
        let engine = Engine::new(Backends { tmux, herdr: None, presets }, limits, max_role);
        tokio::spawn(engine.with_uploads(Some(uploads)).run(rx));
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

    async fn control(&mut self) -> MachineMessage {
        timeout(WAIT, self.control.recv()).await.expect("a message in time").expect("engine is running")
    }

    async fn event(&mut self) -> (u32, ServiceMessage) {
        loop {
            match self.control().await {
                MachineMessage::Event { channel, body } => return (channel, body),
                MachineMessage::Bell(_) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    async fn bell(&mut self) -> Bell {
        loop {
            if let MachineMessage::Bell(bell) = self.control().await {
                return bell;
            }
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

    async fn upload(&self, channel: u32, offset: u64, payload: &[u8]) {
        let frame = Frame { kind: FrameKind::Upload, channel, offset, payload: payload.into() };
        self.inbound.send(Inbound::Frame(frame)).await.unwrap();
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
    let (_, ServiceMessage::Sessions { sessions, presets, features, .. }) = hub.event().await else {
        panic!()
    };
    assert_eq!(features, Some(Features { max_upload: 1 << 20 }));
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
async fn a_closed_terminal_leaves_at_once() {
    let server = Server::new("leave");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    let clients = || server.tmux(&["list-clients"]).lines().count();
    hub.attach(1, &session, None).await;
    hub.attach(2, &session, None).await;
    eventually("two clients", || clients() == 2).await;
    hub.send(1, BrowserMessage::Leave).await;
    // The hub says this once the connection has ended as well.
    hub.send(1, BrowserMessage::Detach).await;
    eventually("one client", || clients() == 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(clients(), 1, "the other terminal stays");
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

#[tokio::test]
async fn switching_sessions_inside_tmux_is_not_reported_as_an_end() {
    let server = Server::new("switch");
    server.tmux(&["new-session", "-d", "-s", "other", "sh"]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    hub.attach(1, &server.id("work-long"), None).await;
    eventually("the client to register", || !server.tmux(&["list-clients"]).is_empty()).await;
    let client = server.tmux(&["list-clients", "-F", "#{client_name}"]);
    server.tmux(&["switch-client", "-c", &client, "-t", "=other"]);
    assert_eq!(hub.event().await, (1, ServiceMessage::Detached));
}

#[tokio::test]
async fn attaching_leaves_the_sessions_environment_alone() {
    let server = Server::new("environment");
    server.tmux(&["set-environment", "-t", "=work-long", "SSH_AUTH_SOCK", "/the/users/agent"]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    for (channel, role) in [(1, Role::Viewer), (2, Role::Operator)] {
        hub.attach_as(channel, role, "owner", &session, None).await;
        eventually("the client to register", || {
            server.tmux(&["list-clients"]).lines().count() == channel as usize
        })
        .await;
        let agent = server.tmux(&["show-environment", "-t", "=work-long", "SSH_AUTH_SOCK"]);
        assert_eq!(agent, "SSH_AUTH_SOCK=/the/users/agent", "{role:?}");
    }
}

#[tokio::test]
async fn input_that_does_not_fit_ends_the_terminal_instead_of_leaving_a_gap() {
    let server = Server::new("overflow");
    let dir = tempfile::tempdir().unwrap();
    let received = dir.path().join("received");
    let command = format!("stty raw -echo; touch {0}; exec cat > {0}", received.display());
    server.tmux(&["new-session", "-d", "-s", "paste", &command]);
    eventually("the program to start", || received.exists()).await;
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    hub.attach(1, &server.id("paste"), None).await;

    // Numbered, so that a missing piece shows.
    let sent: String = (0..400_000).map(|number| format!("{number:07}x")).collect();
    for piece in sent.as_bytes().chunks(16 * 1024) {
        hub.input(1, std::str::from_utf8(piece).unwrap()).await;
    }
    let (_, ServiceMessage::Error { code: ErrorCode::InputOverflow, .. }) = hub.event().await else {
        panic!("expected an overflow")
    };
    assert_eq!(hub.event().await, (1, ServiceMessage::Detached));
    eventually("the client to go", || server.tmux(&["list-clients"]).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let received = std::fs::read_to_string(received).unwrap();
    assert!(sent.starts_with(&received), "{} bytes with a gap", received.len());
}

#[tokio::test]
async fn requests_cannot_pile_up_processes() {
    let server = Server::new("pile");
    let dir = tempfile::tempdir().unwrap();
    let (program, log) = (dir.path().join("tmux"), dir.path().join("log"));
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *session_alerts*) echo x >> {}; sleep 0.5;; esac\nexec tmux \"$@\"\n",
        log.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let limits = Limits::default();
    let allowed = limits.max_commands;
    let mut hub = Hub::connect(&server.engine_with(program.into(), limits, Role::Operator)).await;
    let runs = || std::fs::read_to_string(&log).unwrap_or_default().lines().count();

    for channel in 1..=20 {
        hub.send(channel, BrowserMessage::ListSessions { request_id: channel }).await;
    }
    for _ in 1..=20 {
        let (channel, ServiceMessage::Sessions { request_id, .. }) = hub.event().await else { panic!() };
        assert_eq!(channel, request_id);
    }
    assert_eq!(runs(), 2, "those who asked while one ran share the next");

    let mut answered = 0;
    for request_id in 0..50 {
        hub.send_as(1, Role::Viewer, "guest", BrowserMessage::ListSessions { request_id }).await;
    }
    for _ in 0..50 {
        match hub.event().await.1 {
            ServiceMessage::Sessions { .. } => answered += 1,
            ServiceMessage::Error { code: ErrorCode::Backend, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(answered, allowed);
    hub.send(1, BrowserMessage::ListSessions { request_id: 1 }).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::Sessions { .. }), "the allowance comes back");
}

#[tokio::test]
async fn attaching_again_on_a_channel_replaces_its_client() {
    let server = Server::new("again");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    let mut last = hub.attach(1, &session, None).await;
    for _ in 0..5 {
        last = hub.attach(1, &session, None).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    eventually("one client", || server.tmux(&["list-clients"]).lines().count() == 1).await;
    let resume = Resume { epoch: last.epoch, offset: 0 };
    assert!(!hub.attach(1, &session, Some(resume)).await.reset, "resuming on the same channel still works");
}

#[tokio::test]
async fn nobody_can_push_out_the_terminals_of_others() {
    let server = Server::new("push");
    let limits = Limits { max_attachments: 3, max_attachments_per_principal: 2, ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    let session = server.id("work-long");
    let first = hub.attach(1, &session, None).await;
    hub.send(1, BrowserMessage::Detach).await;

    let attach = |request_id| BrowserMessage::Attach {
        request_id,
        session: session.clone(),
        size: SIZE,
        resume: None,
    };
    hub.attach_as(2, Role::Viewer, "guest", &session, None).await;
    hub.attach_as(3, Role::Viewer, "guest", &session, None).await;
    hub.send_as(4, Role::Viewer, "guest", attach(1)).await;
    let (2 | 3, ServiceMessage::Detached) = hub.event().await else { panic!("not the guest's own") };
    assert!(matches!(hub.event().await, (4, ServiceMessage::Attached { .. })));

    hub.send_as(5, Role::Viewer, "another", attach(1)).await;
    assert!(matches!(hub.event().await, (5, ServiceMessage::Error { code: ErrorCode::Backend, .. })));

    let resume = Resume { epoch: first.epoch, offset: 0 };
    assert!(!hub.attach(6, &session, Some(resume)).await.reset, "the owner's terminal is still there");
}

/// A tmux that fails while the returned file exists.
fn unreliable_tmux(dir: &std::path::Path) -> (OsString, std::path::PathBuf) {
    let (program, broken) = (dir.join("tmux"), dir.join("broken"));
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *list-sessions*) test -e {} && exit 1;; esac\nexec tmux \"$@\"\n",
        broken.display()
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program.into(), broken)
}

#[tokio::test]
async fn a_failing_tmux_is_not_reported_as_the_end_of_a_session() {
    let server = Server::new("unsure");
    let dir = tempfile::tempdir().unwrap();
    let (program, broken) = unreliable_tmux(dir.path());
    let mut hub = Hub::connect(&server.engine_with(program, Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    hub.attach(1, &session, None).await;
    eventually("the client to register", || !server.tmux(&["list-clients"]).is_empty()).await;

    std::fs::write(&broken, "").unwrap();
    server.tmux(&["detach-client", "-s", "=work-long"]);
    assert_eq!(hub.event().await, (1, ServiceMessage::Detached));
    let attach = BrowserMessage::Attach { request_id: 2, session: session.clone(), size: SIZE, resume: None };
    hub.send(1, attach).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::Error { code: ErrorCode::Backend, .. }));

    std::fs::remove_file(&broken).unwrap();
    hub.attach(1, &session, None).await;
}

#[tokio::test]
async fn lists_what_runs_and_whether_it_rang() {
    let server = Server::new("status");
    let ring = "printf '\\a'; exec sleep 60";
    server.tmux(&["new-session", "-d", "-s", "a: b c", ring]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let deadline = Instant::now() + WAIT;
    loop {
        hub.send(1, BrowserMessage::ListSessions { request_id: 1 }).await;
        let (_, ServiceMessage::Sessions { sessions, .. }) = hub.event().await else { panic!() };
        let [rang, quiet] = &sessions[..] else { panic!("{sessions:?}") };
        assert!(rang.name.ends_with("b c") && quiet.name == "work-long", "{sessions:?}");
        assert!(!quiet.bell && quiet.command.is_some() && quiet.active_at.is_some(), "{sessions:?}");
        if rang.bell && rang.command.as_deref() == Some("sleep") {
            break;
        }
        assert!(Instant::now() < deadline, "{sessions:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_hidden_terminal_gets_output_rarely_and_loses_none() {
    let server = Server::new("hidden");
    let limits = Limits { hidden_flush: Duration::from_secs(1), ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    hub.attach(1, &server.id("work-long"), None).await;
    let mut offset = 0;
    hub.input(1, "echo rea''dy\r").await;
    hub.read_until(1, &mut offset, "ready", true).await;

    hub.send(1, BrowserMessage::SetVisible { visible: false }).await;
    // Not interrupted with Ctrl+C, which a shell sometimes loses between two commands of a loop.
    let dir = tempfile::tempdir().unwrap();
    let stop = dir.path().join("stop");
    let ticking = format!("while [ ! -e {} ]; do echo tick; sleep 0.02; done\r", stop.display());
    hub.input(1, &ticking).await;
    let (end, mut frames) = (Instant::now() + Duration::from_secs(3), 0);
    while let Ok(Some(frame)) = timeout_at(end, hub.data.recv()).await {
        assert_eq!(frame.offset, offset, "output must be contiguous");
        offset += frame.payload.len() as u64;
        frames += 1;
        hub.send(1, BrowserMessage::Ack { offset }).await;
    }
    assert!((1..=5).contains(&frames), "{frames} frames in 3 seconds");

    hub.send(1, BrowserMessage::SetVisible { visible: true }).await;
    hub.input(1, "echo ba''ck\r").await;
    let shown = Instant::now();
    std::fs::write(&stop, "").unwrap();
    hub.read_until(1, &mut offset, "back", true).await;
    assert!(shown.elapsed() < Duration::from_millis(900), "took {:?}", shown.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_bells_with_and_without_anybody_attached() {
    let server = Server::new("bells");
    let limits = Limits { bells: Duration::from_millis(200), ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    let session = server.id("work-long");
    // The first look only learns what rang before.
    tokio::time::sleep(Duration::from_millis(600)).await;
    let ring = || server.tmux(&["send-keys", "-t", "=work-long:", "printf '\\a'", "Enter"]);
    let expected = |seen_by: &[&str]| Bell {
        session: session.clone(),
        name: "work-long".into(),
        seen_by: seen_by.iter().map(ToString::to_string).collect(),
        text: None,
    };
    ring();
    assert_eq!(hub.bell().await, expected(&[]));

    // tmux does not flag a window that a client shows, so this comes from the client's output.
    hub.attach(1, &session, None).await;
    let mut offset = 0;
    hub.input(1, "echo rea''dy\r").await;
    hub.read_until(1, &mut offset, "ready", true).await;
    ring();
    assert_eq!(hub.bell().await, expected(&["owner"]));
    hub.send(1, BrowserMessage::SetVisible { visible: false }).await;
    ring();
    assert_eq!(hub.bell().await, expected(&[]), "whoever has just looked away is told");
    ring();
    let again = timeout(Duration::from_secs(2), hub.bell()).await;
    assert!(again.is_err(), "one report a minute: {again:?}");
}

fn code(message: ServiceMessage) -> ErrorCode {
    let ServiceMessage::Error { code, .. } = message else { panic!("unexpected {message:?}") };
    code
}

#[tokio::test]
async fn renames_a_session_without_losing_it() {
    let server = Server::new("rename");
    server.tmux(&["new-session", "-d", "-s", "other", "sh"]);
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    let rename = |name: &str| BrowserMessage::RenameSession {
        request_id: 1,
        session: session.clone(),
        name: name.into(),
    };
    hub.send_as(1, Role::Viewer, "guest", rename("new")).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Forbidden);
    hub.send(1, rename("new")).await;
    assert_eq!(hub.event().await.1, ServiceMessage::Renamed { request_id: 1 });
    assert_eq!(server.id("new"), session);
    hub.send(1, rename("other")).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::AlreadyExists);
    hub.send(1, rename("#(touch x)")).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Invalid);
}

#[tokio::test]
async fn lists_and_switches_windows() {
    let server = Server::new("windows");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let session = server.id("work-long");
    let select = |window: &str| BrowserMessage::SelectWindow {
        request_id: 1,
        session: session.clone(),
        window: window.into(),
    };
    hub.send(1, select("next")).await;
    assert!(
        matches!(hub.event().await.1, ServiceMessage::Windows { .. }),
        "with one window, nothing happens"
    );

    server.tmux(&["new-window", "-d", "-t", "=work-long:", "-n", "my logs", "sh"]);
    hub.send_as(
        1,
        Role::Viewer,
        "guest",
        BrowserMessage::ListWindows { request_id: 1, session: session.clone() },
    )
    .await;
    let (_, ServiceMessage::Windows { windows, .. }) = hub.event().await else { panic!() };
    let [first, second] = &windows[..] else { panic!("{windows:?}") };
    assert!(first.active && !second.active && second.name == "my logs", "{windows:?}");
    hub.send_as(1, Role::Viewer, "guest", select(&second.id)).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Forbidden);

    for (window, active) in [(second.id.as_str(), 1), ("next", 0), ("previous", 1)] {
        hub.send(1, select(window)).await;
        let (_, ServiceMessage::Windows { windows, .. }) = hub.event().await else { panic!() };
        assert_eq!(windows.iter().position(|w| w.active), Some(active), "{window}");
    }
    // A window of another session, and what is no window at all.
    server.tmux(&["new-session", "-d", "-s", "other", "sh"]);
    let other = server.tmux(&["display-message", "-p", "-t", "=other:", "#{window_id}"]);
    for window in [other.as_str(), "@999", "logs", "@1;kill-server", "+1"] {
        hub.send(1, select(window)).await;
        assert_eq!(code(hub.event().await.1), ErrorCode::NotFound, "{window}");
    }
}

#[tokio::test]
async fn operators_read_the_whole_history_in_pages() {
    let server = Server::new("history");
    server.tmux(&["set-option", "-g", "history-limit", "20000"]);
    server.tmux(&[
        "new-session",
        "-d",
        "-s",
        "log",
        "-x",
        "40",
        "-y",
        "10",
        "seq -f 'line %05g é' 12000; exec sleep 60",
    ]);
    eventually("the output", || server.tmux(&["capture-pane", "-p", "-t", "=log:"]).contains("12000")).await;
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let read = |before| BrowserMessage::ReadHistory { request_id: 1, session: server.id("log"), before };
    hub.send_as(1, Role::Viewer, "guest", read(None)).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Forbidden);

    let (mut pages, mut before) = (Vec::new(), None);
    loop {
        hub.send(1, read(before)).await;
        let (_, ServiceMessage::History { text, before: next, .. }) = hub.event().await else { panic!() };
        pages.push(text);
        before = next;
        if before.is_none() {
            break;
        }
    }
    assert!(pages.len() > 1);
    pages.reverse();
    let expected: Vec<_> = (1..=12_000).map(|n| format!("line {n:05} é")).collect();
    assert!(pages.concat() == expected.join("\n"), "{:?}", &pages[0][..100]);
    // The copy is gone with its last page.
    hub.send(1, read(Some(10))).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::NotFound);
}

#[tokio::test]
async fn history_never_comes_from_another_session() {
    let server = Server::new("histories");
    for name in ["one", "two"] {
        let command = format!("seq -f '{name} %05g' 9000; exec sleep 60");
        server.tmux(&[
            "set-option",
            "-g",
            "history-limit",
            "20000",
            ";",
            "new-session",
            "-d",
            "-s",
            name,
            &command,
        ]);
        let target = format!("={name}:");
        eventually("the output", || server.tmux(&["capture-pane", "-p", "-t", &target]).contains("09000"))
            .await;
    }
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let read = |request_id, name, before| BrowserMessage::ReadHistory {
        request_id,
        session: server.id(name),
        before,
    };
    // The answer about the first no longer matters, whichever comes first.
    hub.send(1, read(1, "one", None)).await;
    hub.send(1, read(2, "two", None)).await;
    let before = loop {
        let (_, ServiceMessage::History { request_id, text, before }) = hub.event().await else { panic!() };
        if request_id == 2 {
            assert!(text.contains("two 09000") && !text.contains("one"));
            break before;
        }
    };
    hub.send(1, read(3, "one", before)).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::NotFound);
    hub.send(1, read(4, "two", before)).await;
    let (_, ServiceMessage::History { text, .. }) = hub.event().await else { panic!() };
    assert!(text.contains("two") && !text.contains("one"));
}

#[tokio::test]
async fn a_file_cancelled_at_the_last_moment_is_not_kept() {
    let server = Server::new("cancelled");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let mut kept = 0;
    for request_id in 1..=20 {
        hub.send(1, BrowserMessage::Upload { request_id, name: "a".into(), size: 0 }).await;
        hub.send(1, BrowserMessage::CancelUpload).await;
    }
    // Answered last, so everything before it is known.
    hub.send(2, BrowserMessage::ListSessions { request_id: 99 }).await;
    loop {
        match hub.event().await.1 {
            ServiceMessage::Uploaded { .. } => kept += 1,
            ServiceMessage::Sessions { .. } => break,
            _ => {}
        }
    }
    let folder = server.uploads.path().join("uploads");
    let files = || std::fs::read_dir(&folder).map_or(0, Iterator::count);
    eventually("only what was reported", || files() == kept).await;
}

#[tokio::test]
async fn takes_files_from_operators() {
    let server = Server::new("upload");
    let mut hub = Hub::connect(&server.engine(Limits::default(), Role::Operator)).await;
    let folder = server.uploads.path().join("uploads");
    let announce = |request_id, size| BrowserMessage::Upload { request_id, name: "../a b.png".into(), size };
    hub.send_as(1, Role::Viewer, "guest", announce(1, 3)).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Forbidden);
    hub.send(1, announce(1, (1 << 20) + 1)).await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Invalid);
    hub.upload(1, 0, b"stray").await;

    let content: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
    hub.send(1, announce(2, content.len() as u64)).await;
    let mut offset = 0;
    let path = loop {
        match hub.event().await.1 {
            ServiceMessage::UploadProgress { request_id: 2, received } => {
                while offset < content.len() && offset as u64 + 16_384 <= received + UPLOAD_WINDOW {
                    let end = content.len().min(offset + 16_384);
                    hub.upload(1, offset as u64, &content[offset..end]).await;
                    offset = end;
                }
            }
            ServiceMessage::Uploaded { request_id: 2, path } => break path,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(path.starts_with(folder.to_str().unwrap()) && path.ends_with("-a-b.png"), "{path}");
    assert_eq!(std::fs::read(&path).unwrap(), content);

    // Out of order, cancelled, and left behind by a browser that has gone.
    let files = || std::fs::read_dir(&folder).unwrap().count();
    hub.send(1, announce(3, 10)).await;
    assert!(matches!(hub.event().await.1, ServiceMessage::UploadProgress { received: 0, .. }));
    hub.upload(1, 5, b"later").await;
    assert_eq!(code(hub.event().await.1), ErrorCode::Invalid);
    for end in [BrowserMessage::CancelUpload, BrowserMessage::Detach] {
        hub.send(1, announce(4, 10)).await;
        assert!(matches!(hub.event().await.1, ServiceMessage::UploadProgress { received: 0, .. }));
        hub.send(1, end).await;
        eventually("unfinished files to go", || files() == 1).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn passes_on_what_notify_says() {
    let server = Server::new("notify");
    let tmux = server.backend();
    tmux.notify(Some("work-long"), "before the start").await.unwrap();
    let limits = Limits { bells: Duration::from_millis(200), ..Limits::default() };
    let mut hub = Hub::connect(&server.engine(limits, Role::Operator)).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    // Twice the same words, right after each other.
    for _ in 0..2 {
        tmux.notify(Some("work-long"), "xong  #{pid}\n'rồi'\x1b").await.unwrap();
        let bell = hub.bell().await;
        assert_eq!(bell.session, server.id("work-long"));
        assert_eq!(bell.text.as_deref(), Some("xong #{pid} 'rồi'"));
    }
    assert!(tmux.notify(Some("work"), "a").await.is_err(), "not by prefix");
    assert!(tmux.notify(Some("work-long"), " \n").await.is_err());
}
