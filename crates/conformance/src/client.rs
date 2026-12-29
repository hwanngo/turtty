use std::{pin::Pin, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ed25519_dalek::{Signer, SigningKey};
use futures_util::{SinkExt, StreamExt, stream::Peekable};
use protocol::{AuthContext, BrowserMessage, Frame, HubMessage, MachineMessage, Role, ServiceMessage};
use reqwest::{Method, header};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message, client::IntoClientRequest},
};

use crate::passkey::{Fault, Passkey, random};

const WAIT: Duration = Duration::from_secs(10);

/// One browser profile with its own cookies.
#[derive(Clone)]
pub struct Browser {
    pub base: String,
    /// The `Origin` header it sends.
    pub origin: Option<String>,
    cookies: Vec<(String, String)>,
    http: reqwest::Client,
}

impl Browser {
    pub fn new(base: &str) -> Self {
        let http = reqwest::Client::new();
        Self { base: base.into(), origin: Some(base.into()), cookies: Vec::new(), http }
    }

    fn cookie(&self) -> String {
        self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value, Vec<String>) {
        let mut request = self
            .http
            .request(method, format!("{}/api/{path}", self.base))
            .header(header::COOKIE, self.cookie());
        if let Some(origin) = &self.origin {
            request = request.header(header::ORIGIN, origin);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.expect("the hub answers");
        let status = response.status().as_u16();
        let set = response.headers().get_all(header::SET_COOKIE).iter();
        let cookies = set.map(|v| v.to_str().unwrap().to_owned()).collect();
        let body = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null);
        assert_ne!(status, 500, "{path}: {body}");
        (status, body, cookies)
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        let (status, body, _) = self.call(Method::GET, path, None).await;
        (status, body)
    }

    pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.call(Method::PATCH, path, Some(body)).await;
        (status, body)
    }

    pub async fn delete(&self, path: &str) -> (u16, Value) {
        let (status, body, _) = self.call(Method::DELETE, path, None).await;
        (status, body)
    }

    pub async fn delete_with(&self, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.call(Method::DELETE, path, Some(body)).await;
        (status, body)
    }

    /// Posts without keeping cookies, so that shared browsers can call it.
    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.call(Method::POST, path, Some(body)).await;
        (status, body)
    }

    /// Posts and applies any cookies.
    pub async fn submit(&mut self, path: &str, body: Value) -> (u16, Value) {
        let (status, body, cookies) = self.call(Method::POST, path, Some(body)).await;
        for cookie in cookies {
            // Safari refuses the prefix over plain HTTP.
            let prefix = if self.base.starts_with("https://") { "__Host-" } else { "turtty-" };
            assert!(cookie.starts_with(prefix), "{cookie}");
            for attribute in ["; Path=/", "; Secure", "; HttpOnly", "; SameSite=Strict"] {
                assert!(cookie.contains(attribute), "{cookie} lacks {attribute}");
            }
            let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
            self.cookies.retain(|(existing, _)| existing != name);
            if !value.is_empty() {
                self.cookies.push((name.into(), value.into()));
            }
        }
        (status, body)
    }

    pub async fn register(&mut self, code: &str, name: &str, fault: Fault) -> Result<Passkey, u16> {
        let (status, options) = self.submit("register/start", json!({ "code": code, "name": name })).await;
        if status != 200 {
            return Err(status);
        }
        let (passkey, credential) = Passkey::create(&options, &self.base, fault);
        let (status, _) = self.submit("register/finish", json!({ "credential": credential })).await;
        if status == 200 { Ok(passkey) } else { Err(status) }
    }

    pub async fn login(&mut self, passkey: &Passkey, fault: Fault) -> u16 {
        let (_, options) = self.submit("login/start", json!({})).await;
        let answer = passkey.get(&options, &self.base, fault);
        self.submit("login/finish", answer).await.0
    }

    pub async fn code(&self, body: Value) -> String {
        let (status, body, _) = self.call(Method::POST, "codes", Some(body)).await;
        assert_eq!(status, 200, "{body}");
        body["code"].as_str().unwrap().to_owned()
    }

    /// Opens a WebSocket, or returns the HTTP status that refused it.
    pub async fn socket(&self, path: &str) -> Result<Socket, u16> {
        let mut headers = vec![("cookie", self.cookie())];
        headers.extend(self.origin.clone().map(|origin| ("origin", origin)));
        Socket::open(&self.base, path, &headers).await
    }
}

pub struct Socket {
    stream: Peekable<WebSocketStream<MaybeTlsStream<TcpStream>>>,
}

impl Socket {
    async fn open(base: &str, path: &str, headers: &[(&'static str, String)]) -> Result<Self, u16> {
        let url = format!("{}{path}", base.replacen("http", "ws", 1));
        let mut request = url.into_client_request().unwrap();
        for (name, value) in headers {
            request.headers_mut().insert(*name, value.parse().unwrap());
        }
        match connect_async(request).await {
            Ok((stream, _)) => Ok(Self { stream: stream.peekable() }),
            Err(Error::Http(response)) => Err(response.status().as_u16()),
            Err(error) => panic!("{error}"),
        }
    }

    async fn next(&mut self) -> Message {
        loop {
            let message = tokio::time::timeout(WAIT, self.stream.next()).await.expect("a message in time");
            match message.expect("the socket is open").expect("a valid message") {
                Message::Ping(_) | Message::Pong(_) => {}
                message => return message,
            }
        }
    }

    pub async fn next_text(&mut self) -> String {
        match self.next().await {
            Message::Text(text) => text.to_string(),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub async fn message(&mut self) -> ServiceMessage {
        serde_json::from_str(&self.next_text().await).unwrap()
    }

    pub async fn request(&mut self) -> (u32, Role, BrowserMessage) {
        // Browsers from an earlier step may still be leaving.
        crate::request_of(serde_json::from_str(&self.next_text().await).unwrap())
    }

    /// Whether nothing has arrived yet.
    pub async fn quiet(&mut self) -> bool {
        let next = Pin::new(&mut self.stream).peek();
        tokio::time::timeout(Duration::ZERO, next).await.is_err()
    }

    pub async fn frame(&mut self) -> Frame {
        match self.next().await {
            Message::Binary(bytes) => Frame::decode(&bytes).unwrap(),
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Waits for the hub to close the socket and returns its code.
    pub async fn closed(&mut self) -> u16 {
        loop {
            let message = tokio::time::timeout(WAIT, self.stream.next()).await.expect("a close in time");
            match message {
                Some(Ok(Message::Close(Some(frame)))) => return frame.code.into(),
                Some(Ok(_)) => {}
                other => panic!("closed without a code: {other:?}"),
            }
        }
    }

    /// Whatever arrives until nothing has for a while.
    pub async fn messages_until_quiet(&mut self) -> Vec<ServiceMessage> {
        let mut messages = Vec::new();
        while let Ok(text) = tokio::time::timeout(Duration::from_secs(1), self.next_text()).await {
            messages.push(serde_json::from_str(&text).unwrap());
        }
        messages
    }

    /// Sends `text` until the hub closes the socket. Returns the code, or `None` if it was lost
    /// because the hub stopped reading.
    pub async fn flood(&mut self, text: &str) -> Option<u16> {
        let (mut sink, mut stream) = (&mut self.stream).split();
        let send = async {
            while sink.send(Message::text(text)).await.is_ok() {}
            std::future::pending::<()>().await;
        };
        let closed = async {
            loop {
                match stream.next().await {
                    Some(Ok(Message::Close(frame))) => return frame.map(|frame| frame.code.into()),
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return None,
                }
            }
        };
        tokio::select! {
            () = send => unreachable!(),
            code = closed => code,
            () = tokio::time::sleep(6 * WAIT) => panic!("the hub accepted everything"),
        }
    }

    pub async fn text(&mut self, text: &str) {
        self.stream.send(Message::text(text)).await.unwrap();
    }

    pub async fn send(&mut self, message: &impl Encode) {
        self.text(&message.encode()).await;
    }

    pub async fn send_frame(&mut self, frame: &Frame) {
        self.stream.send(Message::binary(frame.encode())).await.unwrap();
    }
}

pub trait Encode {
    fn encode(&self) -> String;
}

impl Encode for BrowserMessage {
    fn encode(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
}

impl Encode for MachineMessage {
    fn encode(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
}

/// Stands in for the service on one machine.
#[derive(Clone)]
pub struct Machine {
    pub id: String,
    /// The hub named in its signature.
    pub signs_for: String,
    pub(crate) base: String,
    pub(crate) key: SigningKey,
}

impl Machine {
    pub fn unpaired(base: &str) -> Self {
        let key = SigningKey::from_bytes(&random::<32>());
        Self { id: "unknown".into(), signs_for: base.into(), base: base.into(), key }
    }

    /// `address` is what the person typed. Machines that do not say so have to be served as well.
    pub async fn pair(base: &str, code: &str, address: Option<&str>) -> Result<Self, u16> {
        let machine = Self::unpaired(base);
        // The service is not a browser and sends no Origin.
        let caller = Browser { origin: None, ..Browser::new(base) };
        let body = json!({
            "code": code, "public_key": B64.encode(machine.key.verifying_key().as_bytes()),
            "hostname": "studio.local", "os_user": "me", "hub": address,
        });
        let (status, body, _) = caller.call(Method::POST, "pair", Some(body)).await;
        if status != 200 {
            return Err(status);
        }
        assert_eq!(body["hub"], json!(base));
        Ok(Self { id: body["machine_id"].as_str().unwrap().to_owned(), ..machine })
    }

    pub async fn connect(&self) -> Result<Socket, String> {
        let mut socket = self.answer(self.challenge().await?).await;
        match serde_json::from_str(&socket.next_text().await).unwrap() {
            HubMessage::Welcome { .. } => Ok(socket),
            HubMessage::Refused { reason } => Err(reason),
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Connects and returns the nonce to sign. Needs no key, so anyone can do it.
    pub async fn challenge(&self) -> Result<(Socket, String), String> {
        let mut socket = Socket::open(&self.base, &format!("/ws/agent/{}", self.id), &[])
            .await
            .map_err(|s| s.to_string())?;
        match serde_json::from_str(&socket.next_text().await).unwrap() {
            HubMessage::Challenge { nonce } => Ok((socket, nonce)),
            other => panic!("unexpected {other:?}"),
        }
    }

    pub async fn answer(&self, (mut socket, hub_nonce): (Socket, String)) -> Socket {
        let nonce = B64.encode(random::<32>());
        let context = AuthContext {
            hub: &self.signs_for,
            machine_id: &self.id,
            version: protocol::VERSION,
            hub_nonce: &hub_nonce,
            machine_nonce: &nonce,
        };
        let signature = self.key.sign(&context.signing_bytes().unwrap());
        socket
            .send(&MachineMessage::Authenticate {
                machine_id: self.id.clone(),
                nonce,
                signature: B64.encode(signature.to_bytes()),
                min_version: protocol::MIN_VERSION,
                max_version: protocol::VERSION,
                service_version: "test".into(),
            })
            .await;
        socket
    }
}
