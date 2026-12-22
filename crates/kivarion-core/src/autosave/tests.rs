use super::*;
use std::{
    collections::HashMap,
    fs, io,
    path::PathBuf,
    sync::{Barrier, atomic::AtomicBool},
};
use storage::{Stage, backup_path};

const PASSWORD: &str = "autosave-test";
const WAIT: Duration = Duration::from_secs(20);

/// A KDBX 4.1 file with a cheap KDF, so every test can afford many writes.
fn vault(dir: &Path, name: &str) -> PathBuf {
    let mut db = Database::new();
    db.config.kdf_config = keepass::config::KdfConfig::Argon2id {
        iterations: 1,
        memory: 1024 * 1024,
        parallelism: 1,
        version: argon2::Version::Version13,
    };
    db.root_mut().name = "Root".into();
    db.root_mut()
        .add_entry()
        .set_unprotected("Title", "Original");
    let path = dir.join(name);
    let mut bytes = Vec::new();
    db.save(&mut bytes, DatabaseKey::new().with_password(PASSWORD))
        .unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn open(path: &Path, delay: u64, probe: Option<storage::Probe>) -> Session {
    let session = Session::default();
    session.tune(Duration::from_millis(delay), 3, probe);
    assert!(
        session
            .open_vault(path, Some(PASSWORD.into()), None)
            .unwrap()
            .autosave
    );
    session
}

fn root(s: &Session) -> String {
    s.list_groups().unwrap()[0].id.clone()
}

fn add(s: &Session, title: &str) -> String {
    s.save_entry(
        None,
        root(s),
        HashMap::from([("Title".to_string(), title.to_string())]),
    )
    .unwrap()
}

/// Titles in the file on disk, read by an independent session.
fn titles_on_disk(path: &Path, password: &str) -> Result<Vec<String>> {
    let reader = Session::default();
    reader.open_vault(path, Some(password.into()), None)?;
    let mut titles: Vec<_> = reader.search("")?.into_iter().map(|r| r.title).collect();
    titles.sort();
    Ok(titles)
}

fn until(s: &Session, done: impl Fn(&SaveStatus) -> bool) -> SaveStatus {
    let deadline = Instant::now() + WAIT;
    let mut status = s.save_status().unwrap();
    while !done(&status) {
        assert!(Instant::now() < deadline, "timed out in {:?}", status.state);
        status = s
            .wait_status(status.epoch, Duration::from_millis(200))
            .unwrap();
    }
    status
}

fn saved(s: &Session) -> SaveStatus {
    until(s, |st| st.state == SaveState::Saved)
}

/// Counts replacements and can hold or fail a chosen stage.
#[derive(Default)]
struct Faults {
    replaced: AtomicU64,
    fail: Mutex<Option<(Stage, io::ErrorKind)>>,
    hold: Mutex<Option<(Stage, Arc<Barrier>)>>,
}

impl Faults {
    fn probe(self: &Arc<Self>) -> storage::Probe {
        let faults = Arc::clone(self);
        Arc::new(move |stage, _| {
            if stage == Stage::Replace {
                faults.replaced.fetch_add(1, Ordering::SeqCst);
            }
            let hold = faults.hold.lock().unwrap().clone();
            if let Some((at, gate)) = hold
                && at == stage
            {
                *faults.hold.lock().unwrap() = None;
                gate.wait();
                gate.wait();
            }
            match *faults.fail.lock().unwrap() {
                Some((at, kind)) if at == stage => Err(kind.into()),
                _ => Ok(()),
            }
        })
    }

    /// The next write stops at `stage` until the second `wait()`.
    fn hold(&self, stage: Stage) -> Arc<Barrier> {
        let gate = Arc::new(Barrier::new(2));
        *self.hold.lock().unwrap() = Some((stage, Arc::clone(&gate)));
        gate
    }

    fn writes(&self) -> u64 {
        self.replaced.load(Ordering::SeqCst)
    }
}

#[test]
fn rapid_edits_are_coalesced_into_one_write_with_a_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let original = fs::read(&path).unwrap();
    let faults = Arc::new(Faults::default());
    let s = open(&path, 300, Some(faults.probe()));
    assert_eq!(s.save_status().unwrap().state, SaveState::Saved);
    let start = Instant::now();
    for i in 0..5 {
        add(&s, &format!("Entry {i}"));
        std::thread::sleep(Duration::from_millis(40));
    }
    let status = s.save_status().unwrap();
    assert_eq!((status.revision, status.saved), (5, 0));
    assert_eq!(status.state, SaveState::Pending);
    let status = saved(&s);
    assert!(start.elapsed() >= Duration::from_millis(300 + 4 * 40));
    assert_eq!((status.revision, status.saved), (5, 5));
    assert_eq!(faults.writes(), 1);
    assert_eq!(titles_on_disk(&path, PASSWORD).unwrap().len(), 6);
    assert_eq!(fs::read(backup_path(&path, 0)).unwrap(), original);
    // Nothing new: no further write.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(faults.writes(), 1);
}

#[test]
fn a_revision_that_arrives_during_a_write_is_written_next() {
    for stage in [Stage::Verify, Stage::DirSync] {
        let dir = tempfile::tempdir().unwrap();
        let path = vault(dir.path(), "vault.kdbx");
        let faults = Arc::new(Faults::default());
        let s = open(&path, 20, Some(faults.probe()));
        let gate = faults.hold(stage);
        add(&s, "First");
        gate.wait();
        assert_eq!(s.save_status().unwrap().state, SaveState::Saving);
        // Edited while revision 1 is being written (before or after the rename).
        add(&s, "Second");
        assert_eq!(s.save_status().unwrap().revision, 2);
        gate.wait();
        let status = s.flush().unwrap();
        assert_eq!((status.state, status.saved), (SaveState::Saved, 2));
        assert_eq!(faults.writes(), 2);
        assert_eq!(
            titles_on_disk(&path, PASSWORD).unwrap(),
            ["First", "Original", "Second"]
        );
    }
}

#[test]
fn flush_skips_the_delay_and_closing_afterwards_keeps_the_last_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let s = open(&path, 60_000, Some(faults.probe()));
    let gate = faults.hold(Stage::Verify);
    let first = add(&s, "Draft");
    s.flush_async_for_test();
    gate.wait();
    s.save_entry(
        Some(first),
        root(&s),
        HashMap::from([("Title".to_string(), "Final".to_string())]),
    )
    .unwrap();
    gate.wait();
    // The lock path: flush everything, then close.
    let status = s.flush().unwrap();
    assert_eq!(status.saved, 2);
    s.lock();
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Final", "Original"]
    );
}

impl Session {
    fn flush_async_for_test(&self) {
        let _ = self.with_state(|w| {
            w.queue.flush = true;
            Ok(())
        });
    }
}

#[test]
fn a_full_disk_stops_the_queue_until_an_explicit_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let original = fs::read(&path).unwrap();
    let faults = Arc::new(Faults::default());
    *faults.fail.lock().unwrap() = Some((Stage::Write, io::ErrorKind::StorageFull));
    let s = open(&path, 20, Some(faults.probe()));
    add(&s, "Mine");
    let status = until(&s, |st| st.state == SaveState::Failed);
    assert_eq!(status.problem, Some(Problem::NoSpace));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!backup_path(&path, 0).exists());
    // More edits and a flush do not retry behind the user's back.
    add(&s, "More");
    std::thread::sleep(Duration::from_millis(150));
    let status = s.flush().unwrap();
    assert_eq!(status.state, SaveState::Failed);
    assert_eq!(fs::read(&path).unwrap(), original);
    *faults.fail.lock().unwrap() = None;
    s.retry().unwrap();
    assert_eq!(s.flush().unwrap().saved, 2);
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Mine", "More", "Original"]
    );
}

#[test]
fn rotation_failures_keep_the_vault_and_every_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    for i in 0..3 {
        fs::write(backup_path(&path, i), [i as u8]).unwrap();
    }
    let current = fs::read(&path).unwrap();
    let faults = Arc::new(Faults::default());
    *faults.fail.lock().unwrap() = Some((Stage::Backup, io::ErrorKind::PermissionDenied));
    let s = open(&path, 20, Some(faults.probe()));
    add(&s, "Mine");
    let status = until(&s, |st| st.state == SaveState::Failed);
    assert_eq!(status.problem, Some(Problem::Backup));
    assert_eq!(fs::read(&path).unwrap(), current);
    for i in 0..3 {
        assert_eq!(fs::read(backup_path(&path, i)).unwrap(), [i as u8]);
    }
    // A link in a slot is refused before anything moves.
    *faults.fail.lock().unwrap() = None;
    #[cfg(unix)]
    {
        fs::remove_file(backup_path(&path, 1)).unwrap();
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), backup_path(&path, 1)).unwrap();
        s.retry().unwrap();
        let status = s.flush().unwrap();
        assert_eq!(status.problem, Some(Problem::Link));
        assert!(status.detail.unwrap().ends_with("vault.kdbx.bak.1"));
        assert_eq!(fs::read(&path).unwrap(), current);
        fs::remove_file(backup_path(&path, 1)).unwrap();
    }
    s.retry().unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert_eq!(fs::read(backup_path(&path, 0)).unwrap(), current);
}

#[test]
fn an_interrupted_write_leaves_a_whole_old_or_new_file_and_says_which() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let s = open(&path, 20, Some(faults.probe()));
    *faults.fail.lock().unwrap() = Some((Stage::Replace, io::ErrorKind::PermissionDenied));
    add(&s, "Before");
    let status = s.flush().unwrap();
    assert_eq!((status.problem, status.saved), (Some(Problem::Access), 0));
    assert!(status.detail.unwrap().starts_with("Replace"));
    assert_eq!(titles_on_disk(&path, PASSWORD).unwrap(), ["Original"]);

    *faults.fail.lock().unwrap() = Some((Stage::DirSync, io::ErrorKind::Other));
    s.retry().unwrap();
    let status = s.flush().unwrap();
    assert_eq!(
        (status.problem, status.saved, status.revision),
        (Some(Problem::Unconfirmed), 1, 1)
    );
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Before", "Original"]
    );
    // The retry writes the same data again to confirm it.
    *faults.fail.lock().unwrap() = None;
    s.retry().unwrap();
    let status = s.flush().unwrap();
    assert_eq!((status.state, status.saved), (SaveState::Saved, 2));
}

/// Writes a different revision of the vault, as another client would.
fn external_edit(path: &Path, title: &str) {
    let mut db = decode(
        &fs::read(path).unwrap(),
        DatabaseKey::new().with_password(PASSWORD),
    )
    .unwrap();
    db.root_mut().add_entry().set_unprotected("Title", title);
    let mut bytes = Vec::new();
    db.save(&mut bytes, DatabaseKey::new().with_password(PASSWORD))
        .unwrap();
    let incoming = path.with_extension("incoming");
    fs::write(&incoming, bytes).unwrap();
    fs::rename(incoming, path).unwrap();
}

#[test]
fn an_external_change_is_a_conflict_resolved_by_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let s = open(&path, 20, None);
    external_edit(&path, "Theirs");
    add(&s, "Mine");
    let status = until(&s, |st| st.state == SaveState::Conflict);
    assert_eq!(status.problem, Some(Problem::Conflict));
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Original", "Theirs"]
    );
    // A retry alone never overwrites.
    s.retry().unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Conflict);
    s.overwrite().unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Mine", "Original"]
    );
    // Their version is kept as the newest backup.
    let backup = Session::default();
    backup
        .open_vault(&backup_path(&path, 0), Some(PASSWORD.into()), None)
        .unwrap();
    assert_eq!(backup.search("theirs").unwrap().len(), 1);
}

#[test]
fn an_external_change_is_a_conflict_resolved_by_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let s = open(&path, 20, None);
    add(&s, "Mine");
    saved(&s);
    external_edit(&path, "Theirs");
    let disk = fs::read(&path).unwrap();
    add(&s, "Lost");
    until(&s, |st| st.state == SaveState::Conflict);
    s.reload().unwrap();
    let status = s.save_status().unwrap();
    assert_eq!(status.state, SaveState::Saved);
    assert_eq!(status.revision, status.saved);
    let mut titles: Vec<_> = s.search("").unwrap().into_iter().map(|r| r.title).collect();
    titles.sort();
    assert_eq!(titles, ["Mine", "Original", "Theirs"]);
    assert_eq!(titles, titles_on_disk(&path, PASSWORD).unwrap());
    assert_eq!(fs::read(&path).unwrap(), disk);
    // Editing continues against the reloaded version without a conflict.
    add(&s, "After reload");
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert_eq!(titles_on_disk(&path, PASSWORD).unwrap().len(), 4);
}

#[test]
fn two_sessions_on_one_file_never_overwrite_each_other() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let first = open(&path, 20, Some(faults.probe()));
    let second = open(&path, 20, None);
    let gate = faults.hold(Stage::Verify);
    add(&first, "First");
    gate.wait();
    // While the first holds the save lock, the second is refused.
    add(&second, "Second");
    let status = second.flush().unwrap();
    assert_eq!(status.problem, Some(Problem::Locked));
    gate.wait();
    first.flush().unwrap();
    // After the first wrote, the second sees a conflict instead.
    second.retry().unwrap();
    assert_eq!(second.flush().unwrap().state, SaveState::Conflict);
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["First", "Original"]
    );
}

#[test]
fn locking_during_a_write_discards_the_late_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let s = Arc::new(open(&path, 20, Some(faults.probe())));
    let gate = faults.hold(Stage::Verify);
    add(&s, "Late");
    gate.wait();
    let waiter = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.flush().err())
    };
    std::thread::sleep(Duration::from_millis(50));
    s.lock();
    assert_eq!(waiter.join().unwrap(), Some(Error::Closed));
    gate.wait();
    assert_eq!(s.save_status().err(), Some(Error::Closed));
    // The write itself is atomic: the file is the old or the new version.
    let deadline = Instant::now() + WAIT;
    while storage::lock_path(&path).exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let titles = titles_on_disk(&path, PASSWORD).unwrap();
    assert!(titles == ["Original"] || titles == ["Late", "Original"]);
}

#[test]
fn a_key_change_is_written_whole_and_the_old_key_reads_the_file_until_then() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let s = open(&path, 20, Some(faults.probe()));
    let pw = || Some(PASSWORD.to_string());
    assert_eq!(
        s.change_key(
            Some("wrong".into()),
            None,
            Some("new".into()),
            KeyChange::Keep
        ),
        Err(Error::Credentials)
    );
    // No key file to remove and no new password: nothing changes.
    assert_eq!(s.change_key(pw(), None, None, KeyChange::Remove), Ok(None));
    assert_eq!(s.save_status().unwrap().revision, 0);
    *faults.fail.lock().unwrap() = Some((Stage::Write, io::ErrorKind::StorageFull));
    let revision = s
        .change_key(pw(), None, Some("new".into()), KeyChange::Keep)
        .unwrap()
        .unwrap();
    let status = s.flush().unwrap();
    assert_eq!(status.problem, Some(Problem::NoSpace));
    assert!(status.credentials_pending && status.saved < revision);
    assert!(titles_on_disk(&path, PASSWORD).is_ok());
    // Reload reads the file with the credentials it really has.
    s.reload().unwrap();
    assert!(!s.save_status().unwrap().credentials_pending);
    assert_eq!(
        s.change_key(Some("new".into()), None, None, KeyChange::Keep),
        Err(Error::Credentials)
    );
    *faults.fail.lock().unwrap() = None;
    // Password plus a new key file, then the password alone again.
    let key_file = vec![7u8; 64];
    s.change_key(
        pw(),
        None,
        Some("new".into()),
        KeyChange::Replace(key_file.clone().into()),
    )
    .unwrap();
    let status = s.flush().unwrap();
    assert_eq!(status.state, SaveState::Saved);
    assert!(!status.credentials_pending);
    assert_eq!(
        titles_on_disk(&path, PASSWORD).err(),
        Some(Error::Credentials)
    );
    let reader = Session::default();
    reader
        .open_vault(&path, Some("new".into()), Some(key_file.clone()))
        .unwrap();
    s.change_key(Some("new".into()), Some(key_file), None, KeyChange::Remove)
        .unwrap();
    s.flush().unwrap();
    assert!(titles_on_disk(&path, "new").is_ok());
}

#[test]
fn the_last_factor_cannot_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let key_file = vec![9u8; 32];
    let mut db = Database::new();
    db.config.kdf_config = keepass::config::KdfConfig::Aes { rounds: 10 };
    let path = dir.path().join("key-only.kdbx");
    let key = || DatabaseKey::new().with_keyfile(&mut &key_file[..]).unwrap();
    let mut bytes = Vec::new();
    db.save(&mut bytes, key()).unwrap();
    fs::write(&path, bytes).unwrap();
    let s = Session::default();
    s.open_vault(&path, None, Some(key_file.clone())).unwrap();
    assert_eq!(
        s.change_key(None, Some(key_file.clone()), None, KeyChange::Remove),
        Err(Error::Invalid)
    );
    // Replacing the factor set as a whole is fine.
    s.change_key(None, Some(key_file), Some("pw".into()), KeyChange::Remove)
        .unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert!(titles_on_disk(&path, "pw").is_ok());
}

#[test]
fn restore_waits_for_the_queue_and_is_saved_through_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let faults = Arc::new(Faults::default());
    let s = Arc::new(open(&path, 20, Some(faults.probe())));
    add(&s, "One");
    saved(&s);
    add(&s, "Two");
    saved(&s);
    let backups = s.backups().unwrap();
    assert_eq!(backups.len(), 2);
    // Newest first: .bak holds "One", .bak.1 the original file.
    let oldest = backups[1].path.clone();
    assert!(oldest.ends_with("vault.kdbx.bak.1"));
    let restore = Arc::new(s.prepare_restore(&oldest, None, None).unwrap());
    assert_eq!(restore.entries, 1);
    for other in [path.clone(), dir.path().join("other.kdbx.bak")] {
        assert_eq!(
            s.prepare_restore(&other, None, None).err(),
            Some(Error::Invalid)
        );
    }
    // An edit is still being written when the restore is accepted.
    let gate = faults.hold(Stage::Verify);
    add(&s, "Three");
    gate.wait();
    let accepted = Arc::new(AtomicBool::new(false));
    let worker = {
        let (s, restore, accepted) = (Arc::clone(&s), Arc::clone(&restore), Arc::clone(&accepted));
        std::thread::spawn(move || {
            let result = s.accept_restore(&restore);
            accepted.store(true, Ordering::SeqCst);
            result
        })
    };
    std::thread::sleep(Duration::from_millis(150));
    assert!(!accepted.load(Ordering::SeqCst));
    gate.wait();
    worker.join().unwrap().unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert_eq!(titles_on_disk(&path, PASSWORD).unwrap(), ["Original"]);
    // "Three" was written before the restore replaced it.
    let backup = titles_on_disk(&backup_path(&path, 0), PASSWORD).unwrap();
    assert_eq!(backup, ["One", "Original", "Three", "Two"]);

    // The write of a restore fails; the restore stays available for a retry.
    add(&s, "Again");
    saved(&s);
    *faults.fail.lock().unwrap() = Some((Stage::Write, io::ErrorKind::StorageFull));
    s.accept_restore(&restore).unwrap();
    assert_eq!(s.flush().unwrap().problem, Some(Problem::NoSpace));
    assert_eq!(
        titles_on_disk(&path, PASSWORD).unwrap(),
        ["Again", "Original"]
    );
    *faults.fail.lock().unwrap() = None;
    s.retry().unwrap();
    assert_eq!(s.flush().unwrap().state, SaveState::Saved);
    assert_eq!(titles_on_disk(&path, PASSWORD).unwrap(), ["Original"]);
    // Only the session that prepared it can accept it.
    let other = open(&path, 20, None);
    assert_eq!(other.accept_restore(&restore), Err(Error::Invalid));
    s.lock();
    assert_eq!(s.accept_restore(&restore), Err(Error::Closed));
}

#[test]
fn new_and_read_only_sessions_never_write() {
    let s = Session::default();
    s.create("New".into(), "pw".into()).unwrap();
    let status = s.save_status().unwrap();
    assert_eq!((status.state, status.autosave), (SaveState::Unsaved, false));
    assert_eq!(s.flush().unwrap().state, SaveState::Unsaved);
    assert_eq!(s.retry(), Err(Error::Invalid));
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/TestDatabase.kdbx");
    let before = fs::read(&fixture).unwrap();
    let r = Session::default();
    let info = r.open_vault(&fixture, Some("123".into()), None).unwrap();
    assert!(!info.autosave && !info.editable);
    assert_eq!(r.save_status().unwrap().state, SaveState::Saved);
    assert_eq!(r.reload(), Err(Error::Invalid));
    assert_eq!(fs::read(&fixture).unwrap(), before);
}

#[test]
fn a_copy_becomes_the_autosave_target() {
    let dir = tempfile::tempdir().unwrap();
    let s = Session::default();
    s.create("New".into(), "pw".into()).unwrap();
    let copy = Session::default();
    copy.tune(Duration::from_millis(20), 3, None);
    let path = dir.path().join("copy.kdbx");
    assert!(copy.copy_from(&s, &path).unwrap().autosave);
    assert_eq!(copy.save_status().unwrap().state, SaveState::Saved);
    copy.save_group(None, root(&copy), "Saved later".into())
        .unwrap();
    assert_eq!(copy.flush().unwrap().state, SaveState::Saved);
    let reader = Session::default();
    reader.open_vault(&path, Some("pw".into()), None).unwrap();
    assert!(
        reader
            .list_groups()
            .unwrap()
            .iter()
            .any(|g| g.name == "Saved later")
    );
}

/// A lock that cannot wait for a failed queue writes what is in memory to a
/// separate file. The session, its file and its backups stay as they were.
#[test]
fn a_recovery_copy_keeps_changes_the_queue_could_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = vault(dir.path(), "vault.kdbx");
    let original = fs::read(&path).unwrap();
    let faults = Arc::new(Faults::default());
    *faults.fail.lock().unwrap() = Some((Stage::Write, io::ErrorKind::StorageFull));
    let s = open(&path, 20, Some(faults.probe()));
    add(&s, "Unsaved");
    until(&s, |st| st.state == SaveState::Failed);
    let recovery = dir.path().join("recovery.kdbx");
    s.write_recovery(&recovery).unwrap();
    assert_eq!(
        titles_on_disk(&recovery, PASSWORD).unwrap(),
        ["Original", "Unsaved"]
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!backup_path(&path, 0).exists());
    assert_eq!(s.save_status().unwrap().state, SaveState::Failed);
    // Never replaces a file, and needs an open session.
    assert_eq!(s.write_recovery(&recovery), Err(Error::Exists));
    assert_eq!(s.write_recovery(&path), Err(Error::Exists));
    s.lock();
    let late = dir.path().join("late.kdbx");
    assert_eq!(s.write_recovery(&late), Err(Error::Closed));
    assert!(!late.exists());
    assert!(fs::read_dir(dir.path()).unwrap().all(|e| {
        let name = e.unwrap().file_name();
        !name.to_string_lossy().starts_with(".kivarion-")
    }));
}
