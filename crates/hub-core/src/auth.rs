use serde::{Deserialize, Serialize};
use serde_json::json;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Uuid,
};
use webauthn_rs_proto::{AllowCredentials, ResidentKeyRequirement};

use crate::{
    ApiError, CodeKind, Db, Hub, Live, Request, Response,
    api::ApiResult,
    codes::Code,
    db::{all, one},
    role_name,
    session::{Cookie, Session},
    sql,
    util::{decode, display_name, encode, hash, token},
};

const LIFETIME: i64 = 5 * 60;

/// What a registration will do once the browser returns a passkey.
#[derive(Serialize, Deserialize)]
struct Registration {
    state: PasskeyRegistration,
    /// Not the code itself, which would still work for whoever reads the database.
    code_id: String,
    user_id: Uuid,
    /// Set when the account does not exist yet.
    new_user: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Login {
    state: DiscoverableAuthentication,
    /// The session to confirm, instead of signing in.
    verify: Option<String>,
}

#[derive(Deserialize)]
struct UserRow {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct CredentialRow {
    credential: String,
}

fn parse_passkey(row: &CredentialRow) -> Result<Passkey, ApiError> {
    serde_json::from_str(&row.credential).map_err(|e| crate::DbError(format!("stored passkey: {e}")).into())
}

fn passkey_id(passkey: &Passkey) -> String {
    encode(passkey.cred_id().as_ref())
}

impl<D: Db, L: Live> Hub<D, L> {
    pub(crate) async fn register_start(&self, req: &Request) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            code: String,
            name: Option<String>,
        }
        let body: Body = req.json()?;
        let code = self.find_code(req, &body.code).await?;
        let existing: Option<UserRow> = match code.kind {
            // With an owner already present, a setup code recovers that account.
            CodeKind::Setup => {
                one(
                    &self.db,
                    sql!("SELECT id, name FROM users WHERE is_admin = 1 ORDER BY created_at, id LIMIT 1"),
                )
                .await?
            }
            CodeKind::Device => {
                one(&self.db, sql!("SELECT id, name FROM users WHERE id = ?1", code.user_id.as_ref())).await?
            }
            CodeKind::Invite => None,
            CodeKind::Pair => {
                return Err(ApiError::Invalid("that code pairs a machine; use it with `turtty pair`".into()));
            }
        };
        let (user_id, name, new_user) = match existing {
            Some(user) => {
                let id = Uuid::parse_str(&user.id).map_err(|e| crate::DbError(e.to_string()))?;
                (id, user.name, None)
            }
            None => {
                let name = body
                    .name
                    .as_deref()
                    .and_then(display_name)
                    .ok_or_else(|| ApiError::Invalid("choose a name of 1 to 64 characters".into()))?;
                self.require_free_name(&name).await?;
                (Uuid::from_bytes(crate::util::random()), name.clone(), Some(name))
            }
        };
        let rows: Vec<CredentialRow> =
            all(&self.db, sql!("SELECT credential FROM passkeys WHERE user_id = ?1", user_id.to_string()))
                .await?;
        let known =
            rows.iter().map(|r| parse_passkey(r).map(|p| p.cred_id().clone())).collect::<Result<_, _>>()?;
        let (mut options, state) =
            self.webauthn.start_passkey_registration(user_id, &name, &name, Some(known))?;
        // Sign-in asks for no user name, so the authenticator has to remember the account.
        if let Some(selection) = options.public_key.authenticator_selection.as_mut() {
            selection.resident_key = Some(ResidentKeyRequirement::Required);
            selection.require_resident_key = true;
        }
        let registration = Registration { state, code_id: code.id, user_id, new_user };
        let cookie = self.start_ceremony(req, "register", &registration).await?;
        Ok(Response::json(&options).with_cookie(cookie))
    }

    pub(crate) async fn register_finish(&self, req: &Request) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            credential: RegisterPublicKeyCredential,
            passkey_name: Option<String>,
        }
        let body: Body = req.json()?;
        let registration: Registration = self.finish_ceremony(req, "register").await?;
        let passkey = self.webauthn.finish_passkey_registration(&body.credential, &registration.state)?;
        let code = self.find_code_by_id(req, &registration.code_id).await?;
        let user_id = registration.user_id.to_string();
        let id = passkey_id(&passkey);
        let name = body.passkey_name.as_deref().and_then(display_name).unwrap_or_else(|| "Passkey".into());

        let mut statements = Vec::new();
        if let Some(name) = &registration.new_user {
            let is_admin = i64::from(code.kind == CodeKind::Setup);
            statements.push(sql!(
                "INSERT INTO users (id, name, is_admin, created_at)
                 SELECT ?1, ?2, ?3, ?4
                 WHERE EXISTS (SELECT 1 FROM codes WHERE id = ?5 AND consumed_at IS NULL)
                   AND (?3 = 0 OR NOT EXISTS (SELECT 1 FROM users WHERE is_admin = 1))",
                &user_id,
                name,
                is_admin,
                req.now,
                &code.id
            ));
        }
        let passkey_statement = statements.len();
        statements.push(sql!(
            "INSERT INTO passkeys (id, user_id, name, credential, created_at)
             SELECT ?1, id, ?2, ?3, ?4 FROM users
             WHERE id = ?5 AND EXISTS (SELECT 1 FROM codes WHERE id = ?6 AND consumed_at IS NULL)",
            &id,
            name,
            serde_json::to_string(&passkey).map_err(|e| crate::DbError(e.to_string()))?,
            req.now,
            &user_id,
            &code.id
        ));
        if let (Some(machine_id), Some(role)) = (&code.machine_id, code.role) {
            statements.push(grant_statement(&code, machine_id, role_name(role), &user_id, req.now));
        }
        if code.kind == CodeKind::Setup {
            // After a recovery, nothing issued before it may lead back into the account. For a new
            // owner this only voids other setup codes. The passkey exists only if `code` was unused.
            statements.push(sql!(
                "UPDATE codes SET consumed_at = ?1
                 WHERE (kind = 'setup' OR user_id = ?2) AND id <> ?3 AND consumed_at IS NULL
                   AND EXISTS (SELECT 1 FROM passkeys WHERE id = ?4)",
                req.now,
                &user_id,
                &code.id,
                &id
            ));
            for delete in [
                sql!(
                    "DELETE FROM sessions
                     WHERE user_id = ?1 AND EXISTS (SELECT 1 FROM passkeys WHERE id = ?2)",
                    &user_id,
                    &id
                ),
                sql!(
                    "DELETE FROM push_subscriptions
                     WHERE user_id = ?1 AND EXISTS (SELECT 1 FROM passkeys WHERE id = ?2)",
                    &user_id,
                    &id
                ),
            ] {
                statements.push(delete);
            }
        }
        statements.push(code.consume(req.now));
        let changed = self.db.execute(statements).await?;
        if changed.last() != Some(&true) || changed.get(passkey_statement) != Some(&true) {
            return Err(ApiError::Conflict("that code has just been used".into()));
        }

        if code.kind == CodeKind::Setup && registration.new_user.is_none() {
            self.revoke_user(&user_id, None).await?;
            self.record(req.now, Some(&user_id), None, "recover", "").await;
        }
        self.record(req.now, Some(&user_id), None, "add_passkey", code.kind.name()).await;
        self.signed_in(req, &user_id, &id).await
    }

    pub(crate) async fn login_start(&self, req: &Request) -> ApiResult {
        #[derive(Default, Deserialize)]
        struct Body {
            /// Confirms who is signed in, instead of signing anyone in.
            #[serde(default)]
            verify: bool,
        }
        #[derive(Deserialize)]
        struct Id {
            id: String,
        }
        let body: Body = if req.body.is_empty() { Body::default() } else { req.json()? };
        self.limit_sign_ins(req).await?;
        let (mut options, state) = self.webauthn.start_discoverable_authentication()?;
        // The library assumes autofill; ours is an ordinary button.
        options.mediation = None;
        let mut verify = None;
        if body.verify {
            let session = self.session(req).await?;
            let own: Vec<Id> =
                all(&self.db, sql!("SELECT id FROM passkeys WHERE user_id = ?1", &session.user_id)).await?;
            // Only a help for the browser's dialog; `login_finish` decides.
            options.public_key.allow_credentials = own
                .iter()
                .filter_map(|passkey| decode(&passkey.id))
                .map(|id| AllowCredentials { type_: "public-key".into(), id, transports: None })
                .collect();
            verify = Some(session.id);
        }
        let cookie = self.start_ceremony(req, "login", &Login { state, verify }).await?;
        Ok(Response::json(&options).with_cookie(cookie))
    }

    pub(crate) async fn login_finish(&self, req: &Request) -> ApiResult {
        let credential: PublicKeyCredential = req.json()?;
        let Login { state, verify } = self.finish_ceremony(req, "login").await?;
        let verified = match verify {
            Some(id) => match self.session(req).await {
                Ok(session) if session.id == id => Some(session),
                Ok(_) => return Err(ApiError::WrongAccount),
                Err(error) => return Err(error),
            },
            None => None,
        };
        let (user_id, id) = match &verified {
            // An authenticator that was told which passkeys to use may leave out the user.
            Some(session) => (session.user_id.clone(), encode(credential.get_credential_id())),
            None => {
                let (user, id) = self.webauthn.identify_discoverable_authentication(&credential)?;
                (user.to_string(), encode(id))
            }
        };
        let row: Option<CredentialRow> = one(
            &self.db,
            sql!("SELECT credential FROM passkeys WHERE id = ?1 AND user_id = ?2", &id, &user_id),
        )
        .await?;
        let mut passkey = match row {
            Some(row) => parse_passkey(&row)?,
            None if verified.is_some() => return Err(ApiError::WrongAccount),
            None => return Err(ApiError::Invalid("this hub does not know that passkey".into())),
        };
        let result = self.webauthn.finish_discoverable_authentication_v2(&credential, state, &passkey)?;
        passkey.update_credential(&result);
        self.db
            .execute(vec![sql!(
                "UPDATE passkeys SET credential = ?1, last_used_at = ?2 WHERE id = ?3",
                serde_json::to_string(&passkey).map_err(|e| crate::DbError(e.to_string()))?,
                req.now,
                &id
            )])
            .await?;
        if let Some(session) = &verified
            && !self.verified(&session.id, req.now).await?
        {
            return Err(ApiError::Unauthenticated);
        }
        self.record(req.now, Some(&user_id), None, "sign_in", "").await;
        if verified.is_some() {
            return Ok(Response::ok().with_cookie(self.set_cookie(Cookie::Ceremony, "", 0)));
        }
        self.signed_in(req, &user_id, &id).await
    }

    async fn signed_in(&self, req: &Request, user_id: &str, passkey_id: &str) -> ApiResult {
        let mut response = Response::ok().with_cookie(self.set_cookie(Cookie::Ceremony, "", 0));
        response.set_cookies.extend(self.sign_in(req, user_id, passkey_id).await?);
        Ok(response)
    }

    async fn require_free_name(&self, name: &str) -> Result<(), ApiError> {
        let taken: Option<UserRow> =
            one(&self.db, sql!("SELECT id, name FROM users WHERE name = ?1", name)).await?;
        match taken {
            Some(_) => Err(ApiError::Conflict("that name is taken".into())),
            None => Ok(()),
        }
    }

    async fn start_ceremony(
        &self,
        req: &Request,
        kind: &'static str,
        state: &impl Serialize,
    ) -> Result<String, ApiError> {
        let secret = token();
        let state = serde_json::to_string(state).map_err(|e| crate::DbError(e.to_string()))?;
        self.db
            .execute(vec![
                sql!("DELETE FROM ceremonies WHERE expires_at <= ?1", req.now),
                sql!(
                    "INSERT INTO ceremonies (id, kind, state, expires_at) VALUES (?1, ?2, ?3, ?4)",
                    hash(&secret),
                    kind,
                    state,
                    req.now + LIFETIME
                ),
            ])
            .await?;
        Ok(self.set_cookie(Cookie::Ceremony, &secret, LIFETIME))
    }

    /// Takes the ceremony out of the database, so each challenge is answered at most once.
    async fn finish_ceremony<T: for<'de> Deserialize<'de>>(
        &self,
        req: &Request,
        kind: &'static str,
    ) -> Result<T, ApiError> {
        #[derive(Deserialize)]
        struct State {
            state: String,
        }
        let expired = || ApiError::Invalid("that took too long; try again".into());
        let secret = req.cookie(self.cookie_name(Cookie::Ceremony)).ok_or_else(expired)?;
        let row: Option<State> = one(
            &self.db,
            sql!(
                "DELETE FROM ceremonies WHERE id = ?1 AND kind = ?2 AND expires_at > ?3 RETURNING state",
                hash(secret),
                kind,
                req.now
            ),
        )
        .await?;
        // One started before an upgrade may look different.
        serde_json::from_str(&row.ok_or_else(expired)?.state).map_err(|_| expired())
    }

    pub(crate) async fn account(&self, session: &Session) -> ApiResult {
        #[derive(Deserialize, Serialize)]
        struct PasskeyRow {
            id: String,
            name: String,
            created_at: i64,
            last_used_at: Option<i64>,
        }
        let passkeys: Vec<PasskeyRow> = all(
            &self.db,
            sql!(
                "SELECT id, name, created_at, last_used_at FROM passkeys WHERE user_id = ?1 ORDER BY created_at",
                &session.user_id
            ),
        )
        .await?;
        Ok(Response::json(&json!({ "passkeys": passkeys, "current_passkey": session.passkey_id })))
    }

    pub(crate) async fn passkey_delete(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        session.require_verified(req.now)?;
        let changed = self
            .db
            .execute(vec![
                // As `void_access_codes`, but only if the passkey can go. So it has to come first.
                sql!(
                    "UPDATE codes SET consumed_at = ?1
                     WHERE user_id = ?2 AND consumed_at IS NULL
                       AND EXISTS (SELECT 1 FROM passkeys WHERE id = ?3 AND user_id = ?2)
                       AND (SELECT count(*) FROM passkeys WHERE user_id = ?2) > 1",
                    req.now,
                    &session.user_id,
                    id
                ),
                sql!(
                    "DELETE FROM passkeys WHERE id = ?1 AND user_id = ?2
                     AND (SELECT count(*) FROM passkeys WHERE user_id = ?2) > 1",
                    id,
                    &session.user_id
                ),
            ])
            .await?;
        if changed.last() != Some(&true) {
            return Err(ApiError::Conflict("keep at least one passkey, or you could not sign in".into()));
        }
        // Its sessions went with it. Other sockets reconnect on their own.
        self.revoke_user(&session.user_id, None).await?;
        self.record(req.now, Some(&session.user_id), None, "remove_passkey", "").await;
        Ok(Response::ok())
    }
}

/// Grants `user_id` the role an invitation carries, while the invitation is still unused.
pub(crate) fn grant_statement(
    code: &Code,
    machine_id: &str,
    role: &str,
    user_id: &str,
    now: i64,
) -> crate::Statement {
    sql!(
        "INSERT INTO grants (machine_id, user_id, role, created_at)
         SELECT m.id, ?2, ?3, ?4 FROM machines m
         WHERE m.id = ?1 AND m.owner_id <> ?2
           AND EXISTS (SELECT 1 FROM codes WHERE id = ?5 AND consumed_at IS NULL)
         ON CONFLICT (machine_id, user_id) DO UPDATE SET role = excluded.role",
        machine_id,
        user_id,
        role,
        now,
        &code.id
    )
}
