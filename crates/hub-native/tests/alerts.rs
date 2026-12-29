//! Who is told of a bell, with push services that only write down what they get.

use std::sync::Mutex;

use aes_gcm::{Aes128Gcm, KeyInit, aead::Aead};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hkdf::Hkdf;
use hub_core::{Db, Hub, Live, Method, PushRequest, Request, Revocation, sql};
use hub_native::Sqlite;
use p256::{PublicKey, SecretKey, elliptic_curve::sec1::ToSec1Point};
use protocol::Bell;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const ORIGIN: &str = "http://localhost:7681";
const NOW: i64 = 1_800_000_000;
const AUTH: [u8; 16] = [7; 16];

#[derive(Default)]
struct Network {
    sent: Mutex<Vec<PushRequest>>,
    /// Answers for every request, if not 201.
    status: Mutex<Option<u16>>,
}

impl Live for Network {
    async fn online(&self, machine_ids: &[String]) -> Vec<bool> {
        vec![false; machine_ids.len()]
    }

    async fn revoke(&self, _: &Revocation) {}

    async fn push(&self, requests: Vec<PushRequest>) -> Vec<Option<u16>> {
        let answers = vec![self.status.lock().unwrap().or(Some(201)); requests.len()];
        self.sent.lock().unwrap().extend(requests);
        answers
    }
}

struct World {
    hub: Hub<Sqlite, Network>,
    _dir: tempfile::TempDir,
}

fn device() -> SecretKey {
    SecretKey::from_slice(&[9; 32]).unwrap()
}

impl World {
    /// Ann owns machine `m`, which Bob may watch. Eve has an account only.
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Sqlite::open(&dir.path().join("hub.sqlite")).unwrap();
        let hub = Hub::new(db, Network::default(), ORIGIN).unwrap();
        for user in ["ann", "bob", "eve"] {
            let session = B64.encode(Sha256::digest(user));
            let rows = vec![
                sql!("INSERT INTO users (id, name, created_at) VALUES (?1, ?1, 0)", user),
                sql!(
                    "INSERT INTO passkeys (id, user_id, name, credential, created_at) VALUES (?1, ?1, '', '', 0)",
                    user
                ),
                sql!(
                    "INSERT INTO sessions (id, user_id, passkey_id, created_at, last_seen_at, verified_at)
                     VALUES (?1, ?2, ?2, ?3, ?3, ?3)",
                    session,
                    user,
                    NOW
                ),
            ];
            hub.db.execute(rows).await.unwrap();
        }
        let rows = vec![
            sql!(
                "INSERT INTO machines (id, owner_id, name, hostname, os_user, public_key, created_at)
                 VALUES ('m', 'ann', 'studio', 'studio', 'ann', 'k', 0)"
            ),
            sql!(
                "INSERT INTO grants (machine_id, user_id, role, created_at) VALUES ('m', 'bob', 'viewer', 0)"
            ),
        ];
        hub.db.execute(rows).await.unwrap();
        let world = Self { hub, _dir: dir };
        for user in ["ann", "bob", "eve"] {
            assert_eq!(world.subscribe(user, user, NOW).await, 200);
        }
        world
    }

    async fn call(&self, user: &str, method: Method, path: &str, body: Value, now: i64) -> u16 {
        let request = Request {
            method,
            path: format!("/api/{path}"),
            origin: Some(ORIGIN.into()),
            cookie: Some(format!("turtty-session={user}")),
            body: body.to_string().into_bytes(),
            client: "test".into(),
            now,
        };
        self.hub.handle(&request).await.status
    }

    async fn subscribe(&self, user: &str, browser: &str, now: i64) -> u16 {
        let body = json!({
            "endpoint": format!("https://web.push.apple.com/{browser}"),
            "public_key": B64.encode(device().public_key().to_sec1_point(false).as_bytes()),
            "auth": B64.encode(AUTH),
        });
        self.call(user, Method::Post, "push", body, now).await
    }

    async fn alerts(&self, user: &str, enabled: bool) -> u16 {
        self.call(user, Method::Patch, "machines/m/alerts", json!({ "enabled": enabled }), NOW).await
    }

    /// Rings and returns whose browsers were told.
    async fn ring_at(&self, seen_by: &[&str], now: i64) -> Vec<String> {
        let seen_by = seen_by.iter().map(ToString::to_string).collect();
        let bell = Bell { session: "tmux:$1@2".into(), name: "bu\nild".into(), seen_by, text: None };
        self.hub.ring("m", &bell, now).await;
        let sent = std::mem::take(&mut *self.hub.live.sent.lock().unwrap());
        let mut told: Vec<_> =
            sent.iter().map(|request| request.url.rsplit('/').next().unwrap().to_owned()).collect();
        told.sort();
        told
    }

    async fn ring(&self, seen_by: &[&str]) -> Vec<String> {
        self.ring_at(seen_by, NOW).await
    }
}

/// What the browser does with a message.
fn decrypt(body: &[u8]) -> Value {
    let (salt, rest) = body.split_at(16);
    let (sender, sealed) = rest[5..].split_at(65);
    let ours = device();
    let shared = ours.diffie_hellman(&PublicKey::from_sec1_bytes(sender).unwrap());
    let info = [b"WebPush: info\0", ours.public_key().to_sec1_point(false).as_bytes(), sender].concat();
    let (mut secret, mut key, mut nonce) = ([0; 32], [0; 16], [0; 12]);
    Hkdf::<Sha256>::new(Some(&AUTH), shared.raw_secret_bytes()).expand(&info, &mut secret).unwrap();
    let from_secret = Hkdf::<Sha256>::new(Some(salt), &secret);
    from_secret.expand(b"Content-Encoding: aes128gcm\0", &mut key).unwrap();
    from_secret.expand(b"Content-Encoding: nonce\0", &mut nonce).unwrap();
    let plain = Aes128Gcm::new(&key.into()).decrypt(&nonce.into(), sealed).unwrap();
    serde_json::from_slice(plain.strip_suffix(&[2]).unwrap()).unwrap()
}

#[tokio::test]
async fn a_message_names_the_session_and_machine() {
    let world = World::new().await;
    let mut bell =
        Bell { session: "tmux:$1@2".into(), name: "bu\nild".into(), seen_by: Vec::new(), text: None };
    world.hub.ring("m", &bell, NOW).await;
    let sent = std::mem::take(&mut *world.hub.live.sent.lock().unwrap());
    let [request] = &sent[..] else { panic!("{sent:?}") };
    let expected =
        json!({ "machine": "m", "session": "tmux:$1@2", "title": "build", "body": "studio", "at": NOW });
    assert_eq!(decrypt(&request.body), expected);
    let header = |name| request.headers.iter().find(|(known, _)| *known == name).unwrap().1.as_str();
    assert!(header("authorization").starts_with("vapid t="));
    assert_eq!((header("content-encoding"), header("topic").len()), ("aes128gcm", 32));

    bell.text = Some(format!("tests\u{1b} pass{}", "ế".repeat(5000)));
    world.hub.ring("m", &bell, NOW).await;
    let sent = std::mem::take(&mut *world.hub.live.sent.lock().unwrap());
    assert!(sent[0].body.len() < 4096, "push services refuse more");
    let message = decrypt(&sent[0].body);
    assert_eq!(message["title"], "build · studio");
    assert!(message["body"].as_str().unwrap().starts_with("tests passế"));
}

#[tokio::test]
async fn only_people_who_want_it_and_do_not_see_it_are_told() {
    let world = World::new().await;
    assert_eq!(world.ring(&[]).await, ["ann"], "shared machines are quiet until asked");
    assert_eq!(world.alerts("bob", true).await, 200);
    assert_eq!(world.alerts("eve", true).await, 404);
    assert_eq!(world.ring(&[]).await, ["ann", "bob"]);
    assert_eq!(world.ring(&["ann"]).await, ["bob"]);
    assert_eq!(world.alerts("ann", false).await, 200);
    assert_eq!(world.ring(&[]).await, ["bob"]);
    let leave = world.call("bob", Method::Delete, "machines/m/members/bob", json!({}), NOW).await;
    assert_eq!((leave, world.ring(&[]).await), (200, vec![]), "access is checked for every bell");
}

#[tokio::test]
async fn a_subscription_outlives_the_sign_in_but_not_a_sign_out() {
    let world = World::new().await;
    let later = NOW + 30 * 24 * 3600;
    assert_eq!(world.call("ann", Method::Get, "machines", json!({}), later).await, 401);
    assert_eq!(world.ring_at(&[], later).await, ["ann"]);
    assert_eq!(world.call("ann", Method::Post, "logout", json!({}), NOW).await, 200);
    assert!(world.ring(&[]).await.is_empty());

    let world = World::new().await;
    assert_eq!(world.subscribe("ann", "second", NOW).await, 200);
    assert_eq!(world.ring(&[]).await, ["ann", "second"]);
    world.hub.db.execute(vec![sql!("DELETE FROM passkeys WHERE id = 'ann'")]).await.unwrap();
    assert!(world.ring(&[]).await.is_empty(), "a removed passkey takes its browsers along");
}

#[tokio::test]
async fn forgets_browsers_that_are_gone_and_old_ones_beyond_ten() {
    let world = World::new().await;
    *world.hub.live.status.lock().unwrap() = Some(500);
    assert_eq!(world.ring(&[]).await, ["ann"]);
    *world.hub.live.status.lock().unwrap() = Some(410);
    assert_eq!(world.ring(&[]).await, ["ann"], "an error is not the end");
    assert!(world.ring(&[]).await.is_empty());

    for n in 0..12 {
        assert_eq!(world.subscribe("ann", &format!("b{n:02}"), NOW + n).await, 200);
    }
    *world.hub.live.status.lock().unwrap() = None;
    let told = world.ring(&[]).await;
    assert_eq!((told.len(), told[0].as_str()), (10, "b02"));
}

#[tokio::test]
async fn a_machine_cannot_ring_all_day() {
    let world = World::new().await;
    let mut told = 0;
    for n in 0..40 {
        told += world.ring_at(&[], NOW + n).await.len();
    }
    assert_eq!(told, 30);
    assert_eq!(world.ring_at(&[], NOW + 3600).await, ["ann"]);
}
