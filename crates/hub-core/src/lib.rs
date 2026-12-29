//! Everything both hubs share: accounts, passkeys, sessions, machines, sharing and relay rules.
//!
//! This crate performs no I/O. A hub supplies a [`Db`] and a [`Live`] implementation, turns its
//! HTTP requests into [`Request`]s, and applies the relay functions in [`relay`] to its sockets.

mod alerts;
mod api;
mod auth;
mod codes;
mod commands;
mod db;
mod machines;
pub mod relay;
mod session;
mod sharing;
mod util;
mod webpush;

pub use api::{ApiError, Method, Request, Response, client_key};
pub use codes::{CodeKind, new_setup_code};
pub use db::{Db, DbError, Row, Statement, Value};
pub use machines::MachineChallenge;
pub use session::Grant;
pub use util::display_name;
pub use webpush::PushRequest;

use protocol::Role;
use webauthn_rs::prelude::{Url, Webauthn, WebauthnBuilder, WebauthnError};

/// The network around a hub, which this crate cannot reach by itself.
pub trait Live: Send + Sync {
    /// Whether each machine currently has a healthy connection, in the order given.
    fn online(&self, machine_ids: &[String]) -> impl Future<Output = Vec<bool>> + Send;

    /// Closes every socket that `revocation` covers. Failures are tolerated, because grants are
    /// rechecked every [`Grant::MAX_AGE`] seconds.
    fn revoke(&self, revocation: &Revocation) -> impl Future<Output = ()> + Send;

    /// Sends notifications all at once. Returns the HTTP status of each, in the order given, or
    /// `None` where there was no answer within a few seconds.
    fn push(&self, requests: Vec<PushRequest>) -> impl Future<Output = Vec<Option<u16>>> + Send;
}

/// Sockets to close on one machine. An empty filter means all browsers.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Revocation {
    pub machine_ids: Vec<String>,
    pub user_id: Option<String>,
    /// Hash identifying one browser session.
    pub session_id: Option<String>,
    /// Also disconnects the machine itself, after it has been removed.
    pub machine_too: bool,
}

pub struct Hub<D, L> {
    pub db: D,
    pub live: L,
    origin: String,
    webauthn: Webauthn,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("the public URL must be https://host[:port], without a path (http is allowed for localhost)")]
    PublicUrl,
    #[error("passkeys need a host name; an IP address cannot be used")]
    IpAddress,
    #[error("passkey configuration: {0}")]
    Webauthn(#[from] WebauthnError),
}

impl<D: Db, L: Live> Hub<D, L> {
    /// `public_url` is the only source of the passkey RP ID and of the allowed origin.
    pub fn new(db: D, live: L, public_url: &str) -> Result<Self, ConfigError> {
        let url = Url::parse(public_url).map_err(|_| ConfigError::PublicUrl)?;
        let host = url.host_str().ok_or(ConfigError::PublicUrl)?;
        if host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[') {
            return Err(ConfigError::IpAddress);
        }
        let local = host == "localhost" || host.ends_with(".localhost");
        let scheme_ok = url.scheme() == "https" || (url.scheme() == "http" && local);
        if !scheme_ok || url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(ConfigError::PublicUrl);
        }
        let webauthn = WebauthnBuilder::new(host, &url)?.rp_name("turtty").build()?;
        Ok(Self { db, live, origin: url.origin().ascii_serialization(), webauthn })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }
}

pub(crate) fn role_name(role: Role) -> &'static str {
    match role {
        Role::Viewer => "viewer",
        Role::Operator => "operator",
    }
}

pub(crate) fn parse_role(name: &str) -> Option<Role> {
    match name {
        "viewer" => Some(Role::Viewer),
        "operator" => Some(Role::Operator),
        _ => None,
    }
}

/// Response headers both hubs add to everything they serve, besides the policy below.
pub const SECURITY_HEADERS: &[(&str, &str)] = &[
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("permissions-policy", "camera=(), microphone=(), geolocation=()"),
];

/// Sent only over HTTPS.
pub const STRICT_TRANSPORT_SECURITY: &str = "max-age=31536000";

/// Any script running on our pages can type into a shell, so only our own files may load.
/// Inline styles are allowed because xterm.js creates `<style>` elements. The WebSocket origin is
/// spelled out because not every browser covers it with `'self'`.
pub fn content_security_policy(origin: &str) -> String {
    let socket = origin.replacen("http", "ws", 1);
    format!(
        "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
         font-src 'self'; manifest-src 'self'; connect-src 'self' {socket}; frame-ancestors 'none'; \
         base-uri 'none'; form-action 'none'"
    )
}
