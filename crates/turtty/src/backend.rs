//! Terminal session providers. A provider lists, creates and closes sessions, and says which
//! command attaches a client to one.

mod herdr;
mod tmux;

use std::{collections::HashMap, ffi::OsString, path::PathBuf, time::Duration};

use protocol::{PresetInfo, Role, SessionInfo, TermSize};
use thiserror::Error;
use tokio::process::Command;

pub use herdr::{ENVIRONMENT as HERDR_ENVIRONMENT, Herdr};
pub use tmux::Tmux;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("session not found")]
    NotFound,
    #[error("a session with that name already exists")]
    AlreadyExists,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Failed(String),
}

/// The process that attaches a terminal to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachCommand {
    pub program: OsString,
    pub args: Vec<OsString>,
}

/// What the engine needs to start a client.
#[derive(Debug, Clone)]
pub struct AttachPlan {
    pub command: AttachCommand,
    /// Set when the client must follow the session's own size rather than the browser's.
    pub fixed_size: Option<TermSize>,
}

/// Where an attached client currently is, keyed by client process ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientState {
    pub session: String,
    pub size: TermSize,
}

/// A window that rang the bell and has not been looked at since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RungWindow {
    pub session: String,
    pub window: String,
    /// The session's name.
    pub name: String,
    /// The words of `turtty notify`, which counts as a bell of a window of its own.
    pub text: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Preset {
    pub name: String,
    pub kind: PresetKind,
}

#[derive(Debug, Clone)]
pub enum PresetKind {
    /// A tmux session running this program, or the login shell if empty.
    Tmux { command: Vec<String>, directory: Option<PathBuf> },
    /// A native herdr session.
    Herdr,
}

/// Every session provider on this machine.
#[derive(Debug, Clone)]
pub struct Backends {
    pub tmux: Tmux,
    /// Set when a preset uses herdr or the configuration names its program.
    pub herdr: Option<Herdr>,
    pub presets: Vec<Preset>,
}

impl Backends {
    pub fn presets(&self) -> Vec<PresetInfo> {
        self.presets
            .iter()
            .map(|preset| {
                let backend = match preset.kind {
                    PresetKind::Tmux { .. } => "tmux",
                    PresetKind::Herdr => "herdr",
                };
                PresetInfo { name: preset.name.clone(), backend: backend.into() }
            })
            .collect()
    }

    fn herdr_for(&self, session: &str) -> Option<&Herdr> {
        self.herdr.as_ref().filter(|_| session.starts_with("herdr:"))
    }

    /// herdr does not report bells.
    pub async fn rung(&self) -> Result<Vec<RungWindow>, BackendError> {
        self.tmux.rung().await
    }

    pub async fn list(&self) -> Result<Vec<SessionInfo>, BackendError> {
        let Some(herdr) = &self.herdr else { return self.tmux.list().await };
        let (tmux, herdr) = tokio::join!(self.tmux.list(), herdr.list());
        // One broken provider must not hide the other's sessions.
        match (tmux, herdr) {
            (Ok(mut sessions), Ok(more)) => {
                sessions.extend(more);
                Ok(sessions)
            }
            (Ok(sessions), Err(error)) | (Err(error), Ok(sessions)) => {
                tracing::warn!(%error, "one session provider is unavailable");
                Ok(sessions)
            }
            (Err(error), Err(_)) => Err(error),
        }
    }

    pub async fn create(&self, preset: &str, name: &str) -> Result<SessionInfo, BackendError> {
        validate_name(name)?;
        let preset = self
            .presets
            .iter()
            .find(|candidate| candidate.name == preset)
            .ok_or_else(|| BackendError::Invalid("unknown preset".into()))?;
        match &preset.kind {
            PresetKind::Tmux { command, directory } => {
                self.tmux.create(name, command, directory.as_deref()).await
            }
            PresetKind::Herdr => {
                let herdr = self.herdr.as_ref().ok_or_else(|| BackendError::Failed("herdr is off".into()))?;
                if herdr.exists(&format!("herdr:{name}")).await? {
                    return Err(BackendError::AlreadyExists);
                }
                let _client = crate::pty::Background::spawn(&herdr.create_command(name))
                    .map_err(|error| BackendError::Failed(format!("could not start herdr: {error}")))?;
                herdr.wait_until_running(name).await
            }
        }
    }

    pub async fn close(&self, session: &str) -> Result<(), BackendError> {
        match self.herdr_for(session) {
            Some(herdr) => herdr.close(session).await,
            None => self.tmux.close(session).await,
        }
    }

    /// Only for tmux, like everything about windows and history.
    pub async fn rename(&self, session: &str, name: &str) -> Result<(), BackendError> {
        validate_name(name)?;
        self.tmux.rename(session, name).await
    }

    /// An error means that nobody knows, not that the session has ended.
    pub async fn exists(&self, session: &str) -> Result<bool, BackendError> {
        match self.herdr_for(session) {
            Some(herdr) => herdr.exists(session).await,
            None => self.tmux.exists(session).await,
        }
    }

    pub async fn plan_attach(&self, session: &str, role: Role) -> Result<AttachPlan, BackendError> {
        match self.herdr_for(session) {
            Some(herdr) => herdr.plan_attach(session).await,
            None => self.tmux.plan_attach(session, role).await,
        }
    }

    /// Only tmux reports its clients.
    pub async fn clients(&self) -> HashMap<u32, ClientState> {
        self.tmux.clients().await
    }
}

pub(crate) fn validate_name(name: &str) -> Result<(), BackendError> {
    let valid = (1..=64).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !name.starts_with('-');
    if valid {
        Ok(())
    } else {
        Err(BackendError::Invalid(
            "names use 1 to 64 letters, digits, '-' or '_', and do not start with '-'".into(),
        ))
    }
}

/// Runs a helper command, returning standard output or its error text.
pub(crate) async fn run(command: Command) -> Result<String, BackendError> {
    run_for(command, COMMAND_TIMEOUT).await
}

async fn run_for(mut command: Command, limit: Duration) -> Result<String, BackendError> {
    command.kill_on_drop(true).stdin(std::process::Stdio::null());
    let program = command.as_std().get_program().to_string_lossy().into_owned();
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| BackendError::Failed("command timed out".into()))?
        .map_err(|error| BackendError::Failed(format!("could not start {program}: {error}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(BackendError::Failed(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_restricted() {
        for good in ["work", "a_b-3", &"x".repeat(64)] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        for bad in ["", "-t", "a.b", "a:b", "a b", "é", "$1", &"x".repeat(65)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }
}
