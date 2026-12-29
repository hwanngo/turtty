//! What a hub does with frames passing between browsers and a machine. Pure functions, so both
//! hubs enforce the same rules.

use protocol::{
    Bell, BrowserMessage, ErrorCode, Frame, FrameKind, HubMessage, MachineMessage, Role, ServiceMessage,
    close,
};

use crate::Grant;

/// Longest message a hub accepts from a machine.
pub const MAX_TEXT: usize = 256 * 1024;

/// Longest text message a hub accepts from a browser. The largest, creating a session, is a few
/// hundred bytes; typed input travels in binary frames.
pub const MAX_BROWSER_TEXT: usize = 4 * 1024;

/// Bytes one person may have waiting for a machine that reads too slowly. Beyond it, their browser
/// is closed, so that nobody can cost others the machine.
pub const MAX_QUEUED_FOR_MACHINE: usize = 1024 * 1024;

const MAX_BROWSERS: usize = 100;
/// Leaves places for others on a shared machine.
const MAX_BROWSERS_PER_USER: usize = 32;

/// Whether `user_id` may open one more browser connection, given whose are open already.
pub fn has_place(open: impl Iterator<Item = impl AsRef<str>>, user_id: &str) -> bool {
    let (mut all, mut own) = (0, 0);
    for user in open {
        all += 1;
        own += usize::from(user.as_ref() == user_id);
    }
    all < MAX_BROWSERS && own < MAX_BROWSERS_PER_USER
}

/// Connections to one machine's address that have not proved to be the machine yet. Beyond a limit
/// the oldest is closed. A genuine one needs only a moment, so strangers would have to open this
/// many within it.
const MAX_WAITING: usize = 100;
const MAX_WAITING_PER_CLIENT: usize = 10;

/// Which of the waiting connections has to make room for one more from `client`. `waiting` names
/// each one's client, oldest first.
pub fn crowded_out(waiting: &[impl AsRef<str>], client: &str) -> Option<usize> {
    let is_own = |from: &_| AsRef::<str>::as_ref(from) == client;
    let own = waiting.iter().filter(|from| is_own(from)).count();
    if own >= MAX_WAITING_PER_CLIENT {
        waiting.iter().position(|from| is_own(&from))
    } else if waiting.len() >= MAX_WAITING {
        waiting.iter().position(|from| !is_own(&from)).or(Some(0))
    } else {
        None
    }
}

/// Output a hub holds for one browser before closing it with [`close::TOO_SLOW`].
pub const MAX_QUEUED: usize = 256 * 1024;

/// The outcome of one browser message.
#[derive(Debug, PartialEq, Eq)]
pub enum FromBrowser {
    /// Send to the machine.
    Text(String),
    Binary(Vec<u8>),
    /// Send back to the browser.
    Reply(ServiceMessage),
    /// Close the browser's socket with this code.
    Close(u16),
}

pub fn browser_text(grant: &Grant, channel: u32, text: &str) -> FromBrowser {
    if text.len() > MAX_BROWSER_TEXT {
        return FromBrowser::Close(close::PROTOCOL);
    }
    let Ok(body) = serde_json::from_str::<BrowserMessage>(text) else {
        return FromBrowser::Close(close::PROTOCOL);
    };
    if grant.role < body.required_role() {
        return FromBrowser::Reply(forbidden(body.request_id()));
    }
    let message = HubMessage::Request { channel, role: grant.role, principal: grant.user_id.clone(), body };
    FromBrowser::Text(encode(&message))
}

pub fn browser_binary(grant: &Grant, channel: u32, mut bytes: Vec<u8>) -> FromBrowser {
    if !matches!(Frame::peek(&bytes), Ok((FrameKind::Input | FrameKind::Upload, _))) {
        return FromBrowser::Close(close::PROTOCOL);
    }
    if grant.role < Role::Operator {
        return FromBrowser::Reply(forbidden(None));
    }
    // The browser cannot choose whose terminal it types into, or whose file it adds to.
    Frame::set_channel(&mut bytes, channel);
    FromBrowser::Binary(bytes)
}

/// Tells the machine that a browser has gone.
pub fn browser_left(grant: &Grant, channel: u32) -> String {
    encode(&HubMessage::Request {
        channel,
        role: grant.role,
        principal: grant.user_id.clone(),
        body: BrowserMessage::Detach,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum FromMachine {
    /// Send to the browser on this channel.
    Browser(u32, String),
    /// Pass to [`crate::Hub::ring`].
    Bell(Bell),
}

pub fn machine_text(text: &str) -> Option<FromMachine> {
    match serde_json::from_str(text).ok()? {
        MachineMessage::Event { channel, body } => Some(FromMachine::Browser(channel, encode(&body))),
        MachineMessage::Bell(bell) => Some(FromMachine::Bell(bell)),
        MachineMessage::Authenticate { .. } => None,
    }
}

pub fn machine_binary(mut bytes: Vec<u8>) -> Option<(u32, Vec<u8>)> {
    let (FrameKind::Output, channel) = Frame::peek(&bytes).ok()? else { return None };
    Frame::set_channel(&mut bytes, 0);
    Some((channel, bytes))
}

pub fn status(grant: &Grant, online: bool) -> String {
    encode(&ServiceMessage::MachineStatus { online, role: grant.role })
}

pub fn offline(text: &str) -> String {
    let request_id = serde_json::from_str::<BrowserMessage>(text).ok().and_then(|m| m.request_id());
    encode(&ServiceMessage::Error {
        request_id,
        code: ErrorCode::MachineOffline,
        message: "the machine is offline".into(),
    })
}

fn forbidden(request_id: Option<u32>) -> ServiceMessage {
    ServiceMessage::Error {
        request_id,
        code: ErrorCode::Forbidden,
        message: "your role on this machine does not allow that".into(),
    }
}

pub fn encode(message: &impl serde::Serialize) -> String {
    serde_json::to_string(message).expect("protocol types serialise")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(role: Role) -> Grant {
        Grant { machine_id: "m".into(), user_id: "u".into(), session_id: "s".into(), role, checked_at: 0 }
    }

    #[test]
    fn identity_comes_from_the_grant_not_the_browser() {
        let text =
            r#"{"type":"list_sessions","request_id":1,"role":"operator","principal":"evil","channel":9}"#;
        let FromBrowser::Text(sent) = browser_text(&grant(Role::Viewer), 4, text) else { panic!() };
        let HubMessage::Request { channel, role, principal, .. } = serde_json::from_str(&sent).unwrap()
        else {
            panic!()
        };
        assert_eq!((channel, role, principal.as_str()), (4, Role::Viewer, "u"));
    }

    #[test]
    fn viewers_cannot_type_or_manage() {
        let viewer = grant(Role::Viewer);
        let input = Frame { kind: FrameKind::Input, channel: 0, offset: 0, payload: b"x".to_vec() }.encode();
        assert!(matches!(browser_binary(&viewer, 1, input.clone()), FromBrowser::Reply(_)));
        let close = r#"{"type":"close_session","request_id":1,"session":"tmux:$1"}"#;
        assert!(matches!(browser_text(&viewer, 1, close), FromBrowser::Reply(_)));
        let FromBrowser::Binary(sent) = browser_binary(&grant(Role::Operator), 7, input) else { panic!() };
        assert_eq!(Frame::decode(&sent).unwrap().channel, 7);
        let part = Frame { kind: FrameKind::Upload, channel: 0, offset: 0, payload: b"x".to_vec() }.encode();
        assert!(matches!(browser_binary(&viewer, 1, part.clone()), FromBrowser::Reply(_)));
        let FromBrowser::Binary(sent) = browser_binary(&grant(Role::Operator), 7, part) else { panic!() };
        assert_eq!(Frame::decode(&sent).unwrap().channel, 7);
    }

    #[test]
    fn unexpected_traffic_is_refused() {
        let operator = grant(Role::Operator);
        let output = Frame { kind: FrameKind::Output, channel: 0, offset: 0, payload: vec![] }.encode();
        assert_eq!(browser_binary(&operator, 1, output), FromBrowser::Close(close::PROTOCOL));
        assert_eq!(browser_text(&operator, 1, "{}"), FromBrowser::Close(close::PROTOCOL));
        let long = format!(r#"{{"type":"detach","x":"{}"}}"#, "x".repeat(MAX_BROWSER_TEXT));
        assert_eq!(browser_text(&operator, 1, &long), FromBrowser::Close(close::PROTOCOL));
        assert_eq!(machine_text(r#"{"type":"nonsense"}"#), None);
        let input = Frame { kind: FrameKind::Input, channel: 0, offset: 0, payload: vec![] }.encode();
        assert_eq!(machine_binary(input), None);
    }

    #[test]
    fn one_person_cannot_take_every_place() {
        let open = |own: usize, others: usize| {
            let mine = std::iter::repeat_n("me", own);
            has_place(mine.chain(std::iter::repeat_n("other", others)), "me")
        };
        assert!(open(MAX_BROWSERS_PER_USER - 1, 10));
        assert!(!open(MAX_BROWSERS_PER_USER, 0));
        assert!(open(0, MAX_BROWSERS_PER_USER));
        assert!(!open(0, MAX_BROWSERS));
    }

    #[test]
    fn revocations_match_only_their_targets() {
        let grant = grant(Role::Viewer);
        let all = crate::Revocation {
            machine_ids: vec!["m".into()],
            user_id: None,
            session_id: None,
            machine_too: false,
        };
        assert!(grant.covered_by(&all));
        assert!(!grant.covered_by(&crate::Revocation { user_id: Some("other".into()), ..all.clone() }));
        assert!(!grant.covered_by(&crate::Revocation { session_id: Some("other".into()), ..all.clone() }));
        assert!(!grant.covered_by(&crate::Revocation { machine_ids: vec![], ..all }));
    }
}
