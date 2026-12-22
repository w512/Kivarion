//! Rotated backups `<vault>.bak`, `<vault>.bak.N`. Old copies move only by
//! rename, never by writing through a slot path, and every move is undone if
//! a later one fails.
use crate::{save::create_temp_file, with_suffix};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Upper bound when scanning slots, so slots left by a larger depth are found.
pub const MAX_BACKUP_SLOTS: u32 = 64;

/// `<path>.bak` for index 0, `<path>.bak.N` for N ≥ 1.
pub fn backup_path(target: &Path, index: u32) -> PathBuf {
    if index == 0 {
        with_suffix(target, ".bak")
    } else {
        with_suffix(target, &format!(".bak.{index}"))
    }
}

/// Copy through owned handles into a fresh 0600 file with the source's mode
/// and date; unlike `fs::copy`, it cannot write through a link.
fn copy_to_temp(source: &mut fs::File, target: &Path) -> io::Result<tempfile::NamedTempFile> {
    let mut temp = create_temp_file(target)?;
    io::copy(source, temp.as_file_mut())?;
    let meta = source.metadata()?;
    crate::save::apply_saved_file_permissions(temp.as_file(), Some(&meta.permissions()))?;
    // The restore list sorts by date, so a backup keeps its source's date.
    temp.as_file()
        .set_times(fs::FileTimes::new().set_modified(meta.modified()?))?;
    temp.as_file().sync_all()?;
    Ok(temp)
}

struct BackupSlot {
    index: u32,
    path: PathBuf,
    moved_to: Option<PathBuf>,
    // Expired slots wait at exclusive random names until commit.
    parked: Option<tempfile::TempPath>,
}

#[derive(Default)]
struct BackupRotation {
    slots: Vec<BackupSlot>,
    settled: bool,
}

#[derive(Debug)]
pub(crate) enum RotationError {
    /// Rotation failed and every previous backup is back in its slot.
    Failed(io::Error),
    /// A slot is a link, a directory or another special file.
    NotRegular(PathBuf),
    /// Rollback failed too. Each pair is (original slot, current location).
    Rollback(Vec<(PathBuf, PathBuf)>),
}

impl BackupRotation {
    fn rollback(&mut self) -> Result<(), Vec<(PathBuf, PathBuf)>> {
        if self.settled {
            return Ok(());
        }
        self.settled = true;
        // Ascending order vacates .bak.(i+1) before restoring original i+1.
        for i in 0..self.slots.len() {
            let Some(current) = self.slots[i].moved_to.clone() else {
                continue;
            };
            if fs::rename(&current, &self.slots[i].path).is_err() {
                // Stop: continuing could overwrite the copy whose restore just
                // failed. Keep every remaining original and report where it is.
                let mut recovery = Vec::new();
                for pending in &mut self.slots {
                    if let Some(current) = &pending.moved_to {
                        if let Some(parked) = &mut pending.parked {
                            parked.disable_cleanup(true);
                        }
                        recovery.push((pending.path.clone(), current.clone()));
                    }
                }
                return Err(recovery);
            }
            self.slots[i].moved_to = None;
        }
        Ok(())
    }
}

impl Drop for BackupRotation {
    fn drop(&mut self) {
        // Unwinding: restore what can be restored; recovery paths are kept.
        let _ = self.rollback();
    }
}

/// Rotated slots that are not final yet. The caller commits after the vault
/// itself is replaced; dropping or rolling back puts every backup back.
pub(crate) struct Rotation {
    inner: BackupRotation,
    installed: Option<PathBuf>,
}

impl Rotation {
    pub fn commit(mut self) {
        // Only now may the parked expired slots be deleted (by their TempPath).
        self.inner.settled = true;
        self.installed = None;
    }

    pub fn rollback(mut self) -> Result<(), Vec<(PathBuf, PathBuf)>> {
        self.undo()
    }

    fn undo(&mut self) -> Result<(), Vec<(PathBuf, PathBuf)>> {
        self.inner.rollback()?;
        // Slot 0 was empty: remove the copy of the current vault put there.
        if let Some(path) = self.installed.take() {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}

impl Drop for Rotation {
    fn drop(&mut self) {
        if !self.inner.settled {
            let _ = self.undo();
        }
    }
}

#[cfg(test)]
pub(crate) fn rotate_backups(target: &Path, depth: u32) -> Result<(), RotationError> {
    rotate_backups_with(target, depth, |_, _| Ok(())).map(Rotation::commit)
}

/// Prepare the new backup before touching old ones and inspect every slot
/// without following links. `before_rename` injects failures in tests;
/// rollback always uses the real filesystem.
pub(crate) fn rotate_backups_with(
    target: &Path,
    depth: u32,
    mut before_rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<Rotation, RotationError> {
    let mut rotation = BackupRotation::default();
    if depth == 0 {
        rotation.settled = true;
        return Ok(Rotation {
            inner: rotation,
            installed: None,
        });
    }
    if depth > MAX_BACKUP_SLOTS {
        return Err(RotationError::Failed(io::Error::other(
            "backup depth exceeds slot limit",
        )));
    }
    let failed = RotationError::Failed;
    let mut current = fs::File::open(target).map_err(failed)?;
    let newest = copy_to_temp(&mut current, target).map_err(failed)?;
    for index in 0..MAX_BACKUP_SLOTS {
        let path = backup_path(target, index);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => rotation.slots.push(BackupSlot {
                index,
                path,
                moved_to: None,
                parked: None,
            }),
            Ok(_) => return Err(RotationError::NotRegular(path)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(failed(e)),
        }
    }
    let slot0_empty = rotation.slots.first().is_none_or(|s| s.index != 0);

    let result = (|| {
        for slot in rotation.slots.iter_mut().rev() {
            if slot.index >= depth - 1 {
                let parked = create_temp_file(target)?.into_temp_path();
                before_rename(&slot.path, &parked)?;
                fs::rename(&slot.path, &parked)?;
                slot.moved_to = Some(parked.to_path_buf());
                slot.parked = Some(parked);
            } else {
                let destination = backup_path(target, slot.index + 1);
                before_rename(&slot.path, &destination)?;
                fs::rename(&slot.path, &destination)?;
                slot.moved_to = Some(destination);
            }
        }
        let destination = backup_path(target, 0);
        before_rename(newest.path(), &destination)?;
        newest.persist(destination).map_err(|e| e.error)?;
        Ok(())
    })();
    if let Err(error) = result {
        return match rotation.rollback() {
            Ok(()) => Err(RotationError::Failed(error)),
            Err(recovery) => Err(RotationError::Rollback(recovery)),
        };
    }
    Ok(Rotation {
        inner: rotation,
        installed: slot0_empty.then(|| backup_path(target, 0)),
    })
}

/// One rotated backup, as offered for restore.
#[derive(Clone, Debug)]
pub struct Backup {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub size: u64,
}

/// Every regular-file slot, newest first. Gaps do not end the scan; links
/// are left out because a restore never reads through them.
pub fn list_backups(target: &crate::Target) -> Vec<Backup> {
    let mut out: Vec<_> = (0..MAX_BACKUP_SLOTS)
        .filter_map(|index| {
            let path = backup_path(target.path(), index);
            let meta = fs::symlink_metadata(&path).ok().filter(|m| m.is_file())?;
            Some(Backup {
                modified: meta.modified().ok(),
                size: meta.len(),
                path,
            })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.modified));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn backup_path_uses_expected_rotation_names() {
        let target = Path::new("vault.kdbx");
        assert_eq!(backup_path(target, 0), PathBuf::from("vault.kdbx.bak"));
        assert_eq!(backup_path(target, 1), PathBuf::from("vault.kdbx.bak.1"));
        assert_eq!(backup_path(target, 7), PathBuf::from("vault.kdbx.bak.7"));
    }

    #[test]
    fn rotate_backups_shifts_existing_backups_and_keeps_depth() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        fs::write(&target, b"current").unwrap();
        fs::write(backup_path(&target, 0), b"backup-0").unwrap();
        fs::write(backup_path(&target, 1), b"backup-1").unwrap();
        fs::write(backup_path(&target, 2), b"too-old").unwrap();
        rotate_backups(&target, 3).unwrap();
        assert_eq!(read_bytes(&backup_path(&target, 0)), b"current");
        assert_eq!(read_bytes(&backup_path(&target, 1)), b"backup-0");
        assert_eq!(read_bytes(&backup_path(&target, 2)), b"backup-1");
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn rotate_backups_drops_slots_left_behind_by_a_larger_depth() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        fs::write(&target, b"current").unwrap();
        for index in 0..6 {
            fs::write(backup_path(&target, index), format!("old-{index}")).unwrap();
        }
        rotate_backups(&target, 2).unwrap();
        assert_eq!(read_bytes(&backup_path(&target, 0)), b"current");
        assert_eq!(read_bytes(&backup_path(&target, 1)), b"old-0");
        for index in 2..6 {
            assert!(!backup_path(&target, index).exists());
        }
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn rotation_read_failure_preserves_all_previous_backups() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("missing.kdbx");
        for index in 0..5 {
            fs::write(backup_path(&target, index), [index as u8]).unwrap();
        }
        assert!(matches!(
            rotate_backups(&target, 2),
            Err(RotationError::Failed(_))
        ));
        for index in 0..5 {
            assert_eq!(read_bytes(&backup_path(&target, index)), [index as u8]);
        }
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn rotation_rolls_back_every_commit_failure_including_deleted_and_empty_slots() {
        // Changes are: park slot 4; move 2 → 3; move 0 → 1; install new 0.
        for fail_at in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("vault.kdbx");
            fs::write(&target, b"current").unwrap();
            for index in [0, 2, 4] {
                fs::write(backup_path(&target, index), [index as u8]).unwrap();
            }
            let mut calls = 0;
            let error = rotate_backups_with(&target, 4, |_, _| {
                let call = calls;
                calls += 1;
                if call == fail_at {
                    return Err(io::Error::other("injected rotation failure"));
                }
                Ok(())
            })
            .err()
            .unwrap();
            assert!(
                matches!(error, RotationError::Failed(e) if e.to_string().contains("injected"))
            );
            assert_eq!(calls, fail_at + 1);
            assert_eq!(read_bytes(&target), b"current");
            for index in [0, 2, 4] {
                assert_eq!(read_bytes(&backup_path(&target, index)), [index as u8]);
            }
            for index in [1, 3] {
                assert!(!backup_path(&target, index).exists());
            }
            assert_no_temp_files(dir.path());
        }
    }

    #[test]
    fn rotation_guard_restores_previous_backups_during_unwinding() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        fs::write(&target, b"current").unwrap();
        for index in 0..4 {
            fs::write(backup_path(&target, index), [index as u8]).unwrap();
        }
        let failure = std::panic::catch_unwind(|| {
            let _ = rotate_backups_with(&target, 2, |from, to| {
                if from
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".kivarion-")
                    && to == backup_path(&target, 0)
                {
                    panic!("injected panic before commit");
                }
                Ok(())
            });
        });
        assert!(failure.is_err());
        assert_eq!(read_bytes(&target), b"current");
        for index in 0..4 {
            assert_eq!(read_bytes(&backup_path(&target, index)), [index as u8]);
        }
        assert_no_temp_files(dir.path());
    }

    #[test]
    fn failed_rollback_keeps_the_previous_backup_and_reports_its_recovery_path() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        fs::write(&target, b"current").unwrap();
        fs::write(backup_path(&target, 0), b"newest").unwrap();
        fs::write(backup_path(&target, 1), b"older").unwrap();
        let error = rotate_backups_with(&target, 2, |from, to| {
            if from
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".kivarion-")
                && to == backup_path(&target, 0)
            {
                // Slot 0 has moved to 1. Blocking its restore must also keep
                // the older original parked, rather than overwriting slot 1.
                fs::create_dir(to).unwrap();
                return Err(io::Error::other("injected failure with blocked rollback"));
            }
            Ok(())
        })
        .err()
        .unwrap();
        let RotationError::Rollback(recovery) = error else {
            panic!("rollback failure was not reported");
        };
        assert_eq!(read_bytes(&target), b"current");
        assert!(backup_path(&target, 0).is_dir());
        assert_eq!(read_bytes(&backup_path(&target, 1)), b"newest");
        let parked = temp_paths(dir.path());
        assert_eq!(parked.len(), 1);
        assert_eq!(read_bytes(&parked[0]), b"older");
        assert!(recovery.contains(&(backup_path(&target, 1), parked[0].clone())));
        assert!(recovery.contains(&(backup_path(&target, 0), backup_path(&target, 1))));
    }

    #[test]
    fn rotation_preserves_backup_dates_for_restore_ordering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        let target = crate::Target::new(&path).unwrap();
        let previous = backup_path(target.path(), 0);
        fs::write(&previous, b"older").unwrap();
        let old_time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        fs::File::options()
            .write(true)
            .open(&previous)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        let current_time = fs::metadata(&path).unwrap().modified().unwrap();
        rotate_backups(target.path(), 2).unwrap();
        let slot = |i| backup_path(target.path(), i);
        assert_eq!(fs::metadata(slot(1)).unwrap().modified().unwrap(), old_time);
        assert_eq!(
            fs::metadata(slot(0)).unwrap().modified().unwrap(),
            current_time
        );
        let backups = list_backups(&target);
        assert_eq!(backups[0].path, slot(0));
        assert_eq!(backups[1].path, slot(1));
    }

    #[test]
    fn list_backups_reports_slots_after_a_gap_and_skips_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, b"current").unwrap();
        let target = crate::Target::new(&path).unwrap();
        fs::write(backup_path(target.path(), 0), b"newest").unwrap();
        fs::write(backup_path(target.path(), 2), b"older").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&path, backup_path(target.path(), 3)).unwrap();
        let paths: Vec<_> = list_backups(&target).into_iter().map(|b| b.path).collect();
        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&backup_path(target.path(), 2)));
    }

    #[cfg(unix)]
    #[test]
    fn backup_hardlink_is_replaced_without_writing_to_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        let victim = dir.path().join("unrelated.txt");
        fs::write(&target, b"current").unwrap();
        fs::write(&victim, b"unrelated").unwrap();
        fs::hard_link(&victim, backup_path(&target, 0)).unwrap();
        rotate_backups(&target, 2).unwrap();
        assert_eq!(read_bytes(&victim), b"unrelated");
        assert_eq!(read_bytes(&backup_path(&target, 0)), b"current");
        assert_eq!(read_bytes(&backup_path(&target, 1)), b"unrelated");
        assert_no_temp_files(dir.path());
    }
}
