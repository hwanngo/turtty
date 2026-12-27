use std::{
    ffi::OsString,
    time::{Duration, Instant},
};

use protocol::SessionInfo;
use serde::Deserialize;
use tokio::process::Command;

use super::{AttachCommand, AttachPlan, BackendError, run};

const ID_PREFIX: &str = "herdr:";
const START_TIMEOUT: Duration = Duration::from_secs(15);
/// `herdr session stop` waits up to 15 seconds itself.
const STOP_TIMEOUT: Duration = Duration::from_secs(20);

/// Variables that would make herdr think it runs inside one of its own panes.
pub const ENVIRONMENT: [&str; 8] = [
    "HERDR_ENV",
    "HERDR_SESSION",
    "HERDR_SOCKET_PATH",
    "HERDR_CLIENT_SOCKET_PATH",
    "HERDR_PANE_ID",
    "HERDR_TAB_ID",
    "HERDR_WORKSPACE_ID",
    "HERDR_BIN_PATH",
];

#[derive(Debug, Clone)]
pub struct Herdr {
    pub program: OsString,
    /// As in [`super::Tmux::launcher`]: attaching to a new session starts its server.
    pub launcher: Vec<OsString>,
}

#[derive(Deserialize)]
struct SessionList {
    sessions: Vec<ListedSession>,
}

#[derive(Deserialize)]
struct ListedSession {
    name: String,
    running: bool,
}

impl Herdr {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        for name in ENVIRONMENT {
            command.env_remove(name);
        }
        command
    }

    /// Running sessions. herdr also remembers stopped ones, which are not offered because their
    /// programs are gone.
    pub async fn list(&self) -> Result<Vec<SessionInfo>, BackendError> {
        let mut command = self.command();
        command.args(["session", "list", "--json"]);
        let output = run(command).await?;
        let list: SessionList = serde_json::from_str(&output)
            .map_err(|error| BackendError::Failed(format!("unexpected output from herdr: {error}")))?;
        let running = list.sessions.into_iter().filter(|s| s.running && valid_name(&s.name));
        Ok(running.map(|session| info(&session.name)).collect())
    }

    /// herdr has no detached start, so the caller runs this command in a terminal until
    /// [`Self::wait_until_running`] returns. The server it starts then lives on by itself.
    pub fn create_command(&self, name: &str) -> AttachCommand {
        let mut words = self.launcher.clone();
        words.push(self.program.clone());
        words.extend(["session", "attach", name].map(OsString::from));
        AttachCommand { program: words.remove(0), args: words }
    }

    pub async fn wait_until_running(&self, name: &str) -> Result<SessionInfo, BackendError> {
        let id = format!("{ID_PREFIX}{name}");
        let deadline = Instant::now() + START_TIMEOUT;
        while Instant::now() < deadline {
            if self.exists(&id).await.unwrap_or(false) {
                return Ok(info(name));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(BackendError::Failed("herdr did not start the session in time".into()))
    }

    pub async fn close(&self, session: &str) -> Result<(), BackendError> {
        let name = session_name(session)?;
        if !self.exists(session).await? {
            return Err(BackendError::NotFound);
        }
        let mut command = self.command();
        command.args(["session", "stop", name]);
        super::run_for(command, STOP_TIMEOUT).await.map(drop)
    }

    pub async fn exists(&self, session: &str) -> Result<bool, BackendError> {
        Ok(self.list().await?.iter().any(|s| s.id == session))
    }

    pub async fn plan_attach(&self, session: &str) -> Result<AttachPlan, BackendError> {
        let name = session_name(session)?;
        // Attaching would silently create a session that has ended.
        if !self.exists(session).await? {
            return Err(BackendError::NotFound);
        }
        let args = ["session", "attach", name].map(OsString::from).into();
        let command = AttachCommand { program: self.program.clone(), args };
        Ok(AttachPlan { command, fixed_size: None })
    }
}

fn info(name: &str) -> SessionInfo {
    SessionInfo {
        id: format!("{ID_PREFIX}{name}"),
        name: name.to_owned(),
        backend: "herdr".into(),
        created_at: None,
        attached: 0,
        bell: false,
        command: None,
        active_at: None,
    }
}

/// herdr's own rules, minus names that would read as an option.
fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.starts_with(['-', '.'])
}

fn session_name(session: &str) -> Result<&str, BackendError> {
    session.strip_prefix(ID_PREFIX).filter(|name| valid_name(name)).ok_or(BackendError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_ids_never_reach_herdr() {
        assert_eq!(session_name("herdr:my.work-1").unwrap(), "my.work-1");
        for bad in ["herdr:", "herdr:--json", "herdr:..", "herdr:a/b", "herdr:a b", "tmux:$1", "work"] {
            assert!(session_name(bad).is_err(), "{bad}");
        }
    }
}
