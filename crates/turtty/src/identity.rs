//! This machine's key for each hub it is paired with.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ed25519_dalek::{Signer, SigningKey};
use protocol::{AuthContext, MachineMessage};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IdentityError {
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error("{0} must be a regular file owned by you with mode 0600")]
    Permissions(PathBuf),
    #[error("{0} is not a valid key file")]
    Corrupt(PathBuf),
    #[error("already paired with {0}; run `turtty unpair {0}` first")]
    AlreadyPaired(String),
    #[error("not paired with {0}")]
    NotPaired(String),
    #[error("another turtty process is already serving {0}")]
    InUse(String),
}

/// A separate key per hub, so that no hub can pass another's challenge to this machine.
#[derive(Clone, Serialize, Deserialize)]
pub struct Identity {
    /// The hub's public origin, which every signature names.
    pub hub: String,
    pub machine_id: String,
    private_key: String,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Identity({}, {})", self.hub, self.machine_id)
    }
}

pub struct NewKey(SigningKey);

impl NewKey {
    pub fn generate() -> Self {
        Self(SigningKey::from_bytes(&random()))
    }

    pub fn public_key(&self) -> String {
        B64.encode(self.0.verifying_key().as_bytes())
    }

    pub fn into_identity(self, hub: String, machine_id: String) -> Identity {
        Identity { hub, machine_id, private_key: B64.encode(self.0.to_bytes()) }
    }
}

fn random() -> [u8; 32] {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes
}

impl Identity {
    /// Answers a hub's challenge. `None` if the stored key is unusable.
    pub fn answer(&self, hub_nonce: &str) -> Option<MachineMessage> {
        let key: [u8; 32] = B64.decode(&self.private_key).ok()?.try_into().ok()?;
        let nonce = B64.encode(random());
        let context = AuthContext {
            hub: &self.hub,
            machine_id: &self.machine_id,
            version: protocol::VERSION,
            hub_nonce,
            machine_nonce: &nonce,
        };
        let signature = SigningKey::from_bytes(&key).sign(&context.signing_bytes()?);
        Some(MachineMessage::Authenticate {
            machine_id: self.machine_id.clone(),
            nonce,
            signature: B64.encode(signature.to_bytes()),
            min_version: protocol::MIN_VERSION,
            max_version: protocol::VERSION,
            service_version: env!("CARGO_PKG_VERSION").into(),
        })
    }
}

/// Key files, one per hub, in a private directory.
#[derive(Debug, Clone)]
pub struct Identities {
    dir: PathBuf,
}

impl Identities {
    pub fn new(config_dir: &Path) -> Self {
        Self { dir: config_dir.join("hubs") }
    }

    fn path(&self, hub: &str) -> PathBuf {
        let name: String =
            hub.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
        self.dir.join(format!("{name}.json"))
    }

    pub fn get(&self, hub: &str) -> Result<Option<Identity>, IdentityError> {
        let path = self.path(hub);
        match read(&path) {
            Ok(identity) => Ok(Some(identity)),
            Err(IdentityError::Io(_, error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn all(&self) -> Result<Vec<Identity>, IdentityError> {
        self.each()?.into_iter().collect()
    }

    /// Every key, or what is wrong with it.
    pub fn each(&self) -> Result<Vec<Result<Identity, IdentityError>>, IdentityError> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(IdentityError::Io(self.dir.clone(), error)),
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        paths.sort();
        Ok(paths.iter().map(|path| read(path)).collect())
    }

    pub fn add(&self, identity: &Identity) -> Result<(), IdentityError> {
        let fail = |error| IdentityError::Io(self.dir.clone(), error);
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir).map_err(fail)?;
        let path = self.path(&identity.hub);
        // `create_new` neither overwrites a key nor follows a symlink.
        let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path);
        let mut file = file.map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => IdentityError::AlreadyPaired(identity.hub.clone()),
            _ => IdentityError::Io(path.clone(), error),
        })?;
        let text = serde_json::to_vec_pretty(identity).expect("identities serialise");
        file.write_all(&text).and_then(|()| file.sync_all()).map_err(|error| IdentityError::Io(path, error))
    }

    /// Forgets a hub without needing its cooperation.
    pub fn remove(&self, hub: &str) -> Result<(), IdentityError> {
        let path = self.path(hub);
        fs::remove_file(&path).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => IdentityError::NotPaired(hub.to_owned()),
            _ => IdentityError::Io(path, error),
        })
    }

    /// Held while serving a hub. Two processes with one identity would keep replacing each other.
    pub fn lock(&self, hub: &str) -> Result<File, IdentityError> {
        let path = self.path(hub).with_extension("lock");
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path);
        let file = file.map_err(|error| IdentityError::Io(path.clone(), error))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => Err(IdentityError::InUse(hub.to_owned())),
            // Some network file systems have no locks.
            Err(TryLockError::Error(error)) => Err(IdentityError::Io(path, error)),
        }
    }
}

fn read(path: &Path) -> Result<Identity, IdentityError> {
    let fail = |error| IdentityError::Io(path.to_owned(), error);
    let link = fs::symlink_metadata(path).map_err(fail)?;
    let mut file = File::open(path).map_err(fail)?;
    let opened = file.metadata().map_err(fail)?;
    let safe = link.is_file()
        && link.ino() == opened.ino()
        && opened.mode() & 0o077 == 0
        && opened.uid() == nix::unistd::geteuid().as_raw();
    if !safe {
        return Err(IdentityError::Permissions(path.to_owned()));
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(fail)?;
    serde_json::from_str(&text).map_err(|_| IdentityError::Corrupt(path.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keys_are_private_unique_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        let identities = Identities::new(dir.path());
        let hub = "https://hub.example:8443";
        assert!(identities.get(hub).unwrap().is_none());
        assert!(identities.all().unwrap().is_empty());

        let identity = NewKey::generate().into_identity(hub.into(), "id".into());
        identities.add(&identity).unwrap();
        assert!(matches!(identities.add(&identity), Err(IdentityError::AlreadyPaired(_))));
        assert_eq!(identities.all().unwrap()[0].machine_id, "id");
        assert!(!format!("{identity:?}").contains(&identity.private_key));

        let lock = identities.lock(hub).unwrap();
        assert!(matches!(identities.lock(hub), Err(IdentityError::InUse(_))));
        drop(lock);

        let path = identities.path(hub);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(identities.get(hub), Err(IdentityError::Permissions(_))));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let moved = dir.path().join("moved");
        fs::rename(&path, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &path).unwrap();
        assert!(matches!(identities.get(hub), Err(IdentityError::Permissions(_))), "symlinks are refused");

        identities.remove(hub).unwrap();
        assert!(matches!(identities.remove(hub), Err(IdentityError::NotPaired(_))));
    }
}
