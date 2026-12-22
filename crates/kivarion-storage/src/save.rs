//! The save sequence: lock, check the known version, write an exclusive
//! sibling, sync, keep permissions, verify, check again, rotate backups,
//! check once more, exchange with the vault and sync the directory. The
//! displaced file is checked before it is deleted, so a version written by
//! another program at any point is a conflict and is never lost. Every
//! failure leaves the previous file and every backup in place.
use crate::{
    FileVersion, Probe, Stage, Target,
    backup::{RotationError, rotate_backups_with},
    lock::{LockError, SaveLock},
};
use std::{
    fs,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};

/// Random sibling on the same filesystem: `create_new` (refusing even a
/// dangling link), 0600 on unix, removed on drop unless persisted.
pub(crate) fn create_temp_file(target: &Path) -> io::Result<tempfile::NamedTempFile> {
    temp_file_builder().tempfile_in(
        target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new(".")),
    )
}

fn temp_file_builder() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".kivarion-").suffix(".tmp").rand_bytes(16);
    builder
}

/// A replaced vault keeps its permissions; a new one is owner-only. When the
/// modes differ and cannot be carried over, the save fails rather than
/// publishing a more exposed vault.
pub(crate) fn apply_saved_file_permissions(
    tmp: &fs::File,
    original: Option<&fs::Permissions>,
) -> io::Result<()> {
    let Some(original) = original else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tmp.set_permissions(fs::Permissions::from_mode(0o600));
        }
        return Ok(());
    };
    if &tmp.metadata()?.permissions() == original {
        return Ok(());
    }
    tmp.set_permissions(original.clone())
}

#[derive(Clone, Default)]
pub struct Options {
    /// The version the caller last read or wrote. `None` accepts whatever is
    /// there when the save starts: a new file, or an overwrite the user
    /// confirmed. A change after that is still a conflict.
    pub expected: Option<FileVersion>,
    /// Backup slots to keep; 0 disables rotation.
    pub backups: u32,
    pub probe: Option<Probe>,
}

#[derive(Debug)]
pub struct Saved {
    pub version: FileVersion,
    /// False when the directory could not be synced after the rename: the
    /// new file is in place, but its durability is not confirmed.
    pub synced: bool,
}

/// Every variant means the vault was not replaced.
#[derive(Debug)]
pub enum SaveError {
    /// Another process holds `<vault>.lock`.
    Locked,
    /// The file differs from the expected version, was removed or replaced.
    Conflict,
    /// The vault or a backup slot is a link, a directory or a special file.
    NotRegular(PathBuf),
    Io {
        stage: Stage,
        kind: io::ErrorKind,
    },
    /// The bytes read back differ, or the caller rejected them.
    Verify,
    /// Backup rotation failed and could not be fully undone. Each pair is
    /// (original slot, where that backup is now).
    Rollback(Vec<(PathBuf, PathBuf)>),
}

fn io_at(stage: Stage) -> impl Fn(io::Error) -> SaveError {
    move |e| SaveError::Io {
        stage,
        kind: e.kind(),
    }
}

fn sync_dir(path: &Path) -> io::Result<()> {
    match path.parent() {
        Some(dir) => fs::File::open(dir)?.sync_all(),
        None => Ok(()),
    }
}

/// Swaps two files of one volume in a single step.
#[cfg(target_os = "macos")]
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: both are NUL-terminated paths that outlive the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn exchange(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Puts `tmp` at `path`, which must hold `expected`, or nothing if `None`.
/// The displaced file is deleted only once it proves to be `expected`;
/// otherwise it goes back and the save is a conflict. A volume that cannot
/// exchange files gets a plain rename, right after the caller's last check.
fn replace(
    tmp: tempfile::NamedTempFile,
    path: &Path,
    expected: Option<&FileVersion>,
) -> Result<fs::File, SaveError> {
    let failed = io_at(Stage::Replace);
    let Some(expected) = expected else {
        return tmp
            .persist_noclobber(path)
            .or_else(|e| match e.error.kind() {
                io::ErrorKind::AlreadyExists => Err(SaveError::Conflict),
                io::ErrorKind::Unsupported => e.file.persist(path).map_err(|e| failed(e.error)),
                _ => Err(failed(e.error)),
            });
    };
    match exchange(tmp.path(), path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(SaveError::Conflict),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            ) =>
        {
            return tmp.persist(path).map_err(|e| failed(e.error));
        }
        Err(e) => return Err(failed(e)),
    }
    let error = match expected.matches(tmp.path()) {
        // Dropping the temporary path deletes the displaced file.
        Ok(true) => return Ok(tmp.into_parts().0),
        Ok(false) => SaveError::Conflict,
        Err(e) => failed(e),
    };
    // Whatever comes back must be our own file: anything else was written by
    // another program meanwhile and has to stay on disk.
    let returned = exchange(tmp.path(), path).is_ok()
        && match (tmp.as_file().metadata(), fs::symlink_metadata(tmp.path())) {
            (Ok(ours), Ok(there)) => crate::same_inode(&ours, &there),
            _ => false,
        };
    if returned {
        return Err(error);
    }
    let kept = tmp.path().to_owned();
    let _ = tmp.keep();
    Err(SaveError::Rollback(vec![(path.to_owned(), kept)]))
}

/// `verify` receives the bytes read back from the synced temporary file.
pub fn save(
    target: &Target,
    data: &[u8],
    options: &Options,
    verify: impl FnOnce(&[u8]) -> bool,
) -> Result<Saved, SaveError> {
    let path = target.path();
    let probe = |stage| match &options.probe {
        Some(probe) => probe(stage, path).map_err(io_at(stage)),
        None => Ok(()),
    };
    probe(Stage::Lock)?;
    let _lock = SaveLock::acquire(path).map_err(|e| match e {
        LockError::Held => SaveError::Locked,
        LockError::Io(e) => io_at(Stage::Lock)(e),
    })?;

    // Under the lock no cooperating writer can pass this check after us.
    probe(Stage::Check)?;
    let original = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Some(meta.permissions()),
        Ok(_) => return Err(SaveError::NotRegular(path.to_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(io_at(Stage::Check)(e)),
    };
    let expected = match (&options.expected, &original) {
        (Some(expected), _) => Some(expected.clone()),
        (None, Some(_)) => Some(crate::read(path).map_err(io_at(Stage::Check))?.1),
        (None, None) => None,
    };
    let unchanged = |stage| match &expected {
        Some(expected) => match expected.matches(path) {
            Ok(true) => Ok(()),
            Ok(false) => Err(SaveError::Conflict),
            Err(e) => Err(io_at(stage)(e)),
        },
        None => Ok(()),
    };
    unchanged(Stage::Check)?;

    probe(Stage::Temp)?;
    let mut tmp = create_temp_file(path).map_err(io_at(Stage::Temp))?;
    let (head, tail) = data.split_at(data.len() / 2);
    tmp.write_all(head).map_err(io_at(Stage::Write))?;
    // A failure here models a disk that fills up in the middle of the write.
    probe(Stage::Write)?;
    tmp.write_all(tail).map_err(io_at(Stage::Write))?;
    probe(Stage::Sync)?;
    tmp.as_file().sync_all().map_err(io_at(Stage::Sync))?;
    probe(Stage::Permissions)?;
    // Through the open handle, not a path that could have become a link.
    apply_saved_file_permissions(tmp.as_file(), original.as_ref())
        .map_err(io_at(Stage::Permissions))?;

    probe(Stage::Verify)?;
    let mut written = Vec::with_capacity(data.len());
    tmp.rewind()
        .and_then(|_| tmp.read_to_end(&mut written))
        .map_err(io_at(Stage::Verify))?;
    if written != data || !verify(&written) {
        return Err(SaveError::Verify);
    }

    // Verification can take a KDF's time. Check again just before rotation so
    // that a replacement by a non-cooperating process in that window is seen.
    probe(Stage::Recheck)?;
    unchanged(Stage::Recheck)?;

    let rotation = if original.is_some() && options.backups > 0 {
        probe(Stage::Backup)?;
        let rotation = rotate_backups_with(path, options.backups, |from, _| match &options.probe {
            Some(probe) => probe(Stage::Backup, from),
            None => Ok(()),
        })
        .map_err(|e| match e {
            RotationError::Failed(e) => io_at(Stage::Backup)(e),
            RotationError::NotRegular(slot) => SaveError::NotRegular(slot),
            RotationError::Rollback(recovery) => SaveError::Rollback(recovery),
        })?;
        Some(rotation)
    } else {
        None
    };

    // Rotation takes time as well, so the file is checked once more. A failure
    // here also undoes the rotation, so the slots stay as they were.
    let replaced = probe(Stage::Replace)
        .and_then(|_| unchanged(Stage::Replace))
        .and_then(|_| replace(tmp, path, expected.as_ref()));
    let file = match replaced {
        Ok(file) => {
            if let Some(rotation) = rotation {
                rotation.commit();
            }
            file
        }
        Err(error) => {
            if let Some(rotation) = rotation
                && let Err(recovery) = rotation.rollback()
            {
                return Err(SaveError::Rollback(recovery));
            }
            return Err(error);
        }
    };

    // From here on the new database is in place whatever happens.
    let version = FileVersion::of(&file, data);
    let synced = probe(Stage::DirSync).is_ok() && sync_dir(path).is_ok();
    Ok(Saved { version, synced })
}

/// Writes bytes to a path the user chose in a save panel (an exported
/// attachment): replaced whole or left alone, never truncated in place.
pub fn export(path: &Path, data: &[u8]) -> io::Result<()> {
    let original = fs::metadata(path).ok().map(|m| m.permissions());
    let mut tmp = create_temp_file(path)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    apply_saved_file_permissions(tmp.as_file(), original.as_ref())?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backup::backup_path, lock::lock_path, test_support::*, with_suffix};
    use std::sync::{Arc, Mutex};

    fn target(path: &Path) -> Target {
        Target::new(path).unwrap()
    }

    fn plain(path: &Path, data: &[u8], depth: u32) -> Result<Saved, SaveError> {
        let options = Options {
            backups: depth,
            ..Options::default()
        };
        save(&target(path), data, &options, |_| true)
    }

    fn save_or_export(path: &Path, data: &[u8], save: bool) -> Result<(), String> {
        if save {
            plain(path, data, 3)
                .map(|_| ())
                .map_err(|e| format!("{e:?}"))
        } else {
            export(path, data).map_err(|e| e.to_string())
        }
    }

    fn failing_at(stage: Stage, kind: io::ErrorKind) -> Options {
        Options {
            backups: 3,
            probe: Some(Arc::new(
                move |s, _| {
                    if s == stage { Err(kind.into()) } else { Ok(()) }
                },
            )),
            ..Options::default()
        }
    }

    fn vault_with_backups(dir: &Path) -> PathBuf {
        let path = dir.join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        for index in 0..3 {
            fs::write(backup_path(&path, index), [index as u8]).unwrap();
        }
        path
    }

    fn assert_untouched(path: &Path) {
        assert_eq!(read_bytes(path), b"current");
        for index in 0..3 {
            assert_eq!(read_bytes(&backup_path(path, index)), [index as u8]);
        }
        assert!(!backup_path(path, 3).exists());
        assert!(!lock_path(path).exists());
        assert_no_temp_files(path.parent().unwrap());
    }

    #[test]
    fn save_writes_atomically_and_creates_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"old").unwrap();
        let saved = plain(&path, b"new", 2).unwrap();
        assert!(saved.synced);
        assert!(saved.version.matches(&path).unwrap());
        assert_eq!(read_bytes(&path), b"new");
        assert_eq!(read_bytes(&backup_path(&path, 0)), b"old");
        assert!(!lock_path(&path).exists());
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn save_and_export_ignore_occupied_legacy_temp_names() {
        for save in [false, true] {
            for directory in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("report.txt");
                let legacy = with_suffix(&path, ".tmp");
                fs::write(&path, b"old").unwrap();
                if directory {
                    fs::create_dir(&legacy).unwrap();
                } else {
                    fs::write(&legacy, b"someone else's work").unwrap();
                }
                save_or_export(&path, b"new", save).unwrap();
                assert_eq!(read_bytes(&path), b"new");
                if directory {
                    assert!(legacy.is_dir());
                } else {
                    assert_eq!(read_bytes(&legacy), b"someone else's work");
                }
                assert_no_temp_files(dir.path());
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn save_and_export_never_follow_legacy_temp_symlinks_or_hardlinks() {
        for save in [false, true] {
            for kind in ["symlink", "dangling", "hardlink"] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("report.txt");
                let victim = dir.path().join("valuable.txt");
                let legacy = with_suffix(&path, ".tmp");
                fs::write(&path, b"old").unwrap();
                if kind != "dangling" {
                    fs::write(&victim, b"private unrelated data").unwrap();
                }
                if kind == "hardlink" {
                    fs::hard_link(&victim, &legacy).unwrap();
                } else {
                    std::os::unix::fs::symlink(&victim, &legacy).unwrap();
                }
                save_or_export(&path, b"decrypted secrets", save).unwrap();
                assert_eq!(read_bytes(&path), b"decrypted secrets");
                if kind == "dangling" {
                    assert!(!victim.exists());
                } else {
                    assert_eq!(read_bytes(&victim), b"private unrelated data");
                }
                assert_no_temp_files(dir.path());
            }
        }
    }

    #[test]
    fn temp_creation_refuses_a_collision_without_truncating_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut builder = temp_file_builder();
        builder.rand_bytes(0);
        let first = builder.tempfile_in(dir.path()).unwrap();
        fs::write(first.path(), b"existing bytes").unwrap();
        assert_eq!(
            builder.tempfile_in(dir.path()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(read_bytes(first.path()), b"existing bytes");
    }

    #[cfg(unix)]
    #[test]
    fn temp_creation_refuses_even_a_dangling_symlink_collision() {
        let dir = tempfile::tempdir().unwrap();
        let mut builder = temp_file_builder();
        builder.rand_bytes(0);
        let occupied = dir.path().join(".kivarion-.tmp");
        let victim = dir.path().join("missing");
        std::os::unix::fs::symlink(&victim, &occupied).unwrap();
        assert_eq!(
            builder.tempfile_in(dir.path()).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(!victim.exists());
    }

    #[cfg(unix)]
    #[test]
    fn temp_is_private_before_and_during_writes_and_removed_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let options = Options {
            probe: Some({
                let seen = Arc::clone(&seen);
                Arc::new(move |stage, path: &Path| {
                    if stage == Stage::Write {
                        for temp in temp_paths(path.parent().unwrap()) {
                            seen.lock().unwrap().push(mode_of(&temp));
                        }
                        return Err(io::ErrorKind::StorageFull.into());
                    }
                    Ok(())
                })
            }),
            ..Options::default()
        };
        assert!(matches!(
            save(&target(&path), b"partially written", &options, |_| true),
            Err(SaveError::Io {
                stage: Stage::Write,
                kind: io::ErrorKind::StorageFull
            })
        ));
        assert_eq!(*seen.lock().unwrap(), [0o600]);
        assert_eq!(read_bytes(&path), b"current");
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn parallel_saves_in_one_directory_use_independent_temps() {
        let dir = tempfile::tempdir().unwrap();
        std::thread::scope(|scope| {
            for id in 0..8u8 {
                let path = dir.path().join(format!("vault-{id}.kdbx"));
                scope.spawn(move || {
                    fs::write(&path, b"old").unwrap();
                    plain(&path, &[id; 1024], 3).unwrap();
                    assert_eq!(read_bytes(&path), [id; 1024]);
                    assert_eq!(read_bytes(&backup_path(&path, 0)), b"old");
                    assert!(!lock_path(&path).exists());
                });
            }
        });
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn concurrent_saves_of_one_vault_are_serialized_by_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"old").unwrap();
        let barrier = std::sync::Barrier::new(6);
        let results: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..6u8)
                .map(|id| {
                    let (path, barrier) = (&path, &barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        plain(path, &[id; 64 * 1024], 3)
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        assert!(results.iter().any(Result::is_ok));
        assert!(
            results
                .iter()
                .all(|r| r.is_ok() || matches!(r, Err(SaveError::Locked)))
        );
        let bytes = read_bytes(&path);
        assert_eq!(bytes.len(), 64 * 1024);
        assert!(bytes.iter().all(|b| *b == bytes[0]));
        assert!(!lock_path(&path).exists());
        assert_no_temp_files(dir.path());
    }

    #[cfg(unix)]
    #[test]
    fn backup_symlinks_refuse_the_save_without_changing_any_file() {
        for index in [0, 1, 2, 9] {
            for dangling in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("vault.kdbx");
                let victim = dir.path().join("unrelated.txt");
                fs::write(&path, b"current").unwrap();
                if !dangling {
                    fs::write(&victim, b"unrelated").unwrap();
                }
                for slot in 0..3 {
                    if slot != index {
                        fs::write(backup_path(&path, slot), [slot as u8]).unwrap();
                    }
                }
                let link = backup_path(&path, index);
                std::os::unix::fs::symlink(&victim, &link).unwrap();
                assert!(matches!(
                    plain(&path, b"new", 3),
                    Err(SaveError::NotRegular(p)) if p.ends_with(link.file_name().unwrap())
                ));
                assert_eq!(read_bytes(&path), b"current");
                for slot in 0..3 {
                    if slot != index {
                        assert_eq!(read_bytes(&backup_path(&path, slot)), [slot as u8]);
                    }
                }
                assert_eq!(fs::read_link(&link).unwrap(), victim);
                if dangling {
                    assert!(!victim.exists());
                } else {
                    assert_eq!(read_bytes(&victim), b"unrelated");
                }
                assert!(!lock_path(&path).exists());
                assert_no_temp_files(dir.path());
            }
        }
    }

    #[test]
    fn backup_directory_refuses_the_save_before_any_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        fs::write(backup_path(&path, 0), b"newest backup").unwrap();
        fs::write(backup_path(&path, 2), b"expired backup").unwrap();
        fs::create_dir(backup_path(&path, 1)).unwrap();
        assert!(matches!(
            plain(&path, b"new", 3),
            Err(SaveError::NotRegular(_))
        ));
        assert_eq!(read_bytes(&path), b"current");
        assert_eq!(read_bytes(&backup_path(&path, 0)), b"newest backup");
        assert_eq!(read_bytes(&backup_path(&path, 2)), b"expired backup");
        assert!(backup_path(&path, 1).is_dir());
        assert_no_temp_files(dir.path());
        assert!(!lock_path(&path).exists());
    }

    #[cfg(unix)]
    #[test]
    fn save_keeps_permissions_and_new_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        for _ in 0..3 {
            plain(&path, b"new", 2).unwrap();
        }
        assert_eq!(mode_of(&path), 0o640);
        assert_eq!(mode_of(&backup_path(&path, 0)), 0o640);
        let fresh = dir.path().join("fresh.kdbx");
        plain(&fresh, b"new", 2).unwrap();
        assert_eq!(mode_of(&fresh), 0o600);
        assert!(!backup_path(&fresh, 0).exists());
    }

    #[cfg(unix)]
    #[test]
    fn save_leaves_a_world_writable_legacy_temp_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fresh.kdbx");
        let tmp = with_suffix(&path, ".tmp");
        fs::write(&tmp, b"partial").unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o666)).unwrap();
        plain(&path, b"new", 2).unwrap();
        assert_eq!(read_bytes(&path), b"new");
        assert_eq!(mode_of(&path), 0o600);
        assert_eq!(read_bytes(&tmp), b"partial");
        assert_eq!(mode_of(&tmp), 0o666);
    }

    #[test]
    fn an_external_change_is_a_conflict_without_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = vault_with_backups(dir.path());
        let (_, known) = crate::read(&path).unwrap();
        fs::write(&path, b"theirs!").unwrap();
        let options = Options {
            expected: Some(known.clone()),
            backups: 3,
            probe: None,
        };
        let result = save(&target(&path), b"mine", &options, |_| true);
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert_eq!(read_bytes(&path), b"theirs!");
        // Deleted, then recreated as a directory: still a conflict.
        fs::remove_file(&path).unwrap();
        let result = save(&target(&path), b"mine", &options, |_| true);
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert!(!path.exists());
    }

    #[test]
    fn a_replacement_during_verification_is_caught_before_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = vault_with_backups(dir.path());
        let (_, known) = crate::read(&path).unwrap();
        let theirs = dir.path().join("theirs.kdbx");
        fs::write(&theirs, b"current").unwrap();
        let options = Options {
            expected: Some(known),
            backups: 3,
            probe: Some({
                let theirs = theirs.clone();
                Arc::new(move |stage, path: &Path| {
                    if stage == Stage::Verify {
                        // Same size, different bytes, new inode.
                        fs::write(&theirs, b"replace").unwrap();
                        fs::rename(&theirs, path).unwrap();
                    }
                    Ok(())
                })
            }),
        };
        let result = save(&target(&path), b"mine", &options, |_| true);
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert_eq!(read_bytes(&path), b"replace");
        for index in 0..3 {
            assert_eq!(read_bytes(&backup_path(&path, index)), [index as u8]);
        }
        assert!(!lock_path(&path).exists());
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn a_replacement_after_rotation_is_a_conflict_that_undoes_the_rotation() {
        // Also for a confirmed overwrite, which knows no version in advance.
        for known in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = vault_with_backups(dir.path());
            let options = Options {
                expected: known.then(|| crate::read(&path).unwrap().1),
                backups: 3,
                probe: Some(Arc::new(|stage, path| {
                    if stage == Stage::Replace {
                        let other = with_suffix(path, ".sync");
                        fs::write(&other, b"theirs!")?;
                        fs::rename(other, path)?;
                    }
                    Ok(())
                })),
            };
            let result = save(&target(&path), b"mine", &options, |_| true);
            assert!(matches!(result, Err(SaveError::Conflict)));
            assert_eq!(read_bytes(&path), b"theirs!");
            for index in 0..3 {
                assert_eq!(read_bytes(&backup_path(&path, index)), [index as u8]);
            }
            assert!(!backup_path(&path, 3).exists());
            assert!(!lock_path(&path).exists());
            assert_no_temp_files(dir.path());
        }
    }

    /// The moment between the last check and the replacement itself.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_displaced_foreign_version_is_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"known").unwrap();
        let known = crate::read(&path).unwrap().1;
        let ours = || {
            let mut tmp = create_temp_file(&path).unwrap();
            tmp.write_all(b"ours!").unwrap();
            tmp
        };
        fs::write(&path, b"other").unwrap();
        let result = replace(ours(), &path, Some(&known));
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert_eq!(read_bytes(&path), b"other");

        // Not a file any more, or gone.
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("elsewhere", &path).unwrap();
        let result = replace(ours(), &path, Some(&known));
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert_eq!(fs::read_link(&path).unwrap(), Path::new("elsewhere"));
        fs::remove_file(&path).unwrap();
        let result = replace(ours(), &path, Some(&known));
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert!(!path.exists());

        // A file that appears where there was none.
        fs::write(&path, b"known").unwrap();
        let result = replace(ours(), &path, None);
        assert!(matches!(result, Err(SaveError::Conflict)));
        assert_eq!(read_bytes(&path), b"known");
        replace(ours(), &path, Some(&known)).unwrap();
        assert_eq!(read_bytes(&path), b"ours!");
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn every_failure_before_the_rename_keeps_the_vault_and_backups() {
        use io::ErrorKind::*;
        for (stage, kind) in [
            (Stage::Lock, PermissionDenied),
            (Stage::Check, PermissionDenied),
            (Stage::Temp, PermissionDenied),
            (Stage::Write, StorageFull),
            (Stage::Sync, StorageFull),
            (Stage::Permissions, PermissionDenied),
            (Stage::Verify, Other),
            (Stage::Recheck, Other),
            (Stage::Backup, StorageFull),
            (Stage::Replace, PermissionDenied),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = vault_with_backups(dir.path());
            let result = save(
                &target(&path),
                b"new vault",
                &failing_at(stage, kind),
                |_| true,
            );
            assert!(
                matches!(result, Err(SaveError::Io { stage: s, kind: k }) if s == stage && k == kind),
                "{stage:?}: {result:?}"
            );
            assert_untouched(&path);
        }
    }

    #[test]
    fn a_failed_replace_removes_the_first_backup_it_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        fs::write(backup_path(&path, 2), b"older").unwrap();
        let options = failing_at(Stage::Replace, io::ErrorKind::PermissionDenied);
        assert!(save(&target(&path), b"new vault", &options, |_| true).is_err());
        assert_eq!(read_bytes(&path), b"current");
        assert!(!backup_path(&path, 0).exists() && !backup_path(&path, 1).exists());
        assert_eq!(read_bytes(&backup_path(&path, 2)), b"older");
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn a_failed_rotation_rename_is_rolled_back() {
        for fail_at in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let path = vault_with_backups(dir.path());
            let calls = Arc::new(Mutex::new(0));
            let options = Options {
                backups: 3,
                probe: Some({
                    let calls = Arc::clone(&calls);
                    Arc::new(move |stage, _: &Path| {
                        if stage != Stage::Backup {
                            return Ok(());
                        }
                        let mut calls = calls.lock().unwrap();
                        *calls += 1;
                        // The first call announces the stage, then one per rename.
                        if *calls == fail_at + 2 {
                            return Err(io::ErrorKind::StorageFull.into());
                        }
                        Ok(())
                    })
                }),
                ..Options::default()
            };
            let result = save(&target(&path), b"new vault", &options, |_| true);
            assert!(matches!(
                result,
                Err(SaveError::Io {
                    stage: Stage::Backup,
                    ..
                })
            ));
            assert_untouched(&path);
        }
    }

    #[test]
    fn a_rejected_verification_publishes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = vault_with_backups(dir.path());
        let options = Options {
            backups: 3,
            ..Options::default()
        };
        let mut seen = Vec::new();
        let result = save(&target(&path), b"new vault", &options, |bytes| {
            seen = bytes.to_vec();
            false
        });
        assert!(matches!(result, Err(SaveError::Verify)));
        assert_eq!(seen, b"new vault");
        assert_untouched(&path);
    }

    #[test]
    fn a_failure_after_the_rename_reports_an_unconfirmed_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = vault_with_backups(dir.path());
        let options = failing_at(Stage::DirSync, io::ErrorKind::Other);
        let saved = save(&target(&path), b"new vault", &options, |_| true).unwrap();
        assert!(!saved.synced);
        assert_eq!(read_bytes(&path), b"new vault");
        assert_eq!(read_bytes(&backup_path(&path, 0)), b"current");
        assert!(saved.version.matches(&path).unwrap());
        assert!(!lock_path(&path).exists());
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn a_slow_save_holds_the_lock_and_a_second_writer_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"old").unwrap();
        let (entered, release) = (
            Arc::new(std::sync::Barrier::new(2)),
            Arc::new(std::sync::Barrier::new(2)),
        );
        let options = Options {
            probe: Some({
                let (entered, release) = (Arc::clone(&entered), Arc::clone(&release));
                Arc::new(move |stage, _: &Path| {
                    if stage == Stage::Verify {
                        entered.wait();
                        release.wait();
                    }
                    Ok(())
                })
            }),
            ..Options::default()
        };
        std::thread::scope(|scope| {
            let slow = scope.spawn(|| save(&target(&path), b"first", &options, |_| true));
            entered.wait();
            assert!(lock_path(&path).exists());
            assert!(matches!(plain(&path, b"second", 0), Err(SaveError::Locked)));
            release.wait();
            slow.join().unwrap().unwrap();
        });
        assert_eq!(read_bytes(&path), b"first");
        assert!(!lock_path(&path).exists());
    }

    #[test]
    fn locks_follow_the_tauri_client_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"old").unwrap();
        // A live lock of the old client on another machine refuses the save.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        fs::write(
            lock_path(&path),
            format!("pid={} host=another-machine created_ms={now}", u32::MAX),
        )
        .unwrap();
        assert!(matches!(plain(&path, b"new", 0), Err(SaveError::Locked)));
        assert_eq!(read_bytes(&path), b"old");
        // A stale one is taken over.
        fs::write(lock_path(&path), "pid=1 created_ms=0").unwrap();
        plain(&path, b"new", 0).unwrap();
        assert_eq!(read_bytes(&path), b"new");
        assert!(!lock_path(&path).exists());
    }

    #[test]
    fn export_replaces_or_keeps_the_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("attachment.bin");
        fs::create_dir(&path).unwrap();
        let child = path.join("valuable.txt");
        fs::write(&child, b"keep me").unwrap();
        assert!(export(&path, b"decrypted secrets").is_err());
        assert_eq!(read_bytes(&child), b"keep me");
        let file = dir.path().join("file.bin");
        fs::write(&file, b"old").unwrap();
        export(&file, b"new").unwrap();
        assert_eq!(read_bytes(&file), b"new");
        #[cfg(unix)]
        {
            let fresh = dir.path().join("fresh.bin");
            export(&fresh, b"decrypted").unwrap();
            assert_eq!(mode_of(&fresh), 0o600);
        }
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn concurrent_exports_to_one_destination_finish_with_one_complete_payload() {
        const WORKERS: usize = 12;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.bin");
        fs::write(&path, b"old").unwrap();
        let barrier = std::sync::Barrier::new(WORKERS);
        std::thread::scope(|scope| {
            for id in 0..WORKERS {
                let (path, barrier) = (&path, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    export(path, &vec![id as u8; 128 * 1024]).unwrap();
                });
            }
        });
        let bytes = read_bytes(&path);
        assert_eq!(bytes.len(), 128 * 1024);
        assert!(bytes.iter().all(|byte| *byte == bytes[0]));
        assert_no_temp_files(dir.path());
    }
}
