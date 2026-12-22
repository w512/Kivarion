//! Disk access for Kivarion Native: versioned reads, the save lock shared with
//! the Tauri client, atomic replacement and backup rotation.
//!
//! Ported from `src-tauri/src/files.rs` and `access.rs` of Kivarion without the
//! IPC layer. A caller never passes a free path to a write: it saves to a
//! [`Target`] built from the file the user picked, and reads backups only
//! through [`Target::backup`].
mod backup;
mod lock;
pub mod preview;
mod save;

pub use backup::{Backup, MAX_BACKUP_SLOTS, backup_path, list_backups};
pub use lock::lock_path;
pub use save::{Options, SaveError, Saved, export, save};

use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Steps of one save, in order. Tests inject failures and delays at each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Lock,
    Check,
    Temp,
    Write,
    Sync,
    Permissions,
    Verify,
    Recheck,
    Backup,
    Replace,
    DirSync,
}

/// Called at the start of every [`Stage`] (and before every backup rename).
/// An error aborts the save at that point as if the filesystem had failed.
pub type Probe = Arc<dyn Fn(Stage, &Path) -> io::Result<()> + Send + Sync>;

/// Absolute path without `.` or `..`. A `..` is refused rather than resolved.
fn normalize(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => return None,
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
}

/// `<db>.bak` / `<db>.bak.N` → `<db>`, or `None` if the name is not a slot.
fn backup_base(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let (base, rest) = name.rsplit_once(".bak")?;
    if base.is_empty() {
        return None;
    }
    let is_slot = rest.is_empty()
        || rest.strip_prefix('.').is_some_and(|i| {
            !i.is_empty() && i.len() <= 3 && i.chars().all(|c| c.is_ascii_digit())
        });
    is_slot.then(|| path.with_file_name(base))
}

/// The database file the user chose. The only path a save writes, and the
/// only base whose backup slots may be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target(PathBuf);

impl Target {
    /// Resolves links and `..` of an existing file, so that a save replaces
    /// the vault itself and a link keeps pointing at it. A file that does not
    /// exist yet resolves through its directory. Relative paths are refused.
    pub fn new(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        match fs::canonicalize(path) {
            Ok(real) => Ok(Self(real)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
                let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
                Ok(Self(fs::canonicalize(dir)?.join(name)))
            }
            Err(e) => Err(e),
        }
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Accepts only a backup slot of this target, given by its exact path.
    pub fn backup(&self, path: &Path) -> Option<PathBuf> {
        let path = normalize(path)?;
        (backup_base(&path)? == self.0).then_some(path)
    }

    /// Whether `path` is the vault, one of its backup slots or its save
    /// lock, by whatever name. Nothing else may be written there.
    pub fn owns(&self, path: &Path) -> bool {
        same_file(&self.0, path)
            || same_file(&lock_path(&self.0), path)
            || (0..MAX_BACKUP_SLOTS).any(|slot| same_file(&backup_path(&self.0, slot), path))
    }
}

#[cfg(unix)]
pub(crate) fn same_inode(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
pub(crate) fn same_inode(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    false
}

/// Whether both paths lead to one file, through links and different
/// spellings. For files that do not exist yet, whether they would be one on
/// a volume that ignores case.
pub fn same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (fs::metadata(a), fs::metadata(b))
        && same_inode(&a, &b)
    {
        return true;
    }
    match (Target::new(a), Target::new(b)) {
        (Ok(a), Ok(b)) => {
            a.0.to_string_lossy().to_lowercase() == b.0.to_string_lossy().to_lowercase()
        }
        _ => false,
    }
}

/// What was on disk when the session last read or wrote the file. Metadata
/// is a fast path; the content digest decides when metadata differs, so a
/// sync client that only touches attributes is not a conflict, while a
/// replacement with the same size and date is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersion {
    identity: [i64; 7],
    len: u64,
    digest: [u8; 32],
}

fn identity(meta: &fs::Metadata) -> [i64; 7] {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        [
            meta.dev() as i64,
            meta.ino() as i64,
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.mode() as i64,
        ]
    }
    #[cfg(not(unix))]
    {
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as i64);
        [modified, 0, 0, 0, 0, 0, 0]
    }
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

impl FileVersion {
    /// Version of the bytes just written through `file`, from its own handle.
    pub fn of(file: &fs::File, bytes: &[u8]) -> Self {
        Self {
            identity: file.metadata().map_or([0; 7], |m| identity(&m)),
            len: bytes.len() as u64,
            digest: digest(bytes),
        }
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether `path` still holds this version. A missing file, a link or a
    /// directory is a change.
    pub fn matches(&self, path: &Path) -> io::Result<bool> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        if !meta.is_file() || meta.len() != self.len {
            return Ok(false);
        }
        if identity(&meta) == self.identity {
            return Ok(true);
        }
        let (_, current) = read(path)?;
        Ok(current.digest == self.digest)
    }
}

/// Reads a file through one handle. Metadata is taken before the bytes, so
/// a change during the read can only make the next comparison stricter.
pub fn read(path: &Path) -> io::Result<(Vec<u8>, FileVersion)> {
    let mut file = fs::File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut bytes)?;
    let version = FileVersion {
        identity: identity(&meta),
        len: bytes.len() as u64,
        digest: digest(&bytes),
    };
    Ok((bytes, version))
}

/// Reads a backup slot of `target` without following a link in the slot.
pub fn read_backup(target: &Target, path: &Path) -> io::Result<Vec<u8>> {
    let path = target.backup(path).ok_or(io::ErrorKind::PermissionDenied)?;
    if !fs::symlink_metadata(&path)?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(read(&path)?.0)
}

#[cfg(test)]
pub(crate) mod test_support {
    pub fn temp_paths(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".kivarion-")
            })
            .collect()
    }

    pub fn assert_no_temp_files(dir: &std::path::Path) {
        assert!(
            temp_paths(dir).is_empty(),
            "temporary files left behind: {:?}",
            temp_paths(dir)
        );
    }

    pub fn read_bytes(path: &std::path::Path) -> Vec<u8> {
        std::fs::read(path).unwrap()
    }

    #[cfg(unix)]
    pub fn mode_of(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    #[test]
    fn targets_are_absolute_and_resolved() {
        assert!(Target::new(Path::new("vault.kdbx")).is_err());
        let dir = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let fresh = Target::new(&dir.path().join("sub/../new.kdbx")).unwrap();
        assert_eq!(fresh.path(), real.join("new.kdbx"));
        fs::write(dir.path().join("new.kdbx"), b"vault").unwrap();
        let existing = Target::new(&dir.path().join("./sub/../new.kdbx")).unwrap();
        assert_eq!(existing, fresh);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_vault_targets_the_vault_itself() {
        let dir = tempfile::tempdir().unwrap();
        let real = fs::canonicalize(dir.path()).unwrap().join("vault.kdbx");
        fs::write(&real, b"vault").unwrap();
        let link = dir.path().join("shortcut.kdbx");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(Target::new(&link).unwrap().path(), real);
    }

    #[test]
    fn only_backup_slots_of_the_target_are_readable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"vault").unwrap();
        let target = Target::new(&path).unwrap();
        let base = target.path().to_owned();
        for slot in [".bak", ".bak.1", ".bak.63"] {
            assert!(target.backup(&with_suffix(&base, slot)).is_some(), "{slot}");
        }
        for other in [".bak.", ".bak.x", ".bak.1.2", ".bak.1234", ".lock", ""] {
            assert!(
                target.backup(&with_suffix(&base, other)).is_none(),
                "{other}"
            );
        }
        let elsewhere = base.with_file_name("other.kdbx.bak");
        assert!(target.backup(&elsewhere).is_none());
        let sneaky = base.with_file_name("x/../vault.kdbx.bak");
        assert!(target.backup(&sneaky).is_none());
        fs::write(with_suffix(&base, ".bak"), b"old").unwrap();
        assert_eq!(
            read_backup(&target, &with_suffix(&base, ".bak")).unwrap(),
            b"old"
        );
        assert_eq!(
            read_backup(&target, &elsewhere).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_backup_slot_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"vault").unwrap();
        let target = Target::new(&path).unwrap();
        let secret = dir.path().join("id_ed25519");
        fs::write(&secret, b"private key").unwrap();
        let slot = backup_path(target.path(), 0);
        std::os::unix::fs::symlink(&secret, &slot).unwrap();
        assert!(read_backup(&target, &slot).is_err());
    }

    /// The scenarios a synced folder produces, from the point of view of a
    /// session that read version `known`.
    #[test]
    fn versions_follow_content_not_only_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"version one").unwrap();
        let (_, known) = read(&path).unwrap();
        assert!(known.matches(&path).unwrap());

        // A sync client re-delivers identical bytes by rename and keeps the
        // date: new inode, same content. Not a conflict.
        let incoming = dir.path().join(".sync-incoming");
        fs::write(&incoming, b"version one").unwrap();
        let date = fs::metadata(&path).unwrap().modified().unwrap();
        fs::File::options()
            .write(true)
            .open(&incoming)
            .unwrap()
            .set_modified(date)
            .unwrap();
        fs::rename(&incoming, &path).unwrap();
        assert!(known.matches(&path).unwrap());

        // Another machine's edit arrives with the same size and date.
        fs::write(&incoming, b"version two").unwrap();
        fs::File::options()
            .write(true)
            .open(&incoming)
            .unwrap()
            .set_modified(date)
            .unwrap();
        fs::rename(&incoming, &path).unwrap();
        assert!(!known.matches(&path).unwrap());

        // In-place rewrite, then deletion, then a directory in its place.
        let (_, two) = read(&path).unwrap();
        fs::write(&path, b"version 3!!").unwrap();
        assert!(!two.matches(&path).unwrap());
        fs::remove_file(&path).unwrap();
        assert!(!two.matches(&path).unwrap());
        fs::create_dir(&path).unwrap();
        assert!(!two.matches(&path).unwrap());
        assert_no_temp_files(dir.path());
    }

    /// iCloud and Dropbox tag files with extended attributes and may change
    /// their mode; neither changes the vault.
    #[cfg(target_os = "macos")]
    #[test]
    fn attribute_and_mode_changes_by_a_sync_client_are_not_conflicts() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"version one").unwrap();
        let (_, known) = read(&path).unwrap();
        let status = std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "com.example.sync-state", "uploaded"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        let (_, touched) = read(&path).unwrap();
        assert_ne!(touched.identity, known.identity);
        assert!(known.matches(&path).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_swapped_in_for_the_vault_is_a_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        let copy = dir.path().join("copy.kdbx");
        fs::write(&path, b"same bytes").unwrap();
        fs::write(&copy, b"same bytes").unwrap();
        let (_, known) = read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&copy, &path).unwrap();
        assert!(!known.matches(&path).unwrap());
        assert_eq!(read_bytes(&copy), b"same bytes");
    }
}
