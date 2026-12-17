//! Rules that depend on the clock, checked by passing the hub a time of our choosing.

use conformance::{Fault, Passkey};
use hub_core::{Db, Hub, Method, Request, sql};
use hub_native::{Rooms, Sqlite};
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost:7681";
const START: i64 = 1_800_000_000;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

struct Client {
    hub: Hub<Sqlite, Rooms>,
    cookies: Vec<(String, String)>,
    now: i64,
    _dir: tempfile::TempDir,
}

impl Client {
    async fn owner() -> (Self, Passkey) {
        let dir = tempfile::tempdir().unwrap();
        let db = Sqlite::open(&dir.path().join("hub.sqlite")).unwrap();
        let (code, statement) = hub_core::new_setup_code(START);
        db.execute(vec![statement]).await.unwrap();
        let hub = Hub::new(db, Rooms::default(), ORIGIN).unwrap();
        let mut client = Self { hub, cookies: Vec::new(), now: START, _dir: dir };
        let passkey = client.register(&code).await.unwrap();
        (client, passkey)
    }

    async fn call(&mut self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let cookie: Vec<String> =
            self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let request = Request {
            method,
            path: format!("/api/{path}"),
            origin: Some(ORIGIN.into()),
            cookie: Some(cookie.join("; ")),
            body: body.to_string().into_bytes(),
            client: "test".into(),
            now: self.now,
        };
        let response = self.hub.handle(&request).await;
        for cookie in &response.set_cookies {
            let (name, rest) = cookie.split_once('=').unwrap();
            self.cookies.retain(|(known, _)| known != name);
            self.cookies.push((name.into(), rest.split(';').next().unwrap().into()));
        }
        (response.status, serde_json::from_str(&response.body).unwrap())
    }

    async fn register(&mut self, code: &str) -> Result<Passkey, u16> {
        let (status, options) =
            self.call(Method::Post, "register/start", json!({ "code": code, "name": "A" })).await;
        if status != 200 {
            return Err(status);
        }
        let (passkey, credential) = Passkey::create(&options, ORIGIN, Fault::None);
        let body = json!({ "credential": credential, "passkey_name": "key" });
        match self.call(Method::Post, "register/finish", body).await.0 {
            200 => Ok(passkey),
            status => Err(status),
        }
    }

    async fn login_after(&mut self, passkey: &Passkey, delay: i64) -> u16 {
        let (_, options) = self.call(Method::Post, "login/start", json!({})).await;
        self.now += delay;
        self.call(Method::Post, "login/finish", passkey.get(&options, ORIGIN, Fault::None)).await.0
    }

    async fn status(&mut self) -> u16 {
        self.call(Method::Get, "machines", Value::Null).await.0
    }

    async fn code(&mut self, kind: &str) -> (u16, String) {
        let (status, body) = self.call(Method::Post, "codes", json!({ "kind": kind })).await;
        (status, body["code"].as_str().unwrap_or_default().to_owned())
    }
}

#[tokio::test]
async fn an_unused_session_ends_after_twelve_hours() {
    let (mut client, _) = Client::owner().await;
    client.now += 12 * HOUR - MINUTE;
    assert_eq!(client.status().await, 200);
    client.now += 12 * HOUR - MINUTE;
    assert_eq!(client.status().await, 200, "use extends the session");
    client.now += 12 * HOUR + MINUTE;
    assert_eq!(client.status().await, 401);
}

#[tokio::test]
async fn a_busy_session_ends_after_seven_days() {
    let (mut client, _) = Client::owner().await;
    while client.now < START + 7 * DAY - 6 * HOUR {
        client.now += 6 * HOUR;
        assert_eq!(client.status().await, 200);
    }
    client.now = START + 7 * DAY + MINUTE;
    assert_eq!(client.status().await, 401);
}

#[tokio::test]
async fn sensitive_changes_need_a_recent_passkey_check() {
    let (mut client, passkey) = Client::owner().await;
    client.now += 4 * MINUTE;
    assert_eq!(client.code("pair").await.0, 200);
    client.now += 2 * MINUTE;
    let (status, body) = client.call(Method::Post, "codes", json!({ "kind": "pair" })).await;
    assert_eq!((status, body["error"].as_str()), (403, Some("verification_required")));
    assert_eq!(client.login_after(&passkey, 5).await, 200);
    assert_eq!(client.code("pair").await.0, 200);
}

#[tokio::test]
async fn codes_and_ceremonies_expire() {
    let (mut client, passkey) = Client::owner().await;
    let (_, device) = client.code("device").await;
    client.now += 11 * MINUTE;
    assert_eq!(client.register(&device).await.err(), Some(400));
    assert_eq!(client.login_after(&passkey, 10 * MINUTE).await, 400, "an old challenge is refused");
    assert_eq!(client.login_after(&passkey, 5).await, 200);
    let (_, invite) = client.code("invite").await;
    client.now += 3 * DAY + MINUTE;
    let (status, _) = client.call(Method::Post, "invites/inspect", json!({ "code": invite })).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn an_open_connection_loses_access_at_its_next_check() {
    let (mut client, _) = Client::owner().await;
    let user = client.hub.db.query(sql!("SELECT id FROM users")).await.unwrap()[0]["id"].clone();
    let insert = sql!(
        "INSERT INTO machines (id, owner_id, name, hostname, os_user, public_key, created_at)
         VALUES ('m', ?1, 'm', 'm', 'me', 'k', 0)",
        user.as_str()
    );
    client.hub.db.execute(vec![insert]).await.unwrap();
    let cookie = format!("{}={}", client.cookies[0].0, client.cookies[0].1);
    let cookies = client.cookies.iter().fold(cookie, |all, (name, value)| format!("{all}; {name}={value}"));
    let request = Request {
        method: Method::Get,
        path: "/ws/machines/m".into(),
        origin: Some(ORIGIN.into()),
        cookie: Some(cookies),
        body: Vec::new(),
        client: "test".into(),
        now: client.now,
    };
    let foreign = Request { origin: Some("https://evil.example".into()), ..request.clone() };
    assert!(client.hub.authorize_socket(&foreign, "m").await.is_err());
    let grant = client.hub.authorize_socket(&request, "m").await.ok().unwrap();
    assert!(!grant.is_stale(START + 59) && grant.is_stale(START + 60));

    // A watched terminal counts as use, up to the absolute limit.
    let mut now = START;
    while now < START + 6 * DAY {
        now += HOUR;
        assert!(client.hub.recheck(&grant, now).await.is_some());
    }
    assert!(client.hub.recheck(&grant, START + 7 * DAY + 1).await.is_none());

    client.now = now;
    assert_eq!(client.call(Method::Post, "logout", json!({})).await.0, 200);
    assert!(client.hub.recheck(&grant, now).await.is_none());
}
