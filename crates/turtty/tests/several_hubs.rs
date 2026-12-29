//! One machine and two hubs, with the program as people run it.

use std::{
    net::TcpListener,
    path::Path,
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

use conformance::{Browser, Fault};
use hub_native::Server;
use serde_json::json;
use tokio::time::Instant;
use turtty::identity::Identities;

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program in a home folder of its own, and away from the tmux server of whoever runs the test.
fn turtty(home: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_turtty"));
    command.args(arguments).env("HOME", home).env("TMUX_TMPDIR", home).stdin(Stdio::null());
    for name in ["TMUX", "TURTTY_CONFIG_DIR", "TURTTY_DATA_DIR", "TURTTY_LOG", "XDG_CONFIG_HOME"] {
        command.env_remove(name);
    }
    command
}

fn start(home: &Path, arguments: &[&str]) -> Running {
    let quiet = || Stdio::null();
    Running(turtty(home, arguments).stdout(quiet()).stderr(quiet()).spawn().unwrap())
}

fn said(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A hub that runs elsewhere, with its owner's browser.
async fn hub(dir: &Path) -> Browser {
    let port = free_port();
    let origin = format!("http://localhost:{port}");
    let server = Server::bind(hub_native::Config {
        public_url: origin.clone(),
        listen: ([127, 0, 0, 1], port).into(),
        database: dir.join("hub.sqlite"),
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
    browser
}

async fn until_online(browser: &Browser, online: bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while browser.get("machines").await.1[0]["online"] != online {
        assert!(Instant::now() < deadline, "{} never saw online = {online}", browser.base);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_serves_every_hub_it_is_paired_with() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let elsewhere = hub(dir.path()).await;

    // A wrong address costs nothing, and the answer names the right one.
    let code = elsewhere.code(json!({ "kind": "pair" })).await;
    let wrong = elsewhere.base.replace("localhost", "127.0.0.1");
    let refused = turtty(&home, &["pair", &wrong, &code]).output().unwrap();
    assert!(!refused.status.success() && said(&refused).contains(&elsewhere.base), "{refused:?}");
    let paired = turtty(&home, &["pair", &elsewhere.base, &code]).output().unwrap();
    assert!(paired.status.success(), "{paired:?}");
    assert!(said(&paired).contains("service install agent") || !cfg!(target_os = "macos"), "{paired:?}");

    // This machine also runs a hub, for which nobody has registered yet.
    let port = free_port();
    let own = format!("http://localhost:{port}");
    let listen = format!("127.0.0.1:{port}");
    let serve = ["serve", "--public-url", &own, "--listen", &listen];
    let running = start(&home, &serve);
    until_online(&elsewhere, true).await;

    let link = home.join(".local/share/turtty/setup-link");
    let setup = std::fs::read_to_string(&link).unwrap();
    let mut browser = Browser::new(&own);
    browser.register(setup.trim().rsplit('/').next().unwrap(), "Owner", Fault::None).await.unwrap();
    until_online(&browser, true).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while link.exists() {
        assert!(Instant::now() < deadline, "the used setup link is still there");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Everything is served already.
    let idle = turtty(&home, &["agent"]).output().unwrap();
    assert!(!idle.status.success() && said(&idle).contains("already serves every hub"), "{idle:?}");

    // Once one of two is free, `agent` serves that one, and the other as soon as it is free too.
    // A key that cannot be used changes nothing for them.
    drop(running);
    until_online(&elsewhere, false).await;
    std::fs::write(home.join(".config/turtty/hubs/broken.json"), "{}").unwrap();
    let identities = Identities::new(&home.join(".config/turtty"));
    let busy = identities.lock(&elsewhere.base).unwrap();
    let _hub = start(&home, &serve);
    while std::net::TcpStream::connect(&listen).is_err() {
        assert!(Instant::now() < deadline + Duration::from_secs(30), "the hub did not start again");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    until_online(&browser, true).await;
    assert_eq!(elsewhere.get("machines").await.1[0]["online"], false);
    drop(busy);
    until_online(&elsewhere, true).await;
}
