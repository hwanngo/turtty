//! Black-box tests for a hub, run unchanged against the direct hub and the Cloudflare hub.
//!
//! They use only public endpoints, so passing them on both hubs shows that the two behave alike.

mod client;
mod passkey;

use std::time::Duration;

use protocol::{
    Bell, BrowserMessage, ErrorCode, Features, Frame, FrameKind, HubMessage, MachineMessage, Role,
    ServiceMessage, close,
};
use serde_json::{Value, json};

pub use client::{Browser, Encode, Machine, Socket};
pub use passkey::{Fault, Passkey};

/// What becomes of output that a disconnected browser has not read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// The hub cuts the connection and frees it.
    Discarded,
    /// Cloudflare keeps it until the browser reads it or goes away, so it has to count.
    Kept,
}

/// Runs everything against a freshly created hub at `origin`.
pub async fn run(origin: &str, setup_code: &str, unread: Unread) {
    let (mut owner, passkey) = first_owner(origin, setup_code).await;
    passkey_faults(origin, &mut owner, &passkey).await;
    request_forgery(origin, &owner).await;
    let machine = pairing(origin, &owner).await;
    relaying(&owner, &machine).await;
    sharing(origin, &owner, &passkey, &machine).await;
    notifications(&owner, &machine).await;
    commands(origin, &owner).await;
    new_messages(&owner, &machine).await;
    let owner = additional_passkeys(origin, owner).await;
    replacement(&owner, &machine).await;
    handshakes(&owner, &machine).await;
    crowding(origin, &owner, &machine).await;
    hoarding(&owner, &machine, unread).await;
    removal(&owner, &machine).await;
    headers(origin).await;
    licenses(origin).await;
    guessing(origin).await;
}

async fn first_owner(origin: &str, setup_code: &str) -> (Browser, Passkey) {
    let mut browser = Browser::new(origin);
    let (_, state) = browser.get("state").await;
    assert_eq!((&state["setup_required"], &state["user"]), (&json!(true), &Value::Null));
    assert_eq!(browser.get("machines").await.0, 401);

    let (status, _) = browser.post("register/start", json!({ "code": "WRONG", "name": "Owner" })).await;
    assert_eq!(status, 400);
    for fault in [Fault::WrongOrigin, Fault::WrongRelyingParty, Fault::WrongChallenge, Fault::NotVerified] {
        let refused = browser.register(setup_code, "Owner", fault).await.err();
        assert_eq!(refused, Some(400), "{fault:?} at registration");
    }
    // People retype codes in lower case and with separators.
    let typed = format!(" {}-{} ", setup_code[..5].to_lowercase(), &setup_code[5..]);
    let passkey = browser.register(&typed, "Owner", Fault::None).await.expect("setup succeeds");
    let (_, state) = browser.get("state").await;
    assert_eq!((&state["setup_required"], &state["user"]["name"]), (&json!(false), &json!("Owner")));
    assert_eq!(state["user"]["is_admin"], json!(true));

    let again = Browser::new(origin).register(setup_code, "Second", Fault::None).await.err();
    assert_eq!(again, Some(400), "a setup code works once");
    (browser, passkey)
}

async fn passkey_faults(origin: &str, owner: &mut Browser, passkey: &Passkey) {
    let faults = [
        Fault::WrongOrigin,
        Fault::WrongRelyingParty,
        Fault::WrongChallenge,
        Fault::NotVerified,
        Fault::BadSignature,
    ];
    for fault in faults {
        assert_eq!(Browser::new(origin).login(passkey, fault).await, 400, "{fault:?} at sign-in");
    }
    let (_, credential) = {
        let (_, options) = owner.submit("login/start", json!({})).await;
        let answer = passkey.get(&options, origin, Fault::None);
        (owner.submit("login/finish", answer.clone()).await, answer)
    };
    assert_eq!(owner.submit("login/finish", credential).await.0, 400, "a challenge is answered once");

    // An answer to somebody else's challenge.
    let (mut one, mut two) = (Browser::new(origin), Browser::new(origin));
    let (_, options) = one.submit("login/start", json!({})).await;
    two.submit("login/start", json!({})).await;
    assert_eq!(two.submit("login/finish", passkey.get(&options, origin, Fault::None)).await.0, 400);

    // Signing out ends only that browser.
    assert_eq!(one.login(passkey, Fault::None).await, 200);
    assert_eq!(one.get("machines").await.0, 200);
    let stolen = one.clone();
    assert_eq!(one.post("logout", json!({})).await.0, 200);
    assert_eq!(stolen.get("machines").await.0, 401, "the old cookie is dead");
    assert_eq!(owner.get("machines").await.0, 200);
}

async fn request_forgery(origin: &str, owner: &Browser) {
    let mut forged = owner.clone();
    for foreign in [Some("https://evil.example"), Some("null"), None] {
        forged.origin = foreign.map(str::to_owned);
        assert_eq!(forged.post("codes", json!({ "kind": "pair" })).await.0, 403, "{foreign:?}");
        assert_eq!(forged.post("logout", json!({})).await.0, 403, "{foreign:?}");
    }
    assert_eq!(Browser::new(origin).get("state/../machines").await.0, 401);
}

async fn pairing(origin: &str, owner: &Browser) -> Machine {
    let code = owner.code(json!({ "kind": "pair" })).await;
    let refused = Browser::new(origin).register(&code, "Thief", Fault::None).await.err();
    assert_eq!(refused, Some(400), "a pairing code does not sign anyone in");
    let elsewhere = Machine::pair(origin, &code, Some("https://other-hub.example")).await;
    assert_eq!(elsewhere.err(), Some(400), "a wrong address does not use up the code");
    let machine = Machine::pair(origin, &code, Some(origin)).await.expect("pairing succeeds");
    assert!(Machine::pair(origin, &code, None).await.is_err(), "a pairing code works once");
    let code = owner.code(json!({ "kind": "pair" })).await;
    let older = Machine::pair(origin, &code, None).await.expect("older machines give no address");
    assert_eq!(owner.delete(&format!("machines/{}", older.id)).await.0, 200);

    let (_, list) = owner.get("machines").await;
    assert_eq!((&list[0]["online"], &list[0]["role"]), (&json!(false), &json!("owner")));
    assert_eq!(list[0]["fingerprint"].as_str().unwrap().len(), 23);

    let impostor = Machine { id: machine.id.clone(), ..Machine::unpaired(origin) };
    assert!(impostor.connect().await.is_err(), "the wrong key is refused");
    let unknown = Machine::unpaired(origin);
    assert_eq!(unknown.connect().await.err().as_deref(), Some("404"), "an unknown machine is refused");
    let elsewhere = Machine { signs_for: "https://other-hub.example".into(), ..machine.clone() };
    assert!(elsewhere.connect().await.is_err(), "a signature for another hub is refused");
    machine
}

fn output(channel: u32, offset: u64, payload: &[u8]) -> Frame {
    Frame { kind: FrameKind::Output, channel, offset, payload: payload.to_vec() }
}

fn input(channel: u32, payload: &[u8]) -> Frame {
    Frame { kind: FrameKind::Input, channel, offset: 0, payload: payload.to_vec() }
}

async fn relaying(owner: &Browser, machine: &Machine) {
    let path = format!("/ws/machines/{}", machine.id);
    let mut forged = owner.clone();
    forged.origin = Some("https://evil.example".into());
    assert_eq!(forged.socket(&path).await.err(), Some(403));
    assert_eq!(Browser::new(&owner.base).socket(&path).await.err(), Some(401));
    assert_eq!(owner.socket("/ws/machines/unknown").await.err(), Some(404));

    // The browser arrives first and learns when the machine appears.
    let mut browser = owner.socket(&path).await.expect("the owner may connect");
    assert_eq!(
        browser.message().await,
        ServiceMessage::MachineStatus { online: false, role: Role::Operator }
    );
    browser.send(&BrowserMessage::ListSessions { request_id: 7 }).await;
    let ServiceMessage::Error { request_id: Some(7), code: ErrorCode::MachineOffline, .. } =
        browser.message().await
    else {
        panic!("expected an offline error")
    };
    let mut service = machine.connect().await.expect("the machine connects");
    assert_eq!(browser.message().await, ServiceMessage::MachineStatus { online: true, role: Role::Operator });
    assert_eq!(owner.get("machines").await.1[0]["online"], json!(true));

    browser.send(&BrowserMessage::ListSessions { request_id: 8 }).await;
    let (channel, role, body) = service.request().await;
    assert_eq!((role, body), (Role::Operator, BrowserMessage::ListSessions { request_id: 8 }));
    let body = ServiceMessage::Closed { request_id: 8 };
    service.send(&MachineMessage::Event { channel, body: body.clone() }).await;
    assert_eq!(browser.message().await, body);

    // A second browser on the same machine sees only its own traffic.
    let mut other = owner.socket(&path).await.unwrap();
    other.message().await;
    other.send_frame(&input(channel, b"typed")).await;
    let typed = service.frame().await;
    assert_eq!(typed.payload, b"typed");
    assert_ne!(typed.channel, channel, "a browser cannot pick its channel");
    service.send_frame(&output(channel, 5, b"hello")).await;
    assert_eq!(browser.frame().await, output(0, 5, b"hello"));
    service.send_frame(&output(typed.channel, 0, b"other")).await;
    assert_eq!(other.frame().await.payload, b"other");

    for socket in [&mut browser, &mut service] {
        socket.text("ping").await;
        assert_eq!(socket.next_text().await, "pong");
    }

    drop(other);
    let (left, _, body) = service.request().await;
    assert_eq!((left, body), (typed.channel, BrowserMessage::Detach));

    browser.text("not json").await;
    assert_eq!(browser.closed().await, close::PROTOCOL);
    let mut browser = owner.socket(&path).await.unwrap();
    browser.message().await;
    drop(service);
    assert_eq!(
        browser.message().await,
        ServiceMessage::MachineStatus { online: false, role: Role::Operator }
    );
}

async fn sharing(origin: &str, owner: &Browser, owner_passkey: &Passkey, machine: &Machine) {
    let path = format!("/ws/machines/{}", machine.id);
    let members = format!("machines/{}/members", machine.id);
    let invite = json!({ "kind": "invite", "machine_id": machine.id, "role": "viewer" });
    let cancelled = owner.code(invite.clone()).await;
    let (_, pending) = owner.get("invites").await;
    assert_eq!((&pending[0]["machine_id"], &pending[0]["role"]), (&json!(machine.id), &json!("viewer")));
    assert!(!pending.to_string().contains(&cancelled), "the list does not reveal codes");
    let pending = format!("invites/{}", pending[0]["id"].as_str().unwrap());

    let code = owner.code(invite.clone()).await;
    let mut guest = Browser::new(origin);
    let (_, details) = guest.post("invites/inspect", json!({ "code": code })).await;
    assert_eq!((&details["inviter"], &details["role"]), (&json!("Owner"), &json!("viewer")));
    assert_eq!(guest.register(&code, "owner", Fault::None).await.err(), Some(409), "names are unique");
    let guest_passkey =
        guest.register(&code, "Guest", Fault::None).await.expect("the invitation creates an account");
    confirming(owner, owner_passkey, &mut guest, &guest_passkey).await;

    let mut service = machine.connect().await.unwrap();
    let (_, list) = guest.get("machines").await;
    assert_eq!((&list[0]["role"], &list[0]["owner"]), (&json!("viewer"), &json!("Owner")));
    let mut socket = guest.socket(&path).await.expect("a viewer may watch");
    assert_eq!(socket.message().await, ServiceMessage::MachineStatus { online: true, role: Role::Viewer });
    socket.send_frame(&input(0, b"rm -rf /\r")).await;
    let ServiceMessage::Error { code: ErrorCode::Forbidden, .. } = socket.message().await else {
        panic!("a viewer typed")
    };
    let forbidden = BrowserMessage::CreateSession { request_id: 1, preset: "tmux".into(), name: "x".into() };
    socket.send(&forbidden).await;
    let ServiceMessage::Error { code: ErrorCode::Forbidden, .. } = socket.message().await else {
        panic!("a viewer created a session")
    };
    socket.send(&BrowserMessage::ListSessions { request_id: 2 }).await;
    let (_, role, body) = service.request().await;
    let expected = (Role::Viewer, BrowserMessage::ListSessions { request_id: 2 });
    assert_eq!((role, body), expected, "nothing the viewer was refused reached the machine");

    // An invitation can be withdrawn until somebody accepts it, and only by whoever sent it.
    assert_eq!(guest.get("invites").await.1, json!([]));
    assert_eq!(guest.delete(&pending).await.0, 404);
    assert_eq!(owner.delete(&pending).await.0, 200);
    assert_eq!(owner.delete(&pending).await.0, 409);
    assert_eq!(owner.get("invites").await.1, json!([]), "accepted and cancelled ones are gone");
    assert_eq!(guest.post("invites/accept", json!({ "code": cancelled })).await.0, 400);

    // Only the owner manages the machine.
    let machine_path = format!("machines/{}", machine.id);
    assert_eq!(guest.patch(&machine_path, json!({ "name": "mine" })).await.0, 403);
    assert_eq!(guest.delete(&machine_path).await.0, 403);
    assert_eq!(guest.get(&members).await.0, 403);
    assert_eq!(guest.post("codes", invite).await.0, 403);
    assert_eq!(guest.post("codes", json!({ "kind": "invite" })).await.0, 403, "only admins invite accounts");
    assert_eq!(guest.post("codes", json!({ "kind": "setup" })).await.0, 403);
    assert_eq!(guest.get("users").await.0, 403);

    // A role change closes open sockets, and the next one has the new role.
    let (_, list) = owner.get(&members).await;
    let guest_path = format!("{members}/{}", list[0]["id"].as_str().unwrap());
    assert_eq!(owner.patch(&guest_path, json!({ "role": "operator" })).await.0, 200);
    assert_eq!(socket.closed().await, close::REVOKED);
    let mut socket = guest.socket(&path).await.unwrap();
    assert_eq!(socket.message().await, ServiceMessage::MachineStatus { online: true, role: Role::Operator });

    // Signing out closes that browser's sockets, and nobody else's.
    let mut owner_socket = owner.socket(&path).await.unwrap();
    owner_socket.message().await;
    assert_eq!(guest.delete(&guest_path).await.0, 200, "a member may leave");
    assert_eq!(socket.closed().await, close::REVOKED);
    assert_eq!(guest.socket(&path).await.err(), Some(404));
    owner_socket.text("ping").await;
    assert_eq!(owner_socket.next_text().await, "pong");

    // An existing account joins through a link too.
    let code = owner.code(json!({ "kind": "invite", "machine_id": machine.id, "role": "operator" })).await;
    assert_eq!(owner.post("invites/accept", json!({ "code": code })).await.0, 409);
    assert_eq!(guest.post("invites/accept", json!({ "code": code })).await.0, 200);
    assert_eq!(guest.post("invites/accept", json!({ "code": code })).await.0, 400);
    let mut socket = guest.socket(&path).await.unwrap();
    socket.message().await;
    assert_eq!(guest.post("logout", json!({})).await.0, 200);
    assert_eq!(socket.closed().await, close::REVOKED);

    // Removing an account removes its access.
    let (_, users) = owner.get("users").await;
    let id = |name: &str| {
        let user = users.as_array().unwrap().iter().find(|u| u["name"] == name).unwrap();
        format!("users/{}", user["id"].as_str().unwrap())
    };
    assert_eq!(owner.delete(&id("Owner")).await.0, 409);
    assert_eq!(owner.delete(&id("Guest")).await.0, 200);
    assert_eq!(owner.get(&members).await.1, json!([]));
}

/// Confirming who is signed in must never change who that is.
async fn confirming(owner: &Browser, owner_passkey: &Passkey, guest: &mut Browser, guest_passkey: &Passkey) {
    let verify = json!({ "verify": true });
    assert_eq!(Browser::new(&owner.base).submit("login/start", verify.clone()).await.0, 401);

    let (_, options) = guest.submit("login/start", verify.clone()).await;
    let allowed = options["publicKey"]["allowCredentials"].as_array().unwrap();
    assert_eq!(allowed.len(), 1, "only the guest's own passkey is offered");
    let own = guest_passkey.get(&options, &guest.base, Fault::None);
    assert_eq!(allowed[0]["id"], own["id"]);
    assert_eq!(guest.submit("login/finish", own).await.0, 200);

    let (_, options) = guest.submit("login/start", verify.clone()).await;
    let foreign = owner_passkey.get(&options, &guest.base, Fault::None);
    let (status, body) = guest.submit("login/finish", foreign).await;
    assert_eq!((status, &body["error"]), (403, &json!("wrong_account")));
    assert_eq!(guest.get("state").await.1["user"]["name"], json!("Guest"));
}

/// Nothing is sent, because only the real push services are allowed.
async fn notifications(owner: &Browser, machine: &Machine) {
    let (_, key) = owner.get("push").await;
    let key = key["public_key"].as_str().unwrap().to_owned();
    assert_eq!(key.len(), 87, "an uncompressed point");
    assert_eq!(owner.get("push").await.1["public_key"], json!(key), "the key stays the same");

    let subscription =
        |endpoint: &str| json!({ "endpoint": endpoint, "public_key": key, "auth": "BTBZMqHH6r4Tts7J_aSIgg" });
    let refused = owner.post("push", subscription("https://127.0.0.1/latest/meta-data")).await;
    assert_eq!(refused.0, 400, "the hub calls push services only");
    let endpoint = "https://fcm.googleapis.com/fcm/send/conformance";
    for _ in 0..2 {
        assert_eq!(owner.post("push", subscription(endpoint)).await.0, 200);
    }
    assert_eq!(Browser::new(&owner.base).post("push", subscription(endpoint)).await.0, 401);

    let wanted = async || {
        let (_, list) = owner.get("machines").await;
        let known = list.as_array().unwrap().iter().find(|known| known["id"] == json!(machine.id));
        known.unwrap()["alerts"].clone()
    };
    assert_eq!(wanted().await, json!(true), "owners are told unless they say otherwise");
    let path = format!("machines/{}/alerts", machine.id);
    assert_eq!(owner.patch(&path, json!({ "enabled": false })).await.0, 200);
    assert_eq!(wanted().await, json!(false));
    assert_eq!(owner.patch("machines/unknown/alerts", json!({ "enabled": true })).await.0, 404);

    // A bell does not disturb what else the machine says.
    let mut service = machine.connect().await.unwrap();
    let mut browser = owner.socket(&format!("/ws/machines/{}", machine.id)).await.unwrap();
    assert!(matches!(browser.message().await, ServiceMessage::MachineStatus { online: true, .. }));
    let bell = Bell { session: "tmux:$1@1".into(), name: "work".into(), seen_by: Vec::new(), text: None };
    service.send(&MachineMessage::Bell(bell)).await;
    browser.send(&BrowserMessage::ListSessions { request_id: 1 }).await;
    let (channel, ..) = service.request().await;
    let body = ServiceMessage::Closed { request_id: 1 };
    service.send(&MachineMessage::Event { channel, body: body.clone() }).await;
    assert_eq!(browser.message().await, body);

    assert_eq!(owner.patch(&path, json!({ "enabled": true })).await.0, 200);
    assert_eq!(owner.delete_with("push", json!({ "endpoint": endpoint })).await.0, 200);
}

async fn commands(origin: &str, owner: &Browser) {
    let command = |text: &str| json!({ "name": " Deploy ", "text": text, "enter": true });
    assert_eq!(Browser::new(origin).get("commands").await.0, 401);
    for bad in ["", "  \n", "a\u{1b}b", &"x".repeat(2001)] {
        assert_eq!(owner.post("commands", command(bad)).await.0, 400, "{bad:?}");
    }
    assert_eq!(owner.post("commands", command("git pull\n\tmake")).await.0, 200);
    let list = async || owner.get("commands").await.1;
    let known = list().await;
    let id = known[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(known, json!([{ "id": id, "name": "Deploy", "text": "git pull\n\tmake", "enter": 1 }]));

    let path = format!("commands/{id}");
    let changed = json!({ "name": "Rollback", "text": "undo", "enter": false });
    assert_eq!(owner.patch(&path, changed.clone()).await.0, 200);
    assert_eq!(list().await, json!([{ "id": id, "name": "Rollback", "text": "undo", "enter": 0 }]));
    assert_eq!(owner.patch("commands/unknown", changed.clone()).await.0, 404);

    // Somebody else's are out of reach.
    let code = owner.code(json!({ "kind": "invite" })).await;
    let mut guest = Browser::new(origin);
    guest.register(&code, "Reader", Fault::None).await.expect("an invitation creates an account");
    assert_eq!(guest.get("commands").await.1, json!([]));
    assert_eq!(guest.patch(&path, changed).await.0, 404);
    assert_eq!(guest.delete(&path).await.0, 200);
    assert_eq!(list().await.as_array().unwrap().len(), 1);
    assert_eq!(owner.delete(&path).await.0, 200);
    assert_eq!(list().await, json!([]));
}

/// What version 0.2 added passes in both directions.
async fn new_messages(owner: &Browser, machine: &Machine) {
    let mut service = machine.connect().await.unwrap();
    let mut browser = owner.socket(&format!("/ws/machines/{}", machine.id)).await.unwrap();
    assert!(matches!(browser.message().await, ServiceMessage::MachineStatus { online: true, .. }));
    let upload = BrowserMessage::Upload { request_id: 1, name: "a".into(), size: 1 };
    browser.send(&upload).await;
    let (channel, role, body) = service.request().await;
    assert_eq!((role, body), (Role::Operator, upload));
    let part = Frame { kind: FrameKind::Upload, channel: 9, offset: 0, payload: vec![7] };
    browser.send_frame(&part).await;
    assert_eq!(service.frame().await, Frame { channel, ..part });
    // Escaped, the longest page of history is twice as long.
    let text = "\"".repeat(64 * 1024);
    let sessions = Vec::new();
    let features = Some(Features { max_upload: 5 });
    for body in [
        ServiceMessage::Uploaded { request_id: 1, path: "/tmp/a".into() },
        ServiceMessage::History { request_id: 2, text, before: Some(3) },
        ServiceMessage::Sessions { request_id: 3, sessions, presets: Vec::new(), features },
    ] {
        service.send(&MachineMessage::Event { channel, body: body.clone() }).await;
        assert_eq!(browser.message().await, body);
    }
}

async fn additional_passkeys(origin: &str, owner: Browser) -> Browser {
    let (_, account) = owner.get("account").await;
    let first = format!("passkeys/{}", account["passkeys"][0]["id"].as_str().unwrap());
    assert_eq!(owner.delete(&first).await.0, 409, "the last passkey stays");

    let code = owner.code(json!({ "kind": "device" })).await;
    let mut phone = Browser::new(origin);
    let passkey = phone.register(&code, "ignored", Fault::None).await.expect("a device code adds a passkey");
    assert_eq!(phone.get("state").await.1["user"]["name"], json!("Owner"));
    assert_eq!(phone.get("account").await.1["passkeys"].as_array().unwrap().len(), 2);

    assert_eq!(phone.delete(&first).await.0, 200);
    assert_eq!(owner.get("machines").await.0, 401, "sessions of a removed passkey end");
    assert_eq!(phone.login(&passkey, Fault::None).await, 200);
    phone
}

async fn replacement(owner: &Browser, machine: &Machine) {
    let mut old = machine.connect().await.unwrap();
    let mut browser = owner.socket(&format!("/ws/machines/{}", machine.id)).await.unwrap();
    browser.message().await;
    let mut new = machine.connect().await.unwrap();
    assert_eq!(old.closed().await, close::REPLACED);
    // The new connection is announced, and the old one's departure does not mark it offline.
    assert_eq!(browser.message().await, ServiceMessage::MachineStatus { online: true, role: Role::Operator });
    browser.send(&BrowserMessage::ListSessions { request_id: 1 }).await;
    assert_eq!(new.request().await.2, BrowserMessage::ListSessions { request_id: 1 });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(owner.get("machines").await.1[0]["online"], json!(true));
}

async fn handshakes(owner: &Browser, machine: &Machine) {
    let genuine = machine.challenge().await.unwrap();
    let mut strangers = Vec::new();
    for _ in 0..9 {
        strangers.push(machine.challenge().await.unwrap());
    }
    let mut service = machine.answer(genuine).await;
    assert!(service.next_text().await.contains("welcome"), "strangers pushed out the machine");
    drop((service, strangers));

    // Whoever waits longest makes room for the next.
    let (mut oldest, _) = machine.challenge().await.unwrap();
    let mut others = Vec::new();
    for _ in 0..10 {
        others.push(machine.challenge().await.unwrap());
    }
    assert_eq!(oldest.closed().await, close::PROTOCOL);
    drop(others);

    // A machine that vanishes while its answer is checked must not stay online.
    let mut browser = owner.socket(&format!("/ws/machines/{}", machine.id)).await.unwrap();
    for _ in 0..10 {
        drop(machine.answer(machine.challenge().await.unwrap()).await);
    }
    let last = browser.messages_until_quiet().await.pop();
    let offline = ServiceMessage::MachineStatus { online: false, role: Role::Operator };
    assert_eq!(last, Some(offline));
    assert_eq!(owner.get("machines").await.1[0]["online"], json!(false));
}

/// One viewer must not be able to take a shared machine away from the others.
async fn crowding(origin: &str, owner: &Browser, machine: &Machine) {
    let path = format!("/ws/machines/{}", machine.id);
    let code = owner.code(json!({ "kind": "invite", "machine_id": machine.id, "role": "viewer" })).await;
    let mut viewer = Browser::new(origin);
    viewer.register(&code, "Crowd", Fault::None).await.unwrap();
    let mut service = machine.connect().await.unwrap();

    let mut sockets = Vec::new();
    for _ in 0..32 {
        let mut socket = viewer.socket(&path).await.unwrap();
        socket.message().await;
        sockets.push(socket);
    }
    match viewer.socket(&path).await {
        Ok(mut socket) => assert_eq!(socket.closed().await, close::TOO_SLOW),
        Err(status) => assert_eq!(status, 429),
    }
    let mut browser = owner.socket(&path).await.expect("there is still a place for the owner");
    let online = ServiceMessage::MachineStatus { online: true, role: Role::Operator };
    assert_eq!(browser.message().await, online);

    // The machine reads nothing meanwhile.
    let long = BrowserMessage::Attach {
        request_id: 1,
        session: "x".repeat(3900),
        size: protocol::TermSize { cols: 80, rows: 24 },
        resume: None,
    };
    let code = sockets[0].flood(&long.encode()).await;
    assert!(matches!(code, None | Some(close::TOO_SLOW)), "{code:?}");
    let ask = BrowserMessage::ListSessions { request_id: 99 };
    browser.send(&ask).await;
    while service.request().await.2 != ask {}

    let too_long = format!(r#"{{"type":"detach","x":"{}"}}"#, "x".repeat(5000));
    sockets[1].text(&too_long).await;
    assert_eq!(sockets[1].closed().await, close::PROTOCOL);
}

/// Someone who never reads must not make the hub hold more and more, neither by acknowledging
/// output they did not read nor by coming back once they are disconnected.
async fn hoarding(owner: &Browser, machine: &Machine, policy: Unread) {
    let path = format!("/ws/machines/{}", machine.id);
    let mut service = machine.connect().await.unwrap();
    let payload = [b'x'; 16 * 1024];
    let mut unread = Vec::new();
    while let Ok(mut hoarder) = owner.socket(&path).await {
        hoarder.send(&BrowserMessage::ListSessions { request_id: 1 }).await;
        let (channel, ..) = service.request().await;
        let mut sent = 0;
        // The service would keep sending as long as the browser acknowledges.
        while service.quiet().await {
            service.send_frame(&output(channel, sent, &payload)).await;
            sent += payload.len() as u64;
            assert!(sent < 64 << 20, "the hub accepted everything");
        }
        assert_eq!(service.request().await, (channel, Role::Operator, BrowserMessage::Detach));
        unread.push(hoarder);
        if policy == Unread::Discarded {
            return;
        }
        assert!(unread.len() <= 32, "the hub forgot what it still holds");
    }
    // Whoever reads what is left may return.
    for mut hoarder in unread {
        assert_eq!(hoarder.closed().await, close::TOO_SLOW);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    owner.socket(&path).await.expect("there is a place again").message().await;
}

async fn removal(owner: &Browser, machine: &Machine) {
    let mut service = machine.connect().await.unwrap();
    let mut browser = owner.socket(&format!("/ws/machines/{}", machine.id)).await.unwrap();
    browser.message().await;
    let path = format!("machines/{}", machine.id);
    assert_eq!(owner.patch(&path, json!({ "name": "a\u{202e}b" })).await.0, 400);
    assert_eq!(owner.patch(&path, json!({ "name": "Studio" })).await.0, 200);
    assert_eq!(owner.get("machines").await.1[0]["name"], json!("Studio"));
    assert_eq!(owner.delete(&path).await.0, 200);
    assert_eq!(service.closed().await, close::REVOKED);
    assert_eq!(browser.closed().await, close::REVOKED);
    assert!(machine.connect().await.is_err(), "a removed machine cannot return");

    let (_, audit) = owner.get("audit").await;
    let actions: Vec<_> = audit.as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    for action in ["remove_machine", "add_passkey", "sign_in"] {
        assert!(actions.contains(&action), "{action} missing from {actions:?}");
    }
}

async fn headers(origin: &str) {
    for path in ["/", "/api/state"] {
        let response = reqwest::get(format!("{origin}{path}")).await.unwrap();
        let header = |name: &str| response.headers()[name].to_str().unwrap().to_owned();
        let csp = header("content-security-policy");
        assert!(
            csp.contains("default-src 'none'") && csp.contains("frame-ancestors 'none'"),
            "{path}: {csp}"
        );
        assert_eq!(header("x-content-type-options"), "nosniff", "{path}");
        assert_eq!(header("referrer-policy"), "no-referrer", "{path}");
    }
}

async fn licenses(origin: &str) {
    let response = reqwest::get(format!("{origin}/licenses.txt")).await.unwrap();
    let kind = response.headers()["content-type"].to_str().unwrap().to_lowercase();
    assert_eq!(kind.replace(' ', ""), "text/plain;charset=utf-8");
    assert!(response.text().await.unwrap().contains("SIL OPEN FONT LICENSE"));
}

/// Runs last, because it exhausts this address's allowance.
async fn guessing(origin: &str) {
    let browser = Browser::new(origin);
    let mut statuses = Vec::new();
    for _ in 0..12 {
        statuses.push(browser.post("register/start", json!({ "code": "GUESS", "name": "x" })).await.0);
    }
    assert_eq!(statuses.last(), Some(&429), "{statuses:?}");

    // Challenges are free to ask for, so their number is limited as well.
    let mut statuses = Vec::new();
    for _ in 0..70 {
        statuses.push(browser.post("login/start", json!({})).await.0);
    }
    assert_eq!((statuses[0], statuses.last()), (200, Some(&429)), "{statuses:?}");
}

/// Hubs relay these between a machine and a browser; exposed for the load test.
pub fn request_of(message: HubMessage) -> (u32, Role, BrowserMessage) {
    match message {
        HubMessage::Request { channel, role, body, .. } => (channel, role, body),
        other => panic!("unexpected {other:?}"),
    }
}
