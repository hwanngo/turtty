//! Many terminals at once, one of them read by nobody. Run with
//! `cargo test --release -p tmux-browser --test load -- --ignored --nocapture`.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use protocol::{
    BrowserMessage, Frame, FrameKind, HubMessage, MachineMessage, Role, ServiceMessage, TermSize,
};
use tmux_browser::{
    backend::{Backends, Preset, PresetKind, Tmux},
    engine::{Connection, Engine, Inbound, Limits},
};
use tokio::sync::mpsc;

const TERMINALS: u32 = 30;
const SECONDS: u64 = 20;

fn memory() -> u64 {
    let output =
        Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().parse::<u64>().unwrap() / 1024
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes 20 seconds"]
async fn thirty_busy_terminals_stay_responsive_in_bounded_memory() {
    let name = format!("tbtest-load-{}", std::process::id());
    let tmux = |args: &[&str]| {
        Command::new("tmux").args(["-L", &name, "-f", "/dev/null"]).args(args).output().unwrap()
    };
    tmux(&["new-session", "-d", "-s", "echo", "cat"]);
    for index in 1..TERMINALS {
        tmux(&[
            "new-session",
            "-d",
            "-s",
            &format!("busy{index}"),
            "yes 0123456789012345678901234567890123456789",
        ]);
    }
    let backend = Tmux { server_args: ["-L", name.as_str()].map(Into::into).into(), ..Tmux::default() };
    let sessions = backend.list().await.unwrap();
    let presets =
        vec![Preset { name: "Shell".into(), kind: PresetKind::Tmux { command: vec![], directory: None } }];
    let engine =
        Engine::new(Backends { tmux: backend, herdr: None, presets }, Limits::default(), Role::Operator);
    let (connections, receiver) = mpsc::channel(1);
    tokio::spawn(engine.run(receiver));
    let (inbound, inbound_rx) = mpsc::channel(256);
    let (control, mut control_rx) = mpsc::unbounded_channel();
    let (data, mut data_rx) = mpsc::channel::<Frame>(4);
    connections.send(Connection { inbound: inbound_rx, control, data }).await.ok().unwrap();
    let request = |channel, body| {
        Inbound::Message(HubMessage::Request { channel, role: Role::Operator, principal: "u".into(), body })
    };
    let baseline = memory();
    let mut echo = 0;
    for (channel, session) in (1..).zip(&sessions) {
        if session.name == "echo" {
            echo = channel;
        }
        let size = TermSize { cols: 120, rows: 40 };
        let body = BrowserMessage::Attach { request_id: 1, session: session.id.clone(), size, resume: None };
        inbound.send(request(channel, body)).await.unwrap();
    }
    // The first busy terminal is never acknowledged, like a browser that stopped drawing.
    let stalled = if echo == 1 { 2 } else { 1 };

    let end = Instant::now() + Duration::from_secs(SECONDS);
    let (mut bytes, mut stalled_bytes, mut peak) = (0_u64, 0_u64, 0);
    let mut latencies = Vec::new();
    let mut typed: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    while Instant::now() < end {
        tokio::select! {
            Some(frame) = data_rx.recv() => {
                let length = frame.payload.len() as u64;
                bytes += length;
                if frame.channel == stalled {
                    stalled_bytes += length;
                } else {
                    let offset = frame.offset + length;
                    inbound.send(request(frame.channel, BrowserMessage::Ack { offset })).await.unwrap();
                }
                if frame.channel == echo && frame.payload.contains(&b'x')
                    && let Some(start) = typed.take()
                {
                    latencies.push(start.elapsed());
                }
            }
            Some(message) = control_rx.recv() => {
                if let MachineMessage::Event { body: ServiceMessage::Error { message, .. }, .. } = message {
                    panic!("{message}");
                }
            }
            _ = tick.tick() => {
                peak = peak.max(memory());
                if typed.is_none() {
                    typed = Some(Instant::now());
                    let frame = Frame { kind: FrameKind::Input, channel: echo, offset: 0, payload: b"x".to_vec() };
                    inbound.send(Inbound::Frame(frame)).await.unwrap();
                }
            }
        }
    }
    let socket = tmux(&["display-message", "-p", "#{socket_path}"]).stdout;
    tmux(&["kill-server"]);
    let _ = std::fs::remove_file(String::from_utf8_lossy(&socket).trim());

    latencies.sort();
    let (median, p99) = (latencies[latencies.len() / 2], latencies[latencies.len() * 99 / 100]);
    println!(
        "{TERMINALS} terminals: {:.1} MB/s, echo median {median:?}, p99 {p99:?}, memory {baseline} -> {peak} MB, \
         stalled terminal got {} KB",
        bytes as f64 / 1e6 / SECONDS as f64,
        stalled_bytes / 1024
    );
    assert!(latencies.len() > 50, "typing stopped getting through");
    assert!(p99 < Duration::from_millis(500), "{p99:?}");
    assert!(stalled_bytes <= 300 * 1024, "{stalled_bytes}");
    assert!(peak - baseline < 150, "{peak} MB");
}
