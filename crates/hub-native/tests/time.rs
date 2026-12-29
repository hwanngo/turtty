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
    origin: &'static str,
    cookies: Vec<(String, String)>,
    now: i64,
    _dir: tempfile::TempDir,
}

impl Client {
    fn new() -> Self {
        Self::at(ORIGIN)
    }

    fn at(origin: &'static str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Sqlite::open(&dir.path().join("hub.sqlite")).unwrap();
        let hub = Hub::new(db, Rooms::default(), origin).unwrap();
        Self { hub, origin, cookies: Vec::new(), now: START, _dir: dir }
    }

    async fn owner() -> (Self, Passkey) {
        let mut client = Self::new();
        let code = client.setup_code().await;
        let passkey = client.register(&code).await.unwrap();
        (client, passkey)
    }

    async fn setup_code(&self) -> String {
        let (code, statement) = hub_core::new_setup_code(self.now);
        self.hub.db.execute(vec![statement]).await.unwrap();
        code
    }

    /// Whether a code of any kind can still be used.
    async fn is_valid(&mut self, code: &str) -> bool {
        self.call(Method::Post, "invites/inspect", json!({ "code": code })).await.0 == 200
    }

    async fn add_machine(&self) {
        let insert = sql!(
            "INSERT INTO machines (id, owner_id, name, hostname, os_user, public_key, created_at)
             SELECT 'm', id, 'm', 'm', 'me', 'k', 0 FROM users"
        );
        self.hub.db.execute(vec![insert]).await.unwrap();
    }

    async fn call(&mut self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let cookie: Vec<String> =
            self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let request = Request {
            method,
            path: format!("/api/{path}"),
            origin: Some(self.origin.into()),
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
        let (passkey, credential) = Passkey::create(&options, self.origin, Fault::None);
        let body = json!({ "credential": credential, "passkey_name": "key" });
        match self.call(Method::Post, "register/finish", body).await.0 {
            200 => Ok(passkey),
            status => Err(status),
        }
    }

    async fn login_after(&mut self, passkey: &Passkey, delay: i64) -> u16 {
        let (_, options) = self.call(Method::Post, "login/start", json!({})).await;
        self.now += delay;
        self.call(Method::Post, "login/finish", passkey.get(&options, self.origin, Fault::None)).await.0
    }

    async fn ceremonies(&self) -> String {
        let rows = self.hub.db.query(sql!("SELECT state FROM ceremonies")).await.unwrap();
        json!(rows).to_string()
    }

    fn cookie_names(&self) -> Vec<&str> {
        self.cookies.iter().map(|(name, _)| name.as_str()).collect()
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
    client.add_machine().await;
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

#[tokio::test]
async fn setting_up_uses_up_every_setup_code() {
    let mut client = Client::new();
    let (first, second) = (client.setup_code().await, client.setup_code().await);
    assert!(client.is_valid(&first).await && client.is_valid(&second).await);
    client.register(&second).await.unwrap();
    assert!(!client.is_valid(&first).await);
}

#[tokio::test]
async fn nothing_issued_before_a_recovery_works_after_it() {
    let (mut client, _) = Client::owner().await;
    let mut issued = Vec::new();
    for kind in ["device", "pair", "invite"] {
        issued.push(client.code(kind).await.1);
    }
    let recovery = client.setup_code().await;
    issued.push(client.setup_code().await);
    let stolen = std::mem::take(&mut client.cookies);

    client.register(&recovery).await.unwrap();
    for code in &issued {
        assert!(!client.is_valid(code).await);
    }
    assert_eq!(client.status().await, 200);
    client.cookies = stolen;
    assert_eq!(client.status().await, 401);
}

#[tokio::test]
async fn signing_out_everywhere_or_removing_a_passkey_voids_codes_and_invitations() {
    let (mut client, passkey) = Client::owner().await;
    let mut issued = Vec::new();
    for kind in ["device", "pair", "invite"] {
        issued.push(client.code(kind).await.1);
    }
    assert_eq!(client.call(Method::Post, "logout/all", json!({})).await.0, 200);
    for code in &issued {
        assert!(!client.is_valid(code).await);
    }

    assert_eq!(client.login_after(&passkey, 1).await, 200);
    let (_, account) = client.call(Method::Get, "account", Value::Null).await;
    let first = account["passkeys"][0]["id"].as_str().unwrap().to_owned();
    let (_, device) = client.code("device").await;
    client.cookies.clear();
    client.register(&device).await.unwrap();
    let (_, device) = client.code("device").await;
    assert_eq!(client.call(Method::Delete, "passkeys/unknown", Value::Null).await.0, 409);
    assert!(client.is_valid(&device).await, "nothing was removed");
    assert_eq!(client.call(Method::Delete, &format!("passkeys/{first}"), Value::Null).await.0, 200);
    assert!(!client.is_valid(&device).await);

    let (_, account) = client.call(Method::Get, "account", Value::Null).await;
    let last = account["passkeys"][0]["id"].as_str().unwrap().to_owned();
    let (_, device) = client.code("device").await;
    assert_eq!(client.call(Method::Delete, &format!("passkeys/{last}"), Value::Null).await.0, 409);
    assert!(client.is_valid(&device).await, "the last passkey stays, and so do the codes");
}

#[tokio::test]
async fn removing_someone_needs_a_recent_passkey_check_but_leaving_does_not() {
    let (mut client, passkey) = Client::owner().await;
    client.add_machine().await;
    let invite = json!({ "kind": "invite", "machine_id": "m", "role": "viewer" });
    let (_, first) = client.call(Method::Post, "codes", invite.clone()).await;
    let (_, second) = client.call(Method::Post, "codes", invite).await;
    let owner = std::mem::take(&mut client.cookies);
    let (_, options) =
        client.call(Method::Post, "register/start", json!({ "code": first["code"], "name": "Guest" })).await;
    let (_, credential) = Passkey::create(&options, ORIGIN, Fault::None);
    assert_eq!(
        client.call(Method::Post, "register/finish", json!({ "credential": credential })).await.0,
        200
    );
    let guest = std::mem::replace(&mut client.cookies, owner);
    let (_, members) = client.call(Method::Get, "machines/m/members", Value::Null).await;
    let path = format!("machines/m/members/{}", members[0]["id"].as_str().unwrap());

    client.now += 6 * MINUTE;
    let owner = std::mem::replace(&mut client.cookies, guest);
    assert_eq!(client.call(Method::Delete, &path, Value::Null).await.0, 200, "a member may leave");
    let again = json!({ "code": second["code"] });
    assert_eq!(client.call(Method::Post, "invites/accept", again).await.0, 200);

    client.cookies = owner;
    let (status, body) = client.call(Method::Delete, &path, Value::Null).await;
    assert_eq!((status, body["error"].as_str()), (403, Some("verification_required")));
    assert_eq!(client.login_after(&passkey, 5).await, 200);
    assert_eq!(client.call(Method::Delete, &path, Value::Null).await.0, 200);
}

#[tokio::test]
async fn asking_for_sign_in_challenges_is_limited() {
    let (mut client, passkey) = Client::owner().await;
    for _ in 0..60 {
        assert_eq!(client.call(Method::Post, "login/start", json!({})).await.0, 200);
    }
    for _ in 0..100 {
        assert_eq!(client.call(Method::Post, "login/start", json!({})).await.0, 429);
    }
    let rows = client.hub.db.query(sql!("SELECT count(*) AS n FROM ceremonies")).await.unwrap();
    assert_eq!(rows[0]["n"], json!(60));
    client.now += MINUTE;
    assert_eq!(client.login_after(&passkey, 1).await, 200);
}

#[tokio::test]
async fn limits_end_although_the_clock_was_ahead() {
    let mut client = Client::new();
    client.now += 30 * DAY;
    for _ in 0..61 {
        client.call(Method::Post, "login/start", json!({})).await;
    }
    for _ in 0..10 {
        assert!(!client.is_valid("wrong").await);
    }
    client.now -= 30 * DAY;
    assert_eq!(client.call(Method::Post, "login/start", json!({})).await.0, 200);
    assert_eq!(client.call(Method::Post, "invites/inspect", json!({ "code": "wrong" })).await.0, 400);
}

/// Safari refuses the `__Host-` prefix on http://localhost.
#[tokio::test]
async fn cookies_have_the_strictest_name_the_address_allows() {
    for (origin, names) in [
        ("https://hub.example", ["__Host-ceremony", "__Host-session"]),
        (ORIGIN, ["turtty-ceremony", "turtty-session"]),
    ] {
        let mut client = Client::at(origin);
        let code = client.setup_code().await;
        client.register(&code).await.unwrap();
        assert_eq!(client.cookie_names(), names);
        assert_eq!(client.status().await, 200);
    }
}

#[tokio::test]
async fn a_confirmation_counts_only_for_the_session_that_asked() {
    let (mut client, passkey) = Client::owner().await;
    let verify = json!({ "verify": true });
    let refused = (403, json!("wrong_account"));

    // Meanwhile the browser signed in again.
    let (_, options) = client.call(Method::Post, "login/start", verify.clone()).await;
    let asked = client.cookies.clone();
    client.cookies.clear();
    assert_eq!(client.login_after(&passkey, 1).await, 200);
    let session = client.cookies.iter().find(|(name, _)| name == "turtty-session").unwrap().clone();
    let ceremony = asked.iter().find(|(name, _)| name == "turtty-ceremony").unwrap().clone();
    client.cookies = vec![session.clone(), ceremony];
    let answer = passkey.get(&options, ORIGIN, Fault::None);
    let (status, body) = client.call(Method::Post, "login/finish", answer).await;
    assert_eq!((status, body["error"].clone()), refused);
    assert!(client.cookies.contains(&session), "the session stays");
    assert_eq!(client.status().await, 200);

    // Meanwhile it was signed out, for example from another device.
    let (_, options) = client.call(Method::Post, "login/start", verify.clone()).await;
    client.hub.db.execute(vec![sql!("DELETE FROM sessions")]).await.unwrap();
    let answer = passkey.get(&options, ORIGIN, Fault::None);
    assert_eq!(client.call(Method::Post, "login/finish", answer).await.0, 401);
    assert_eq!(client.status().await, 401, "confirming signs nobody in");
    assert_eq!(client.call(Method::Post, "login/start", verify).await.0, 401);
}

#[tokio::test]
async fn a_started_registration_does_not_reveal_its_code() {
    let mut client = Client::new();
    let code = client.setup_code().await;
    let start = json!({ "code": code, "name": "A" });
    let (_, options) = client.call(Method::Post, "register/start", start.clone()).await;
    assert!(!client.ceremonies().await.contains(&code));

    // One started before an upgrade is refused like one that took too long, and the code stays good.
    let older = sql!("UPDATE ceremonies SET state = '{}'");
    client.hub.db.execute(vec![older]).await.unwrap();
    let (_, credential) = Passkey::create(&options, ORIGIN, Fault::None);
    let finish = json!({ "credential": credential });
    assert_eq!(client.call(Method::Post, "register/finish", finish).await.0, 400);
    client.register(&code).await.unwrap();
}

#[tokio::test]
async fn the_log_names_who_changed_a_role_and_whose() {
    let (mut client, _) = Client::owner().await;
    client.add_machine().await;
    client
        .hub
        .db
        .execute(vec![
            sql!("INSERT INTO users (id, name, created_at) VALUES ('g', 'Guest', 0)"),
            sql!("INSERT INTO grants (machine_id, user_id, role, created_at) VALUES ('m', 'g', 'viewer', 0)"),
        ])
        .await
        .unwrap();
    let member = "machines/m/members/g";
    assert_eq!(client.call(Method::Patch, member, json!({ "role": "operator" })).await.0, 200);
    assert_eq!(client.call(Method::Delete, member, Value::Null).await.0, 200);
    let entry = |entry: &Value| json!([entry["action"], entry["detail"], entry["user"]]);
    let (_, log) = client.call(Method::Get, "audit", Value::Null).await;
    assert_eq!(entry(&log[0]), json!(["leave", "by A", "Guest"]));
    assert_eq!(entry(&log[1]), json!(["change_role", "operator, by A", "Guest"]));

    assert_eq!(client.call(Method::Delete, "users/g", Value::Null).await.0, 200);
    let (_, log) = client.call(Method::Get, "audit", Value::Null).await;
    assert_eq!(entry(&log[0]), json!(["remove_user", "Guest", "A"]));
}
