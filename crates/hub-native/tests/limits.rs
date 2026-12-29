//! What strangers can cost the hub, spoken as raw bytes because no honest client does this.

use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hub_core::{Db, sql};
use hub_native::{Config, Server, Sqlite, Tls};
use sha2::{Digest, Sha256};

/// A hub with one machine, `m`.
async fn hub(dir: &Path) -> SocketAddr {
    hub_with(config(dir)).await
}

fn config(dir: &Path) -> Config {
    Config {
        public_url: "http://localhost:7681".into(),
        listen: ([127, 0, 0, 1], 0).into(),
        database: dir.join("hub.sqlite"),
        tls: None,
        behind_proxy: false,
        client_address_header: None,
    }
}

async fn hub_with(config: Config) -> SocketAddr {
    let server = Server::bind(config).await.unwrap();
    let rows = vec![
        sql!("INSERT INTO users (id, name, created_at) VALUES ('u', 'u', 0)"),
        sql!(
            "INSERT INTO machines (id, owner_id, name, hostname, os_user, public_key, created_at)
             VALUES ('m', 'u', 'm', 'm', 'me', 'k', 0)"
        ),
    ];
    server.hub().db.execute(rows).await.unwrap();
    let address = server.address().unwrap();
    tokio::spawn(server.run(std::future::pending()));
    address
}

/// A hub, and the cookie of somebody who may watch its machine.
async fn signed_in(dir: &Path) -> (SocketAddr, String) {
    let address = hub(dir).await;
    let id = URL_SAFE_NO_PAD.encode(Sha256::digest("secret"));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let rows = vec![
        sql!(
            "INSERT INTO passkeys (id, user_id, name, credential, created_at) VALUES ('p', 'u', 'p', '', 0)"
        ),
        sql!(
            "INSERT INTO sessions (id, user_id, passkey_id, created_at, last_seen_at, verified_at)
             VALUES (?1, 'u', 'p', ?2, ?2, ?2)",
            id,
            now
        ),
    ];
    Sqlite::open(&dir.join("hub.sqlite")).unwrap().execute(rows).await.unwrap();
    (address, "turtty-session=secret".into())
}

fn watch(cookie: &str) -> String {
    upgrade("m")
        .replace("/ws/agent/", "/ws/machines/")
        .replace("Host: x\r\n", &format!("Host: x\r\nOrigin: http://localhost:7681\r\nCookie: {cookie}\r\n"))
}

fn connect(address: SocketAddr, first: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(45))).unwrap();
    stream.write_all(first.as_bytes()).unwrap();
    stream
}

fn upgrade(machine: &str) -> String {
    format!(
        "GET /ws/agent/{machine} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    )
}

/// Reads until the hub hangs up, and returns what it said and how long that took.
fn until_closed(mut stream: TcpStream) -> (String, Duration) {
    let (started, mut said) = (Instant::now(), Vec::new());
    match stream.read_to_end(&mut said) {
        Err(error) if error.kind() != std::io::ErrorKind::ConnectionReset => panic!("{error}"),
        _ => (String::from_utf8_lossy(&said).into_owned(), started.elapsed()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_known_machines_get_a_websocket() {
    let dir = tempfile::tempdir().unwrap();
    let address = hub(dir.path()).await;
    let mut answer = [0; 12];
    connect(address, &upgrade("nobody")).read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"HTTP/1.1 404");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_huge_frame_is_refused_before_it_arrives() {
    let dir = tempfile::tempdir().unwrap();
    let mut stream = connect(hub(dir.path()).await, &upgrade("m"));
    // Announces 16 MiB of text and sends none of it.
    let mut frame = vec![0x81, 0x80 | 127];
    frame.extend((16u64 << 20).to_be_bytes());
    frame.extend([0; 4]);
    stream.write_all(&frame).unwrap();
    let (said, after) = until_closed(stream);
    assert!(said.starts_with("HTTP/1.1 101"), "{said}");
    assert!(after < Duration::from_secs(5), "closed only after {after:?}");
}

/// Browsers prefer HTTP/2 when it is offered, but only HTTP/1.1 has a time limit between requests.
#[tokio::test(flavor = "multi_thread")]
async fn speaks_http1_only() {
    let dir = tempfile::tempdir().unwrap();
    let (certificate, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    let made = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=localhost", "-keyout"])
        .arg(&key)
        .arg("-out")
        .arg(&certificate)
        .output()
        .expect("openssl is installed");
    assert!(made.status.success(), "{made:?}");
    let address = hub_with(Config { tls: Some(Tls { certificate, key }), ..config(dir.path()) }).await;
    let client = Command::new("openssl")
        .args(["s_client", "-alpn", "h2,http/1.1", "-connect", &address.to_string()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&client.stdout);
    assert!(said.contains("ALPN protocol: http/1.1"), "{said}");

    let plain = tempfile::tempdir().unwrap();
    let (said, after) = until_closed(connect(hub(plain.path()).await, "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"));
    assert!(said.is_empty() && after < Duration::from_secs(5), "{after:?}: {said:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_that_ask_for_nothing_are_closed() {
    let dir = tempfile::tempdir().unwrap();
    let address = hub(dir.path()).await;
    let body = "POST /api/login/start HTTP/1.1\r\nHost: x\r\nContent-Length: 50\r\n\r\n";
    let cases = [
        ("silent", "", 10),
        ("unfinished headers", "GET / HTTP/1.1\r\n", 10),
        ("unfinished body", body, 30),
        ("idle after a request", "GET /healthz HTTP/1.1\r\nHost: x\r\n\r\n", 30),
    ];
    let waiting = cases.map(|(name, first, limit)| {
        let stream = connect(address, first);
        let task = tokio::task::spawn_blocking(move || until_closed(stream).1);
        (name, limit, task)
    });
    for (name, limit, task) in waiting {
        let after = task.await.unwrap();
        let expected = Duration::from_secs(limit - 1)..Duration::from_secs(limit + 8);
        assert!(expected.contains(&after), "{name}: closed after {after:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_apps_own_files_are_compressed() {
    let dir = tempfile::tempdir().unwrap();
    let address = hub(dir.path()).await;
    let answer = |path: &str| {
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n");
        let mut said = Vec::new();
        connect(address, &request).read_to_end(&mut said).unwrap();
        let said = String::from_utf8_lossy(&said).to_ascii_lowercase();
        said.split("\r\n\r\n").next().unwrap().to_owned()
    };
    let api = answer("/api/state");
    assert!(api.starts_with("http/1.1 200") && !api.contains("content-encoding"), "{api}");
    // Without a build of the web app there is nothing to serve.
    let page = answer("/");
    if page.starts_with("http/1.1 200") {
        assert!(page.contains("content-encoding: gzip") && page.contains("vary: accept-encoding"), "{page}");
        assert!(page.contains("content-security-policy"), "{page}");
        let icon = answer("/icon-192.png");
        assert!(icon.starts_with("http/1.1 200") && !icon.contains("content-encoding"), "{icon}");
    }
}

/// Reads nothing for longer than the hub waits.
#[tokio::test(flavor = "multi_thread")]
async fn browsers_that_stop_reading_are_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let (address, cookie) = signed_in(dir.path()).await;
    let mut stream = connect(address, &watch(&cookie));
    stream.set_write_timeout(Some(Duration::from_secs(1))).unwrap();
    // Each asks for an answer, until those fill every buffer and the hub reads no more either.
    let pings = [0x81, 0x84, 0, 0, 0, 0, b'p', b'i', b'n', b'g'].repeat(1000);
    let after = tokio::task::spawn_blocking(move || {
        let (started, mut sent) = (Instant::now(), 0);
        loop {
            match stream.write(&pings[sent % pings.len()..]) {
                Ok(n) => sent += n,
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => return started.elapsed(),
            }
            assert!(started.elapsed() < Duration::from_secs(60), "still open");
        }
    });
    let after = after.await.unwrap();
    assert!(after > Duration::from_secs(29), "closed after {after:?}");
}

/// The opposite: all of these are fine.
#[tokio::test(flavor = "multi_thread")]
async fn slow_and_quiet_browsers_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (address, cookie) = signed_in(dir.path()).await;
    let quiet = connect(address, &watch(&cookie));
    let quiet = tokio::task::spawn_blocking(move || {
        let mut quiet = quiet;
        std::thread::sleep(Duration::from_secs(40));
        quiet.write_all(&[0x81, 0x84, 0, 0, 0, 0, b'p', b'i', b'n', b'g']).unwrap();
        let (mut said, mut part) = (Vec::new(), [0; 1024]);
        while !said.ends_with(b"\x81\x04pong") {
            let n = quiet.read(&mut part).unwrap();
            assert!(n > 0, "the hub hung up");
            said.extend(&part[..n]);
        }
    });

    // Without a build of the web app there is nothing to download.
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist/assets");
    let files = std::fs::read_dir(assets).into_iter().flatten().flatten();
    if let Some((size, file)) = files.map(|file| (file.metadata().unwrap().len(), file.file_name())).max() {
        let file = file.into_string().unwrap();
        let request = format!("GET /assets/{file} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let mut stream = connect(address, &request);
        let slow = tokio::task::spawn_blocking(move || {
            let (mut part, mut got) = (vec![0; size as usize / 80], 0);
            loop {
                match stream.read(&mut part).unwrap() {
                    0 => return got,
                    n => got += n as u64,
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        assert!(slow.await.unwrap() > size, "the download was cut off");
    }
    quiet.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_can_say_whom_it_speaks_for() {
    let dir = tempfile::tempdir().unwrap();
    let header = Some("x-forwarded-for".parse().unwrap());
    let unprotected = Config { client_address_header: header, ..config(dir.path()) };
    assert!(Server::bind(unprotected.clone()).await.is_err(), "anyone could write that header");
    let address = hub_with(Config { behind_proxy: true, ..unprotected }).await;
    let guess = |forwarded: &str| {
        let body = r#"{"code":"WRONG"}"#;
        let request = format!(
            "POST /api/invites/inspect HTTP/1.1\r\nHost: x\r\nOrigin: http://localhost:7681\r\n\
             X-Forwarded-For: {forwarded}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        until_closed(connect(address, &request)).0[9..12].to_owned()
    };
    for attempt in 0..10 {
        assert_eq!(guess(&format!("198.51.100.{attempt}, 192.0.2.1")), "400");
    }
    assert_eq!(guess("198.51.100.99, 192.0.2.1"), "429", "a claimed address does not help");
    assert_eq!(guess("192.0.2.2"), "400", "others keep their allowance");
    for _ in 0..10 {
        assert_eq!(guess("nonsense"), "400");
    }
    assert_eq!(guess("rubbish"), "429", "without an address, everyone shares one allowance");
}
