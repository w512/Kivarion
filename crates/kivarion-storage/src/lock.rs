//! `<vault>.lock`, created with `create_new`, serializes writers across
//! processes. The file format is the one the Tauri client writes, so the old
//! and the new client never write the same vault at the same time.
use crate::with_suffix;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub fn lock_path(target: &Path) -> PathBuf {
    with_suffix(target, ".lock")
}

const STALE_LOCK: Duration = Duration::from_secs(120);

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn parse_lock_field<'a>(contents: &'a str, key: &str) -> Option<&'a str> {
    contents.split_whitespace().find_map(|part| {
        let (part_key, value) = part.split_once('=')?;
        (part_key == key).then_some(value)
    })
}

fn parse_lock_value(contents: &str, key: &str) -> Option<u128> {
    parse_lock_field(contents, key).and_then(|value| value.parse().ok())
}

/// Keeps a value on one whitespace-free token; it is only compared with ours.
fn sanitize_lock_value(value: &str) -> String {
    value
        .trim()
        .chars()
        .take(64)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn hostname() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: the buffer is valid for its whole length and is NUL-terminated below.
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) };
    if result != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
    Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
}

/// The same identity the Tauri client records on macOS: the hostname.
fn machine_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let id = sanitize_lock_value(&hostname().unwrap_or_default());
        if id.is_empty() { "unknown".into() } else { id }
    })
}

pub(crate) fn process_is_running(pid: u32) -> bool {
    if pid == std::process::id() {
        return true;
    }
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // Signal 0 only checks existence. Only ESRCH proves the process is gone.
    // SAFETY: kill with signal 0 sends nothing.
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// A lock without `host=` predates the field and counts as local.
fn lock_was_written_here(contents: &str) -> bool {
    parse_lock_field(contents, "host").is_none_or(|host| host == machine_id())
}

fn lock_file_is_stale(path: &Path) -> bool {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        // Released between the failed create_new and this read.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
        Err(_) => String::new(),
    };
    let created_ms = parse_lock_value(&contents, "created_ms").or_else(|| {
        fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_millis())
    });
    if created_ms.is_some_and(|created| now_ms().saturating_sub(created) > STALE_LOCK.as_millis()) {
        return true;
    }
    // A lock synced in from another machine names a PID that means nothing
    // here; it is judged by age alone.
    if !lock_was_written_here(&contents) {
        return false;
    }
    let pid = parse_lock_value(&contents, "pid").and_then(|pid| u32::try_from(pid).ok());
    matches!(pid, Some(pid) if !process_is_running(pid))
}

pub(crate) enum LockError {
    Held,
    Io(io::Error),
}

pub(crate) struct SaveLock {
    path: PathBuf,
    file: Option<fs::File>,
}

impl SaveLock {
    pub fn acquire(target: &Path) -> Result<Self, LockError> {
        let path = lock_path(target);
        for attempt in 0..2 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let _ = writeln!(
                        file,
                        "pid={} host={} created_ms={}",
                        std::process::id(),
                        machine_id(),
                        now_ms()
                    );
                    let _ = file.sync_all();
                    return Ok(Self {
                        path,
                        file: Some(file),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if attempt == 0 && lock_file_is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    return Err(LockError::Held);
                }
                Err(e) => return Err(LockError::Io(e)),
            }
        }
        Err(LockError::Held)
    }
}

impl Drop for SaveLock {
    fn drop(&mut self) {
        let _ = self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEAD_PID: u32 = u32::MAX;

    fn write_lock_file(target: &Path, contents: &str) {
        fs::write(lock_path(target), contents).unwrap();
    }

    #[test]
    fn machine_id_is_a_single_sanitized_token() {
        let id = machine_id();
        assert!(!id.is_empty());
        assert_eq!(id, sanitize_lock_value(id));
        assert_eq!(sanitize_lock_value(" my host.local\n"), "my_host.local");
        assert_eq!(sanitize_lock_value(&"x".repeat(200)).len(), 64);
    }

    #[test]
    fn a_lock_file_from_another_machine_ignores_the_pid() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        write_lock_file(
            &target,
            &format!(
                "pid={DEAD_PID} host=another-machine created_ms={}",
                now_ms()
            ),
        );
        assert!(!lock_file_is_stale(&lock_path(&target)));
        write_lock_file(
            &target,
            &format!(
                "pid={} host=another-machine created_ms=0",
                std::process::id()
            ),
        );
        assert!(lock_file_is_stale(&lock_path(&target)));
    }

    #[test]
    fn a_lock_file_from_this_machine_still_follows_the_pid() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        write_lock_file(
            &target,
            &format!(
                "pid={DEAD_PID} host={} created_ms={}",
                machine_id(),
                now_ms()
            ),
        );
        assert!(lock_file_is_stale(&lock_path(&target)));
        write_lock_file(
            &target,
            &format!(
                "pid={} host={} created_ms={}",
                std::process::id(),
                machine_id(),
                now_ms()
            ),
        );
        assert!(!lock_file_is_stale(&lock_path(&target)));
        // Written by a client that predates `host=`: counts as local.
        write_lock_file(
            &target,
            &format!("pid={} created_ms={}", std::process::id(), now_ms()),
        );
        assert!(!lock_file_is_stale(&lock_path(&target)));
    }

    #[test]
    fn a_taken_lock_file_records_this_machine_and_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.kdbx");
        let guard = SaveLock::acquire(&target).ok().unwrap();
        let contents = fs::read_to_string(lock_path(&target)).unwrap();
        assert_eq!(parse_lock_field(&contents, "host"), Some(machine_id()));
        assert_eq!(
            parse_lock_value(&contents, "pid"),
            Some(u128::from(std::process::id()))
        );
        assert!(matches!(SaveLock::acquire(&target), Err(LockError::Held)));
        drop(guard);
        assert!(!lock_path(&target).exists());
    }

    #[test]
    fn a_lock_file_that_is_already_gone_counts_as_stale() {
        let dir = tempfile::tempdir().unwrap();
        assert!(lock_file_is_stale(&lock_path(
            &dir.path().join("vault.kdbx")
        )));
    }
}
