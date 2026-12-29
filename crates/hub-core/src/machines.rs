use ed25519_dalek::{Signature, VerifyingKey};
use protocol::{AuthContext, MachineMessage};
use serde::Deserialize;
use serde_json::json;

use crate::{
    ApiError, CodeKind, Db, DbError, Hub, Live, Request, Response, Revocation,
    api::ApiResult,
    codes::new_code,
    db::{all, one},
    parse_role,
    session::Session,
    sql,
    util::{decode, display_name, encode, fingerprint, hash, random, token},
};

/// Proof demanded from a connecting machine. Keep it with that one socket and drop it once used.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct MachineChallenge {
    pub nonce: String,
    issued_at: i64,
}

impl MachineChallenge {
    const LIFETIME: i64 = 30;

    pub fn new(now: i64) -> Self {
        Self { nonce: token(), issued_at: now }
    }
}

fn verifying_key(encoded: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = decode(encoded)?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok().filter(|key| !key.is_weak())
}

impl<D: Db, L: Live> Hub<D, L> {
    /// Adds the calling machine to the account that created the code.
    pub(crate) async fn pair(&self, req: &Request) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            code: String,
            public_key: String,
            hostname: String,
            os_user: String,
            /// The address the person gave. Older machines compare it only after pairing.
            hub: Option<String>,
        }
        let body: Body = req.json()?;
        // Before the code is used up: the machine will sign for this address and no other.
        if body.hub.is_some_and(|hub| hub != self.origin()) {
            return Err(ApiError::Invalid(format!(
                "this hub's address is {0}; run `turtty pair {0} <code>` with the same code",
                self.origin()
            )));
        }
        let invalid = |what: &str| ApiError::Invalid(format!("invalid {what}"));
        verifying_key(&body.public_key).ok_or_else(|| invalid("public key"))?;
        let hostname = display_name(&body.hostname).ok_or_else(|| invalid("host name"))?;
        let os_user = display_name(&body.os_user).ok_or_else(|| invalid("user name"))?;
        let code = self.find_code(req, &body.code).await?;
        if code.kind != CodeKind::Pair {
            return Err(ApiError::Invalid("that code does not pair a machine; open it in a browser".into()));
        }
        let id = encode(&random::<16>());
        let changed = self
            .db
            .execute(vec![
                sql!(
                    "INSERT INTO machines (id, owner_id, name, hostname, os_user, public_key, created_at)
                     SELECT ?1, user_id, ?2, ?2, ?3, ?4, ?5 FROM codes WHERE id = ?6 AND consumed_at IS NULL",
                    &id,
                    &hostname,
                    os_user,
                    &body.public_key,
                    req.now,
                    &code.id
                ),
                code.consume(req.now),
            ])
            .await?;
        if changed != [true, true] {
            return Err(ApiError::Conflict("that code has just been used".into()));
        }
        self.record(req.now, code.user_id.as_deref(), Some(&id), "pair", &hostname).await;
        Ok(Response::json(&json!({ "machine_id": id, "hub": self.origin() })))
    }

    /// Creates a pairing code for the hub's owner, for the machine the hub itself runs on.
    /// `None` until someone has registered.
    pub async fn local_pair_code(&self, now: i64) -> Result<Option<String>, DbError> {
        let code = new_code();
        let changed = self
            .db
            .execute(vec![sql!(
                "INSERT INTO codes (id, kind, user_id, created_at, expires_at)
                 SELECT ?1, 'pair', id, ?2, ?3 FROM users WHERE is_admin = 1 ORDER BY created_at, id LIMIT 1",
                hash(&code),
                now,
                now + 60
            )])
            .await?;
        Ok((changed == [true]).then_some(code))
    }

    /// Whether anyone has registered yet.
    pub async fn has_owner(&self) -> Result<bool, DbError> {
        Ok(!self.db.query(sql!("SELECT id FROM users LIMIT 1")).await?.is_empty())
    }

    pub async fn has_machine(&self, machine_id: &str) -> Result<bool, crate::DbError> {
        let rows = self.db.query(sql!("SELECT id FROM machines WHERE id = ?1", machine_id)).await?;
        Ok(!rows.is_empty())
    }

    /// Verifies a machine's answer to `challenge` and returns the negotiated protocol version.
    /// The error text is safe to send back.
    pub async fn authenticate_machine(
        &self,
        machine_id: &str,
        challenge: MachineChallenge,
        answer: &MachineMessage,
        now: i64,
    ) -> Result<u16, &'static str> {
        #[derive(Deserialize)]
        struct Key {
            public_key: String,
        }
        let MachineMessage::Authenticate {
            machine_id: claimed,
            nonce,
            signature,
            min_version,
            max_version,
            ..
        } = answer
        else {
            return Err("expected authentication");
        };
        if claimed != machine_id || now - challenge.issued_at > MachineChallenge::LIFETIME {
            return Err("authentication failed");
        }
        let version = protocol::negotiate(*min_version, *max_version)
            .ok_or("this hub does not support the service's protocol version; update turtty")?;
        let row: Option<Key> =
            one(&self.db, sql!("SELECT public_key FROM machines WHERE id = ?1", machine_id))
                .await
                .map_err(|_| "hub database unavailable")?;
        let verified = row.and_then(|row| {
            let key = verifying_key(&row.public_key)?;
            let signature = Signature::from_slice(&decode(signature)?).ok()?;
            let context = AuthContext {
                hub: self.origin(),
                machine_id,
                version: *max_version,
                hub_nonce: &challenge.nonce,
                machine_nonce: nonce,
            };
            key.verify_strict(&context.signing_bytes()?, &signature).ok()
        });
        verified.ok_or("authentication failed")?;
        self.machine_seen(machine_id, now).await;
        self.record(now, None, Some(machine_id), "connect", "").await;
        Ok(version)
    }

    /// Records contact with a machine, on connect and on disconnect.
    pub async fn machine_seen(&self, machine_id: &str, now: i64) {
        let statement = sql!("UPDATE machines SET last_seen_at = ?1 WHERE id = ?2", now, machine_id);
        if let Err(error) = self.db.execute(vec![statement]).await {
            tracing::warn!(%error, "could not update last seen");
        }
    }

    pub(crate) async fn machines(&self, session: &Session) -> ApiResult {
        #[derive(Deserialize)]
        struct MachineRow {
            id: String,
            name: String,
            hostname: String,
            os_user: String,
            public_key: String,
            created_at: i64,
            last_seen_at: Option<i64>,
            owner_id: String,
            owner_name: String,
            role: Option<String>,
            alerts: Option<i64>,
        }
        let rows: Vec<MachineRow> = all(
            &self.db,
            sql!(
                "SELECT m.id, m.name, m.hostname, m.os_user, m.public_key, m.created_at, m.last_seen_at,
                        m.owner_id, u.name AS owner_name, g.role, a.enabled AS alerts
                 FROM machines m JOIN users u ON u.id = m.owner_id
                 LEFT JOIN grants g ON g.machine_id = m.id AND g.user_id = ?1
                 LEFT JOIN machine_alerts a ON a.machine_id = m.id AND a.user_id = ?1
                 WHERE m.owner_id = ?1 OR g.user_id IS NOT NULL
                 ORDER BY m.owner_id <> ?1, m.name COLLATE NOCASE, m.id",
                &session.user_id
            ),
        )
        .await?;
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let online = self.live.online(&ids).await;
        let machines: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(index, m)| {
                let owned = m.owner_id == session.user_id;
                let role = if owned {
                    "owner"
                } else {
                    m.role.as_deref().and_then(parse_role).map_or("viewer", crate::role_name)
                };
                json!({
                    "id": m.id, "name": m.name, "hostname": m.hostname, "os_user": m.os_user,
                    "fingerprint": fingerprint(&m.public_key), "created_at": m.created_at,
                    "last_seen_at": m.last_seen_at, "owner": m.owner_name, "role": role,
                    "alerts": m.alerts.map_or(owned, |enabled| enabled == 1),
                    "online": online.get(index).copied().unwrap_or(false),
                })
            })
            .collect();
        Ok(Response::json(&machines))
    }

    pub(crate) async fn machine_rename(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            name: String,
        }
        self.require_owner(session, id).await?;
        let name = display_name(&req.json::<Body>()?.name)
            .ok_or_else(|| ApiError::Invalid("choose a name of 1 to 64 characters".into()))?;
        self.db.execute(vec![sql!("UPDATE machines SET name = ?1 WHERE id = ?2", name, id)]).await?;
        Ok(Response::ok())
    }

    pub(crate) async fn machine_delete(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        self.require_owner(session, id).await?;
        session.require_verified(req.now)?;
        self.db.execute(vec![sql!("DELETE FROM machines WHERE id = ?1", id)]).await?;
        self.live
            .revoke(&Revocation {
                machine_ids: vec![id.to_owned()],
                user_id: None,
                session_id: None,
                machine_too: true,
            })
            .await;
        self.record(req.now, Some(&session.user_id), Some(id), "remove_machine", "").await;
        Ok(Response::ok())
    }
}
