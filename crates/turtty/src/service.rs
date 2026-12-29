//! Runs turtty in the background for the current user: with launchd on macOS, systemd on Linux.

use std::{
    ffi::OsString,
    fs::File,
    io,
    os::{
        fd::AsFd,
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use thiserror::Error;

/// The option of `turtty serve` that leaves out this machine's sessions.
pub const HUB_ONLY: &str = "--hub-only";
const LABEL: &str = "dev.turtty";
const UNIT: &str = "turtty.service";
/// Log files on macOS are kept below this size. The one before is kept as well.
const LOG_SIZE: u64 = 10 << 20;

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("{0} is not supported; start `turtty agent` or `turtty serve` in your own way")]
    Unsupported(&'static str),
    #[error("cannot find your home directory")]
    NoHome,
    #[error("the service is not installed; run `turtty service install`")]
    NotInstalled,
    #[error(
        "the installed service runs a hub, which would go offline. {0}. To replace it anyway, add --replace"
    )]
    RunsHub(&'static str),
    #[error("{0:?} cannot be part of a service, because it is not plain text")]
    Unprintable(OsString),
    #[error("{path}: {source}")]
    File { path: PathBuf, source: io::Error },
    #[error("cannot run {0}: {1}")]
    Missing(&'static str, io::Error),
    #[error("`{command}` failed: {output}")]
    Failed { command: String, output: String },
    #[error(
        "the service does not stay up; {0} says why. It is tried again until you run `turtty service uninstall`"
    )]
    Down(String),
}

type Result<T> = std::result::Result<T, ServiceError>;

/// What the service runs, and with which environment.
struct Job {
    /// The program and its arguments.
    command: Vec<String>,
    environment: Vec<(&'static str, String)>,
}

#[derive(Clone, Copy)]
enum Manager {
    Launchd,
    Systemd,
}

/// The current user's service, which may not be installed yet.
pub struct Service {
    manager: Manager,
    home: PathBuf,
}

impl Service {
    pub fn new() -> Result<Self> {
        let manager = match std::env::consts::OS {
            "macos" => Manager::Launchd,
            "linux" => Manager::Systemd,
            other => return Err(ServiceError::Unsupported(other)),
        };
        Ok(Self { manager, home: std::env::home_dir().ok_or(ServiceError::NoHome)? })
    }

    /// Where the service is described.
    fn file(&self) -> PathBuf {
        match self.manager {
            Manager::Launchd => self.home.join(format!("Library/LaunchAgents/{LABEL}.plist")),
            Manager::Systemd => std::env::var_os("XDG_CONFIG_HOME")
                .filter(|dir| !dir.is_empty())
                .map_or_else(|| self.home.join(".config"), PathBuf::from)
                .join("systemd/user")
                .join(UNIT),
        }
    }

    fn log(&self) -> PathBuf {
        self.home.join("Library/Logs/turtty.log")
    }

    /// How to read the service's log.
    pub fn log_hint(&self) -> String {
        match self.manager {
            Manager::Launchd => self.log().display().to_string(),
            Manager::Systemd => format!("`journalctl --user -u {UNIT}`"),
        }
    }

    pub fn is_installed(&self) -> bool {
        self.file().exists()
    }

    /// Whether the installed service was given exactly this argument.
    fn runs(&self, argument: &str) -> bool {
        let written = match self.manager {
            Manager::Launchd => format!("<string>{argument}</string>"),
            Manager::Systemd => format!(" \"{argument}\""),
        };
        std::fs::read_to_string(self.file()).is_ok_and(|description| description.contains(&written))
    }

    /// There is one service, so installing `agent` would take a hub offline that it runs now.
    pub fn require_no_hub(&self) -> Result<()> {
        if self.runs(HUB_ONLY) {
            return Err(ServiceError::RunsHub(
                "To offer this machine's sessions as well, repeat `turtty service install serve ...` without \
                 --hub-only",
            ));
        }
        if self.runs("serve") {
            return Err(ServiceError::RunsHub(
                "It also serves this machine's sessions to every other hub it is paired with; after pairing, \
                 run `turtty service restart`",
            ));
        }
        Ok(())
    }

    /// What to do once this machine is paired with another hub.
    pub fn after_pairing(&self) -> &'static str {
        if self.runs(HUB_ONLY) {
            "The installed service only runs a hub. To offer this machine's sessions, repeat \
             `turtty service install serve ...` without --hub-only."
        } else if self.is_installed() {
            "Now run `turtty service restart`."
        } else {
            "Now run `turtty service install agent`."
        }
    }

    /// Starts `turtty` with `arguments` now and at every login, in place of an earlier
    /// installation. Returns the program it runs.
    pub fn install(&self, arguments: Vec<OsString>) -> Result<PathBuf> {
        let program = self.program()?;
        let mut command = vec![text(program.clone().into())?];
        for argument in arguments {
            command.push(text(argument)?);
        }
        let default = |name| match name {
            "LANG" => Some(if matches!(self.manager, Manager::Launchd) { "en_US.UTF-8" } else { "C.UTF-8" }),
            _ => None,
        };
        let mut environment = Vec::new();
        // Everything is found the same way as in the shell that installs.
        for name in ["HOME", "PATH", "LANG", "TURTTY_LOG", "TMUX_TMPDIR", "XDG_CONFIG_HOME"] {
            if let Some(value) = std::env::var_os(name).or_else(|| default(name).map(Into::into)) {
                environment.push((name, text(value)?));
            }
        }
        let job = Job { command, environment };
        let file = self.file();
        let content = match self.manager {
            Manager::Launchd => {
                create_parent(&self.log())?;
                launchd_plist(&job, &text(self.log().into())?)
            }
            Manager::Systemd => systemd_unit(&job),
        };
        create_parent(&file)?;
        std::fs::write(&file, content).map_err(at(&file))?;
        self.start()?;
        Ok(program)
    }

    /// Starts the installed service, or starts it again.
    pub fn restart(&self) -> Result<()> {
        if !self.is_installed() {
            return Err(ServiceError::NotInstalled);
        }
        self.start()
    }

    /// Stops the service and forgets it. The program and its data stay.
    pub fn uninstall(&self) -> Result<()> {
        let file = self.file();
        if !file.exists() {
            return Err(ServiceError::NotInstalled);
        }
        match self.manager {
            // Fails if it is not loaded, which is the goal.
            Manager::Launchd => drop(run("launchctl", &["bootout", &target()])),
            Manager::Systemd => drop(run("systemctl", &["--user", "disable", "--now", UNIT])?),
        }
        std::fs::remove_file(&file).map_err(at(&file))?;
        if matches!(self.manager, Manager::Systemd) {
            run("systemctl", &["--user", "daemon-reload"])?;
        }
        Ok(())
    }

    /// Whether the service ends when its user logs out.
    pub fn stops_at_logout(&self) -> bool {
        let user = nix::unistd::geteuid().to_string();
        matches!(self.manager, Manager::Systemd)
            && run("loginctl", &["show-user", &user, "--property=Linger", "--value"])
                .map_or(true, |linger| linger.trim() != "yes")
    }

    fn start(&self) -> Result<()> {
        match self.manager {
            Manager::Launchd => {
                let (domain, file) = (domain(), text(self.file().into())?);
                let _ = run("launchctl", &["bootout", &target()]);
                // `bootout` returns before the old service is gone.
                let mut attempts = 0;
                while let Err(error) = run("launchctl", &["bootstrap", &domain, &file]) {
                    attempts += 1;
                    if attempts == 10 {
                        return Err(error);
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            Manager::Systemd => {
                run("systemctl", &["--user", "daemon-reload"])?;
                run("systemctl", &["--user", "enable", UNIT])?;
                run("systemctl", &["--user", "restart", UNIT])?;
            }
        }
        // Mistakes such as a port in use show within a moment.
        std::thread::sleep(Duration::from_secs(2));
        if self.is_running() { Ok(()) } else { Err(ServiceError::Down(self.log_hint())) }
    }

    fn is_running(&self) -> bool {
        match self.manager {
            Manager::Launchd => run("launchctl", &["print", &target()])
                .is_ok_and(|state| state.lines().any(|line| line.trim() == "state = running")),
            Manager::Systemd => run("systemctl", &["--user", "is-active", UNIT]).is_ok(),
        }
    }

    /// Where the service finds this program. A program on the `PATH` is used where it is, so that a
    /// package manager can upgrade it. Any other, such as a fresh download, is copied to
    /// `~/.local/bin`.
    fn program(&self) -> Result<PathBuf> {
        let current = std::env::current_exe().map_err(at("turtty"))?;
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(installed) = on_path(&current, std::env::split_paths(&path)) {
            return Ok(installed);
        }
        let program = self.home.join(".local/bin/turtty");
        if same_file(&current, &program) {
            return Ok(program);
        }
        create_parent(&program)?;
        // A rename replaces the file even while the old version is running.
        let new = program.with_extension("new");
        std::fs::copy(&current, &new).map_err(at(&new))?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).map_err(at(&new))?;
        std::fs::rename(&new, &program).map_err(at(&program))?;
        Ok(program)
    }
}

/// Keeps the log of the launchd service from growing without limit, as nothing else on macOS does.
/// Does nothing if this process writes elsewhere.
pub async fn limit_log() {
    let Ok(service) = Service::new() else { return };
    let mut hourly = tokio::time::interval(Duration::from_secs(3600));
    while matches!(service.manager, Manager::Launchd) && writes_to(&service.log()) {
        hourly.tick().await;
        if let Err(error) = rotate(&service.log(), LOG_SIZE) {
            tracing::warn!(%error, "could not shorten the log");
        }
    }
}

fn writes_to(log: &Path) -> bool {
    let own = io::stderr().as_fd().try_clone_to_owned().and_then(|error| File::from(error).metadata());
    matches!((own, log.metadata()), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Moves a log's contents rather than the file, which launchd keeps open. It appends, so the next
/// line lands at the new end.
fn rotate(log: &Path, limit: u64) -> io::Result<()> {
    if log.metadata()?.len() > limit {
        std::fs::copy(log, log.with_extension("old.log"))?;
        File::options().write(true).open(log)?.set_len(0)?;
    }
    Ok(())
}

/// The name by which `program` is found, which stays the same when a package manager puts a link to
/// another version there.
fn on_path(program: &Path, mut folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    folders.find_map(|folder| {
        let candidate = folder.join("turtty");
        (folder.is_absolute() && same_file(program, &candidate)).then_some(candidate)
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn text(value: OsString) -> Result<String> {
    match value.into_string() {
        Ok(text) if !text.contains(char::is_control) => Ok(text),
        Ok(text) => Err(ServiceError::Unprintable(text.into())),
        Err(value) => Err(ServiceError::Unprintable(value)),
    }
}

fn at(path: impl Into<PathBuf>) -> impl FnOnce(io::Error) -> ServiceError {
    let path = path.into();
    move |source| ServiceError::File { path, source }
}

fn create_parent(file: &Path) -> Result<()> {
    let folder = file.parent().unwrap_or(file);
    std::fs::create_dir_all(folder).map_err(at(folder))
}

fn domain() -> String {
    format!("gui/{}", nix::unistd::geteuid())
}

fn target() -> String {
    format!("{}/{LABEL}", domain())
}

fn run(program: &'static str, arguments: &[&str]) -> Result<String> {
    let output =
        Command::new(program).args(arguments).output().map_err(|e| ServiceError::Missing(program, e))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    Err(ServiceError::Failed {
        command: format!("{program} {}", arguments.join(" ")),
        output: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    })
}

fn launchd_plist(job: &Job, log: &str) -> String {
    let string = |text: &str| {
        format!("<string>{}</string>", text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
    };
    let command: String = job.command.iter().map(|part| format!("    {}\n", string(part))).collect();
    let environment: String = job
        .environment
        .iter()
        .map(|(name, value)| format!("    <key>{name}</key>{}\n", string(value)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>{label}
  <key>ProgramArguments</key>
  <array>
{command}  </array>
  <key>EnvironmentVariables</key>
  <dict>
{environment}  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <!-- tmux started by the service must outlive it. -->
  <key>AbandonProcessGroup</key><true/>
  <key>StandardErrorPath</key>{log}
</dict>
</plist>
"#,
        label = string(LABEL),
        log = string(log),
    )
}

fn systemd_unit(job: &Job) -> String {
    let quote =
        |text: &str| format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\"").replace('%', "%%"));
    // Only commands expand variables.
    let command: Vec<_> = job.command.iter().map(|part| quote(part).replace('$', "$$")).collect();
    let environment: String = job
        .environment
        .iter()
        .map(|(name, value)| format!("Environment={}\n", quote(&format!("{name}={value}"))))
        .collect();
    format!(
        "[Unit]
Description=Terminal sessions in the browser

[Service]
ExecStart={}
{environment}Restart=always
RestartSec=5

[Install]
WantedBy=default.target
",
        command.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn job() -> Job {
        Job {
            command: [r"/home/a b/turtty", "serve", "--tls-key", r#"/k<&>"$HOME\%h"#].map(Into::into).into(),
            environment: vec![("PATH", "/bin:/$x%y".into())],
        }
    }

    #[test]
    fn systemd_reads_back_what_was_meant() {
        let unit = systemd_unit(&job());
        let command = r#"ExecStart="/home/a b/turtty" "serve" "--tls-key" "/k<&>\"$$HOME\\%%h""#;
        assert!(unit.contains(&format!("\n{command}\n")), "{unit}");
        assert!(unit.contains("\nEnvironment=\"PATH=/bin:/$x%%y\"\n"), "{unit}");
    }

    #[test]
    fn launchd_reads_back_what_was_meant() {
        let plist = launchd_plist(&job(), "/log");
        assert!(plist.contains(r#"<string>/k&lt;&amp;&gt;"$HOME\%h</string>"#), "{plist}");
        assert!(plist.contains("<key>PATH</key><string>/bin:/$x%y</string>"), "{plist}");
    }

    #[test]
    fn a_hub_is_not_replaced_by_accident() {
        let home = tempfile::tempdir().unwrap();
        let service = Service { manager: Manager::Launchd, home: home.path().into() };
        let describe = |arguments: &[&str]| {
            let command = arguments.iter().map(ToString::to_string).collect();
            let plist = launchd_plist(&Job { command, environment: Vec::new() }, "/log");
            create_parent(&service.file()).unwrap();
            std::fs::write(service.file(), plist).unwrap();
        };
        assert!(service.require_no_hub().is_ok());
        assert!(service.after_pairing().contains("install agent"));

        describe(&["/serve/turtty", "agent"]);
        assert!(service.require_no_hub().is_ok());
        assert!(service.after_pairing().contains("restart"));

        describe(&["turtty", "serve", "--public-url", "https://a"]);
        assert!(service.require_no_hub().unwrap_err().to_string().contains("restart"));
        assert!(service.after_pairing().contains("restart"));

        describe(&["turtty", "serve", "--public-url", "https://a", HUB_ONLY]);
        assert!(service.require_no_hub().unwrap_err().to_string().contains("without --hub-only"));
        assert!(service.after_pairing().contains("without --hub-only"));
    }

    #[test]
    fn a_log_that_is_open_for_appending_starts_again() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("turtty.log");
        let mut open = File::options().create(true).append(true).open(&log).unwrap();
        open.write_all(b"first\n").unwrap();
        rotate(&log, 6).unwrap();
        assert_eq!(std::fs::read(&log).unwrap(), b"first\n", "not too long yet");
        rotate(&log, 5).unwrap();
        open.write_all(b"second\n").unwrap();
        assert_eq!(std::fs::read(&log).unwrap(), b"second\n");
        assert_eq!(std::fs::read(dir.path().join("turtty.old.log")).unwrap(), b"first\n");
    }

    #[test]
    fn a_line_break_cannot_add_a_setting() {
        assert!(text("a\nExecStart=/bin/evil".into()).is_err());
    }

    #[test]
    fn a_link_on_the_path_is_kept_as_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let (cellar, bin) = (dir.path().join("cellar"), dir.path().join("bin"));
        std::fs::create_dir(&cellar).unwrap();
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(cellar.join("turtty"), "").unwrap();
        std::os::unix::fs::symlink(cellar.join("turtty"), bin.join("turtty")).unwrap();
        let folders = || ["relative".into(), "/nowhere".into(), bin.clone()].into_iter();
        assert_eq!(on_path(&cellar.join("turtty"), folders()), Some(bin.join("turtty")));
        std::fs::write(dir.path().join("turtty"), "").unwrap();
        assert_eq!(on_path(&dir.path().join("turtty"), folders()), None);
    }
}
