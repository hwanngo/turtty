use std::{
    collections::HashSet,
    ffi::OsString,
    path::{Path, PathBuf},
};

use protocol::Role;
use serde::Deserialize;
use thiserror::Error;

use crate::{
    backend::{Backends, Herdr, Preset, PresetKind, Tmux},
    uploads::Uploads,
};

const MAX_UPLOAD_MB: u64 = 20;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not read {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Parse(PathBuf, toml::de::Error),
    #[error("{0}: {1}")]
    Invalid(PathBuf, String),
}

/// `config.toml`. Every field is optional, and a missing file means the defaults.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct File {
    max_role: Option<Role>,
    tmux: TmuxSection,
    herdr: HerdrSection,
    uploads: UploadsSection,
    /// Prefix for commands that may start a session server. Defaults to a systemd scope under systemd.
    launcher: Option<Vec<String>>,
    presets: Vec<PresetSection>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct TmuxSection {
    program: Option<String>,
    /// As in `tmux -L`.
    socket_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct HerdrSection {
    /// Naming it lists herdr sessions even without a herdr preset.
    program: Option<String>,
}

/// Files that operators send from their browser.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct UploadsSection {
    /// On unless this says otherwise.
    enabled: Option<bool>,
    max_size_mb: Option<u64>,
    /// Where to keep them [default: ~/.cache/turtty/uploads]
    directory: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BackendName {
    #[default]
    Tmux,
    Herdr,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetSection {
    name: String,
    #[serde(default)]
    backend: BackendName,
    #[serde(default)]
    command: Vec<String>,
    /// Where the session starts; `~/` means the home directory, which is also the default.
    directory: Option<String>,
}

#[derive(Debug)]
pub struct Config {
    pub max_role: Role,
    pub backends: Backends,
    /// `None` if they are turned off.
    pub uploads: Option<Uploads>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(ConfigError::Read(path.to_owned(), error)),
        };
        let file: File = toml::from_str(&text).map_err(|error| ConfigError::Parse(path.to_owned(), error))?;
        file.build().map_err(|reason| ConfigError::Invalid(path.to_owned(), reason))
    }
}

impl File {
    fn build(self) -> Result<Config, String> {
        let mut presets: Vec<Preset> = Vec::new();
        let mut names = HashSet::new();
        for section in self.presets {
            let name = section.name.trim().to_owned();
            if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
                return Err(format!("preset name {name:?} must be 1 to 40 printable characters"));
            }
            if !names.insert(name.clone()) {
                return Err(format!("preset {name:?} is defined twice"));
            }
            let kind = match section.backend {
                BackendName::Tmux => PresetKind::Tmux {
                    command: section.command,
                    directory: section.directory.as_deref().map(expand_home).transpose()?,
                },
                BackendName::Herdr if section.command.is_empty() && section.directory.is_none() => {
                    PresetKind::Herdr
                }
                BackendName::Herdr => {
                    return Err(format!("preset {name:?}: herdr presets take no command or directory"));
                }
            };
            presets.push(Preset { name, kind });
        }
        if presets.is_empty() {
            presets.push(Preset {
                name: "Shell".into(),
                kind: PresetKind::Tmux { command: Vec::new(), directory: None },
            });
        }
        let mut tmux = Tmux::default();
        if let Some(program) = self.tmux.program {
            tmux.program = program.into();
        }
        if let Some(socket) = self.tmux.socket_name {
            tmux.server_args = vec!["-L".into(), socket.into()];
        }
        let launcher: Vec<OsString> =
            self.launcher.unwrap_or_else(default_launcher).into_iter().map(Into::into).collect();
        tmux.launcher = launcher.clone();
        let wants_herdr = presets.iter().any(|preset| matches!(preset.kind, PresetKind::Herdr));
        let program = self.herdr.program.or_else(|| wants_herdr.then(|| "herdr".into()));
        let herdr = program.map(|program| Herdr { program: program.into(), launcher });
        let max_size = match self.uploads.max_size_mb.unwrap_or(MAX_UPLOAD_MB) {
            megabytes @ 1..=1000 => megabytes * 1024 * 1024,
            _ => return Err("uploads: max_size_mb must be 1 to 1000".into()),
        };
        let uploads = match self.uploads.enabled {
            Some(false) => None,
            _ => {
                let directory = self.uploads.directory.as_deref().unwrap_or("~/.cache/turtty/uploads");
                Some(Uploads { directory: expand_home(directory)?, max_size })
            }
        };
        Ok(Config {
            max_role: self.max_role.unwrap_or(Role::Operator),
            backends: Backends { tmux, herdr, presets },
            uploads,
        })
    }
}

fn expand_home(directory: &str) -> Result<PathBuf, String> {
    let path = match directory.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().ok_or("cannot find your home directory")?.join(rest),
        None => PathBuf::from(directory),
    };
    if path.is_absolute() { Ok(path) } else { Err(format!("directory {directory:?} must be absolute")) }
}

/// systemd kills everything in a unit's control group when the unit stops. A tmux server started
/// by this service would die with it, so it gets a scope of its own.
fn default_launcher() -> Vec<String> {
    if cfg!(target_os = "linux") && std::env::var_os("INVOCATION_ID").is_some() {
        let version = std::process::Command::new("systemd-run").arg("--version").output();
        scope(&version.map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default())
    } else {
        Vec::new()
    }
}

/// Later versions replace `${...}` in the command unless told not to; earlier ones refuse the option.
fn scope(version: &str) -> Vec<String> {
    let number = version.split_whitespace().nth(1).unwrap_or_default();
    let number = number.split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
    let verbatim = number.parse().is_ok_and(|number: u32| number >= 254);
    let options = ["systemd-run", "--user", "--scope", "--quiet", "--collect"].into_iter();
    options.chain(verbatim.then_some("--expand-environment=no")).chain(["--"]).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn systemd_leaves_commands_alone() {
        for (version, words) in [
            ("systemd 252 (252.39-1~deb12u1)", 6),
            ("systemd 254~rc1 (x)", 7),
            ("systemd 259.1-2 (259.1-2)\n+PAM", 7),
            ("", 6),
        ] {
            let command = scope(version);
            assert_eq!((command.len(), command.last().unwrap().as_str()), (words, "--"), "{version}");
        }
    }

    fn build(text: &str) -> Result<Config, String> {
        toml::from_str::<File>(text).map_err(|e| e.to_string())?.build()
    }

    #[test]
    fn defaults_offer_a_shell() {
        let config = build("").unwrap();
        assert_eq!(config.max_role, Role::Operator);
        assert_eq!(config.backends.presets.len(), 1);
        assert!(config.backends.tmux.server_args.is_empty());
    }

    #[test]
    fn presets_use_tmux_unless_they_say_otherwise() {
        let config = build("[[presets]]\nname = 'a'\n[[presets]]\nname = 'b'\nbackend = 'herdr'").unwrap();
        let backends: Vec<_> = config.backends.presets().into_iter().map(|p| p.backend).collect();
        assert_eq!(backends, ["tmux", "herdr"]);
        assert!(config.backends.herdr.is_some());
        assert!(build("").unwrap().backends.herdr.is_none());
    }

    #[test]
    fn uploads_are_limited_and_can_be_turned_off() {
        let size = |text| build(text).unwrap().uploads.map(|uploads| uploads.max_size);
        assert_eq!(size(""), Some(20 << 20));
        assert_eq!(size("[uploads]\nmax_size_mb = 5"), Some(5 << 20));
        assert_eq!(size("[uploads]\nenabled = false"), None);
        let kept = build("[uploads]\ndirectory = '/srv/in'").unwrap().uploads.unwrap();
        assert_eq!(kept.directory, PathBuf::from("/srv/in"));
        assert!(build("[uploads]\ndirectory = 'relative'").is_err());
        assert!(build("[uploads]\nmax_size_mb = 0").is_err());
        assert!(build("[uploads]\nenable = false").is_err(), "a typo must not leave them on");
    }

    #[test]
    fn mistakes_are_reported_rather_than_ignored() {
        assert!(build("max_rol = 'viewer'").is_err(), "a typo must not leave a machine open");
        assert!(build("max_role = 'admin'").is_err());
        assert!(build("[[presets]]\nname = 'a'\n[[presets]]\nname = 'a'").is_err());
        assert!(build("[[presets]]\nname = ''").is_err());
        assert!(build("[[presets]]\nname = 'a'\nbackend = 'screen'").is_err());
        assert!(build("[[presets]]\nname = 'a'\nbackend = 'herdr'\ncommand = ['sh']").is_err());
        assert!(build("[[presets]]\nname = 'a'\ndirectory = 'relative'").is_err());
        assert_eq!(build("max_role = 'viewer'").unwrap().max_role, Role::Viewer);
    }
}
