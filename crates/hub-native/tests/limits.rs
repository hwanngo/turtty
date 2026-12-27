//! What strangers can cost the hub, spoken as raw bytes because no honest client does this.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use hub_core::{Db, sql};
use hub_native::{Config, Server, Tls};

/// A hub with one machine, `m`.
async fn hub(dir: &Path) -> SocketAddr {
    hub_with(dir, None).await
}

async fn hub_with(dir: &Path, tls: Option<Tls>) -> SocketAddr {
    let server = Server::bind(Config {
        public_url: "http://localhost:7681".into(),
        listen: ([127, 0, 0, 1], 0).into(),
        database: dir.join("hub.sqlite"),
        tls,
        behind_proxy: false,
    })
    .await
    .unwrap();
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
    let address = hub_with(dir.path(), Some(Tls { certificate, key })).await;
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
