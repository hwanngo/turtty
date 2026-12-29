use protocol::Role;
use serde::Deserialize;
use serde_json::json;

use crate::{
    ApiError, Db, DbError, Hub, Live, Request, Response, Statement,
    api::{ApiResult, client_key},
    db::one,
    role_name,
    session::Session,
    sql,
    util::{hash, random},
};

/// No 0/O or 1/I/L, so codes survive being read aloud or typed on a phone.
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789@";

/// Generous, because behind a proxy everyone may share one allowance.
const SIGN_INS_PER_MINUTE: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeKind {
    /// Creates the first owner, or recovers their account.
    Setup,
    /// Adds a passkey to the account that created it.
    Device,
    /// Creates an account, joins a shared machine, or both.
    Invite,
    /// Adds a machine to the account that created it.
    Pair,
}

impl CodeKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Setup => "setup",
            Self::Device => "device",
            Self::Invite => "invite",
            Self::Pair => "pair",
        }
    }

    fn lifetime(self) -> i64 {
        match self {
            Self::Setup => 3600,
            Self::Device | Self::Pair => 600,
            Self::Invite => 3 * 24 * 3600,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Code {
    pub id: String,
    pub kind: CodeKind,
    pub user_id: Option<String>,
    pub machine_id: Option<String>,
    pub role: Option<Role>,
}

impl Code {
    /// Marks the code used. Include it last in the batch whose other statements check
    /// `EXISTS (... consumed_at IS NULL ...)`, so that only one of two racing requests succeeds.
    pub fn consume(&self, now: i64) -> Statement {
        sql!("UPDATE codes SET consumed_at = ?1 WHERE id = ?2 AND consumed_at IS NULL", now, &self.id)
    }
}

/// Voids the unused codes and invitations a stolen browser could have left behind to return with.
pub(crate) fn void_access_codes(user_id: &str, now: i64) -> Statement {
    sql!(
        "UPDATE codes SET consumed_at = ?1
         WHERE user_id = ?2 AND consumed_at IS NULL",
        now,
        user_id
    )
}

/// Attempts count for a minute. Those from the future are from when the clock was wrong, and would
/// otherwise count until then; clocks of Workers may differ a little.
fn forget_attempts(now: i64) -> Statement {
    sql!("DELETE FROM attempts WHERE window_start <= ?1 OR window_start > ?2", now - 60, now + 60)
}

/// 130 bits in groups of five letters.
pub(crate) fn new_code() -> String {
    // '@' would be awkward to type; rejection sampling keeps the other 31 letters uniform.
    let mut letters = String::new();
    while letters.len() < 27 {
        for byte in random::<32>() {
            let letter = ALPHABET[usize::from(byte & 31)];
            if letter != b'@' && letters.len() < 27 {
                letters.push(char::from(letter));
            }
        }
    }
    letters
}

/// Accepts what people actually type: lower case, spaces and dashes.
fn normalize(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect()
}

/// A setup code for the person who runs the hub, with the statement that stores it.
pub fn new_setup_code(now: i64) -> (String, Statement) {
    let code = new_code();
    let statement = setup_statement(&code, now, now + CodeKind::Setup.lifetime());
    (code, statement)
}

fn setup_statement(code: &str, now: i64, expires_at: i64) -> Statement {
    sql!(
        "INSERT INTO codes (id, kind, created_at, expires_at) VALUES (?1, 'setup', ?2, ?3)
         ON CONFLICT (id) DO NOTHING",
        hash(&normalize(code)),
        now,
        expires_at
    )
}

impl<D: Db, L: Live> Hub<D, L> {
    /// Accepts a setup code configured outside the database (the Worker's `SETUP_CODE` secret).
    /// It works once: a consumed code stays recorded.
    pub async fn allow_setup_code(&self, code: &str, now: i64) -> Result<(), DbError> {
        if normalize(code).len() < 20 {
            return Err(DbError("SETUP_CODE must have at least 20 letters or digits".into()));
        }
        self.db.execute(vec![setup_statement(code, now, i64::MAX >> 12)]).await.map(drop)
    }

    /// Finds an unused, unexpired code, counting failures against the client.
    pub(crate) async fn find_code(&self, req: &Request, code: &str) -> Result<Code, ApiError> {
        self.find_code_by_id(req, &hash(&normalize(code))).await
    }

    pub(crate) async fn find_code_by_id(&self, req: &Request, id: &str) -> Result<Code, ApiError> {
        self.check_attempts(req).await?;
        let found: Option<Code> = one(
            &self.db,
            sql!(
                "SELECT id, kind, user_id, machine_id, role FROM codes
                 WHERE id = ?1 AND consumed_at IS NULL AND expires_at > ?2",
                id,
                req.now
            ),
        )
        .await?;
        if found.is_none() {
            self.count_failure(req).await?;
        }
        found.ok_or_else(|| ApiError::Invalid("that code is wrong, used or expired".into()))
    }

    async fn check_attempts(&self, req: &Request) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Attempts {
            count: i64,
        }
        let attempts: Option<Attempts> = one(
            &self.db,
            sql!(
                "SELECT count FROM attempts WHERE key = ?1 AND window_start > ?2 AND window_start <= ?3",
                client_key(&req.client),
                req.now - 60,
                req.now + 60
            ),
        )
        .await?;
        if attempts.is_some_and(|a| a.count >= 10) { Err(ApiError::RateLimited) } else { Ok(()) }
    }

    async fn count_failure(&self, req: &Request) -> Result<(), DbError> {
        self.db
            .execute(vec![
                forget_attempts(req.now),
                sql!(
                    "INSERT INTO attempts (key, window_start, count) VALUES (?1, ?2, 1)
                     ON CONFLICT (key) DO UPDATE SET count = count + 1",
                    client_key(&req.client),
                    req.now
                ),
            ])
            .await
            .map(drop)
    }

    /// Counts a sign-in against the client. Once over the limit, nothing more is written.
    pub(crate) async fn limit_sign_ins(&self, req: &Request) -> Result<(), ApiError> {
        let changed = self
            .db
            .execute(vec![
                forget_attempts(req.now),
                sql!(
                    "INSERT INTO attempts (key, window_start, count) VALUES (?1, ?2, 1)
                     ON CONFLICT (key) DO UPDATE SET count = count + 1 WHERE count < ?3",
                    format!("sign-in {}", client_key(&req.client)),
                    req.now,
                    SIGN_INS_PER_MINUTE
                ),
            ])
            .await?;
        if changed.last() == Some(&true) { Ok(()) } else { Err(ApiError::RateLimited) }
    }

    pub(crate) async fn code_create(&self, req: &Request, session: &Session) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            kind: CodeKind,
            machine_id: Option<String>,
            role: Option<Role>,
        }
        let body: Body = req.json()?;
        session.require_verified(req.now)?;
        let (machine_id, role) = match (body.kind, body.machine_id, body.role) {
            (CodeKind::Setup, ..) => return Err(ApiError::Forbidden),
            (CodeKind::Invite, Some(machine_id), Some(role)) => {
                self.require_owner(session, &machine_id).await?;
                (Some(machine_id), Some(role))
            }
            // An invitation without a machine only creates an account.
            (CodeKind::Invite, None, None) => {
                Self::require_admin(session)?;
                (None, None)
            }
            (CodeKind::Device | CodeKind::Pair, None, None) => (None, None),
            _ => return Err(ApiError::Invalid("choose both a machine and a role".into())),
        };
        let code = new_code();
        let expires_at = req.now + body.kind.lifetime();
        // The session may have been ended, and its codes voided, since this request was let in.
        let changed = self
            .db
            .execute(vec![
                sql!("DELETE FROM codes WHERE expires_at <= ?1", req.now),
                sql!(
                    "INSERT INTO codes (id, kind, user_id, machine_id, role, created_at, expires_at)
                     SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
                     WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?8)",
                    hash(&code),
                    body.kind.name(),
                    &session.user_id,
                    machine_id.as_ref(),
                    role.map(role_name),
                    req.now,
                    expires_at,
                    &session.id
                ),
            ])
            .await?;
        if changed.last() != Some(&true) {
            return Err(ApiError::Unauthenticated);
        }
        self.record(req.now, Some(&session.user_id), machine_id.as_deref(), "create_code", body.kind.name())
            .await;
        Ok(Response::json(&json!({ "code": code, "expires_at": expires_at })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_long_and_forgiving_to_type() {
        let code = new_code();
        assert_eq!(code.len(), 27);
        assert_eq!(normalize(&code), code);
        assert_eq!(normalize(" abcde-fghjk "), "ABCDEFGHJK");
        assert_ne!(code, new_code());
    }
}
