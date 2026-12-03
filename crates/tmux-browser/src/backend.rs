//! Terminal session providers. A provider lists, creates and closes sessions, and says which
//! command attaches a client to one.

mod tmux;

use std::{collections::HashMap, ffi::OsString, time::Duration};

use protocol::{PresetInfo, Role, SessionInfo, TermSize};
use thiserror::Error;
use tokio::process::Command;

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

#[derive(Debug, Clone)]
pub struct Preset {
    pub name: String,
    /// Program to run in a new session, or the login shell if empty.
    pub command: Vec<String>,
}

/// Every session provider on this machine.
#[derive(Debug, Clone)]
pub struct Backends {
    pub tmux: Tmux,
    pub presets: Vec<Preset>,
}

impl Backends {
    pub fn presets(&self) -> Vec<PresetInfo> {
        self.presets
            .iter()
            .map(|preset| PresetInfo { name: preset.name.clone(), backend: "tmux".into() })
            .collect()
    }

    pub async fn list(&self) -> Result<Vec<SessionInfo>, BackendError> {
        self.tmux.list().await
    }

    pub async fn create(&self, preset: &str, name: &str) -> Result<SessionInfo, BackendError> {
        validate_name(name)?;
        let preset = self
            .presets
            .iter()
            .find(|candidate| candidate.name == preset)
            .ok_or_else(|| BackendError::Invalid("unknown preset".into()))?;
        self.tmux.create(name, &preset.command).await
    }

    pub async fn close(&self, session: &str) -> Result<(), BackendError> {
        self.tmux.close(session).await
    }

    pub async fn exists(&self, session: &str) -> bool {
        self.tmux.exists(session).await
    }

    pub async fn plan_attach(&self, session: &str, role: Role) -> Result<AttachPlan, BackendError> {
        self.tmux.plan_attach(session, role).await
    }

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
pub(crate) async fn run(mut command: Command) -> Result<String, BackendError> {
    command.kill_on_drop(true).stdin(std::process::Stdio::null());
    let output = tokio::time::timeout(COMMAND_TIMEOUT, command.output())
        .await
        .map_err(|_| BackendError::Failed("command timed out".into()))?
        .map_err(|error| BackendError::Failed(format!("could not start command: {error}")))?;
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
