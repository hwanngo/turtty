//! Delivers notifications to the push services of browsers.

use std::{sync::LazyLock, time::Duration};

use hub_core::PushRequest;
use tokio::task::spawn_blocking;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        // Built in, because the container image has no certificates of its own.
        .tls_config(TlsConfig::builder().root_certs(RootCerts::WebPki).build())
        .http_status_as_error(false)
        // Only the push services named by hub-core may be called.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
});

pub async fn send(requests: Vec<PushRequest>) -> Vec<Option<u16>> {
    let running: Vec<_> =
        requests.into_iter().map(|request| spawn_blocking(move || post(&request))).collect();
    let mut answers = Vec::new();
    for answer in running {
        answers.push(answer.await.ok().flatten());
    }
    answers
}

fn post(request: &PushRequest) -> Option<u16> {
    let mut post = AGENT.post(&request.url);
    for (name, value) in &request.headers {
        post = post.header(*name, value);
    }
    match post.send(&request.body[..]) {
        Ok(response) => Some(response.status().as_u16()),
        Err(error) => {
            tracing::debug!(%error, "a push service did not answer");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    use super::*;

    /// Answers one request and returns it.
    fn service(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/send", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"sealed") {
                let mut part = [0; 1024];
                let length = stream.read(&mut part).unwrap();
                request.extend_from_slice(&part[..length]);
            }
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8(request).unwrap()
        });
        (url, served)
    }

    fn request(url: String) -> PushRequest {
        PushRequest { url, headers: vec![("ttl", "60".into())], body: b"sealed".to_vec() }
    }

    #[tokio::test]
    async fn posts_and_reports_each_answer() {
        let (accepted, first) = service("HTTP/1.1 201 Created\r\ncontent-length: 0\r\n\r\n");
        // Following it would reach the closed port and give `None`.
        let (moved, second) =
            service("HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/\r\ncontent-length: 0\r\n\r\n");
        let answers =
            send(vec![request(accepted), request("http://127.0.0.1:1/".into()), request(moved)]).await;
        assert_eq!(answers, [Some(201), None, Some(302)]);
        let sent = first.join().unwrap();
        assert!(sent.starts_with("POST /send HTTP/1.1\r\n") && sent.contains("ttl: 60\r\n"), "{sent}");
        second.join().unwrap();
    }
}
