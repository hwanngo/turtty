use std::{collections::HashMap, ffi::OsString, path::Path};

use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};
use protocol::{Role, SessionInfo, TermSize, WindowInfo};
use tokio::process::Command;

use super::{AttachCommand, AttachPlan, BackendError, ClientState, RungWindow, run};

const ID_PREFIX: &str = "tmux:";
/// Versions look like `tmux 3.5a`. Others, such as `tmux master`, are assumed to be new.
fn too_old(version: &str) -> bool {
    let number = version.trim_start_matches(|c: char| !c.is_ascii_digit());
    let mut parts = number.split(|c: char| !c.is_ascii_digit()).map_while(|part| part.parse::<u32>().ok());
    parts.next().is_some_and(|major| (major, parts.next().unwrap_or(0)) < (3, 2))
}

/// tmux numbers sessions from `$0` again after its server restarts, so an ID also carries the
/// creation time. Otherwise an old browser tab could open an unrelated session.
///
/// Only the name may contain spaces, so it comes last. `session_alerts` lists windows such as `1!,2#`,
/// where `!` is a bell.
const SESSION_FORMAT: &str = "#{session_id}@#{session_created} #{session_attached} #{window_activity} \
     #{session_alerts} #{s/ /_/:pane_current_command} #{session_name}";

/// Where `turtty notify` leaves its words: an option of the session, which every service that serves
/// it reads along with the bells. The value is `<unique>.<text in base64url>`.
const NOTICE: &str = "@turtty_notice";
/// Characters of a notice that are kept.
const MAX_NOTICE: usize = 300;

/// Lines of history that are read, and bytes that are kept of them.
const HISTORY_LINES: &str = "-50000";
const MAX_HISTORY: usize = 2 * 1024 * 1024;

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
        // `-u` because a service often runs without a locale, and tmux would then mangle names.
        command.args(&self.server_args).arg("-u").env_remove("TMUX");
        command
    }

    /// What `tmux -V` says, or why this tmux cannot be used.
    pub async fn version(&self) -> Result<String, BackendError> {
        let mut command = Command::new(&self.program);
        command.arg("-V");
        let version = run(command).await?.trim().to_owned();
        if too_old(&version) {
            return Err(BackendError::Failed(format!("{version} is too old, turtty needs 3.2 or later")));
        }
        Ok(version)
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
                command.args(args).arg(&self.program).args(&self.server_args).arg("-u").env_remove("TMUX");
                command
            }
            None => self.command(),
        };
        command.args(["new-session", "-d", "-P", "-F", SESSION_FORMAT, "-s", name]);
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

    /// The windows with a bell nobody has looked at since. A window that some client shows is not
    /// among them, whether or not anybody sits in front of that client.
    pub async fn rung(&self) -> Result<Vec<RungWindow>, BackendError> {
        let mut command = self.command();
        command.args([
            "list-windows",
            "-a",
            "-F",
            "#{window_bell_flag} #{session_id}@#{session_created} #{window_id} #{session_name}",
            ";",
            "list-sessions",
            "-F",
            &format!("notice #{{session_id}}@#{{session_created}} #{{{NOTICE}}} #{{session_name}}"),
        ]);
        match run(command).await {
            Ok(output) => Ok(output.lines().filter_map(parse_rung).collect()),
            Err(BackendError::Failed(message)) if no_server(&message) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Leaves `text` for the services, in the session called `session` or else the one this process
    /// runs in.
    pub async fn notify(&self, session: Option<&str>, text: &str) -> Result<(), BackendError> {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text: String = text.chars().filter(|c| !c.is_control()).take(MAX_NOTICE).collect();
        if text.is_empty() {
            return Err(BackendError::Invalid("there is nothing to say".into()));
        }
        let (mut command, target) = match (session, std::env::var_os("TMUX_PANE")) {
            (Some(name), _) => {
                let sessions = self.list().await?;
                let id = sessions.iter().find(|s| s.name == name).ok_or(BackendError::NotFound)?;
                (self.command(), tmux_id(&id.id)?.into())
            }
            (None, Some(pane)) => {
                let mut command = Command::new(&self.program);
                command.arg("-u");
                (command, pane)
            }
            (None, None) => {
                return Err(BackendError::Invalid(
                    "run this inside tmux, or name a session with --session".into(),
                ));
            }
        };
        let mut unique = [0; 6];
        getrandom::fill(&mut unique).map_err(|error| BackendError::Failed(error.to_string()))?;
        let encode = |bytes: &[u8]| BASE64_URL_SAFE_NO_PAD.encode(bytes);
        let value = format!("{}.{}", encode(&unique), encode(text.as_bytes()));
        command.args(["set-option", "-t"]).arg(target).args([NOTICE, &value]);
        run(command).await.map(drop)
    }

    /// `name` must already be validated.
    pub async fn rename(&self, session: &str, name: &str) -> Result<(), BackendError> {
        let id = self.existing(session).await?;
        let mut command = self.command();
        command.args(["rename-session", "-t", id, "--", name]);
        match run(command).await {
            Err(BackendError::Failed(message)) if message.contains("duplicate session") => {
                Err(BackendError::AlreadyExists)
            }
            result => result.map(drop),
        }
    }

    pub async fn windows(&self, session: &str) -> Result<Vec<WindowInfo>, BackendError> {
        let id = self.existing(session).await?;
        let mut command = self.command();
        command.args([
            "list-windows",
            "-t",
            id,
            "-F",
            "#{window_id} #{window_index} #{window_active} #{window_bell_flag} #{window_name}",
        ]);
        Ok(run(command).await?.lines().filter_map(parse_window).collect())
    }

    /// `window` is an ID, `next` or `previous`.
    pub async fn select_window(&self, session: &str, window: &str) -> Result<(), BackendError> {
        let id = self.existing(session).await?;
        let mut command = self.command();
        match window {
            "next" => command.args(["next-window", "-t", id]),
            "previous" => command.args(["previous-window", "-t", id]),
            _ if window.strip_prefix('@').is_some_and(is_number) => {
                command.args(["select-window", "-t", &format!("{id}:{window}")])
            }
            _ => return Err(BackendError::NotFound),
        };
        match run(command).await {
            // There is only one.
            Err(BackendError::Failed(message))
                if message.contains("no next window") || message.contains("no previous window") =>
            {
                Ok(())
            }
            Err(BackendError::Failed(message)) if message.contains("can't find window") => {
                Err(BackendError::NotFound)
            }
            result => result.map(drop),
        }
    }

    /// The text of the current pane with its history, without colours. Wrapped lines are joined.
    pub async fn history(&self, session: &str) -> Result<String, BackendError> {
        let id = self.existing(session).await?;
        let mut command = self.command();
        command.args(["capture-pane", "-p", "-J", "-S", HISTORY_LINES, "-t", &format!("{id}:")]);
        Ok(tidy(&run(command).await?))
    }

    async fn existing<'a>(&self, session: &'a str) -> Result<&'a str, BackendError> {
        let id = tmux_id(session)?;
        if self.exists(session).await? { Ok(id) } else { Err(BackendError::NotFound) }
    }

    pub async fn close(&self, session: &str) -> Result<(), BackendError> {
        let id = self.existing(session).await?;
        let mut command = self.command();
        command.args(["kill-session", "-t", id]);
        run(command).await.map(drop)
    }

    pub async fn exists(&self, session: &str) -> Result<bool, BackendError> {
        Ok(self.list().await?.iter().any(|s| s.id == session))
    }

    pub async fn plan_attach(&self, session: &str, role: Role) -> Result<AttachPlan, BackendError> {
        let id = self.existing(session).await?;
        let mut args = self.server_args.clone();
        // `-E`, or tmux would replace the session's `SSH_AUTH_SOCK`, `DISPLAY` and the like with the
        // service's own.
        args.extend(["-u", "attach-session", "-E"].map(OsString::from));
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
            "#{client_pid} #{session_id}@#{session_created} #{window_width} #{window_height} #{status}",
        ]);
        let output = run(command).await.unwrap_or_default();
        output.lines().filter_map(parse_client).collect()
    }
}

/// Extracts `$3` from `tmux:$3@1700000000`. Names are refused: tmux matches them by prefix, so one
/// could hit the wrong session.
fn tmux_id(session: &str) -> Result<&str, BackendError> {
    session
        .strip_prefix(ID_PREFIX)
        .and_then(|id| id.split_once('@'))
        .filter(|(id, created)| id.strip_prefix('$').is_some_and(is_number) && is_number(created))
        .map(|(id, _)| id)
        .ok_or(BackendError::NotFound)
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn no_server(message: &str) -> bool {
    message.contains("no server running") || message.contains("error connecting to")
}

fn parse_session(line: &str) -> Option<SessionInfo> {
    let mut fields = line.splitn(6, ' ');
    let id = fields.next().filter(|id| id.starts_with('$'))?;
    let created_at = id.split_once('@')?.1.parse().ok();
    let attached = fields.next()?.parse().ok()?;
    let active_at = fields.next()?.parse().ok();
    let bell = fields.next()?.contains('!');
    let command = Some(fields.next()?.to_owned()).filter(|command| !command.is_empty());
    let name = fields.next()?.to_owned();
    Some(SessionInfo {
        id: format!("{ID_PREFIX}{id}"),
        name,
        backend: "tmux".into(),
        created_at,
        attached,
        bell,
        command,
        active_at,
    })
}

fn parse_rung(line: &str) -> Option<RungWindow> {
    let (kind, rest) = line.split_once(' ')?;
    let mut fields = rest.splitn(3, ' ');
    let session = format!("{ID_PREFIX}{}", fields.next()?);
    let (window, name) = (fields.next()?.to_owned(), fields.next()?.to_owned());
    let text = match kind {
        "1" => None,
        // Empty in sessions without one.
        "notice" => {
            let text = BASE64_URL_SAFE_NO_PAD.decode(window.split_once('.')?.1).ok()?;
            Some(String::from_utf8(text).ok()?)
        }
        _ => return None,
    };
    Some(RungWindow { session, window, name, text })
}

fn parse_window(line: &str) -> Option<WindowInfo> {
    let mut fields = line.splitn(5, ' ');
    Some(WindowInfo {
        id: fields.next().filter(|id| id.starts_with('@'))?.to_owned(),
        index: fields.next()?.parse().ok()?,
        active: fields.next()? == "1",
        bell: fields.next()? == "1",
        name: fields.next()?.to_owned(),
    })
}

/// Drops the blanks at the end of lines and of the text, and what is too long at its start.
fn tidy(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let mut text = lines.join("\n");
    if text.len() > MAX_HISTORY {
        let cut = text.ceil_char_boundary(text.len() - MAX_HISTORY);
        let line = text[cut..].find('\n').map_or(cut, |end| cut + end + 1);
        text.drain(..line);
    }
    text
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
    fn old_versions_are_recognised() {
        for good in ["tmux 3.2", "tmux 3.2a", "tmux 3.10", "tmux 4", "tmux next-3.6", "tmux master", ""] {
            assert!(!too_old(good), "{good}");
        }
        for bad in ["tmux 3.1c", "tmux 2.9a", "tmux 3"] {
            assert!(too_old(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_missing_program_is_named() {
        let tmux = Tmux { program: "no-such-tmux".into(), ..Tmux::default() };
        let error = tmux.list().await.unwrap_err().to_string();
        assert!(error.contains("could not start no-such-tmux"), "{error}");
    }

    #[test]
    fn only_numeric_ids_reach_tmux() {
        assert_eq!(tmux_id("tmux:$12@1700000000").unwrap(), "$12");
        for bad in
            ["work", "tmux:work", "tmux:$@1", "tmux:$1", "tmux:$1;kill-server@1", "tmux:=work@1", "$1@1", ""]
        {
            assert!(tmux_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_tmux_output() {
        let session = parse_session("$3@1700000000 2 1700000009 0#,1!# vim my: session").unwrap();
        assert_eq!(
            (session.id.as_str(), session.name.as_str(), session.attached),
            ("tmux:$3@1700000000", "my: session", 2)
        );
        assert_eq!(session.created_at, Some(1_700_000_000));
        assert_eq!(
            (session.bell, session.command.as_deref(), session.active_at),
            (true, Some("vim"), Some(1_700_000_009))
        );
        let quiet = parse_session("$3@1700000000 0 1700000009   a").unwrap();
        assert_eq!((quiet.bell, quiet.command, quiet.name.as_str()), (false, None, "a"));
        assert_eq!(parse_size("80 23 on"), Some(TermSize { cols: 80, rows: 24 }));
        assert_eq!(parse_size("80 23 off"), Some(TermSize { cols: 80, rows: 23 }));
        assert_eq!(parse_size("80 22 2"), Some(TermSize { cols: 80, rows: 24 }));
        assert_eq!(parse_session("garbage"), None);
        let rung = parse_rung("1 $3@1700000000 @7 my: session").unwrap();
        assert_eq!(
            (rung.session.as_str(), rung.window.as_str(), rung.name.as_str()),
            ("tmux:$3@1700000000", "@7", "my: session")
        );
        assert_eq!(parse_rung("0 $3@1700000000 @7 quiet"), None);
        let notice = parse_rung("notice $3@1700000000 abc.eG9uZyBy4buTaQ my: session").unwrap();
        assert_eq!((notice.text.as_deref(), notice.name.as_str()), (Some("xong rồi"), "my: session"));
        assert_eq!(parse_rung("notice $3@1700000000  my: session"), None);
        let window = parse_window("@7 2 1 0 my window").unwrap();
        assert_eq!((window.id.as_str(), window.index, window.name.as_str()), ("@7", 2, "my window"));
        assert_eq!((window.active, window.bell), (true, false));
    }

    #[test]
    fn history_is_trimmed_and_keeps_its_end() {
        assert_eq!(tidy("a  \n\n  b \n\n  \n"), "a\n\n  b");
        assert_eq!(tidy("\n"), "");
        let long = "é line\n".repeat(MAX_HISTORY / 4);
        let kept = tidy(&long);
        assert!(kept.len() <= MAX_HISTORY && kept.starts_with("é line\n") && kept.ends_with("é line"));
    }
}
