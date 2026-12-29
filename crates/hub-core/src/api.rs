use std::net::{IpAddr, Ipv6Addr};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use webauthn_rs::prelude::WebauthnError;

use crate::{Db, DbError, Hub, Live, session::Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Delete,
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: Method,
    /// Path without a query string, for example `/api/machines`.
    pub path: String,
    pub origin: Option<String>,
    pub cookie: Option<String>,
    pub body: Vec<u8>,
    /// Used only to slow down guessing, never to identify anyone.
    pub client: String,
    /// Unix seconds.
    pub now: i64,
}

/// What allowances are counted by. Anyone with IPv6 holds a whole /64, so that counts as one.
pub fn client_key(address: &str) -> String {
    match address.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V6(ip)) => Ipv6Addr::from_bits(ip.to_bits() >> 64 << 64).to_string(),
        Ok(ip) => ip.to_string(),
        Err(_) => address.to_owned(),
    }
}

impl Request {
    pub(crate) fn json<T: DeserializeOwned>(&self) -> Result<T, ApiError> {
        serde_json::from_slice(&self.body).map_err(|_| ApiError::Invalid("malformed request".into()))
    }

    pub(crate) fn cookie(&self, name: &str) -> Option<&str> {
        self.cookie
            .as_deref()?
            .split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// Always JSON.
    pub body: String,
    pub set_cookies: Vec<String>,
}

impl Response {
    pub(crate) fn json(body: &impl Serialize) -> Self {
        let body = serde_json::to_string(body).expect("response types serialise");
        Self { status: 200, body, set_cookies: Vec::new() }
    }

    pub(crate) fn ok() -> Self {
        Self::json(&json!({}))
    }

    pub(crate) fn with_cookie(mut self, cookie: String) -> Self {
        self.set_cookies.push(cookie);
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("sign in first")]
    Unauthenticated,
    #[error("confirm with your passkey first")]
    VerificationRequired,
    #[error("that passkey belongs to another account")]
    WrongAccount,
    #[error("you do not have access to that")]
    Forbidden,
    #[error("not found")]
    NotFound,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("too many attempts; wait a minute")]
    RateLimited,
    #[error("the passkey was not accepted")]
    Passkey(#[from] WebauthnError),
    #[error("something went wrong")]
    Internal(#[from] DbError),
}

impl ApiError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Unauthenticated => 401,
            Self::VerificationRequired | Self::WrongAccount | Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::Invalid(_) | Self::Passkey(_) => 400,
            Self::Conflict(_) => 409,
            Self::RateLimited => 429,
            Self::Internal(_) => 500,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Unauthenticated => "unauthenticated",
            Self::VerificationRequired => "verification_required",
            Self::WrongAccount => "wrong_account",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Invalid(_) => "invalid",
            Self::Conflict(_) => "conflict",
            Self::RateLimited => "rate_limited",
            Self::Passkey(_) => "passkey",
            Self::Internal(_) => "internal",
        }
    }
}

impl From<ApiError> for Response {
    fn from(error: ApiError) -> Self {
        match &error {
            ApiError::Internal(cause) => tracing::error!(%cause, "request failed"),
            ApiError::Passkey(cause) => tracing::info!(%cause, "passkey rejected"),
            _ => {}
        }
        let body = json!({ "error": error.code(), "message": error.to_string() });
        Self { status: error.status(), body: body.to_string(), set_cookies: Vec::new() }
    }
}

pub(crate) type ApiResult = Result<Response, ApiError>;

impl<D: Db, L: Live> Hub<D, L> {
    /// Serves every `/api/` request.
    pub async fn handle(&self, req: &Request) -> Response {
        self.route(req).await.unwrap_or_else(Response::from)
    }

    async fn route(&self, req: &Request) -> ApiResult {
        use Method::{Delete, Get, Patch, Post};
        let path: Vec<&str> = req.path.trim_start_matches("/api/").split('/').collect();

        // The one state-changing request that does not come from a page of ours.
        if (req.method, path.as_slice()) == (Post, &["pair"]) {
            return self.pair(req).await;
        }
        if req.method != Get && req.origin.as_deref() != Some(self.origin()) {
            return Err(ApiError::Forbidden);
        }
        match (req.method, path.as_slice()) {
            (Get, ["state"]) => return self.state(req).await,
            (Post, ["register", "start"]) => return self.register_start(req).await,
            (Post, ["register", "finish"]) => return self.register_finish(req).await,
            (Post, ["login", "start"]) => return self.login_start(req).await,
            (Post, ["login", "finish"]) => return self.login_finish(req).await,
            (Post, ["invites", "inspect"]) => return self.invite_inspect(req).await,
            _ => {}
        }

        let session = self.session(req).await?;
        match (req.method, path.as_slice()) {
            (Post, ["logout"]) => self.logout(req, &session, false).await,
            (Post, ["logout", "all"]) => self.logout(req, &session, true).await,
            (Get, ["account"]) => self.account(&session).await,
            (Delete, ["passkeys", id]) => self.passkey_delete(req, &session, id).await,
            (Post, ["codes"]) => self.code_create(req, &session).await,
            (Post, ["invites", "accept"]) => self.invite_accept(req, &session).await,
            (Get, ["invites"]) => self.invites(req, &session).await,
            (Delete, ["invites", id]) => self.invite_cancel(req, &session, id).await,
            (Get, ["commands"]) => self.commands(&session).await,
            (Post, ["commands"]) => self.command_create(req, &session).await,
            (Patch, ["commands", id]) => self.command_update(req, &session, id).await,
            (Delete, ["commands", id]) => self.command_delete(&session, id).await,
            (Get, ["push"]) => self.push_key().await,
            (Post, ["push"]) => self.push_subscribe(req, &session).await,
            (Delete, ["push"]) => self.push_unsubscribe(req, &session).await,
            (Patch, ["machines", id, "alerts"]) => self.machine_alerts(req, &session, id).await,
            (Get, ["machines"]) => self.machines(&session).await,
            (Patch, ["machines", id]) => self.machine_rename(req, &session, id).await,
            (Delete, ["machines", id]) => self.machine_delete(req, &session, id).await,
            (Get, ["machines", id, "members"]) => self.members(&session, id).await,
            (Patch, ["machines", id, "members", user]) => self.member_update(req, &session, id, user).await,
            (Delete, ["machines", id, "members", user]) => self.member_remove(req, &session, id, user).await,
            (Get, ["users"]) => self.users(&session).await,
            (Delete, ["users", id]) => self.user_delete(req, &session, id).await,
            (Get, ["audit"]) => self.audit(&session).await,
            _ => Err(ApiError::NotFound),
        }
    }

    pub(crate) fn require_admin(session: &Session) -> Result<(), ApiError> {
        if session.is_admin == 1 { Ok(()) } else { Err(ApiError::Forbidden) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowances_cover_a_whole_ipv6_network() {
        assert_eq!(client_key("2001:db8:1:2:3:4:5:6"), client_key("2001:db8:1:2::1"));
        assert_ne!(client_key("2001:db8:1:2::1"), client_key("2001:db8:1:3::1"));
        assert_eq!(client_key("::ffff:192.0.2.1"), "192.0.2.1");
        assert_ne!(client_key("192.0.2.1"), client_key("192.0.2.2"));
    }
}
