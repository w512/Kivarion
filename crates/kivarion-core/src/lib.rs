//! Vault sessions. A handle is never rebound to a different database.
mod autosave;
mod editing;
mod entries;
pub mod generator;
mod parcel;
pub mod policy;
pub use autosave::{KeyChange, Problem, Restore, SaveState, SaveStatus, millis};
pub use editing::Action;
use editing::Workspace;
use entries::hidden;
pub use entries::{
    Attachment, CARD_TEMPLATE, Change, ChangeKind, EntryChanges, IconChoice, MAX_HISTORY,
    MAX_ICON_BYTES, MAX_STANDARD_ICON, TEMPLATE_KEY, Version, image_type, unique_attachment_name,
    valid_attachment_name,
};
use keepass::{
    Database, DatabaseKey, DatabaseVersion,
    db::{Entry, EntryId, GroupId, Value},
    error::{CryptographyError, DatabaseOpenError, DatabaseVersionParseError},
};
pub use kivarion_storage as storage;
pub use parcel::Parcel;
use std::{
    path::Path,
    sync::{Arc, Condvar, Mutex},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("file unavailable")]
    Access,
    #[error("unsupported database format")]
    Format,
    #[error("invalid credentials")]
    Credentials,
    #[error("damaged database")]
    Corrupt,
    #[error("opening cancelled")]
    Cancelled,
    #[error("closed session")]
    Closed,
    #[error("session already used")]
    Busy,
    #[error("unknown identifier")]
    NotFound,
    #[error("invalid operation")]
    Invalid,
    #[error("read only")]
    ReadOnly,
    #[error("destination exists")]
    Exists,
    #[error("round trip mismatch")]
    Verification,
    #[error("unsaved changes")]
    Unsaved,
    #[error("system resources unavailable")]
    System,
    #[error("key derivation too expensive")]
    Costly,
}
type Result<T> = std::result::Result<T, Error>;

/// The parser is not ours. Should a damaged file make it panic, that must not
/// end the app: another thread may hold changes that are not saved yet.
fn contained<T>(parse: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(parse)).unwrap_or(Err(Error::Corrupt))
}

// Shared with the compatibility executable. Never forward parser diagnostics to UI.
pub fn decode(bytes: &[u8], key: DatabaseKey) -> Result<Database> {
    match DatabaseVersion::parse(bytes) {
        Ok(DatabaseVersion::KDB3(1) | DatabaseVersion::KDB4(0 | 1)) => {}
        Err(DatabaseVersionParseError::UnexpectedEof) => return Err(Error::Corrupt),
        _ => return Err(Error::Format),
    }
    let parse = || Ok(Database::parse(bytes, key));
    contained(parse)?.map_err(|e| match e {
        DatabaseOpenError::Cryptography(CryptographyError::KdfTooExpensive) => Error::Costly,
        DatabaseOpenError::Key(_) => Error::Credentials,
        DatabaseOpenError::UnsupportedVersion | DatabaseOpenError::VersionParse(_) => Error::Format,
        DatabaseOpenError::Io(_) => Error::Access,
        _ => Error::Corrupt,
    })
}

// Accepts a password, a key file or both; never an empty key.
fn make_key(password: Option<&str>, key_file: Option<&[u8]>) -> Result<DatabaseKey> {
    let mut key = DatabaseKey::new();
    if let Some(password) = password {
        key = key.with_password(password);
    } else if key_file.is_none() {
        return Err(Error::Credentials);
    }
    if let Some(mut bytes) = key_file {
        if bytes.is_empty() {
            return Err(Error::Credentials);
        }
        key = key
            .with_keyfile(&mut bytes)
            .map_err(|_| Error::Credentials)?;
    }
    Ok(key)
}

/// Decodes and reports whether the session may write the result: KDBX 4.x
/// without XML elements or attributes this client does not recognize.
fn load(bytes: &[u8], key: &DatabaseKey) -> Result<(Database, bool)> {
    let db = decode(bytes, key.clone())?;
    let supported = matches!(db.config.version, DatabaseVersion::KDB4(0 | 1))
        && contained(|| {
            let xml = Database::get_xml(&mut &bytes[..], key.clone());
            Ok(xml.is_ok_and(|xml| policy::recognized(&Zeroizing::new(xml)).unwrap_or(false)))
        })?;
    Ok((db, supported))
}

pub struct Info {
    pub id: String,
    pub format: String,
    pub editable: bool,
    pub can_copy: bool,
    /// KDBX 4.0 that [`Session::enable_editing`] may convert in place.
    pub can_convert: bool,
    /// Edits are written back to the opened file.
    pub autosave: bool,
    pub groups: u64,
    pub entries: u64,
}
pub struct Group {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub count: u64,
    pub custom_icon: Option<String>,
    pub recycle_bin: bool,
    pub trash_enabled: bool,
}
pub struct Row {
    pub id: String,
    pub group_id: String,
    pub title: String,
    pub username: String,
    /// Standard icon (KDBX `IconID`), and the custom icon drawn instead.
    pub icon: u32,
    pub custom_icon: Option<String>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
}
pub struct Field {
    pub name: String,
    pub value: Option<String>,
}
pub struct Detail {
    pub fields: Vec<Field>,
    pub row: Row,
    pub url: String,
    pub notes: String,
    pub history_count: u64,
    pub masked_count: u64,
    pub attachment_count: u64,
    pub attachment_bytes: u64,
    pub attachments: Vec<Attachment>,
    /// `Kivarion.EntryTemplate`, such as `credit-card:v1`.
    pub template: Option<String>,
    pub modified_ms: Option<i64>,
}

fn matches_search(entry: &Entry, query: &str) -> bool {
    query.is_empty()
        || entry.fields.iter().any(|(name, v)| {
            if hidden(entry, name, v) {
                return false;
            }
            (!matches!(name.as_str(), "Title" | "UserName" | "URL" | "Notes")
                && name.to_lowercase().contains(query))
                || v.get().to_lowercase().contains(query)
        })
}

// Only display explicitly permitted public fields. A protected Title is not public.
fn display(entry: &Entry, name: &str) -> String {
    match entry.fields.get(name) {
        Some(Value::Unprotected(s)) => s.clone(),
        _ => String::new(),
    }
}
fn row(entry: &keepass::db::EntryRef<'_>) -> Row {
    let (icon, custom_icon) = entries::icon_of(entry);
    Row {
        id: entry.id().uuid().to_string(),
        group_id: entry.parent().id().uuid().to_string(),
        title: display(entry, "Title"),
        username: display(entry, "UserName"),
        icon,
        custom_icon,
        created_ms: entry.times.creation.map(|t| t.and_utc().timestamp_millis()),
        modified_ms: entry
            .times
            .last_modification
            .map(|t| t.and_utc().timestamp_millis()),
    }
}

enum State {
    Fresh,
    Opening,
    Ready(Box<Workspace>),
    Closed,
}
pub struct Session {
    shared: Arc<Shared>,
}
// The writer thread holds the same `Shared`; it exits once the state closes,
// or at once if the opened vault has no file to write back to.
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    tuning: autosave::Tuning,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State::Fresh),
                changed: Condvar::new(),
                tuning: autosave::Tuning::default(),
            }),
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.lock();
    }
}
impl Session {
    pub fn open_vault(
        &self,
        path: &Path,
        password: Option<String>,
        key_file: Option<Vec<u8>>,
    ) -> Result<Info> {
        let password = password.map(Zeroizing::new);
        let key_file = key_file.map(Zeroizing::new);
        self.open_with(|| {
            let key = make_key(
                password.as_deref().map(|p| p.as_str()),
                key_file.as_deref().map(|k| k.as_slice()),
            )?;
            // Links resolve to the vault itself, so a save keeps the link.
            let target = storage::Target::new(path).map_err(|_| Error::Access)?;
            // The version describes exactly the bytes that were decoded.
            let (bytes, version) = storage::read(target.path()).map_err(|_| Error::Access)?;
            if self.closed() {
                return Err(Error::Cancelled);
            }
            let (db, supported) = load(&bytes, &key)?;
            if self.closed() {
                return Err(Error::Cancelled);
            }
            let mut workspace =
                Workspace::new(db, supported.then_some(key), Some(target.path().to_owned()));
            let old_format = workspace.db.config.version == DatabaseVersion::KDB4(0);
            let disk = Some(autosave::Disk {
                target,
                version,
                old_format,
            });
            if workspace.editable() {
                workspace.disk = disk;
            } else if old_format && workspace.key.is_some() {
                workspace.convertible = disk;
            }
            Ok(workspace)
        })
    }

    /// Opens bytes that someone else has read, only to look at them: the
    /// session keeps neither the key nor a file, so it cannot write anything.
    pub fn open_bytes(
        &self,
        bytes: &[u8],
        password: Option<String>,
        key_file: Option<Vec<u8>>,
    ) -> Result<Info> {
        let password = password.map(Zeroizing::new);
        let key_file = key_file.map(Zeroizing::new);
        self.open_with(|| {
            let key = make_key(
                password.as_deref().map(|p| p.as_str()),
                key_file.as_deref().map(|k| k.as_slice()),
            )?;
            // Not `load`: whether the file may be written does not matter
            // here, and finding out takes a second key derivation.
            Ok(Workspace::new(decode(bytes, key)?, None, None))
        })
    }

    fn open_with(&self, load: impl FnOnce() -> Result<Workspace>) -> Result<Info> {
        {
            let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
            match *state {
                State::Fresh => *state = State::Opening,
                State::Closed => return Err(Error::Cancelled),
                _ => return Err(Error::Busy),
            }
        }
        // Before anything is read or written: without its writer a session
        // would accept changes that no one saves.
        if autosave::spawn_writer(Arc::clone(&self.shared)).is_err() {
            self.lock();
            return Err(Error::System);
        }
        // Never hold the session mutex across file I/O or the KDF.
        let result = load();
        let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        if !matches!(*state, State::Opening) {
            return Err(Error::Cancelled);
        }
        // The writer waits for the outcome, whichever it is; it runs once
        // the lock is released.
        self.shared.changed.notify_all();
        *state = State::Closed;
        let workspace = result?;
        let info = workspace.info();
        *state = State::Ready(Box::new(workspace));
        Ok(info)
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Database) -> Result<T>) -> Result<T> {
        let state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        match &*state {
            State::Ready(w) => f(&w.db),
            _ => Err(Error::Closed),
        }
    }

    pub fn list_groups(&self) -> Result<Vec<Group>> {
        self.read(|db| {
            let mut result = Vec::with_capacity(db.num_groups());
            let mut stack = vec![(db.root().id(), None)];
            while let Some((group, parent_id)) = stack.pop() {
                if result.len() >= db.num_groups() {
                    return Err(Error::Corrupt);
                }
                let group = db.group(group).ok_or(Error::Corrupt)?;
                let id = group.id().uuid().to_string();
                let start = stack.len();
                stack.extend(group.group_ids().map(|g| (g, Some(id.clone()))));
                stack[start..].reverse();
                result.push(Group {
                    id,
                    parent_id,
                    name: group.name.clone(),
                    count: group.entry_ids().count() as u64,
                    custom_icon: group.custom_icon().map(|i| i.id().uuid().to_string()),
                    trash_enabled: editing::bin(db).is_some(),
                    recycle_bin: editing::bin(db) == Some(group.id()),
                });
            }
            Ok(result)
        })
    }

    pub fn list_entries(&self, group_id: &str, offset: u32, limit: u32) -> Result<Vec<Row>> {
        self.read(|db| {
            let id = GroupId::from_uuid(Uuid::parse_str(group_id).map_err(|_| Error::NotFound)?);
            let group = db.group(id).ok_or(Error::NotFound)?;
            Ok(group
                .entries()
                .skip(offset as usize)
                .take(limit as usize)
                .map(|e| row(&e))
                .collect())
        })
    }

    /// Global search follows the tree order, omitting the entire recycle subtree.
    pub fn search(&self, query: &str) -> Result<Vec<Row>> {
        let query = query.trim().to_lowercase();
        self.read(|db| {
            let mut rows = Vec::new();
            let mut stack = vec![db.root().id()];
            let mut visited = 0;
            while let Some(id) = stack.pop() {
                visited += 1;
                if visited > db.num_groups() {
                    return Err(Error::Corrupt);
                }
                if editing::bin(db) == Some(id) {
                    continue;
                }
                let group = db.group(id).ok_or(Error::Corrupt)?;
                rows.extend(
                    group
                        .entries()
                        .filter(|e| matches_search(e, &query))
                        .map(|e| row(&e)),
                );
                let start = stack.len();
                stack.extend(group.group_ids());
                stack[start..].reverse();
            }
            Ok(rows)
        })
    }

    /// The caller must explicitly request one field from the current handle.
    pub fn reveal(&self, entry_id: &str, name: &str) -> Result<String> {
        self.read(|db| {
            let id = EntryId::from_uuid(Uuid::parse_str(entry_id).map_err(|_| Error::NotFound)?);
            let e = db.entry(id).ok_or(Error::NotFound)?;
            let value = e.fields.get(name).ok_or(Error::NotFound)?;
            if !hidden(&e, name, value) {
                return Err(Error::NotFound);
            }
            Ok(value.get().clone())
        })
    }

    pub fn get_entry(&self, entry_id: &str) -> Result<Detail> {
        self.read(|db| {
            let id = EntryId::from_uuid(Uuid::parse_str(entry_id).map_err(|_| Error::NotFound)?);
            let e = db.entry(id).ok_or(Error::NotFound)?;
            let mut fields: Vec<_> = e
                .fields
                .iter()
                .filter_map(|(name, v)| {
                    let masked = hidden(&e, name, v);
                    if !masked && (name == "Title" || v.get().is_empty()) {
                        return None;
                    }
                    Some(Field {
                        name: name.clone(),
                        value: (!masked).then(|| v.get().clone()),
                    })
                })
                .collect();
            // An e-mail identifies the account like the username, so it is
            // read beside it; stored and edited it stays a custom field.
            fields.sort_by_key(|f| {
                (
                    match f.name.as_str() {
                        "UserName" => 0,
                        name if entries::is_email(name) => 1,
                        "Password" => 2,
                        "URL" => 3,
                        "Notes" => 5,
                        _ => 4,
                    },
                    f.name.to_lowercase(),
                )
            });
            Ok(Detail {
                history_count: e
                    .history
                    .as_ref()
                    .map_or(0, |h| h.get_entries().len() as u64),
                row: row(&e),
                url: display(&e, "URL"),
                notes: display(&e, "Notes"),
                masked_count: fields.iter().filter(|f| f.value.is_none()).count() as u64,
                fields,
                attachment_count: e.attachments_named().count() as u64,
                attachment_bytes: e
                    .attachments_named()
                    .map(|(_, a)| a.data.get().len() as u64)
                    .sum(),
                attachments: entries::attachments(&e),
                template: entries::template(&e).map(str::to_owned),
                modified_ms: e
                    .times
                    .last_modification
                    .map(|t| t.and_utc().timestamp_millis()),
            })
        })
    }

    pub fn closed(&self) -> bool {
        self.shared
            .state
            .lock()
            .map_or(true, |s| matches!(*s, State::Closed))
    }
    /// Drops the graph and credentials at once. A write already on its way
    /// finishes atomically; its result is discarded.
    pub fn lock(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        *state = State::Closed;
        self.shared.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, Barrier},
        thread,
    };

    #[test]
    fn cancellation_during_load_never_publishes_late_success_or_error() {
        for success in [true, false] {
            let session = Arc::new(Session::default());
            let gate = Arc::new(Barrier::new(2));
            let worker = {
                let session = Arc::clone(&session);
                let gate = Arc::clone(&gate);
                thread::spawn(move || {
                    session
                        .open_with(|| {
                            gate.wait();
                            gate.wait();
                            if success {
                                Ok(Workspace::new(Database::new(), None, None))
                            } else {
                                Err(Error::Credentials)
                            }
                        })
                        .err()
                })
            };
            gate.wait();
            assert_eq!(
                session.open_with(|| unreachable!()).err(),
                Some(Error::Busy)
            );
            session.lock();
            gate.wait();
            assert_eq!(worker.join().unwrap(), Some(Error::Cancelled));
            assert_eq!(session.list_groups().err(), Some(Error::Closed));
            assert_eq!(
                session.open_with(|| unreachable!()).err(),
                Some(Error::Cancelled)
            );
            assert_eq!(Arc::strong_count(&session), 1);
            // The writer thread holds the state until it has seen the end.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while Arc::strong_count(&session.shared) > 1 {
                assert!(std::time::Instant::now() < deadline, "still in use");
                thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    /// A fixture whose header fields went through `change`, with a checksum
    /// that is right again: it needs no key.
    fn with_header(version: u8, change: impl Fn(u8, &mut Vec<u8>)) -> Vec<u8> {
        use sha2::{Digest as _, Sha256};
        let old = version == 3;
        let data: &[u8] = if old {
            include_bytes!("../../../fixtures/KeePassXC-2.7.12.kdbx")
        } else {
            include_bytes!("../../../fixtures/TestDatabase.kdbx")
        };
        assert_eq!(data[10], version);
        let (mut at, mut out) = (12, data[..12].to_vec());
        loop {
            let kind = data[at];
            let (start, len) = if old {
                (
                    at + 3,
                    usize::from(u16::from_le_bytes([data[at + 1], data[at + 2]])),
                )
            } else {
                let len = data[at + 1..at + 5].try_into().unwrap();
                (at + 5, u32::from_le_bytes(len) as usize)
            };
            let mut field = data[start..start + len].to_vec();
            change(kind, &mut field);
            out.push(kind);
            let len = (field.len() as u32).to_le_bytes();
            out.extend(&len[..if old { 2 } else { 4 }]);
            out.extend(&field);
            at = start
                + data[at + 1..start]
                    .iter()
                    .rev()
                    .fold(0, |n, b| n << 8 | usize::from(*b));
            if kind == 0 {
                break;
            }
        }
        if !old {
            let sum = Sha256::digest(&out);
            out.extend(&sum[..]);
            at += 32;
        }
        out.extend(&data[at..]);
        out
    }

    fn opened(data: &[u8]) -> Option<Error> {
        let key = DatabaseKey::new().with_password("not the password");
        decode(data, key).err()
    }

    #[test]
    fn a_header_with_short_fields_is_damaged_and_ends_nothing() {
        for version in [3, 4] {
            // Only the length matters below, so the rest has to stay as it was.
            let whole: &[u8] = match version {
                3 => include_bytes!("../../../fixtures/KeePassXC-2.7.12.kdbx"),
                _ => include_bytes!("../../../fixtures/TestDatabase.kdbx"),
            };
            assert_eq!(with_header(version, |_, _| {}), whole);
        }
        // The numbers of the header: compression, rounds, inner cipher.
        for (version, short, whole) in [(3, 3, 4), (3, 6, 8), (3, 10, 4), (4, 3, 4)] {
            for len in 0..whole {
                let data = with_header(version, |kind, field| {
                    if kind == short {
                        field.truncate(len);
                    }
                });
                // Not caught on the way: the parser itself refuses it.
                let key = DatabaseKey::new().with_password("x");
                assert!(Database::parse(&data, key).is_err());
                assert_eq!(opened(&data), Some(Error::Corrupt));
            }
        }
    }

    #[test]
    fn a_number_cut_short_in_the_key_derivation_is_damaged() {
        let data = with_header(4, |kind, field| {
            if kind == 11 {
                // One field, a number of 8 bytes that has only 2.
                *field = vec![0, 1, 5, 1, 0, 0, 0, b'R', 2, 0, 0, 0, 1, 1, 0];
            }
        });
        assert_eq!(opened(&data), Some(Error::Corrupt));
    }

    #[test]
    fn a_wrong_password_of_an_old_file_is_not_damage() {
        let whole: &[u8] = include_bytes!("../../../fixtures/KeePassXC-2.7.12.kdbx");
        // Fewer rounds: the key is another one anyway.
        let quick = with_header(3, |kind, field| {
            if kind == 6 {
                *field = 1_u64.to_le_bytes().to_vec();
            }
        });
        // By chance the padding is right for one key in 256.
        for n in 0..20 {
            let key = DatabaseKey::new().with_password(&n.to_string());
            assert_eq!(decode(&quick, key).err(), Some(Error::Credentials));
        }
        let right = || DatabaseKey::new().with_password("123");
        assert!(decode(whole, right()).is_ok());
        // With the right password a file cut short is still called damaged.
        for cut in [1, 16, 160] {
            let error = decode(&whole[..whole.len() - cut], right()).err();
            assert_eq!(error, Some(Error::Corrupt), "{cut}");
        }
    }

    #[test]
    fn a_panic_of_the_parser_is_a_damaged_file() {
        let result = contained(|| -> Result<()> { panic!("expected by this test") });
        assert_eq!(result, Err(Error::Corrupt));
    }

    #[test]
    fn the_file_cannot_ask_for_any_amount_of_work() {
        let rounds = with_header(3, |kind, field| {
            if kind == 6 {
                *field = u64::MAX.to_le_bytes().to_vec();
            }
        });
        assert_eq!(opened(&rounds), Some(Error::Costly));
        for (name, value) in [
            (b'M', (4_u64 << 30) + 1024),
            (b'M', u64::MAX),
            (b'I', u64::MAX),
            (b'I', 1 << 32),
        ] {
            let data = with_header(4, |kind, field| {
                if kind == 11 {
                    let name = [1, 0, 0, 0, name];
                    let at = field.windows(5).position(|w| w == name).unwrap() + 9;
                    field[at..at + 8].copy_from_slice(&value.to_le_bytes());
                }
            });
            assert_eq!(opened(&data), Some(Error::Costly), "{value}");
        }
        let lanes = with_header(4, |kind, field| {
            if kind == 11 {
                let at = field.windows(5).position(|w| w == [1, 0, 0, 0, b'P']);
                let at = at.unwrap() + 9;
                field[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            }
        });
        assert_eq!(opened(&lanes), Some(Error::Costly));
    }

    #[test]
    fn bytes_open_like_the_file_but_cannot_be_changed() {
        let password = || Some("123".to_owned());
        for name in [
            "TestDatabase.kdbx",
            "KeePassXC-2.7.12.kdbx",
            "SwiftLarge.kdbx",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
            let bytes = std::fs::read(fixtures.join(name)).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            let (file, memory) = (Session::default(), Session::default());
            let of_file = file.open_vault(&path, password(), None).unwrap();
            let info = memory.open_bytes(&bytes, password(), None).unwrap();
            assert_eq!(
                (info.groups, info.entries, info.format),
                (of_file.groups, of_file.entries, of_file.format)
            );
            assert!(!info.editable && !info.can_copy && !info.can_convert && !info.autosave);

            let rows = |session: &Session| -> Vec<_> {
                let rows = session.search("").unwrap();
                rows.into_iter().map(|r| (r.id, r.title)).collect()
            };
            assert!(!rows(&memory).is_empty());
            assert_eq!(rows(&memory), rows(&file));

            let root = memory.list_groups().unwrap()[0].id.clone();
            let changed = memory.save_group(None, root, "New".into());
            assert_eq!(changed.err(), Some(Error::ReadOnly));
            assert_eq!(memory.enable_editing().err(), Some(Error::ReadOnly));
            memory.lock();
            assert_eq!(memory.search("").err(), Some(Error::Closed));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn bytes_that_do_not_open_say_why() {
        let whole: &[u8] = include_bytes!("../../../fixtures/TestDatabase.kdbx");
        let open = |bytes: &[u8], password: Option<&str>| {
            Session::default()
                .open_bytes(bytes, password.map(str::to_owned), None)
                .err()
        };
        assert_eq!(open(whole, Some("124")), Some(Error::Credentials));
        assert_eq!(open(whole, None), Some(Error::Credentials));
        assert_eq!(open(&whole[..40], Some("123")), Some(Error::Corrupt));
        assert_eq!(open(b"", Some("123")), Some(Error::Corrupt));
        assert_eq!(
            open(b"not a database at all", Some("123")),
            Some(Error::Format)
        );
    }

    #[test]
    fn search_and_fields_obey_protection_even_for_plaintext_card_secrets() {
        use keepass::db::{CustomDataItem, CustomDataValue};
        let session = Session::default();
        let mut db = Database::new();
        let mut root = db.root_mut();
        let mut entry = root.add_entry();
        entry.custom_data.insert(
            "Kivarion.EntryTemplate".into(),
            CustomDataItem {
                value: Some(CustomDataValue::String("credit-card:v1".into())),
                last_modification_time: None,
            },
        );
        let id = entry.id().uuid().to_string();
        entry.set_unprotected("Title", "ПРИМЕР");
        entry.set_unprotected("ExtraField", "public");
        entry.set_protected("PrivateField", "protected");
        for name in ["Password", "PIN", "Card Number", "CVV/CVC"] {
            entry.set_unprotected(name, "masked");
        }
        let mut bin = root.add_group();
        let bin_id = bin.id();
        bin.add_group()
            .add_entry()
            .set_unprotected("Title", "deleted");
        db.meta.recyclebin_enabled = Some(true);
        db.meta.recyclebin_uuid = Some(bin_id.uuid());
        session
            .open_with(|| Ok(Workspace::new(db, None, None)))
            .unwrap();
        for word in [
            "deleted",
            "masked",
            "privatefield",
            "protected",
            "pin",
            "password",
        ] {
            assert!(session.search(word).unwrap().is_empty());
        }
        for word in ["пример", "extrafield", "PUBLIC", ""] {
            assert_eq!(session.search(word).unwrap().len(), 1);
        }
        let card = session.get_entry(&id).unwrap();
        assert_eq!(card.fields.iter().filter(|f| f.value.is_none()).count(), 5);
        assert!(session.reveal(&id, "PIN").unwrap() == "masked");
        session.lock();
        assert_eq!(session.reveal(&id, "PIN").err(), Some(Error::Closed));
        assert_eq!(session.search("").err(), Some(Error::Closed));
    }

    #[test]
    fn large_attachment_stays_in_rust_and_protected_columns_are_blank() {
        let session = Session::default();
        let size = 12 * 1024 * 1024;
        let mut db = Database::new();
        let group = db.root().id().uuid().to_string();
        let mut root = db.root_mut();
        let mut item = root.add_entry();
        for key in ["Title", "UserName", "URL", "Notes"] {
            item.set_protected(key, "never exposed");
        }
        item.set_unprotected("Password", "private");
        let bytes = vec![42u8; size];
        let ptr = bytes.as_ptr();
        item.add_attachment("large", Value::unprotected(bytes));
        let id = item.id().uuid().to_string();
        root.add_entry().set_unprotected("Title", "Другой 🔑");
        session
            .open_with(|| Ok(Workspace::new(db, None, None)))
            .unwrap();
        let rows = session.list_entries(&group, 0, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].title.is_empty() && rows[0].username.is_empty());
        assert_eq!(
            session.list_entries(&group, 1, 1).unwrap()[0].title,
            "Другой 🔑"
        );
        for _ in 0..10 {
            let detail = session.get_entry(&id).unwrap();
            assert_eq!(detail.attachment_bytes, size as u64);
            assert_eq!(detail.masked_count, 5);
            assert!(detail.url.is_empty() && detail.notes.is_empty());
        }
        session
            .read(|db| {
                assert_eq!(
                    db.iter_all_attachments()
                        .next()
                        .unwrap()
                        .data
                        .get()
                        .as_ptr(),
                    ptr
                );
                Ok(())
            })
            .unwrap();
        session.lock();
        assert!(matches!(
            *session.shared.state.lock().unwrap(),
            State::Closed
        ));
    }
}
