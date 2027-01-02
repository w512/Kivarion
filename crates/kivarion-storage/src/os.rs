//! Everything a save needs from the operating system: file identity, the
//! exchange of two files, directory sync, and who holds a lock.
use std::{fs, io, path::Path};

#[cfg(unix)]
pub(crate) use unix::*;
#[cfg(windows)]
pub(crate) use windows::*;

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{ffi::CString, os::unix::ffi::OsStrExt, os::unix::fs::MetadataExt};

    /// Changes whenever the file may have changed. `meta` is that of `file`.
    pub fn identity(_: &fs::File, meta: &fs::Metadata) -> [i64; 7] {
        of_metadata(meta)
    }

    /// The same for a path that is known not to be a link.
    pub fn path_identity(_: &Path, meta: &fs::Metadata) -> [i64; 7] {
        of_metadata(meta)
    }

    fn of_metadata(meta: &fs::Metadata) -> [i64; 7] {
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

    /// Whether both paths lead to one existing file, through links.
    pub fn same_existing(a: &Path, b: &Path) -> bool {
        match (fs::metadata(a), fs::metadata(b)) {
            (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
            _ => false,
        }
    }

    /// Volume and number of an open file. They stay when it is renamed.
    pub fn file_id(file: &fs::File) -> Option<[i64; 2]> {
        file.metadata()
            .ok()
            .map(|m| [m.dev() as i64, m.ino() as i64])
    }

    /// The same for what is at `path` itself, not what it links to.
    pub fn id_at(path: &Path) -> Option<[i64; 2]> {
        fs::symlink_metadata(path)
            .ok()
            .map(|m| [m.dev() as i64, m.ino() as i64])
    }

    /// The handle of a new file through its exchange with the vault.
    pub fn during_exchange(file: fs::File) -> Option<fs::File> {
        Some(file)
    }

    /// Files that are open elsewhere can be replaced here, so nothing is
    /// worth waiting for.
    pub fn wait_if_busy(_: &io::Error, _: &mut u32) -> bool {
        false
    }

    pub fn sync_dir(path: &Path) -> io::Result<()> {
        match path.parent() {
            Some(dir) => fs::File::open(dir)?.sync_all(),
            None => Ok(()),
        }
    }

    /// Swaps two files of one volume in a single step.
    pub fn exchange(a: &Path, b: &Path) -> io::Result<()> {
        let a = CString::new(a.as_os_str().as_bytes())?;
        let b = CString::new(b.as_os_str().as_bytes())?;
        // SAFETY: both are NUL-terminated paths that outlive the call.
        #[cfg(target_vendor = "apple")]
        let result = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
        // SAFETY: as above; absolute paths ignore the directory argument.
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn hostname() -> Option<String> {
        let mut buffer = [0u8; 256];
        // SAFETY: the buffer is valid for its whole length and stays NUL-terminated.
        let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len() - 1) };
        if result != 0 {
            return None;
        }
        let end = buffer.iter().position(|b| *b == 0).unwrap_or(buffer.len());
        Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
    }

    /// What Kivarion 1.8 records in a lock: on Linux the machine id, which
    /// survives a change of the host name, elsewhere the host name.
    pub fn machine_name() -> Option<String> {
        #[cfg(target_os = "linux")]
        for path in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
            if let Ok(id) = fs::read_to_string(path)
                && !id.trim().is_empty()
            {
                return Some(id);
            }
        }
        hostname()
    }

    pub fn process_is_running(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // Signal 0 only checks existence. Only ESRCH proves the process is gone.
        // SAFETY: kill with signal 0 sends nothing.
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_SHARING_VIOLATION, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FileBasicInfo,
            GetFileInformationByHandle, GetFileInformationByHandleEx, MoveFileExW, ReplaceFileW,
            SetFileAttributesW,
        },
        System::{
            SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW},
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                WaitForSingleObject,
            },
        },
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Opens a file or directory only to ask about it.
    fn inspect(path: &Path, follow: bool) -> io::Result<fs::File> {
        let link = if follow {
            0
        } else {
            FILE_FLAG_OPEN_REPARSE_POINT
        };
        fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | link)
            .open(path)
    }

    /// Volume, index on the volume, attributes and write time.
    fn numbers(file: &fs::File) -> io::Result<[i64; 4]> {
        // SAFETY: plain data, valid when zeroed.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is open and `info` outlives the call.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let join = |high: u32, low: u32| ((high as i64) << 32) | low as i64;
        Ok([
            info.dwVolumeSerialNumber as i64,
            join(info.nFileIndexHigh, info.nFileIndexLow),
            info.dwFileAttributes as i64,
            join(
                info.ftLastWriteTime.dwHighDateTime,
                info.ftLastWriteTime.dwLowDateTime,
            ),
        ])
    }

    /// The change time cannot be set by ordinary tools, unlike the write time.
    fn change_time(file: &fs::File) -> io::Result<i64> {
        // SAFETY: plain data, valid when zeroed.
        let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
        // SAFETY: the size given is that of the structure of this class.
        let done = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&raw mut info).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if done == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.ChangeTime)
    }

    /// Zeros when the volume does not answer. They never count as a match,
    /// so the contents are compared instead.
    pub fn identity(file: &fs::File, _: &fs::Metadata) -> [i64; 7] {
        match (numbers(file), change_time(file)) {
            (Ok([volume, index, attributes, written]), Ok(changed)) => {
                [volume, index, attributes, written, changed, 1, 0]
            }
            _ => [0; 7],
        }
    }

    pub fn path_identity(path: &Path, meta: &fs::Metadata) -> [i64; 7] {
        inspect(path, false).map_or([0; 7], |file| identity(&file, meta))
    }

    fn same(a: io::Result<fs::File>, b: io::Result<fs::File>) -> bool {
        match (a.and_then(|f| numbers(&f)), b.and_then(|f| numbers(&f))) {
            (Ok(a), Ok(b)) => a[..2] == b[..2],
            _ => false,
        }
    }

    pub fn same_existing(a: &Path, b: &Path) -> bool {
        same(inspect(a, true), inspect(b, true))
    }

    pub fn file_id(file: &fs::File) -> Option<[i64; 2]> {
        numbers(file).ok().map(|n| [n[0], n[1]])
    }

    pub fn id_at(path: &Path) -> Option<[i64; 2]> {
        file_id(&inspect(path, false).ok()?)
    }

    /// `ReplaceFileW` shares the new file with nobody, us included, so the
    /// handle is closed first.
    pub fn during_exchange(_: fs::File) -> Option<fs::File> {
        None
    }

    /// Renames without replacing what may have appeared at `to`.
    fn move_new(from: &Path, to: &Path) -> io::Result<()> {
        let (from, to) = (wide(from), wide(to));
        // SAFETY: NUL-terminated paths that outlive the call.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// The file system journals renames; a directory cannot be flushed.
    pub fn sync_dir(_: &Path) -> io::Result<()> {
        Ok(())
    }

    /// Whether to try a replacement again, after a pause. Antivirus and sync
    /// programs open files for a moment, and so does another replacement. All
    /// these errors leave both files under their own names.
    pub fn wait_if_busy(error: &io::Error, attempt: &mut u32) -> bool {
        const ERROR_UNABLE_TO_REMOVE_REPLACED: i32 = 1175;
        const BUSY: [i32; 3] = [
            ERROR_ACCESS_DENIED as i32,
            ERROR_SHARING_VIOLATION as i32,
            ERROR_UNABLE_TO_REMOVE_REPLACED,
        ];
        let busy = error.raw_os_error().is_some_and(|e| BUSY.contains(&e));
        *attempt += 1;
        if !busy || *attempt > 50 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        true
    }

    fn replace_file(target: &Path, new: &Path, displaced: &Path) -> io::Result<()> {
        let (target, new, displaced) = (wide(target), wide(new), wide(displaced));
        // SAFETY: NUL-terminated paths that outlive the call; the rest is reserved.
        let done = unsafe {
            ReplaceFileW(
                target.as_ptr(),
                new.as_ptr(),
                displaced.as_ptr(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if done == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Puts `a` at `b` and what was at `b` at `a`. Windows has no exchange in
    /// one step: the displaced file goes through a third name beside them and
    /// is on disk under one of the names at any moment. Neither file may be
    /// open without sharing, and `a` may not be open at all.
    pub fn exchange(a: &Path, b: &Path) -> io::Result<()> {
        /// The vault was moved away, but the new file did not take its place.
        const ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: i32 = 1177;
        let between = crate::with_suffix(a, ".old");
        if fs::symlink_metadata(&between).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        // A temporary file is marked as such, and the mark would stay.
        // SAFETY: a NUL-terminated path that outlives the call.
        unsafe { SetFileAttributesW(wide(a).as_ptr(), FILE_ATTRIBUTE_NORMAL) };
        let mut attempt = 0;
        let replaced = loop {
            match replace_file(b, a, &between) {
                Err(error) if wait_if_busy(&error, &mut attempt) => {}
                result => break result,
            }
        };
        if let Err(error) = replaced {
            if error.raw_os_error() == Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) {
                move_new(&between, b)?;
            }
            return Err(error);
        }
        move_new(&between, a).or_else(|error| {
            // Undo rather than report a failure with the new file in place.
            move_new(b, a)?;
            move_new(&between, b)?;
            Err(error)
        })
    }

    /// The name Kivarion 1.8 records in a lock.
    pub fn machine_name() -> Option<String> {
        let mut buffer = [0u16; 256];
        let mut len = buffer.len() as u32;
        // SAFETY: `len` is the capacity of the buffer.
        let done = unsafe {
            GetComputerNameExW(
                ComputerNamePhysicalDnsHostname,
                buffer.as_mut_ptr(),
                &mut len,
            )
        };
        (done != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
    }

    pub fn process_is_running(pid: u32) -> bool {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: opens a handle or returns null.
        let handle = unsafe { OpenProcess(access, 0, pid) };
        if handle.is_null() {
            // Access denied means that the process is there.
            return io::Error::last_os_error().raw_os_error()
                != Some(ERROR_INVALID_PARAMETER as i32);
        }
        // SAFETY: the handle is valid and owned from here on.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        // A finished process stays openable while someone holds a handle.
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn an_exchange_swaps_the_files_and_keeps_their_ids() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        let first = file_id(&fs::File::open(&a).unwrap());
        assert!(first.is_some() && first == id_at(&a) && first != id_at(&b));
        exchange(&a, &b).unwrap();
        assert_eq!(read_bytes(&a), b"second");
        assert_eq!(read_bytes(&b), b"first");
        assert!(first == id_at(&b) && first != id_at(&a));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

        // Nothing to displace: the new file stays where it was.
        fs::remove_file(&b).unwrap();
        let error = exchange(&a, &b).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(read_bytes(&a), b"second");
        assert!(!b.exists());
    }

    #[cfg(windows)]
    #[test]
    fn an_exchange_waits_for_a_file_that_is_briefly_open() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        let open = |path| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(path)
                .unwrap()
        };
        let held = open(&b);
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(held);
        });
        exchange(&a, &b).unwrap();
        release.join().unwrap();
        assert_eq!(read_bytes(&a), b"second");
        assert_eq!(read_bytes(&b), b"first");

        // One that stays open is an error, and nothing moves.
        let held = open(&b);
        assert!(exchange(&a, &b).is_err());
        drop(held);
        assert_eq!(read_bytes(&a), b"second");
        assert_eq!(read_bytes(&b), b"first");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_replacement_of_the_same_size_and_date_has_another_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (path, other) = (dir.path().join("vault"), dir.path().join("other"));
        fs::write(&path, b"current").unwrap();
        fs::write(&other, b"changed").unwrap();
        let (_, known) = crate::read(&path).unwrap();
        assert!(known.matches(&path).unwrap());
        let date = fs::metadata(&path).unwrap().modified().unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&other)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(date))
            .unwrap();
        fs::rename(&other, &path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), date);
        assert!(!known.matches(&path).unwrap());
    }

    #[test]
    fn finished_processes_are_not_running() {
        assert!(process_is_running(std::process::id()));
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_is_running(pid));
        assert!(machine_name().is_some_and(|name| !name.trim().is_empty()));
    }
}
