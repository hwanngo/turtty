//! What a hub does with frames passing between browsers and a machine. Pure functions, so both
//! hubs enforce the same rules.

use protocol::{
    BrowserMessage, ErrorCode, Frame, FrameKind, HubMessage, MachineMessage, Role, ServiceMessage, close,
};

use crate::Grant;

/// Longest text message a hub accepts from either side.
pub const MAX_TEXT: usize = 256 * 1024;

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
    if text.len() > MAX_TEXT {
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
    if !matches!(Frame::peek(&bytes), Ok((FrameKind::Input, _))) {
        return FromBrowser::Close(close::PROTOCOL);
    }
    if grant.role < Role::Operator {
        return FromBrowser::Reply(forbidden(None));
    }
    // The browser cannot choose whose terminal it types into.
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

/// Unwraps an event from a machine into the browser's channel and message.
pub fn machine_text(text: &str) -> Option<(u32, String)> {
    match serde_json::from_str(text).ok()? {
        MachineMessage::Event { channel, body } => Some((channel, encode(&body))),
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
    }

    #[test]
    fn unexpected_traffic_is_refused() {
        let operator = grant(Role::Operator);
        let output = Frame { kind: FrameKind::Output, channel: 0, offset: 0, payload: vec![] }.encode();
        assert_eq!(browser_binary(&operator, 1, output), FromBrowser::Close(close::PROTOCOL));
        assert_eq!(browser_text(&operator, 1, "{}"), FromBrowser::Close(close::PROTOCOL));
        assert_eq!(machine_text(r#"{"type":"nonsense"}"#), None);
        let input = Frame { kind: FrameKind::Input, channel: 0, offset: 0, payload: vec![] }.encode();
        assert_eq!(machine_binary(input), None);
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
