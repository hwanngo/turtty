//! Browser, hub, service and tmux together, over real sockets.

use std::{process::Command, time::Duration};

use conformance::{Browser, Fault, Socket};
use hub_native::Server;
use protocol::{BrowserMessage, Frame, FrameKind, Resume, ServiceMessage, TermSize};
use tokio::{sync::mpsc, time::Instant};
use turtty::{
    backend::{Backends, Preset, PresetKind, Tmux},
    engine::{Engine, Limits},
    identity::NewKey,
    transport,
};

struct Cleanup(String);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let tmux = |args: &[&str]| Command::new("tmux").args(["-L", &self.0]).args(args).output().unwrap();
        let path = tmux(&["display-message", "-p", "#{socket_path}"]).stdout;
        tmux(&["kill-server"]);
        let _ = std::fs::remove_file(String::from_utf8_lossy(&path).trim());
    }
}

async fn attach(socket: &mut Socket, session: &str, resume: Option<Resume>) -> (String, u64, bool) {
    let size = TermSize { cols: 100, rows: 30 };
    socket.send(&BrowserMessage::Attach { request_id: 2, session: session.into(), size, resume }).await;
    loop {
        match socket.message().await {
            ServiceMessage::Attached { epoch, offset, reset, .. } => return (epoch, offset, reset),
            ServiceMessage::MachineStatus { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

async fn read_until(socket: &mut Socket, offset: &mut u64, needle: &str) {
    let mut seen = Vec::new();
    while !seen.windows(needle.len()).any(|window| window == needle.as_bytes()) {
        let frame = socket.frame().await;
        assert_eq!(frame.offset, *offset, "output is contiguous");
        *offset += frame.payload.len() as u64;
        seen.extend(frame.payload);
        socket.send(&BrowserMessage::Ack { offset: *offset }).await;
    }
}

fn typed(text: &str) -> Frame {
    Frame { kind: FrameKind::Input, channel: 0, offset: 0, payload: text.into() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_reaches_a_shell_and_resumes_after_losing_its_connection() {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let origin = format!("http://localhost:{port}");
    let server = Server::bind(hub_native::Config {
        public_url: origin.clone(),
        listen: ([127, 0, 0, 1], port).into(),
        database: dir.path().join("hub.sqlite"),
        tls: None,
        behind_proxy: false,
        client_address_header: None,
    })
    .await
    .unwrap();
    let setup = server.first_setup_code().await.unwrap().unwrap();
    tokio::spawn(server.run(std::future::pending()));
    let mut browser = Browser::new(&origin);
    browser.register(&setup, "Owner", Fault::None).await.unwrap();

    // Pair as `turtty pair` does.
    let key = NewKey::generate();
    let code = browser.code(serde_json::json!({ "kind": "pair" })).await;
    let body = serde_json::json!({
        "code": code, "public_key": key.public_key(), "hostname": "test", "os_user": "me",
    });
    let (status, paired) = browser.post("pair", body).await;
    assert_eq!(status, 200, "{paired}");
    let machine_id = paired["machine_id"].as_str().unwrap().to_owned();
    let identity = key.into_identity(origin.clone(), machine_id.clone());

    let tmux_socket = format!("tbtest-e2e-{}", std::process::id());
    let _cleanup = Cleanup(tmux_socket.clone());
    let tmux = Tmux {
        server_args: ["-f", "/dev/null", "-L", &tmux_socket].map(Into::into).into(),
        ..Tmux::default()
    };
    let presets = vec![Preset {
        name: "Shell".into(),
        kind: PresetKind::Tmux { command: vec!["sh".into()], directory: None },
    }];
    let engine =
        Engine::new(Backends { tmux, herdr: None, presets }, Limits::default(), protocol::Role::Operator);
    let (connections, receiver) = mpsc::channel(1);
    tokio::spawn(engine.run(receiver));
    tokio::spawn(transport::run(identity, origin, connections));

    let path = format!("/ws/machines/{machine_id}");
    let deadline = Instant::now() + Duration::from_secs(10);
    while browser.get("machines").await.1[0]["online"] != true {
        assert!(Instant::now() < deadline, "the machine never came online");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut socket = browser.socket(&path).await.unwrap();
    socket.message().await;
    let create = BrowserMessage::CreateSession { request_id: 1, preset: "Shell".into(), name: "e2e".into() };
    socket.send(&create).await;
    let ServiceMessage::Created { session, .. } = socket.message().await else { panic!() };

    let (epoch, mut offset, reset) = attach(&mut socket, &session.id, None).await;
    assert!(reset);
    socket.send_frame(&typed("echo fi''rst\r")).await;
    read_until(&mut socket, &mut offset, "first").await;

    // The network goes away in the middle of a stream of output.
    socket.send_frame(&typed("for i in 1 2 3 4 5 6; do echo line-$i; sleep 0.2; done; echo do''ne\r")).await;
    read_until(&mut socket, &mut offset, "line-1").await;
    drop(socket);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut socket = browser.socket(&path).await.unwrap();
    let resume = Resume { epoch: epoch.clone(), offset };
    let resumed = attach(&mut socket, &session.id, Some(resume)).await;
    assert_eq!(resumed, (epoch, offset, false), "continues exactly where it stopped");
    read_until(&mut socket, &mut offset, "done").await;

    // Keystrokes stay fast from end to end.
    let mut slowest = Duration::ZERO;
    for index in 0..20 {
        let started = Instant::now();
        socket.send_frame(&typed(&format!("echo k''ey{index}\r"))).await;
        read_until(&mut socket, &mut offset, &format!("key{index}")).await;
        slowest = slowest.max(started.elapsed());
    }
    println!("slowest echo: {slowest:?}");
    assert!(slowest < Duration::from_millis(500), "{slowest:?}");
}
