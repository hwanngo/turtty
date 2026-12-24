use protocol::Role;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    ApiError, CodeKind, Db, Hub, Live, Request, Response, Revocation,
    api::ApiResult,
    auth::grant_statement,
    db::{all, one},
    role_name,
    session::Session,
    sql,
};

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

impl<D: Db, L: Live> Hub<D, L> {
    pub(crate) async fn require_owner(&self, session: &Session, machine_id: &str) -> Result<(), ApiError> {
        match self.role_on(&session.user_id, machine_id).await? {
            Some((_, true)) => Ok(()),
            Some((_, false)) => Err(ApiError::Forbidden),
            None => Err(ApiError::NotFound),
        }
    }

    /// Describes an invitation to whoever holds its code, before they accept.
    pub(crate) async fn invite_inspect(&self, req: &Request) -> ApiResult {
        #[derive(Deserialize)]
        struct Details {
            inviter: String,
            machine: Option<String>,
        }
        let code = self.find_code(req, &req.json::<CodeBody>()?.code).await?;
        if code.kind != CodeKind::Invite {
            return Ok(Response::json(&json!({ "kind": code.kind.name() })));
        }
        let details: Option<Details> = one(
            &self.db,
            sql!(
                "SELECT u.name AS inviter, m.name AS machine FROM codes c
                 JOIN users u ON u.id = c.user_id LEFT JOIN machines m ON m.id = c.machine_id
                 WHERE c.id = ?1",
                &code.id
            ),
        )
        .await?;
        let details = details.ok_or(ApiError::NotFound)?;
        Ok(Response::json(&json!({
            "kind": "invite", "inviter": details.inviter, "machine": details.machine,
            "role": code.role.map(role_name),
        })))
    }

    /// Accepts a machine invitation with an existing account.
    pub(crate) async fn invite_accept(&self, req: &Request, session: &Session) -> ApiResult {
        let code = self.find_code(req, &req.json::<CodeBody>()?.code).await?;
        let (CodeKind::Invite, Some(machine_id), Some(role)) = (code.kind, &code.machine_id, code.role)
        else {
            return Err(ApiError::Invalid("that code does not share a machine".into()));
        };
        if self.require_owner(session, machine_id).await.is_ok() {
            return Err(ApiError::Conflict("you own this machine; send the link to someone else".into()));
        }
        let grant = grant_statement(&code, machine_id, role_name(role), &session.user_id, req.now);
        let changed = self.db.execute(vec![grant, code.consume(req.now)]).await?;
        if changed != [true, true] {
            return Err(ApiError::Conflict("that code has just been used".into()));
        }
        // The invitation may have changed a role the user already had.
        self.revoke_user(&session.user_id, None).await?;
        self.record(req.now, Some(&session.user_id), Some(machine_id), "join", role_name(role)).await;
        Ok(Response::ok())
    }

    pub(crate) async fn members(&self, session: &Session, machine_id: &str) -> ApiResult {
        #[derive(Deserialize, Serialize)]
        struct Member {
            id: String,
            name: String,
            role: String,
            created_at: i64,
        }
        self.require_owner(session, machine_id).await?;
        let members: Vec<Member> = all(
            &self.db,
            sql!(
                "SELECT u.id, u.name, g.role, g.created_at FROM grants g JOIN users u ON u.id = g.user_id
                 WHERE g.machine_id = ?1 ORDER BY u.name COLLATE NOCASE",
                machine_id
            ),
        )
        .await?;
        Ok(Response::json(&members))
    }

    pub(crate) async fn member_update(
        &self,
        req: &Request,
        session: &Session,
        machine_id: &str,
        user_id: &str,
    ) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            role: Role,
        }
        let role = role_name(req.json::<Body>()?.role);
        self.require_owner(session, machine_id).await?;
        session.require_verified(req.now)?;
        let changed = self
            .db
            .execute(vec![sql!(
                "UPDATE grants SET role = ?1 WHERE machine_id = ?2 AND user_id = ?3",
                role,
                machine_id,
                user_id
            )])
            .await?;
        if changed != [true] {
            return Err(ApiError::NotFound);
        }
        self.revoke_member(machine_id, user_id).await;
        self.record(req.now, Some(user_id), Some(machine_id), "change_role", role).await;
        Ok(Response::ok())
    }

    /// The owner removes a member, or a member leaves.
    pub(crate) async fn member_remove(
        &self,
        req: &Request,
        session: &Session,
        machine_id: &str,
        user_id: &str,
    ) -> ApiResult {
        if user_id != session.user_id {
            self.require_owner(session, machine_id).await?;
            session.require_verified(req.now)?;
        }
        let changed = self
            .db
            .execute(vec![sql!(
                "DELETE FROM grants WHERE machine_id = ?1 AND user_id = ?2",
                machine_id,
                user_id
            )])
            .await?;
        if changed != [true] {
            return Err(ApiError::NotFound);
        }
        self.revoke_member(machine_id, user_id).await;
        self.record(req.now, Some(user_id), Some(machine_id), "leave", "").await;
        Ok(Response::ok())
    }

    async fn revoke_member(&self, machine_id: &str, user_id: &str) {
        self.live
            .revoke(&Revocation {
                machine_ids: vec![machine_id.to_owned()],
                user_id: Some(user_id.to_owned()),
                session_id: None,
                machine_too: false,
            })
            .await;
    }

    pub(crate) async fn users(&self, session: &Session) -> ApiResult {
        #[derive(Deserialize, Serialize)]
        struct User {
            id: String,
            name: String,
            is_admin: i64,
            created_at: i64,
            machines: i64,
        }
        Self::require_admin(session)?;
        let users: Vec<User> = all(
            &self.db,
            sql!(
                "SELECT id, name, is_admin, created_at,
                        (SELECT count(*) FROM machines WHERE owner_id = users.id) AS machines
                 FROM users ORDER BY created_at, id"
            ),
        )
        .await?;
        Ok(Response::json(&users))
    }

    pub(crate) async fn user_delete(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        #[derive(Deserialize)]
        struct Machine {
            id: String,
        }
        Self::require_admin(session)?;
        session.require_verified(req.now)?;
        if id == session.user_id {
            return Err(ApiError::Conflict("you cannot remove your own account".into()));
        }
        let owned: Vec<Machine> =
            all(&self.db, sql!("SELECT id FROM machines WHERE owner_id = ?1", id)).await?;
        let reachable = self.accessible_machines(id).await?;
        if self.db.execute(vec![sql!("DELETE FROM users WHERE id = ?1", id)]).await? != [true] {
            return Err(ApiError::NotFound);
        }
        let user = Some(id.to_owned());
        self.live
            .revoke(&Revocation {
                machine_ids: reachable,
                user_id: user,
                session_id: None,
                machine_too: false,
            })
            .await;
        let machine_ids = owned.into_iter().map(|m| m.id).collect();
        self.live
            .revoke(&Revocation { machine_ids, user_id: None, session_id: None, machine_too: true })
            .await;
        self.record(req.now, Some(&session.user_id), None, "remove_user", id).await;
        Ok(Response::ok())
    }

    /// Entries about the caller and the machines they own. Administrators also see account
    /// events, but not activity on other people's machines.
    pub(crate) async fn audit(&self, session: &Session) -> ApiResult {
        #[derive(Deserialize, Serialize)]
        struct Entry {
            at: i64,
            action: String,
            detail: String,
            user: Option<String>,
            machine: Option<String>,
        }
        let entries: Vec<Entry> = all(
            &self.db,
            sql!(
                "SELECT a.at, a.action, a.detail, u.name AS user, m.name AS machine FROM audit a
                 LEFT JOIN users u ON u.id = a.user_id LEFT JOIN machines m ON m.id = a.machine_id
                 WHERE a.user_id = ?1 OR m.owner_id = ?1 OR (?2 = 1 AND a.machine_id IS NULL)
                 ORDER BY a.id DESC LIMIT 200",
                &session.user_id,
                session.is_admin
            ),
        )
        .await?;
        Ok(Response::json(&entries))
    }
}
