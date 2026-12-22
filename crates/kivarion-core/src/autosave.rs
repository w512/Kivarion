//! The one write queue of a session.
//!
//! Every confirmed change gets the next revision. A writer thread waits until
//! changes have been quiet for the save delay (300 ms), takes a snapshot of
//! the newest revision and writes it through `kivarion-storage` without
//! holding the session lock, so editing continues while it writes. A newer
//! revision that arrives during the write, or during the steps after the
//! rename, is written next. A failure stops the queue until the user retries,
//! overwrites, reloads, restores or saves a copy.
use super::*;
use std::{
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime},
};

/// The file an editable session writes back to.
pub(super) struct Disk {
    pub target: storage::Target,
    /// What the session last read or wrote. A different file is a conflict.
    pub version: storage::FileVersion,
    /// The file is still KDBX 4.0. The write that converts it keeps a backup
    /// whatever the backup depth is.
    pub old_format: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    /// Every revision is on disk.
    Saved,
    /// Changes wait for the save delay or for the write in progress.
    Pending,
    Saving,
    /// A write failed; the queue waits for an explicit command.
    Failed,
    /// The file changed outside this session; nothing was overwritten.
    Conflict,
    Reloading,
    /// A new database that has never been written; use Save Copy.
    Unsaved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Conflict,
    /// Another Kivarion process is writing this file.
    Locked,
    Access,
    NoSpace,
    /// The written file did not decode to the same data.
    Verification,
    /// The vault or a backup slot is a link or directory.
    Link,
    /// Backup rotation failed; all backups were put back.
    Backup,
    /// Backup rotation failed and some backups could not be put back.
    Rollback,
    /// The file was replaced but the directory could not be synced.
    Unconfirmed,
}

#[derive(Clone, Debug)]
pub struct SaveStatus {
    /// Changes with every status change; pass it to `wait_status`.
    pub epoch: u64,
    pub revision: u64,
    pub saved: u64,
    pub state: SaveState,
    pub problem: Option<Problem>,
    /// Paths for Link and Rollback, the failed step otherwise. No vault data.
    pub detail: Option<String>,
    pub autosave: bool,
    /// New credentials are in memory but not yet in the file.
    pub credentials_pending: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    pub revision: u64,
    pub saved: u64,
    due: Option<Instant>,
    flush: bool,
    force: bool,
    writing: Option<u64>,
    problem: Option<(Problem, Option<String>)>,
    pub reloading: bool,
    epoch: u64,
    /// The credentials the file has, while they differ from the session's:
    /// a key change waits to be written.
    disk_key: Option<DatabaseKey>,
}

impl Queue {
    pub fn touch(&mut self, delay: Duration) {
        self.revision += 1;
        // Rapid edits push the deadline: one write for the whole burst.
        self.due = Some(Instant::now() + delay);
        self.epoch += 1;
    }

    fn pending(&self) -> bool {
        self.revision > self.saved
    }

    fn changed(&mut self) {
        self.epoch += 1;
    }
}

/// Test and settings hooks. Atomics, so no lock order with the state.
pub(super) struct Tuning {
    delay_ms: AtomicU64,
    backups: AtomicU32,
    probe: Mutex<Option<storage::Probe>>,
    /// Stands for a system that refuses new threads.
    #[cfg(test)]
    no_threads: std::sync::atomic::AtomicBool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            delay_ms: AtomicU64::new(300),
            backups: AtomicU32::new(3),
            probe: Mutex::new(None),
            #[cfg(test)]
            no_threads: Default::default(),
        }
    }
}

impl Tuning {
    pub fn delay(&self) -> Duration {
        Duration::from_millis(self.delay_ms.load(Ordering::Relaxed))
    }
    fn options(&self, expected: Option<storage::FileVersion>) -> storage::Options {
        storage::Options {
            expected,
            backups: self.backups.load(Ordering::Relaxed),
            probe: self.probe.lock().ok().and_then(|p| p.clone()),
        }
    }
}

struct Job {
    revision: u64,
    db: Database,
    key: DatabaseKey,
    target: storage::Target,
    expected: Option<storage::FileVersion>,
    old_format: bool,
}

type Failure = (Problem, Option<String>);

fn describe(error: storage::SaveError) -> Failure {
    use storage::{SaveError as E, Stage};
    match error {
        E::Conflict => (Problem::Conflict, None),
        E::Locked => (Problem::Locked, None),
        E::NotRegular(path) => (Problem::Link, Some(path.display().to_string())),
        E::Verify => (Problem::Verification, None),
        E::Rollback(recovery) => (
            Problem::Rollback,
            Some(
                recovery
                    .iter()
                    .map(|(slot, now)| format!("{} is at {}", slot.display(), now.display()))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        ),
        E::Io {
            kind: std::io::ErrorKind::StorageFull,
            ..
        } => (Problem::NoSpace, None),
        E::Io {
            stage: Stage::Backup,
            kind,
        } => (Problem::Backup, Some(format!("{kind:?}"))),
        E::Io { stage, kind } => (Problem::Access, Some(format!("{stage:?}: {kind:?}"))),
    }
}

impl Job {
    fn run(&self, tuning: &Tuning) -> std::result::Result<storage::Saved, Failure> {
        let mut bytes = Vec::new();
        self.db
            .save(&mut bytes, self.key.clone())
            .map_err(|_| (Problem::Verification, None))?;
        let mut options = tuning.options(self.expected.clone());
        if self.old_format {
            options.backups = options.backups.max(1);
        }
        // The synced temporary file must decode to the snapshot before it may
        // replace the vault.
        storage::save(&self.target, &bytes, &options, |written| {
            decode(written, self.key.clone()).is_ok_and(|db| self.db.persisted_eq(&db))
        })
        .map_err(describe)
    }
}

impl Workspace {
    pub fn status(&self) -> SaveStatus {
        let q = &self.queue;
        let state = if q.reloading {
            SaveState::Reloading
        } else if q.writing.is_some() {
            SaveState::Saving
        } else if let Some((problem, _)) = q.problem {
            if problem == Problem::Conflict {
                SaveState::Conflict
            } else {
                SaveState::Failed
            }
        } else if !q.pending() {
            SaveState::Saved
        } else if self.disk.is_none() {
            SaveState::Unsaved
        } else {
            SaveState::Pending
        };
        SaveStatus {
            epoch: q.epoch,
            revision: q.revision,
            saved: q.saved,
            state,
            problem: q.problem.as_ref().map(|p| p.0),
            detail: q.problem.as_ref().and_then(|p| p.1.clone()),
            autosave: self.disk.is_some(),
            credentials_pending: q.disk_key.is_some(),
        }
    }

    fn next_job(&mut self, now: Instant) -> Option<Job> {
        let disk = self.disk.as_ref()?;
        let key = self.key.as_ref()?;
        let q = &mut self.queue;
        if q.writing.is_some() || q.problem.is_some() || q.reloading || !q.pending() {
            return None;
        }
        if !q.flush && q.due.is_some_and(|due| due > now) {
            return None;
        }
        q.writing = Some(q.revision);
        q.flush = false;
        q.due = None;
        let expected = (!std::mem::take(&mut q.force)).then(|| disk.version.clone());
        q.changed();
        Some(Job {
            revision: q.revision,
            db: self.db.clone(),
            key: key.clone(),
            target: disk.target.clone(),
            expected,
            old_format: disk.old_format,
        })
    }

    fn wake_at(&self) -> Option<Instant> {
        let q = &self.queue;
        (q.pending() && q.problem.is_none() && !q.flush)
            .then_some(q.due)
            .flatten()
    }

    fn finish(&mut self, job: &Job, result: std::result::Result<storage::Saved, Failure>) {
        let q = &mut self.queue;
        q.writing = None;
        q.changed();
        match result {
            Ok(saved) => {
                if let Some(disk) = self.disk.as_mut() {
                    disk.version = saved.version;
                    disk.old_format = false;
                }
                q.saved = q.saved.max(job.revision);
                // The key may have changed again during the write; the file
                // now has the one it was written with.
                q.disk_key = (self.key.as_ref() != Some(&job.key)).then(|| job.key.clone());
                if !saved.synced {
                    q.problem = Some((Problem::Unconfirmed, None));
                }
            }
            Err(failure) => q.problem = Some(failure),
        }
    }
}

/// Started while the session opens; waits for the vault.
pub(super) fn spawn_writer(shared: Arc<Shared>) -> std::io::Result<()> {
    #[cfg(test)]
    if shared.tuning.no_threads.load(Ordering::Relaxed) {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    std::thread::Builder::new()
        .name("kivarion-save".into())
        .spawn(move || writer(&shared))
        .map(|_| ())
}

fn writer(shared: &Shared) {
    loop {
        let job = {
            let Ok(mut state) = shared.state.lock() else {
                return;
            };
            loop {
                let w = match &mut *state {
                    State::Ready(w) if w.disk.is_some() || w.convertible.is_some() => w,
                    State::Opening => {
                        let Ok(next) = shared.changed.wait(state) else {
                            return;
                        };
                        state = next;
                        continue;
                    }
                    _ => return,
                };
                let now = Instant::now();
                if let Some(job) = w.next_job(now) {
                    shared.changed.notify_all();
                    break job;
                }
                let wake = w.wake_at();
                let waited = match wake {
                    Some(at) => shared
                        .changed
                        .wait_timeout(state, at.saturating_duration_since(now))
                        .ok()
                        .map(|r| r.0),
                    None => shared.changed.wait(state).ok(),
                };
                let Some(next) = waited else { return };
                state = next;
            }
        };
        // Serialization, the KDF and all file I/O run without the lock.
        // A panic must not end the thread: the write would stay "in progress"
        // and every flush would wait for it forever.
        let run = std::panic::AssertUnwindSafe(|| job.run(&shared.tuning));
        let result = std::panic::catch_unwind(run)
            .unwrap_or_else(|_| Err((Problem::Access, Some("Internal error".into()))));
        let Ok(mut state) = shared.state.lock() else {
            return;
        };
        let State::Ready(w) = &mut *state else {
            // Locked meanwhile: the late result describes nothing that is open.
            return;
        };
        w.finish(&job, result);
        shared.changed.notify_all();
    }
}

#[derive(Clone)]
pub enum KeyChange {
    Keep,
    Remove,
    Replace(Zeroizing<Vec<u8>>),
}

/// A backup decoded for restore, tied to the session that prepared it.
pub struct Restore {
    db: Database,
    instance: Uuid,
    pub format: String,
    pub groups: u64,
    pub entries: u64,
}

/// Asks for an immediate write of what is queued; the status once nothing
/// is left to write or a problem stopped the queue.
fn flushed(w: &mut Workspace) -> Option<Result<SaveStatus>> {
    let autosave = w.disk.is_some();
    let q = &mut w.queue;
    if autosave && q.pending() && q.problem.is_none() {
        q.flush = true;
    }
    let idle = q.writing.is_none() && !q.reloading;
    let done = !autosave || q.problem.is_some() || !q.pending();
    (idle && done).then(|| Ok(w.status()))
}

impl Session {
    fn with_state<T>(&self, f: impl FnOnce(&mut Workspace) -> Result<T>) -> Result<T> {
        let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        let result = match &mut *state {
            State::Ready(w) => f(w),
            _ => Err(Error::Closed),
        };
        self.shared.changed.notify_all();
        result
    }

    /// Waits until `ready` accepts the workspace; `ready` may update it.
    /// Wakes the writer only when `ready` asked for an immediate write, so
    /// two waiters never wake each other in a loop.
    fn wait_for<T>(&self, ready: impl FnMut(&mut Workspace) -> Option<Result<T>>) -> Result<T> {
        // Without a deadline the wait ends only with a result.
        self.wait_until(None, ready)?.ok_or(Error::Closed)
    }

    /// [`Session::wait_for`] with a limit; `None` once `deadline` has passed.
    fn wait_until<T>(
        &self,
        deadline: Option<Instant>,
        mut ready: impl FnMut(&mut Workspace) -> Option<Result<T>>,
    ) -> Result<Option<T>> {
        let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        loop {
            let State::Ready(w) = &mut *state else {
                return Err(Error::Closed);
            };
            let flush = w.queue.flush;
            let result = ready(w);
            if result.is_some() || w.queue.flush != flush {
                self.shared.changed.notify_all();
            }
            if let Some(result) = result {
                return result.map(Some);
            }
            state = match deadline {
                None => self.shared.changed.wait(state).map_err(|_| Error::Closed)?,
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Ok(None);
                    }
                    let waited = self.shared.changed.wait_timeout(state, left);
                    waited.map_err(|_| Error::Closed)?.0
                }
            };
        }
    }

    pub fn save_status(&self) -> Result<SaveStatus> {
        self.with_state(|w| Ok(w.status()))
    }

    /// Turns a KDBX 4.0 session into an editable one after the user agreed to
    /// convert the file. Writes nothing itself: the file becomes KDBX 4.1 with
    /// the first change, and the version before it is kept as a backup.
    pub fn enable_editing(&self) -> Result<Info> {
        self.with_state(|w| {
            if w.editable() {
                return Ok(w.info());
            }
            if w.convertible.is_none() {
                return Err(Error::ReadOnly);
            }
            w.db.upgrade().map_err(|_| Error::Format)?;
            w.disk = w.convertible.take();
            w.queue.changed();
            Ok(w.info())
        })
    }

    /// Long poll: returns when the epoch differs from `after` or at timeout.
    pub fn wait_status(&self, after: u64, timeout: Duration) -> Result<SaveStatus> {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        loop {
            let State::Ready(w) = &*state else {
                return Err(Error::Closed);
            };
            let now = Instant::now();
            if w.queue.epoch != after || now >= deadline {
                return Ok(w.status());
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, deadline - now)
                .map_err(|_| Error::Closed)?
                .0;
        }
    }

    /// Writes everything queued now, including revisions that arrive while
    /// it waits, and returns once the queue is empty or stopped by a problem.
    /// Never retries a failure.
    pub fn flush(&self) -> Result<SaveStatus> {
        self.wait_for(flushed)
    }

    /// [`Session::flush`] that returns the status as it is once `limit` has
    /// passed. The write goes on; closing the session drops its result.
    pub fn flush_within(&self, limit: Duration) -> Result<SaveStatus> {
        match self.wait_until(Some(Instant::now() + limit), flushed)? {
            Some(status) => Ok(status),
            None => self.save_status(),
        }
    }

    /// The explicit retry after a failed write.
    pub fn retry(&self) -> Result<()> {
        self.with_state(|w| {
            if w.disk.is_none() || w.queue.reloading {
                return Err(Error::Invalid);
            }
            let q = &mut w.queue;
            q.problem = None;
            if !q.pending() {
                // Unconfirmed: write the same data again to confirm it.
                q.revision += 1;
            }
            q.flush = true;
            q.changed();
            Ok(())
        })
    }

    /// Replaces the externally changed file after the user confirmed it.
    pub fn overwrite(&self) -> Result<()> {
        self.with_state(|w| {
            let q = &mut w.queue;
            if w.disk.is_none() || !matches!(q.problem, Some((Problem::Conflict, _))) {
                return Err(Error::Invalid);
            }
            q.problem = None;
            q.force = true;
            q.flush = true;
            if !q.pending() {
                q.revision += 1;
            }
            q.changed();
            Ok(())
        })
    }

    /// Discards every unsaved change, including an unsaved key change, and
    /// takes the file as it is now. Waits for a write in progress first.
    /// Returns the last revision written before that; later ones are gone.
    pub fn reload(&self) -> Result<u64> {
        let (target, keys, instance) = self.wait_for(|w| {
            let Some(disk) = &w.disk else {
                return Some(Err(Error::Invalid));
            };
            let q = &mut w.queue;
            if q.reloading {
                return Some(Err(Error::Busy));
            }
            if q.writing.is_some() {
                return None;
            }
            q.reloading = true;
            q.due = None;
            q.flush = false;
            q.force = false;
            q.changed();
            // The file has the old credentials while a key change is unsaved.
            let keys: Vec<_> = q.disk_key.iter().chain(w.key.iter()).cloned().collect();
            Some(Ok((disk.target.clone(), keys, w.instance)))
        })?;
        let loaded = (|| {
            let (bytes, version) = storage::read(target.path()).map_err(|_| Error::Access)?;
            let mut last = Error::Credentials;
            for key in keys {
                match load(&bytes, &key) {
                    // Another client may have written the file back as 4.0.
                    Ok((mut db, true)) => {
                        let old_format = db.config.version == DatabaseVersion::KDB4(0);
                        db.upgrade().map_err(|_| Error::Format)?;
                        return Ok((db, key, version, old_format));
                    }
                    Ok(_) => return Err(Error::Format),
                    Err(e) => last = e,
                }
            }
            Err(last)
        })();
        self.with_state(|w| {
            if w.instance != instance {
                return Err(Error::Cancelled);
            }
            w.queue.reloading = false;
            w.queue.changed();
            let (db, key, version, old_format) = loaded?;
            w.db = db;
            w.key = Some(key);
            if let Some(disk) = w.disk.as_mut() {
                disk.version = version;
                disk.old_format = old_format;
            }
            let q = &mut w.queue;
            q.disk_key = None;
            q.problem = None;
            let written = q.saved;
            q.revision += 1;
            q.saved = q.revision;
            Ok(written)
        })
    }

    pub fn backups(&self) -> Result<Vec<storage::Backup>> {
        let target = self.with_state(|w| {
            w.disk
                .as_ref()
                .map(|d| d.target.clone())
                .ok_or(Error::Invalid)
        })?;
        Ok(storage::list_backups(&target))
    }

    /// Decodes a backup slot of this session's file without changing the
    /// session. Without credentials, tries the current and the on-disk key.
    pub fn prepare_restore(
        &self,
        path: &Path,
        password: Option<String>,
        key_file: Option<Vec<u8>>,
    ) -> Result<Restore> {
        let password = password.map(Zeroizing::new);
        let key_file = key_file.map(Zeroizing::new);
        let given = if password.is_some() || key_file.is_some() {
            Some(make_key(
                password.as_deref().map(|p| p.as_str()),
                key_file.as_deref().map(|k| k.as_slice()),
            )?)
        } else {
            None
        };
        let (target, keys, instance) = self.with_state(|w| {
            let disk = w.disk.as_ref().ok_or(Error::Invalid)?;
            let keys: Vec<_> = match &given {
                Some(key) => vec![key.clone()],
                None => w
                    .key
                    .iter()
                    .chain(w.queue.disk_key.iter())
                    .cloned()
                    .collect(),
            };
            Ok((disk.target.clone(), keys, w.instance))
        })?;
        let bytes = storage::read_backup(&target, path).map_err(|e| match e.kind() {
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::InvalidInput => {
                Error::Invalid
            }
            _ => Error::Access,
        })?;
        let mut last = Error::Credentials;
        for key in keys {
            match load(&bytes, &key) {
                Ok((mut db, true)) => {
                    let format = db.config.version.to_string();
                    db.upgrade().map_err(|_| Error::Format)?;
                    return Ok(Restore {
                        format,
                        groups: db.num_groups() as u64,
                        entries: db.num_entries() as u64,
                        db,
                        instance,
                    });
                }
                Ok(_) => return Err(Error::Format),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Waits for every earlier revision, then takes the backup's groups and
    /// entries as a new change written through the same queue with the
    /// session's current credentials. Can be repeated with the same restore.
    ///
    /// Changes that a failed write left only in memory would be lost, in no
    /// file and no backup: `Unsaved`, unless `discard` confirms that.
    pub fn accept_restore(&self, restore: &Restore, discard: bool) -> Result<()> {
        let delay = self.shared.tuning.delay();
        self.wait_for(|w| {
            if w.instance != restore.instance {
                return Some(Err(Error::Invalid));
            }
            let q = &mut w.queue;
            if q.reloading {
                return Some(Err(Error::Busy));
            }
            if q.pending() && q.problem.is_none() {
                q.flush = true;
                return None;
            }
            if q.writing.is_some() {
                return None;
            }
            if q.pending() && !discard {
                return Some(Err(Error::Unsaved));
            }
            w.db = restore.db.clone();
            let q = &mut w.queue;
            q.problem = None;
            q.touch(delay);
            q.flush = true;
            Some(Ok(()))
        })
    }

    /// Replaces the whole key after checking the current one. Until a write
    /// with the new key succeeds, `reload` can still read the file with the
    /// old one. Returns the revision whose write makes the change real, or
    /// `None` when the new key equals the current one.
    pub fn change_key(
        &self,
        current_password: Option<String>,
        current_key_file: Option<Vec<u8>>,
        password: Option<String>,
        key_file: KeyChange,
    ) -> Result<Option<u64>> {
        let current_password = current_password.map(Zeroizing::new);
        let current_key_file = current_key_file.map(Zeroizing::new);
        let password = password.filter(|p| !p.is_empty()).map(Zeroizing::new);
        let current = make_key(
            current_password.as_deref().map(|p| p.as_str()),
            current_key_file.as_deref().map(|k| k.as_slice()),
        )?;
        let new_password = password.as_ref().or(current_password.as_ref());
        let new_key_file = match &key_file {
            KeyChange::Keep => current_key_file.as_deref().map(|k| k.as_slice()),
            KeyChange::Remove => None,
            KeyChange::Replace(bytes) => Some(bytes.as_slice()),
        };
        // Never remove the last factor.
        if new_password.is_none() && new_key_file.is_none() {
            return Err(Error::Invalid);
        }
        let new = make_key(new_password.map(|p| p.as_str()), new_key_file)?;
        // A key file that cannot be used fails here, not on the next save.
        let mut probe = Database::new();
        probe.config.kdf_config = keepass::config::KdfConfig::Aes { rounds: 1 };
        probe
            .save(&mut Vec::new(), new.clone())
            .map_err(|_| Error::Invalid)?;
        let delay = self.shared.tuning.delay();
        self.with_state(|w| {
            if !w.editable() {
                return Err(Error::ReadOnly);
            }
            if w.queue.reloading {
                return Err(Error::Busy);
            }
            if w.key.as_ref() != Some(&current) {
                return Err(Error::Credentials);
            }
            if new == current {
                return Ok(None);
            }
            // The first unsaved change records what the file really has.
            if w.disk.is_some() && w.queue.disk_key.is_none() {
                w.queue.disk_key = w.key.clone();
            }
            w.key = Some(new);
            let q = &mut w.queue;
            q.touch(delay);
            q.flush = true;
            Ok(Some(q.revision))
        })
    }

    #[doc(hidden)]
    /// Test hook: save delay, backup depth and an injected storage probe.
    pub fn tune(&self, delay: Duration, backups: u32, probe: Option<storage::Probe>) {
        let t = &self.shared.tuning;
        t.delay_ms
            .store(delay.as_millis() as u64, Ordering::Relaxed);
        t.backups.store(backups, Ordering::Relaxed);
        if let Ok(mut slot) = t.probe.lock() {
            *slot = probe;
        }
    }

    pub fn set_backup_depth(&self, depth: u32) {
        self.shared
            .tuning
            .backups
            .store(depth.min(storage::MAX_BACKUP_SLOTS), Ordering::Relaxed);
    }
}

/// Milliseconds since 1970 for display; `None` when unknown.
pub fn millis(time: Option<SystemTime>) -> Option<i64> {
    time?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests;
