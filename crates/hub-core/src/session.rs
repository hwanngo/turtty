use protocol::Role;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    ApiError, Db, DbError, Hub, Live, Request, Response, Revocation,
    api::ApiResult,
    codes::void_access_codes,
    db::{all, one},
    parse_role, sql,
    util::{hash, token},
};

const IDLE: i64 = 12 * 3600;
const ABSOLUTE: i64 = 7 * 24 * 3600;
/// How recent a passkey check must be for a sensitive change.
const VERIFIED_FOR: i64 = 5 * 60;
/// Avoids a write on every request.
const TOUCH_EVERY: i64 = 5 * 60;

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Session {
    pub id: String,
    pub user_id: String,
    pub user_name: String,
    pub is_admin: i64,
    pub passkey_id: String,
    pub verified_at: i64,
    last_seen_at: i64,
}

impl Session {
    pub fn require_verified(&self, now: i64) -> Result<(), ApiError> {
        if now - self.verified_at <= VERIFIED_FOR { Ok(()) } else { Err(ApiError::VerificationRequired) }
    }
}

/// Permission for one browser socket on one machine, kept with the socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub machine_id: String,
    pub user_id: String,
    pub session_id: String,
    pub role: Role,
    pub checked_at: i64,
}

impl Grant {
    /// Seconds before a grant must be checked again.
    pub const MAX_AGE: i64 = 60;

    pub fn is_stale(&self, now: i64) -> bool {
        now - self.checked_at >= Self::MAX_AGE
    }

    pub fn covered_by(&self, revocation: &Revocation) -> bool {
        revocation.machine_ids.contains(&self.machine_id)
            && revocation.user_id.as_ref().is_none_or(|id| *id == self.user_id)
            && revocation.session_id.as_ref().is_none_or(|id| *id == self.session_id)
    }
}

/// The cookies a browser holds for this hub.
#[derive(Clone, Copy)]
pub(crate) enum Cookie {
    Session,
    Ceremony,
}

impl<D: Db, L: Live> Hub<D, L> {
    pub(crate) fn cookie_name(&self, cookie: Cookie) -> &'static str {
        // Safari refuses the prefix over plain HTTP, which only localhost uses. Everything there
        // shares its cookies, so the names say whose they are.
        match (cookie, self.origin().starts_with("https://")) {
            (Cookie::Session, true) => "__Host-session",
            (Cookie::Ceremony, true) => "__Host-ceremony",
            (Cookie::Session, false) => "turtty-session",
            (Cookie::Ceremony, false) => "turtty-ceremony",
        }
    }

    pub(crate) fn set_cookie(&self, cookie: Cookie, value: &str, max_age: i64) -> String {
        let name = self.cookie_name(cookie);
        format!("{name}={value}; Path=/; Max-Age={max_age}; Secure; HttpOnly; SameSite=Strict")
    }

    pub(crate) async fn session(&self, req: &Request) -> Result<Session, ApiError> {
        let secret = req.cookie(self.cookie_name(Cookie::Session)).ok_or(ApiError::Unauthenticated)?;
        let session = self.session_by_id(&hash(secret), req.now).await?.ok_or(ApiError::Unauthenticated)?;
        if req.now - session.last_seen_at >= TOUCH_EVERY {
            self.touch(&session.id, req.now).await?;
        }
        Ok(session)
    }

    async fn touch(&self, session_id: &str, now: i64) -> Result<(), DbError> {
        self.db
            .execute(vec![sql!("UPDATE sessions SET last_seen_at = ?1 WHERE id = ?2", now, session_id)])
            .await
            .map(drop)
    }

    async fn session_by_id(&self, id: &str, now: i64) -> Result<Option<Session>, DbError> {
        one(
            &self.db,
            sql!(
                "SELECT s.id, s.user_id, s.passkey_id, s.verified_at, s.last_seen_at,
                        u.name AS user_name, u.is_admin
                 FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.id = ?1 AND s.last_seen_at > ?2 AND s.created_at > ?3",
                id,
                now - IDLE,
                now - ABSOLUTE,
            ),
        )
        .await
    }

    /// Marks a session freshly verified. Returns whether it still exists.
    pub(crate) async fn verified(&self, session_id: &str, now: i64) -> Result<bool, DbError> {
        let update =
            sql!("UPDATE sessions SET verified_at = ?1, last_seen_at = ?1 WHERE id = ?2", now, session_id);
        Ok(self.db.execute(vec![update]).await? == [true])
    }

    /// Signs a browser in, returning the cookie to set. Signing in again as the same user keeps
    /// the session (and its open terminals) and marks it freshly verified.
    pub(crate) async fn sign_in(
        &self,
        req: &Request,
        user_id: &str,
        passkey_id: &str,
    ) -> Result<Option<String>, ApiError> {
        if let Ok(current) = self.session(req).await {
            if current.user_id == user_id {
                self.verified(&current.id, req.now).await?;
                return Ok(None);
            }
            self.end_sessions(&current.user_id, Some(&current.id), req.now).await?;
        }
        let secret = token();
        self.db
            .execute(vec![
                sql!(
                    "DELETE FROM sessions WHERE last_seen_at <= ?1 OR created_at <= ?2",
                    req.now - IDLE,
                    req.now - ABSOLUTE
                ),
                sql!(
                    "INSERT INTO sessions (id, user_id, passkey_id, created_at, last_seen_at, verified_at)
                     VALUES (?1, ?2, ?3, ?4, ?4, ?4)",
                    hash(&secret),
                    user_id,
                    passkey_id,
                    req.now
                ),
            ])
            .await?;
        Ok(Some(self.set_cookie(Cookie::Session, &secret, ABSOLUTE)))
    }

    /// Deletes one session, or all of a user's sessions along with the codes they created to let
    /// more devices in, stops their notifications and closes their sockets.
    async fn end_sessions(&self, user_id: &str, session_id: Option<&str>, now: i64) -> Result<(), DbError> {
        let statements = match session_id {
            Some(id) => vec![
                sql!("DELETE FROM sessions WHERE id = ?1", id),
                sql!("DELETE FROM push_subscriptions WHERE session_id = ?1", id),
            ],
            None => vec![
                sql!("DELETE FROM push_subscriptions WHERE user_id = ?1", user_id),
                sql!("DELETE FROM sessions WHERE user_id = ?1", user_id),
                void_access_codes(user_id, now),
            ],
        };
        self.db.execute(statements).await?;
        self.revoke_user(user_id, session_id).await
    }

    pub(crate) async fn revoke_user(&self, user_id: &str, session_id: Option<&str>) -> Result<(), DbError> {
        let revocation = Revocation {
            machine_ids: self.accessible_machines(user_id).await?,
            user_id: Some(user_id.to_owned()),
            session_id: session_id.map(str::to_owned),
            machine_too: false,
        };
        self.live.revoke(&revocation).await;
        Ok(())
    }

    pub(crate) async fn accessible_machines(&self, user_id: &str) -> Result<Vec<String>, DbError> {
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        let rows: Vec<Id> = all(
            &self.db,
            sql!(
                "SELECT id FROM machines WHERE owner_id = ?1
                 UNION SELECT machine_id FROM grants WHERE user_id = ?1",
                user_id
            ),
        )
        .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }

    pub(crate) async fn logout(&self, req: &Request, session: &Session, everywhere: bool) -> ApiResult {
        let only = (!everywhere).then_some(session.id.as_str());
        self.end_sessions(&session.user_id, only, req.now).await?;
        self.record(req.now, Some(&session.user_id), None, "sign_out", "").await;
        Ok(Response::ok().with_cookie(self.set_cookie(Cookie::Session, "", 0)))
    }

    /// Whether anyone has registered yet, and who is signed in.
    pub(crate) async fn state(&self, req: &Request) -> ApiResult {
        #[derive(Deserialize)]
        struct Count {
            n: i64,
        }
        let user = match self.session(req).await {
            Ok(s) => json!({ "id": s.user_id, "name": s.user_name, "is_admin": s.is_admin == 1 }),
            Err(ApiError::Unauthenticated) => serde_json::Value::Null,
            Err(error) => return Err(error),
        };
        let users: Option<Count> = one(&self.db, sql!("SELECT count(*) AS n FROM users")).await?;
        Ok(Response::json(&json!({
            "setup_required": users.is_none_or(|c| c.n == 0),
            "user": user,
            "version": env!("CARGO_PKG_VERSION"),
        })))
    }

    /// Checks a browser's WebSocket upgrade for `machine_id`.
    pub async fn authorize_socket(&self, req: &Request, machine_id: &str) -> Result<Grant, ApiError> {
        if req.origin.as_deref() != Some(self.origin()) {
            return Err(ApiError::Forbidden);
        }
        let session = self.session(req).await?;
        let (role, _) = self.role_on(&session.user_id, machine_id).await?.ok_or(ApiError::NotFound)?;
        self.record(req.now, Some(&session.user_id), Some(machine_id), "open", crate::role_name(role)).await;
        Ok(Grant {
            machine_id: machine_id.to_owned(),
            user_id: session.user_id,
            session_id: session.id,
            role,
            checked_at: req.now,
        })
    }

    /// Renews a stale grant from the database. `None` means the socket must close.
    pub async fn recheck(&self, grant: &Grant, now: i64) -> Option<Grant> {
        let session = self.session_by_id(&grant.session_id, now).await.ok()??;
        let (role, _) = self.role_on(&grant.user_id, &grant.machine_id).await.ok()??;
        // A changed role takes effect on a new connection, so both sides start from a clean state.
        if role != grant.role {
            return None;
        }
        if now - session.last_seen_at >= TOUCH_EVERY {
            self.touch(&session.id, now).await.ok()?;
        }
        Some(Grant { checked_at: now, ..grant.clone() })
    }

    /// A user's role on a machine and whether they own it.
    pub(crate) async fn role_on(
        &self,
        user_id: &str,
        machine_id: &str,
    ) -> Result<Option<(Role, bool)>, DbError> {
        #[derive(Deserialize)]
        struct Access {
            owner_id: String,
            role: Option<String>,
        }
        let access: Option<Access> = one(
            &self.db,
            sql!(
                "SELECT m.owner_id, g.role FROM machines m
                 LEFT JOIN grants g ON g.machine_id = m.id AND g.user_id = ?1
                 WHERE m.id = ?2",
                user_id,
                machine_id
            ),
        )
        .await?;
        Ok(access.and_then(|access| {
            if access.owner_id == user_id {
                Some((Role::Operator, true))
            } else {
                Some((parse_role(&access.role?)?, false))
            }
        }))
    }

    /// Adds to the audit log. A failure is logged rather than failing the action it describes.
    pub(crate) async fn record(
        &self,
        now: i64,
        user_id: Option<&str>,
        machine_id: Option<&str>,
        action: &'static str,
        detail: &str,
    ) {
        const KEEP: i64 = 90 * 24 * 3600;
        // A browser opens several connections and an unstable network many more; once an hour says
        // as much and keeps the log readable.
        let quiet = if matches!(action, "open" | "connect") { 3600 } else { 0 };
        let result = self
            .db
            .execute(vec![
                sql!(
                    "INSERT INTO audit (at, user_id, machine_id, action, detail)
                     SELECT ?1, ?2, ?3, ?4, ?5 WHERE ?6 = 0 OR NOT EXISTS (
                         SELECT 1 FROM audit WHERE at > ?1 - ?6 AND action = ?4 AND detail = ?5
                         AND user_id IS ?2 AND machine_id IS ?3)",
                    now,
                    user_id,
                    machine_id,
                    action,
                    detail,
                    quiet
                ),
                sql!("DELETE FROM audit WHERE at < ?1", now - KEEP),
            ])
            .await;
        if let Err(error) = result {
            tracing::error!(%error, action, "could not write the audit log");
        }
    }
}
