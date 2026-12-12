use std::{collections::HashMap, ffi::OsString, path::Path};

use protocol::{Role, SessionInfo, TermSize};
use tokio::process::Command;

use super::{AttachCommand, AttachPlan, BackendError, ClientState, run};

const ID_PREFIX: &str = "tmux:";
const SESSION_FORMAT: &str = "#{session_id} #{session_attached} #{session_created} #{session_name}";

#[derive(Debug, Clone)]
pub struct Tmux {
    pub program: OsString,
    /// Arguments placed before every tmux command, such as `-L name` for another server.
    pub server_args: Vec<OsString>,
    /// Runs `new-session`, which may start the tmux server. Under systemd this is
    /// `systemd-run --user --scope`, so that stopping the service does not kill the server.
    pub launcher: Vec<OsString>,
}

impl Default for Tmux {
    fn default() -> Self {
        Self { program: "tmux".into(), server_args: Vec::new(), launcher: Vec::new() }
    }
}

impl Tmux {
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.server_args).env_remove("TMUX");
        command
    }

    pub async fn list(&self) -> Result<Vec<SessionInfo>, BackendError> {
        let mut command = self.command();
        command.args(["list-sessions", "-F", SESSION_FORMAT]);
        match run(command).await {
            Ok(output) => Ok(output.lines().filter_map(parse_session).collect()),
            Err(BackendError::Failed(message)) if no_server(&message) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// `name` must already be validated.
    pub async fn create(
        &self,
        name: &str,
        program: &[String],
        directory: Option<&Path>,
    ) -> Result<SessionInfo, BackendError> {
        let mut command = match self.launcher.split_first() {
            Some((launcher, args)) => {
                let mut command = Command::new(launcher);
                command.args(args).arg(&self.program).args(&self.server_args).env_remove("TMUX");
                command
            }
            None => self.command(),
        };
        command.args(["-u", "new-session", "-d", "-P", "-F", SESSION_FORMAT, "-s", name]);
        if let Some(directory) = directory.map(Path::to_owned).or_else(std::env::home_dir) {
            command.arg("-c").arg(directory);
        }
        if !program.is_empty() {
            command.arg("--").args(program);
        }
        match run(command).await {
            Ok(output) => output
                .lines()
                .find_map(parse_session)
                .ok_or_else(|| BackendError::Failed("tmux did not report the new session".into())),
            Err(BackendError::Failed(message)) if message.contains("duplicate session") => {
                Err(BackendError::AlreadyExists)
            }
            Err(error) => Err(error),
        }
    }

    pub async fn close(&self, session: &str) -> Result<(), BackendError> {
        let id = tmux_id(session)?;
        if !self.exists(session).await {
            return Err(BackendError::NotFound);
        }
        let mut command = self.command();
        command.args(["kill-session", "-t", id]);
        run(command).await.map(drop)
    }

    pub async fn exists(&self, session: &str) -> bool {
        let Ok(id) = tmux_id(session) else { return false };
        let mut command = self.command();
        command.args(["has-session", "-t", id]);
        run(command).await.is_ok()
    }

    pub async fn plan_attach(&self, session: &str, role: Role) -> Result<AttachPlan, BackendError> {
        let id = tmux_id(session)?;
        if !self.exists(session).await {
            return Err(BackendError::NotFound);
        }
        let mut args = self.server_args.clone();
        args.extend(["-u", "attach-session"].map(OsString::from));
        let mut fixed_size = None;
        if role == Role::Viewer {
            // tmux ignores this client's size only while another client is attached, so its PTY
            // also has to match the window. The `read-only` flag is deliberately absent: while
            // such a client is the only one, tmux refuses `send-keys` from local scripts too. The
            // engine never forwards a viewer's input, so the flag would add nothing.
            args.extend(["-f", "ignore-size"].map(OsString::from));
            let mut command = self.command();
            let target = format!("{id}:");
            command.args([
                "display-message",
                "-p",
                "-t",
                &target,
                "#{window_width} #{window_height} #{status}",
            ]);
            fixed_size = parse_size(run(command).await?.trim());
        }
        args.extend(["-t", id].map(OsString::from));
        Ok(AttachPlan { command: AttachCommand { program: self.program.clone(), args }, fixed_size })
    }

    pub async fn clients(&self) -> HashMap<u32, ClientState> {
        let mut command = self.command();
        command.args([
            "list-clients",
            "-F",
            "#{client_pid} #{session_id} #{window_width} #{window_height} #{status}",
        ]);
        let output = run(command).await.unwrap_or_default();
        output.lines().filter_map(parse_client).collect()
    }
}

/// Only IDs of the form `$3` are accepted: tmux matches names by prefix, so a name could hit the
/// wrong session.
fn tmux_id(session: &str) -> Result<&str, BackendError> {
    session
        .strip_prefix(ID_PREFIX)
        .filter(|id| {
            id.strip_prefix('$')
                .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        })
        .ok_or(BackendError::NotFound)
}

fn no_server(message: &str) -> bool {
    message.contains("no server running") || message.contains("error connecting to")
}

fn parse_session(line: &str) -> Option<SessionInfo> {
    let mut fields = line.splitn(4, ' ');
    let id = fields.next().filter(|id| id.starts_with('$'))?;
    let attached = fields.next()?.parse().ok()?;
    let created_at = fields.next()?.parse().ok();
    let name = fields.next()?.to_owned();
    Some(SessionInfo { id: format!("{ID_PREFIX}{id}"), name, backend: "tmux".into(), created_at, attached })
}

/// Parses `width height status`, adding the status lines that sit outside the window.
fn parse_size(text: &str) -> Option<TermSize> {
    let mut fields = text.split(' ');
    let cols = fields.next()?.parse().ok()?;
    let rows: u16 = fields.next()?.parse().ok()?;
    let status = match fields.next()? {
        "off" => 0,
        "on" => 1,
        lines => lines.parse().ok()?,
    };
    Some(TermSize { cols, rows: rows.saturating_add(status) })
}

fn parse_client(line: &str) -> Option<(u32, ClientState)> {
    let mut fields = line.splitn(3, ' ');
    let pid = fields.next()?.parse().ok()?;
    let session = format!("{ID_PREFIX}{}", fields.next()?);
    let size = parse_size(fields.next()?)?;
    Some((pid, ClientState { session, size }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numeric_ids_reach_tmux() {
        assert_eq!(tmux_id("tmux:$12").unwrap(), "$12");
        for bad in ["work", "tmux:work", "tmux:$", "tmux:$1;kill-server", "tmux:=work", "$1", ""] {
            assert!(tmux_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_tmux_output() {
        let session = parse_session("$3 2 1700000000 my session").unwrap();
        assert_eq!(
            (session.id.as_str(), session.name.as_str(), session.attached),
            ("tmux:$3", "my session", 2)
        );
        assert_eq!(parse_size("80 23 on"), Some(TermSize { cols: 80, rows: 24 }));
        assert_eq!(parse_size("80 23 off"), Some(TermSize { cols: 80, rows: 23 }));
        assert_eq!(parse_size("80 22 2"), Some(TermSize { cols: 80, rows: 24 }));
        assert_eq!(parse_session("garbage"), None);
    }
}
