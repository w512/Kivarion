use super::*;
use keepass::db::Times;
use std::io::{Read, Seek, Write};

pub(super) struct Workspace {
    pub db: Database,
    pub source: Option<std::path::PathBuf>,
    pub key: Option<DatabaseKey>,
    /// Present only for an editable file: the autosave target.
    pub disk: Option<autosave::Disk>,
    /// The file of a KDBX 4.0 session, which stays read-only until
    /// [`Session::enable_editing`] makes this the autosave target.
    pub convertible: Option<autosave::Disk>,
    pub queue: autosave::Queue,
    /// Ties a prepared restore to the session that prepared it.
    pub instance: Uuid,
}

impl Workspace {
    pub fn new(db: Database, key: Option<DatabaseKey>, source: Option<std::path::PathBuf>) -> Self {
        Self {
            db,
            key,
            source,
            disk: None,
            convertible: None,
            queue: autosave::Queue::default(),
            instance: Uuid::new_v4(),
        }
    }

    pub fn editable(&self) -> bool {
        self.key.is_some() && self.db.config.version == DatabaseVersion::KDB4(1)
    }

    pub fn info(&self) -> Info {
        Info {
            id: Uuid::new_v4().to_string(),
            editable: self.editable(),
            can_copy: self.key.is_some(),
            can_convert: self.convertible.is_some(),
            autosave: self.disk.is_some(),
            format: self.db.config.version.to_string(),
            groups: self.db.num_groups() as u64,
            entries: self.db.num_entries() as u64,
        }
    }

    fn publish(mut self, path: &Path) -> Result<Self> {
        let key = self.key.as_ref().ok_or(Error::ReadOnly)?;
        if self.source.as_deref() == Some(path) {
            return Err(Error::Exists);
        }
        self.db.upgrade().map_err(|_| Error::Format)?;
        let (target, file, written, reopened) = write_new(&self.db, key, path)?;
        // From the handle: describes the inode just written, whatever the path
        // points to by now.
        let version = storage::FileVersion::of(Some(&file), &written);
        self.source = Some(target.path().to_owned());
        self.db = reopened;
        self.convertible = None;
        self.disk = Some(autosave::Disk {
            target,
            version,
            old_format: false,
        });
        Ok(self)
    }
}

/// Writes `db` to a path that must not exist yet, beside it first, then
/// checks the bytes on disk decode to the same graph. Never replaces a file.
fn write_new(
    db: &Database,
    key: &DatabaseKey,
    path: &Path,
) -> Result<(storage::Target, std::fs::File, Vec<u8>, Database)> {
    if path.symlink_metadata().is_ok() {
        return Err(Error::Exists);
    }
    let mut bytes = Zeroizing::new(vec![]);
    db.save(&mut *bytes, key.clone())
        .map_err(|_| Error::Verification)?;
    let mut file = tempfile::Builder::new()
        .prefix(".kivarion-")
        .tempfile_in(path.parent().ok_or(Error::Access)?)
        .map_err(|_| Error::Access)?;
    let mut written = Vec::new();
    file.write_all(&bytes)
        .and_then(|_| file.as_file().sync_all())
        .and_then(|_| file.rewind())
        .and_then(|_| file.read_to_end(&mut written))
        .map_err(|_| Error::Access)?;
    if written != *bytes {
        return Err(Error::Verification);
    }
    let reopened = decode(&written, key.clone()).map_err(|_| Error::Verification)?;
    if !db.persisted_eq(&reopened) {
        return Err(Error::Verification);
    }
    let target = storage::Target::new(path).map_err(|_| Error::Access)?;
    let file = file.persist_noclobber(target.path()).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            Error::Exists
        } else {
            Error::Access
        }
    })?;
    Ok((target, file, written, reopened))
}

pub enum Action {
    Move(String),
    Trash,
    Restore,
    Permanent,
}

pub(super) fn bin(db: &Database) -> Option<GroupId> {
    db.recycle_bin()
        .filter(|g| db.meta.recyclebin_enabled == Some(true) && g.id() != db.root().id())
        .map(|g| g.id())
}

pub(super) fn uuid(s: &str) -> Result<Uuid> {
    Uuid::parse_str(s).map_err(|_| Error::NotFound)
}
fn group_id(s: &str) -> Result<GroupId> {
    Ok(GroupId::from_uuid(uuid(s)?))
}
pub(super) fn inside(db: &Database, mut id: GroupId, target: Option<GroupId>) -> Result<bool> {
    for _ in 0..db.num_groups() {
        let group = db.group(id).ok_or(Error::NotFound)?;
        if Some(id) == target {
            return Ok(true);
        }
        match group.parent() {
            Some(p) => id = p.id(),
            None => return Ok(false),
        }
    }
    Err(Error::Corrupt)
}
pub(super) fn destination(db: &Database, s: &str) -> Result<GroupId> {
    let id = group_id(s)?;
    if inside(db, id, bin(db))? {
        return Err(Error::Invalid);
    }
    Ok(id)
}

impl Session {
    pub fn create(&self, name: String, password: String) -> Result<Info> {
        let password = Zeroizing::new(password);
        self.open_with(|| {
            if name.trim().is_empty() || password.is_empty() {
                return Err(Error::Invalid);
            }
            let mut db = Database::new();
            db.config.kdf_config = keepass::config::KdfConfig::Argon2id {
                iterations: 3,
                memory: 64 * 1024 * 1024,
                parallelism: 4,
                version: argon2::Version::Version13,
            };
            db.meta.database_name = Some(name.clone());
            db.meta.history_max_items = Some(10);
            db.root_mut().name = name;
            let mut root = db.root_mut();
            let mut trash = root.add_group();
            trash.name = "Recycle Bin".into();
            trash.set_icon_builtin(43);
            db.meta.recyclebin_uuid = Some(trash.id().uuid());
            db.meta.recyclebin_enabled = Some(true);
            db.meta.recyclebin_changed = Some(Times::now());
            let mut workspace =
                Workspace::new(db, Some(DatabaseKey::new().with_password(&password)), None);
            // Exists only in memory until the first copy is written.
            workspace.queue.revision = 1;
            Ok(workspace)
        })
    }

    pub fn copy_from(&self, source: &Session, path: &Path) -> Result<Info> {
        self.open_with(|| {
            let snapshot = match &*source.shared.state.lock().map_err(|_| Error::Closed)? {
                State::Ready(w) => Workspace::new(w.db.clone(), w.key.clone(), w.source.clone()),
                _ => return Err(Error::Closed),
            };
            snapshot.publish(path)
        })
    }

    /// Writes what is in memory to a new file with the session's current key,
    /// without touching the session or its queue. Used when a lock cannot
    /// wait for the queue: nothing that was not written is silently lost.
    pub fn write_recovery(&self, path: &Path) -> Result<()> {
        let (mut db, key) = match &*self.shared.state.lock().map_err(|_| Error::Closed)? {
            State::Ready(w) => (w.db.clone(), w.key.clone().ok_or(Error::ReadOnly)?),
            _ => return Err(Error::Closed),
        };
        db.upgrade().map_err(|_| Error::Format)?;
        write_new(&db, &key, path).map(|_| ())
    }

    /// `f` reports whether it changed the graph; only a change is queued.
    pub(super) fn change<T>(
        &self,
        f: impl FnOnce(&mut Database) -> Result<(T, bool)>,
    ) -> Result<T> {
        let mut state = self.shared.state.lock().map_err(|_| Error::Closed)?;
        let State::Ready(w) = &mut *state else {
            return Err(Error::Closed);
        };
        if !w.editable() {
            return Err(Error::ReadOnly);
        }
        // A reload is replacing the graph and discards local changes.
        if w.queue.reloading {
            return Err(Error::Busy);
        }
        let (value, changed) = f(&mut w.db)?;
        if changed {
            w.queue.touch(self.shared.tuning.delay());
            self.shared.changed.notify_all();
        }
        Ok(value)
    }

    pub fn save_group(&self, id: Option<String>, parent: String, name: String) -> Result<String> {
        self.change(|db| {
            if name.trim().is_empty() {
                return Err(Error::Invalid);
            }
            let (id, changed) = if let Some(id) = id {
                let id = destination(db, &id)?;
                let mut g = db.group_mut(id).ok_or(Error::NotFound)?;
                let changed = g.name != name;
                if changed {
                    g.name = name;
                    g.times.last_modification = Some(Times::now());
                }
                (id, changed)
            } else {
                let parent = destination(db, &parent)?;
                let mut p = db.group_mut(parent).ok_or(Error::NotFound)?;
                let mut group = p.add_group();
                group.name = name;
                (group.id(), true)
            };
            Ok((id.uuid().to_string(), changed))
        })
    }

    /// Sets field values; a field keeps its protection, Password is always
    /// protected. See [`Session::update_entry`] for everything else.
    pub fn save_entry(
        &self,
        id: Option<String>,
        parent: String,
        fields: std::collections::HashMap<String, String>,
    ) -> Result<String> {
        self.update_entry(
            id,
            parent,
            crate::EntryChanges {
                fields,
                ..Default::default()
            },
        )
    }

    pub fn relocate(&self, id: String, is_group: bool, action: Action) -> Result<String> {
        self.change(|db| {
            let uuid = uuid(&id)?;
            let gid = GroupId::from_uuid(uuid);
            let eid = EntryId::from_uuid(uuid);
            let trash = bin(db);
            let (parent, previous) = if is_group {
                if let Some(bin) = trash
                    && inside(db, bin, Some(gid))?
                {
                    return Err(Error::Invalid);
                }
                let group = db.group(gid).ok_or(Error::NotFound)?;
                (
                    group.parent().ok_or(Error::Invalid)?.id(),
                    group.previous_parent().map(|g| g.id()),
                )
            } else {
                let entry = db.entry(eid).ok_or(Error::NotFound)?;
                (entry.parent().id(), entry.previous_parent().map(|g| g.id()))
            };
            let deleted = inside(db, parent, trash)?;
            let target = match action {
                Action::Trash if !deleted => trash.ok_or(Error::Invalid)?,
                Action::Move(ref target) if !deleted => destination(db, target)?,
                Action::Restore if deleted => match previous {
                    Some(p) if !inside(db, p, trash)? => p,
                    _ => db.root().id(),
                },
                Action::Permanent if deleted || trash.is_none() => {
                    let now = Some(Times::now());
                    if is_group {
                        let mut pending = vec![gid];
                        let mut removed = vec![];
                        while let Some(next) = pending.pop() {
                            let g = db.group(next).ok_or(Error::Corrupt)?;
                            pending.extend(g.group_ids());
                            removed.push(next.uuid());
                            removed.extend(g.entry_ids().map(|e| e.uuid()));
                        }
                        db.group_mut(gid).ok_or(Error::NotFound)?.remove();
                        db.deleted_objects
                            .extend(removed.into_iter().map(|id| (id, now)));
                    } else {
                        db.entry_mut(eid).ok_or(Error::NotFound)?.remove();
                        db.deleted_objects.insert(uuid, now);
                    }
                    return Ok((parent.uuid().to_string(), true));
                }
                _ => return Err(Error::Invalid),
            };
            let moved = target != parent;
            if moved {
                if is_group {
                    let mut g = db.group_mut(gid).ok_or(Error::NotFound)?;
                    g.move_to(target).map_err(|_| Error::Invalid)?;
                    g.times.location_changed = Some(Times::now());
                } else {
                    let mut e = db.entry_mut(eid).ok_or(Error::NotFound)?;
                    e.move_to(target).map_err(|_| Error::Invalid)?;
                    e.times.location_changed = Some(Times::now());
                }
            }
            Ok((target.uuid().to_string(), moved))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(format!("{name}.kdbx"))
    }
    fn create() -> (Session, String) {
        let s = Session::default();
        s.create("Example".into(), "123".into()).unwrap();
        let root = s.list_groups().unwrap()[0].id.clone();
        (s, root)
    }
    fn edit(s: &Session, parent: &str, id: Option<String>, title: &str) -> String {
        s.save_entry(
            id,
            parent.into(),
            [
                ("Title".into(), title.into()),
                ("Password".into(), "secret".into()),
            ]
            .into(),
        )
        .unwrap()
    }
    #[test]
    fn copy_fixtures() {
        for name in [
            "TestDatabase",
            "Kivarion-1.8.1",
            "SwiftPaired",
            "SwiftLarge",
            "SwiftKeyOnly",
        ] {
            let s = Session::default();
            let path = fixture(name);
            let original = fs::read(&path).unwrap();
            let info = s
                .open_vault(
                    &path,
                    (name != "SwiftKeyOnly").then(|| "123".into()),
                    matches!(name, "SwiftPaired" | "SwiftKeyOnly").then(|| vec![42; 32]),
                )
                .unwrap();
            assert!(info.can_copy);
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("copy.kdbx");
            let copy = Session::default();
            if !info.editable {
                assert_eq!(
                    s.save_group(None, "".into(), "group".into()),
                    Err(Error::ReadOnly)
                );
            }
            assert!(copy.copy_from(&s, &file).unwrap().editable);
            if copy.search("").unwrap().is_empty() {
                edit(&copy, &copy.list_groups().unwrap()[0].id, None, "first");
            }
            let row = copy.search("").unwrap().remove(0);
            edit(&copy, &row.group_id, Some(row.id.clone()), "Edited");
            let second = Session::default();
            second
                .copy_from(&copy, &dir.path().join("edited.kdbx"))
                .unwrap();
            assert_eq!(second.get_entry(&row.id).unwrap().row.title, "Edited");
            assert!(fs::read(path).unwrap() == original);
        }
    }
    #[test]
    fn new_history_and_conflicts() {
        let (s, root) = create();
        let id = edit(&s, &root, None, "0");
        for i in 1..=12 {
            edit(&s, &root, Some(id.clone()), &i.to_string());
        }
        edit(&s, &root, Some(id.clone()), "12");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("copy.kdbx");
        let copy = Session::default();
        copy.copy_from(&s, &path).unwrap();
        copy.read(|db| {
            let e = db.entry(EntryId::from_uuid(uuid(&id)?)).unwrap();
            let h = e.history.as_ref().unwrap().get_entries();
            assert_eq!(h.len(), 10);
            assert_eq!(h[0].get_title(), Some("2"));
            assert_eq!(h[9].get_title(), Some("11"));
            Ok(())
        })
        .unwrap();
        let original = fs::read(&path).unwrap();
        assert_eq!(
            Session::default().copy_from(&copy, &path).err(),
            Some(Error::Exists)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let link = dir.path().join("link");
            symlink(&path, &link).unwrap();
            assert_eq!(
                Session::default().copy_from(&copy, &link).err(),
                Some(Error::Exists)
            );
        }
        assert!(fs::read(path).unwrap() == original);
        assert!(copy.get_entry(&id).is_ok());
    }
    #[test]
    fn history_is_not_trimmed_until_an_actual_edit() {
        let (s, root) = create();
        let id = edit(&s, &root, None, "active");
        let eid = EntryId::from_uuid(uuid(&id).unwrap());
        s.change(|db| {
            let mut history = keepass::db::History::default();
            for _ in 0..15 {
                history.add_entry((*db.entry(eid).unwrap()).clone());
            }
            db.replace_history(eid, history);
            Ok(((), true))
        })
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.kdbx");
        let copy = Session::default();
        copy.copy_from(&s, &path).unwrap();
        let opened = Session::default();
        opened.open_vault(&path, Some("123".into()), None).unwrap();
        edit(&opened, &root, Some(id.clone()), "active");
        assert_eq!(opened.get_entry(&id).unwrap().history_count, 15);
        edit(&opened, &root, Some(id.clone()), "updated");
        assert_eq!(opened.get_entry(&id).unwrap().history_count, 10);
    }

    #[test]
    fn recycle_tree() {
        let (s, root) = create();
        let a = s.save_group(None, root.clone(), "a".into()).unwrap();
        let b = s.save_group(None, a.clone(), "b".into()).unwrap();
        assert_eq!(
            s.relocate(a.clone(), true, Action::Move(b.clone())),
            Err(Error::Invalid)
        );
        let id = edit(&s, &b, None, "example");
        assert_eq!(
            s.relocate(id.clone(), false, Action::Permanent),
            Err(Error::Invalid)
        );
        s.relocate(id.clone(), false, Action::Trash).unwrap();
        assert_eq!(s.relocate(id.clone(), false, Action::Restore).unwrap(), b);
        s.relocate(b.clone(), true, Action::Trash).unwrap();
        assert!(s.search("").unwrap().is_empty());
        let dir = tempfile::tempdir().unwrap();
        let restored = Session::default();
        restored
            .copy_from(&s, &dir.path().join("trash.kdbx"))
            .unwrap();
        assert_eq!(
            restored.relocate(b.clone(), true, Action::Restore).unwrap(),
            a
        );
        assert_eq!(s.relocate(b.clone(), true, Action::Restore).unwrap(), a);
        s.relocate(id.clone(), false, Action::Trash).unwrap();
        s.relocate(a.clone(), true, Action::Trash).unwrap();
        s.relocate(a, true, Action::Permanent).unwrap();
        assert_eq!(
            s.relocate(id.clone(), false, Action::Restore).unwrap(),
            root
        );
        s.relocate(id.clone(), false, Action::Trash).unwrap();
        s.relocate(id.clone(), false, Action::Permanent).unwrap();
        assert!(s.get_entry(&id).is_err());
    }
}
