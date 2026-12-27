//! Private files for Quick Look. Ported from `src-tauri/src/quicklook.rs` of
//! Kivarion 1.8.
//!
//! Quick Look needs a real file, so a decrypted attachment has to leave the
//! process. Each preview gets its own directory (`0700`) under one root,
//! named `preview-<pid>-<n>`, holding one file (`0600`). The directory is
//! removed when the preview closes, when the vault locks, and, for previews
//! of processes that are no longer running, at the next launch. Directories
//! of a running process are left alone: a second copy of the app may be
//! showing one right now.
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// The process a preview directory belongs to, or `None` for a name this
/// module did not write.
fn owner(name: &std::ffi::OsStr) -> Option<u32> {
    let (pid, id) = name.to_str()?.strip_prefix("preview-")?.split_once('-')?;
    let pid = pid.parse::<u32>().ok()?;
    id.parse::<u64>().ok()?;
    (pid != 0).then_some(pid)
}

/// A file name that stays inside its directory.
pub fn sanitize(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .collect();
    match cleaned.trim() {
        "" | "." | ".." => "attachment".into(),
        _ => cleaned,
    }
}

/// On Windows the temporary folder of the user is already private.
fn private_dir() -> fs::DirBuilder {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

fn private_file() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
}

fn private_root(root: &Path) -> io::Result<()> {
    private_dir().recursive(true).create(root)?;
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(io::Error::other("preview root is not a directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes `data` as `name` into a new private directory under `root` and
/// returns the file's path. On failure nothing is left behind.
pub fn write(root: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    private_root(root)?;
    for _ in 0..100 {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("preview-{}-{id}", std::process::id()));
        match private_dir().create(&dir) {
            Ok(()) => {
                let path = dir.join(sanitize(name));
                let result = private_file().open(&path).and_then(|mut file| {
                    file.write_all(data)?;
                    file.sync_all()
                });
                return match result {
                    Ok(()) => Ok(path),
                    Err(error) => {
                        let _ = fs::remove_dir_all(&dir);
                        Err(error)
                    }
                };
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("no free preview directory"))
}

/// Removes the preview directory holding `file`. Refuses any path that is
/// not a preview of this process directly under `root`.
pub fn discard(root: &Path, file: &Path) -> io::Result<()> {
    let dir = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mine = dir.parent() == Some(root)
        && dir
            .file_name()
            .and_then(owner)
            .is_some_and(|pid| pid == std::process::id());
    if !mine {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Removes every preview under `root` except those of running processes
/// (other than this one, whose previews are all stale at launch or lock).
/// Anything under the root that this module would not have written, a
/// symbolic link included, is removed without following it.
pub fn clear(root: &Path) -> io::Result<()> {
    clear_with(root, |pid| {
        pid != std::process::id() && crate::lock::process_is_running(pid)
    })
}

fn clear_with(root: &Path, running: impl Fn(u32) -> bool) -> io::Result<()> {
    let meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return fs::remove_file(root);
    }
    let mut first = None;
    for item in fs::read_dir(root)? {
        let result = item.and_then(|item| {
            let kind = item.file_type()?;
            if kind.is_dir() && owner(&item.file_name()).is_some_and(&running) {
                return Ok(());
            }
            if kind.is_dir() {
                fs::remove_dir_all(item.path())
            } else {
                fs::remove_file(item.path())
            }
        });
        if let Err(e) = result {
            first.get_or_insert(e);
        }
    }
    match fs::remove_dir(root) {
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            first.get_or_insert(e);
        }
        _ => {}
    }
    first.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn names_never_leave_the_directory() {
        assert_eq!(sanitize("../secret.txt"), "secret.txt");
        assert_eq!(sanitize("dir\\evil\0name.txt"), "evilname.txt");
        assert_eq!(sanitize("a/b/.."), "attachment");
        assert_eq!(sanitize(""), "attachment");
        assert_eq!(sanitize("Отчёт 2026.pdf"), "Отчёт 2026.pdf");
    }

    #[test]
    fn a_preview_is_private_and_discarded_whole() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("previews");
        let file = write(&root, "../card.txt", b"secret").unwrap();
        assert_eq!(file.file_name().unwrap(), "card.txt");
        assert_eq!(read_bytes(&file), b"secret");
        #[cfg(unix)]
        {
            assert_eq!(mode_of(&root), 0o700);
            assert_eq!(mode_of(file.parent().unwrap()), 0o700);
            assert_eq!(mode_of(&file), 0o600);
        }
        let other = write(&root, "card.txt", b"other").unwrap();
        assert_ne!(file.parent(), other.parent());

        // Only a preview directory of this process, directly under the root.
        assert!(discard(&root, &temp.path().join("x/y")).is_err());
        assert!(discard(temp.path(), &file).is_err());
        discard(&root, &file).unwrap();
        assert!(!file.parent().unwrap().exists());
        assert!(other.exists());
        discard(&root, &file).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_root_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let elsewhere = temp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        let root = temp.path().join("previews");
        std::os::unix::fs::symlink(&elsewhere, &root).unwrap();
        assert!(write(&root, "a.txt", b"x").is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        clear(&root).unwrap();
        assert!(elsewhere.exists() && !root.exists());
    }

    #[test]
    fn launch_cleanup_keeps_previews_of_running_processes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("previews");
        let live = root.join("preview-4242-7");
        let stale = root.join("preview-4343-8");
        let foreign = root.join("preview-4242-invalid");
        for dir in [&live, &stale, &foreign] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("a.txt"), b"decrypted").unwrap();
        }
        fs::write(root.join("stray"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(temp.path(), root.join("link")).unwrap();
        clear_with(&root, |pid| pid == 4242).unwrap();
        assert_eq!(read_bytes(&live.join("a.txt")), b"decrypted");
        assert!(!stale.exists() && !foreign.exists());
        assert!(!root.join("stray").exists() && !root.join("link").exists());
        assert!(temp.path().exists());

        clear_with(&root, |_| false).unwrap();
        assert!(!root.exists());
        clear(&root).unwrap();
    }

    #[test]
    fn cleanup_removes_this_process_previews() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("previews");
        let file = write(&root, "a.txt", b"x").unwrap();
        clear(&root).unwrap();
        assert!(!file.exists() && !root.exists());
    }
}
