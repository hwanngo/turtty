//! Commands a person keeps to type them with one press.

use serde::{Deserialize, Serialize};

use crate::{
    ApiError, Db, Hub, Live, Request, Response,
    api::ApiResult,
    db::all,
    session::Session,
    sql,
    util::{display_name, token},
};

/// How many one person can keep.
const MAX_COMMANDS: i64 = 100;
const MAX_TEXT: usize = 2000;

#[derive(Deserialize)]
struct Body {
    name: String,
    text: String,
    enter: bool,
}

impl Body {
    fn read(req: &Request) -> Result<Self, ApiError> {
        let Self { name, text, enter } = req.json()?;
        let name = display_name(&name)
            .ok_or_else(|| ApiError::Invalid("choose a name of 1 to 64 characters".into()))?;
        let printable = |c: char| !c.is_control() || matches!(c, '\n' | '\t');
        if text.trim().is_empty() || text.chars().count() > MAX_TEXT || !text.chars().all(printable) {
            return Err(ApiError::Invalid("a command has 1 to 2000 printable characters".into()));
        }
        Ok(Self { name, text, enter })
    }
}

impl<D: Db, L: Live> Hub<D, L> {
    pub(crate) async fn commands(&self, session: &Session) -> ApiResult {
        #[derive(Serialize, Deserialize)]
        struct Row {
            id: String,
            name: String,
            text: String,
            enter: i64,
        }
        let rows: Vec<Row> = all(
            &self.db,
            sql!(
                "SELECT id, name, text, enter FROM commands WHERE user_id = ?1 ORDER BY saved_at, id",
                &session.user_id
            ),
        )
        .await?;
        Ok(Response::json(&rows))
    }

    pub(crate) async fn command_create(&self, req: &Request, session: &Session) -> ApiResult {
        let Body { name, text, enter } = Body::read(req)?;
        let insert = sql!(
            "INSERT INTO commands (id, user_id, name, text, enter, saved_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE (SELECT count(*) FROM commands WHERE user_id = ?2) < ?7",
            token(),
            &session.user_id,
            name,
            text,
            i64::from(enter),
            req.now,
            MAX_COMMANDS
        );
        if self.db.execute(vec![insert]).await? != [true] {
            return Err(ApiError::Conflict("you can keep 100 commands; remove one first".into()));
        }
        Ok(Response::ok())
    }

    pub(crate) async fn command_update(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        let Body { name, text, enter } = Body::read(req)?;
        let update = sql!(
            "UPDATE commands SET name = ?3, text = ?4, enter = ?5 WHERE id = ?1 AND user_id = ?2",
            id,
            &session.user_id,
            name,
            text,
            i64::from(enter)
        );
        if self.db.execute(vec![update]).await? != [true] {
            return Err(ApiError::NotFound);
        }
        Ok(Response::ok())
    }

    pub(crate) async fn command_delete(&self, session: &Session, id: &str) -> ApiResult {
        let delete = sql!("DELETE FROM commands WHERE id = ?1 AND user_id = ?2", id, &session.user_id);
        self.db.execute(vec![delete]).await?;
        Ok(Response::ok())
    }
}
