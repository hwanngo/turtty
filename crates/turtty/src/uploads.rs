//! Stores files that a browser sends, so that programs in a terminal can be given their path.

use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use tokio::{
    fs::{self, File, OpenOptions},
    io::AsyncWriteExt,
    sync::mpsc,
};

/// Bytes stored between two reports.
const REPORT_EVERY: u64 = 64 * 1024;
/// Uploads are meant to be used soon. What is older makes room.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// In bytes. File systems commonly allow 255.
const MAX_NAME: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploads {
    pub directory: PathBuf,
    /// Largest file, in bytes.
    pub max_size: u64,
}

/// Removes an unfinished file, whatever ends its upload.
struct Unfinished(Option<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Uploads {
    /// Stores the `size` bytes that arrive in `parts` and returns where. `report` learns how many
    /// are stored, first of none, which tells the browser to begin. Returns `None` if `parts` ends
    /// early, because the browser left or cancelled.
    pub async fn receive(
        &self,
        name: &str,
        size: u64,
        mut parts: mpsc::Receiver<Vec<u8>>,
        report: impl Fn(u64),
    ) -> io::Result<Option<PathBuf>> {
        self.prepare().await?;
        let mut unique = [0; 4];
        getrandom::fill(&mut unique)?;
        let unique: String = unique.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = self.directory.join(format!("{unique}-{}", safe_name(name)));
        let mut file: File = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).await?;
        let mut unfinished = Unfinished(Some(path));
        let (mut stored, mut reported) = (0, 0);
        report(0);
        while stored < size {
            let Some(part) = parts.recv().await else { return Ok(None) };
            stored += part.len() as u64;
            if stored > size {
                return Err(io::Error::other("the file is larger than announced"));
            }
            file.write_all(&part).await?;
            if stored - reported >= REPORT_EVERY {
                file.flush().await?;
                reported = stored;
                report(stored);
            }
        }
        file.flush().await?;
        Ok(unfinished.0.take())
    }

    /// Makes the folder, for this user only, and removes old uploads from it. One that exists
    /// already keeps its permissions.
    async fn prepare(&self) -> io::Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.directory).await?;
        let mut entries = fs::read_dir(&self.directory).await?;
        while let Some(entry) = entries.next_entry().await? {
            if is_old_upload(&entry).await {
                let _ = fs::remove_file(entry.path()).await;
            }
        }
        Ok(())
    }
}

/// Only what this module named itself, in case somebody keeps other files there.
async fn is_old_upload(entry: &fs::DirEntry) -> bool {
    let name = entry.file_name();
    let ours = name
        .to_str()
        .and_then(|name| name.split_once('-'))
        .is_some_and(|(unique, _)| unique.len() == 8 && unique.bytes().all(|b| b.is_ascii_hexdigit()));
    let Ok(metadata) = entry.metadata().await else { return false };
    let age = metadata.modified().ok().and_then(|at| SystemTime::now().duration_since(at).ok());
    ours && metadata.is_file() && age.is_some_and(|age| age > KEEP)
}

/// Letters and digits of any language, and little else, so that no shell or program trips over it.
/// The end stays, because it says what kind of file it is.
fn safe_name(name: &str) -> String {
    let base = Path::new(name).file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let safe: String =
        base.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_') { c } else { '-' }).collect();
    let start = safe.ceil_char_boundary(safe.len().saturating_sub(MAX_NAME));
    let safe = safe[start..].trim_start_matches(['-', '.']);
    if safe.is_empty() { "file".into() } else { safe.into() }
}

#[cfg(test)]
mod tests {
    use std::{os::unix::fs::PermissionsExt, sync::Mutex};

    use super::*;

    #[test]
    fn names_cannot_leave_the_folder_or_confuse_a_shell() {
        for (name, safe) in [
            ("photo.png", "photo.png"),
            ("ảnh màn hình (1).png", "ảnh-màn-hình--1-.png"),
            ("../../.ssh/authorized_keys", "authorized_keys"),
            ("..", "file"),
            ("", "file"),
            ("-rf", "rf"),
            (".bashrc", "bashrc"),
            ("a\n$(id)`b`;c'\"\\.txt", "a---id--b--c---.txt"),
        ] {
            assert_eq!(safe_name(name), safe, "{name:?}");
        }
        let long = safe_name(&format!("{}.png", "ả".repeat(300)));
        assert!(long.ends_with("ả.png") && (MAX_NAME - 3..=MAX_NAME).contains(&long.len()));
    }

    fn uploads(directory: &Path) -> Uploads {
        Uploads { directory: directory.join("a/uploads"), max_size: 1 << 20 }
    }

    #[tokio::test]
    async fn stores_what_arrives_for_this_user_only() {
        let temporary = tempfile::tempdir().unwrap();
        let (parts, receiver) = mpsc::channel(20);
        for _ in 0..10 {
            parts.send(vec![7; 16 * 1024]).await.unwrap();
        }
        let reports = Mutex::new(Vec::new());
        let report = |stored| reports.lock().unwrap().push(stored);
        let uploads = uploads(temporary.path());
        let path = uploads.receive("a b.bin", 160 * 1024, receiver, report).await.unwrap().unwrap();
        assert!(path.to_str().unwrap().ends_with("-a-b.bin"));
        assert_eq!(std::fs::read(&path).unwrap(), vec![7; 160 * 1024]);
        assert_eq!(*reports.lock().unwrap(), [0, 64 * 1024, 128 * 1024]);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(&uploads.directory)), (0o600, 0o700));
    }

    #[tokio::test]
    async fn nothing_remains_of_a_broken_upload() {
        let temporary = tempfile::tempdir().unwrap();
        let uploads = uploads(temporary.path());
        let (parts, receiver) = mpsc::channel(2);
        parts.send(vec![1; 10]).await.unwrap();
        drop(parts);
        assert!(uploads.receive("a", 20, receiver, |_| ()).await.unwrap().is_none());
        let (parts, receiver) = mpsc::channel(2);
        parts.send(vec![1; 30]).await.unwrap();
        assert!(uploads.receive("a", 20, receiver, |_| ()).await.is_err());
        assert_eq!(std::fs::read_dir(&uploads.directory).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn old_uploads_make_room() {
        let temporary = tempfile::tempdir().unwrap();
        let uploads = uploads(temporary.path());
        std::fs::create_dir_all(&uploads.directory).unwrap();
        for (name, days) in [("0123abcd-old.png", 8), ("0123abcd-new.png", 6), ("my-own.png", 100)] {
            let file = std::fs::File::create(uploads.directory.join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 3600)).unwrap();
        }
        uploads.prepare().await.unwrap();
        let mut left: Vec<_> =
            std::fs::read_dir(&uploads.directory).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["0123abcd-new.png", "my-own.png"]);
    }
}
