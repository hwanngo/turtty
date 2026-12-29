//! Wire protocol shared by the service, both hubs and (through fixtures) the web app.
//!
//! Control messages are JSON text frames. Terminal bytes travel in binary [`Frame`]s.

mod frame;
mod message;

pub use frame::{Frame, FrameError, FrameKind, HEADER_LEN, MAX_PAYLOAD};
pub use message::*;

/// Newest protocol version this build speaks.
pub const VERSION: u16 = 1;
/// Oldest protocol version this build still accepts (the previous release, once there is one).
pub const MIN_VERSION: u16 = 1;

/// Bytes of a file a browser may send beyond what the service has stored.
pub const UPLOAD_WINDOW: u64 = 256 * 1024;

/// Application-level keepalive. Fixed text, so a Durable Object can answer without waking.
pub const PING: &str = "ping";
pub const PONG: &str = "pong";

/// WebSocket close codes used by the hubs.
pub mod close {
    /// The hub is restarting; reconnect.
    pub const RESTART: u16 = 1012;
    /// The session or permission behind this socket is gone; do not reconnect blindly.
    pub const REVOKED: u16 = 4001;
    /// A newer connection for the same machine took over.
    pub const REPLACED: u16 = 4002;
    /// The peer sent something the protocol does not allow.
    pub const PROTOCOL: u16 = 4003;
    /// The browser fell too far behind, sent faster than the machine reads, or has too many
    /// connections; reconnect and resume by offset.
    pub const TOO_SLOW: u16 = 4008;
}

/// Picks the version both sides can speak, or `None` if the ranges do not overlap.
pub fn negotiate(peer_min: u16, peer_max: u16) -> Option<u16> {
    let version = peer_max.min(VERSION);
    (version >= peer_min.max(MIN_VERSION)).then_some(version)
}

/// Bytes a machine signs to prove it holds its key. Every field is validated to contain no newline
/// by [`AuthContext::signing_bytes`], so the encoding is unambiguous.
#[derive(Debug, Clone, Copy)]
pub struct AuthContext<'a> {
    /// Hub origin, for example `https://hub.example.com`. Stops one hub relaying another's challenge.
    pub hub: &'a str,
    pub machine_id: &'a str,
    pub version: u16,
    pub hub_nonce: &'a str,
    pub machine_nonce: &'a str,
}

impl AuthContext<'_> {
    pub fn signing_bytes(&self) -> Option<Vec<u8>> {
        let fields = [self.hub, self.machine_id, self.hub_nonce, self.machine_nonce];
        if fields.iter().any(|f| f.is_empty() || f.contains('\n')) {
            return None;
        }
        Some(
            format!(
                "turtty machine auth v1\n{}\n{}\n{}\n{}\n{}",
                self.hub, self.machine_id, self.version, self.hub_nonce, self.machine_nonce
            )
            .into_bytes(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_needs_an_overlap() {
        assert_eq!(negotiate(1, 1), Some(1));
        assert_eq!(negotiate(1, 9), Some(VERSION));
        assert_eq!(negotiate(VERSION + 1, VERSION + 2), None);
        assert_eq!(negotiate(0, 0), None);
    }

    #[test]
    fn signing_bytes_reject_ambiguous_fields() {
        let ok =
            AuthContext { hub: "https://a", machine_id: "m", version: 1, hub_nonce: "x", machine_nonce: "y" };
        assert!(ok.signing_bytes().is_some());
        assert!(AuthContext { machine_id: "m\n1", ..ok }.signing_bytes().is_none());
        assert!(AuthContext { hub_nonce: "", ..ok }.signing_bytes().is_none());
        let other_hub = AuthContext { hub: "https://b", ..ok };
        assert_ne!(ok.signing_bytes(), other_hub.signing_bytes());
    }
}
