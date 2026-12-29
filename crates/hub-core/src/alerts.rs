//! Tells people that a session rang while they were not looking.

use protocol::Bell;
use serde::Deserialize;
use serde_json::json;

use crate::{
    ApiError, Db, DbError, Hub, Live, Request, Response,
    api::ApiResult,
    db::{all, one},
    session::Session,
    sql,
    util::hash,
    webpush::{PushRequest, Recipient, ServerKey, is_push_service},
};

/// Browsers one person can register. The one unused the longest makes room.
const MAX_BROWSERS: i64 = 10;
/// A Worker may make only 50 requests of its own per event, on Cloudflare's free plan.
const MAX_RECIPIENTS: i64 = 40;
/// A machine shared by somebody else must not be able to keep a phone ringing.
const BELLS_PER_HOUR: i64 = 30;
/// Seconds a push service keeps a message for a device that is off.
const KEEP_FOR: i64 = 4 * 3600;
const MAX_SESSION_ID: usize = 200;
const MAX_NAME: usize = 100;
/// Push services take messages of at least 4 KiB.
const MAX_WORDS: usize = 300;

fn printable(text: &str, most: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(most).collect()
}

impl<D: Db, L: Live> Hub<D, L> {
    async fn server_key(&self) -> Result<ServerKey, DbError> {
        #[derive(Deserialize)]
        struct Key {
            value: String,
        }
        let find = || one::<Key>(&self.db, sql!("SELECT value FROM hub_keys WHERE name = 'push'"));
        let stored = match find().await? {
            Some(stored) => Some(stored),
            None => {
                // Whoever is first decides.
                let insert = sql!(
                    "INSERT INTO hub_keys (name, value) VALUES ('push', ?1) ON CONFLICT (name) DO NOTHING",
                    ServerKey::generate().secret()
                );
                self.db.execute(vec![insert]).await?;
                find().await?
            }
        };
        stored
            .and_then(|key| ServerKey::parse(&key.value))
            .ok_or_else(|| DbError("the push key is unreadable".into()))
    }

    /// What a browser needs to subscribe.
    pub(crate) async fn push_key(&self) -> ApiResult {
        Ok(Response::json(&json!({ "public_key": self.server_key().await?.public() })))
    }

    /// Registers the calling browser. Repeating it ties the subscription to the current sign-in.
    pub(crate) async fn push_subscribe(&self, req: &Request, session: &Session) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            endpoint: String,
            public_key: String,
            auth: String,
        }
        let body: Body = req.json()?;
        if !is_push_service(&body.endpoint) {
            return Err(ApiError::Invalid("this browser's push service is not supported".into()));
        }
        if Recipient::parse(&body.public_key, &body.auth).is_none() {
            return Err(ApiError::Invalid("malformed request".into()));
        }
        let id = hash(&body.endpoint);
        let known = self
            .db
            .query(sql!(
                "SELECT id FROM push_subscriptions WHERE id = ?1 AND user_id = ?2",
                &id,
                &session.user_id
            ))
            .await?;
        // The sign-in may have ended since this request was let in.
        let changed = self
            .db
            .execute(vec![
                sql!(
                    "INSERT INTO push_subscriptions
                         (id, user_id, passkey_id, session_id, endpoint, public_key, auth, seen_at)
                     SELECT ?1, user_id, passkey_id, id, ?3, ?4, ?5, ?6 FROM sessions WHERE id = ?2
                     ON CONFLICT (id) DO UPDATE SET
                         user_id = excluded.user_id, passkey_id = excluded.passkey_id,
                         session_id = excluded.session_id, public_key = excluded.public_key,
                         auth = excluded.auth, seen_at = excluded.seen_at",
                    &id,
                    &session.id,
                    &body.endpoint,
                    &body.public_key,
                    &body.auth,
                    req.now
                ),
                sql!(
                    "DELETE FROM push_subscriptions WHERE user_id = ?1 AND id NOT IN (
                         SELECT id FROM push_subscriptions WHERE user_id = ?1
                         ORDER BY seen_at DESC, id = ?2 DESC LIMIT ?3)",
                    &session.user_id,
                    &id,
                    MAX_BROWSERS
                ),
            ])
            .await?;
        if changed.first() != Some(&true) {
            return Err(ApiError::Unauthenticated);
        }
        if known.is_empty() {
            self.record(req.now, Some(&session.user_id), None, "enable_push", "").await;
        }
        Ok(Response::ok())
    }

    pub(crate) async fn push_unsubscribe(&self, req: &Request, session: &Session) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            endpoint: String,
        }
        let delete = sql!(
            "DELETE FROM push_subscriptions WHERE id = ?1 AND user_id = ?2",
            hash(&req.json::<Body>()?.endpoint),
            &session.user_id
        );
        self.db.execute(vec![delete]).await?;
        Ok(Response::ok())
    }

    /// Chooses whether the caller hears of bells on a machine they can reach.
    pub(crate) async fn machine_alerts(&self, req: &Request, session: &Session, id: &str) -> ApiResult {
        #[derive(Deserialize)]
        struct Body {
            enabled: bool,
        }
        let Body { enabled } = req.json()?;
        self.role_on(&session.user_id, id).await?.ok_or(ApiError::NotFound)?;
        let set = sql!(
            "INSERT INTO machine_alerts (machine_id, user_id, enabled) VALUES (?1, ?2, ?3)
             ON CONFLICT (machine_id, user_id) DO UPDATE SET enabled = excluded.enabled",
            id,
            &session.user_id,
            i64::from(enabled)
        );
        self.db.execute(vec![set]).await?;
        Ok(Response::ok())
    }

    /// Passes on a bell from an authenticated machine to everyone who wants to know and is not
    /// already looking. Failures are only logged, because nobody waits for an answer.
    pub async fn ring(&self, machine_id: &str, bell: &Bell, now: i64) {
        if let Err(error) = self.try_ring(machine_id, bell, now).await {
            tracing::error!(%error, "could not send notifications");
        }
    }

    async fn try_ring(&self, machine_id: &str, bell: &Bell, now: i64) -> Result<(), DbError> {
        #[derive(Deserialize)]
        struct Row {
            id: String,
            user_id: String,
            endpoint: String,
            public_key: String,
            auth: String,
            machine: String,
        }
        if bell.session.is_empty() || bell.session.len() > MAX_SESSION_ID {
            return Ok(());
        }
        let mut rows: Vec<Row> = all(
            &self.db,
            sql!(
                "SELECT p.id, p.user_id, p.endpoint, p.public_key, p.auth, m.name AS machine
                 FROM push_subscriptions p JOIN machines m ON m.id = ?1
                 LEFT JOIN grants g ON g.machine_id = m.id AND g.user_id = p.user_id
                 LEFT JOIN machine_alerts a ON a.machine_id = m.id AND a.user_id = p.user_id
                 WHERE CASE WHEN m.owner_id = p.user_id THEN coalesce(a.enabled, 1)
                            WHEN g.user_id IS NOT NULL THEN coalesce(a.enabled, 0)
                            ELSE 0 END = 1
                 ORDER BY m.owner_id <> p.user_id, p.seen_at DESC LIMIT ?2",
                machine_id,
                MAX_RECIPIENTS
            ),
        )
        .await?;
        rows.retain(|row| !bell.seen_by.contains(&row.user_id));
        let Some(machine) = rows.first().map(|row| row.machine.clone()) else { return Ok(()) };
        if !self.count_bell(machine_id, now).await? {
            tracing::info!(machine = machine_id, "too many bells this hour");
            return Ok(());
        }

        let name = printable(&bell.name, MAX_NAME);
        let words = bell.text.as_deref().map(|text| printable(text, MAX_WORDS));
        let (title, body) = match words.filter(|words| !words.is_empty()) {
            Some(words) => (format!("{name} · {machine}"), words),
            None => (name, machine),
        };
        let message = json!({
            "machine": machine_id, "session": bell.session, "title": title, "body": body, "at": now,
        });
        let message = message.to_string();
        // Until it is delivered, a newer bell of the same session replaces this one.
        let mut topic = hash(&format!("{machine_id} {}", bell.session));
        topic.truncate(32);
        let key = self.server_key().await?;
        let (ids, requests): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .filter_map(|row| {
                let body = Recipient::parse(&row.public_key, &row.auth)?.encrypt(message.as_bytes());
                let headers = vec![
                    ("authorization", key.authorization(&row.endpoint, self.origin(), now)?),
                    ("content-encoding", "aes128gcm".into()),
                    ("content-type", "application/octet-stream".into()),
                    ("ttl", KEEP_FOR.to_string()),
                    ("topic", topic.clone()),
                    ("urgency", "high".into()),
                ];
                Some((row.id, PushRequest { url: row.endpoint, headers, body }))
            })
            .unzip();
        let answers = self.live.push(requests).await;
        tracing::debug!(machine = machine_id, ?answers, "sent notifications");
        let mut gone = Vec::new();
        for (id, answer) in ids.into_iter().zip(answers) {
            match answer {
                Some(200..=299) => {}
                Some(404 | 410) => gone.push(sql!("DELETE FROM push_subscriptions WHERE id = ?1", id)),
                Some(status) => tracing::warn!(status, "a push service refused a notification"),
                None => tracing::warn!("a push service could not be reached"),
            }
        }
        if !gone.is_empty() {
            self.db.execute(gone).await?;
        }
        Ok(())
    }

    /// Returns false once the machine has used up this hour's allowance.
    async fn count_bell(&self, machine_id: &str, now: i64) -> Result<bool, DbError> {
        let count = sql!(
            "INSERT INTO bells (machine_id, window_start, count) VALUES (?1, ?2, 1)
             ON CONFLICT (machine_id) DO UPDATE SET
                 count = CASE WHEN window_start <= ?3 THEN 1 ELSE count + 1 END,
                 window_start = CASE WHEN window_start <= ?3 THEN ?2 ELSE window_start END
             WHERE window_start <= ?3 OR count < ?4",
            machine_id,
            now,
            now - 3600,
            BELLS_PER_HOUR
        );
        Ok(self.db.execute(vec![count]).await? == [true])
    }
}
