use kivarion_core as core;
use std::sync::Arc;
uniffi::setup_scaffolding!();

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum VaultError {
    #[error("file unavailable")]
    Access,
    #[error("unsupported format")]
    Format,
    #[error("invalid credentials")]
    Credentials,
    #[error("damaged database")]
    Corrupt,
    #[error("cancelled")]
    Cancelled,
    #[error("closed")]
    Closed,
    #[error("busy")]
    Busy,
    #[error("not found")]
    NotFound,
    #[error("Verification")]
    Verification,
    #[error("Exists")]
    Exists,
    #[error("Invalid")]
    Invalid,
    #[error("ReadOnly")]
    ReadOnly,
    #[error("Unsaved")]
    Unsaved,
    #[error("System")]
    System,
}
impl From<core::Error> for VaultError {
    fn from(e: core::Error) -> Self {
        match e {
            core::Error::Access => Self::Access,
            core::Error::Format => Self::Format,
            core::Error::Credentials => Self::Credentials,
            core::Error::Corrupt => Self::Corrupt,
            core::Error::Cancelled => Self::Cancelled,
            core::Error::Closed => Self::Closed,
            core::Error::Busy => Self::Busy,
            core::Error::ReadOnly => Self::ReadOnly,
            core::Error::Invalid => Self::Invalid,
            core::Error::Exists => Self::Exists,
            core::Error::Verification => Self::Verification,
            core::Error::NotFound => Self::NotFound,
            core::Error::Unsaved => Self::Unsaved,
            core::Error::System => Self::System,
        }
    }
}

#[derive(uniffi::Record)]
pub struct VaultInfo {
    pub session_id: String,
    pub format: String,
    pub group_count: u64,
    pub entry_count: u64,
    pub read_only: bool,
    pub can_copy: bool,
    /// KDBX 4.0 that `enable_editing` may convert in place.
    pub can_convert: bool,
    /// Changes are written back to the opened file.
    pub autosave: bool,
}
#[derive(uniffi::Record)]
pub struct GroupRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub count: u64,
    pub custom_icon: Option<String>,
    pub recycle_bin: bool,
    pub trash_enabled: bool,
}
#[derive(uniffi::Record)]
pub struct EntryRow {
    pub id: String,
    pub group_id: String,
    pub title: String,
    pub username: String,
    /// Standard icon, KDBX `IconID`; a custom icon is drawn instead if set.
    pub icon: u32,
    pub custom_icon: Option<String>,
    pub created_ms: Option<i64>,
    pub modified_ms: Option<i64>,
}
impl From<core::Row> for EntryRow {
    fn from(r: core::Row) -> Self {
        Self {
            id: r.id,
            group_id: r.group_id,
            title: r.title,
            username: r.username,
            icon: r.icon,
            custom_icon: r.custom_icon,
            created_ms: r.created_ms,
            modified_ms: r.modified_ms,
        }
    }
}
#[derive(uniffi::Record)]
pub struct AttachmentInfo {
    pub name: String,
    pub size: u64,
}
#[derive(uniffi::Record)]
pub struct DisplayField {
    pub name: String,
    pub value: Option<String>,
}
#[derive(uniffi::Record)]
pub struct EntryDetail {
    pub fields: Vec<DisplayField>,
    pub row: EntryRow,
    pub url: String,
    pub notes: String,
    pub history_count: u64,
    pub masked_count: u64,
    pub attachment_count: u64,
    pub attachment_bytes: u64,
    pub attachments: Vec<AttachmentInfo>,
    /// `Kivarion.EntryTemplate`, such as `credit-card:v1`.
    pub template: Option<String>,
    pub modified_ms: Option<i64>,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Field,
    Attachment,
    Icon,
}

/// One difference from the current entry. A secret only says whether a
/// value is present (`Some("")`) or empty (`None`).
#[derive(uniffi::Record)]
pub struct HistoryChange {
    pub kind: ChangeKind,
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub secret: bool,
}

#[derive(uniffi::Record)]
pub struct HistoryVersion {
    pub index: u32,
    pub modified_ms: Option<i64>,
    pub title: String,
    pub changes: Vec<HistoryChange>,
}

/// What an editor changed. Protected values it never saw are absent.
#[derive(uniffi::Record)]
pub struct EntryChanges {
    pub fields: std::collections::HashMap<String, String>,
    pub removed: Vec<String>,
    pub renamed: std::collections::HashMap<String, String>,
    pub protection: std::collections::HashMap<String, bool>,
    pub template: Option<String>,
    /// Attachments to remove, then the files to add.
    pub detached: Vec<String>,
    pub attached: Vec<Arc<AttachmentFile>>,
}

/// A file read for an entry that is still being edited. The bytes stay here
/// and are dropped with the draft.
#[derive(uniffi::Object)]
pub struct AttachmentFile {
    name: String,
    data: zeroize::Zeroizing<Vec<u8>>,
}

#[uniffi::export]
impl AttachmentFile {
    /// Reads the file at `path`; the caller confirmed its size first. The
    /// name gets a number if one of `taken` has it.
    #[uniffi::constructor]
    pub fn read(path: String, taken: Vec<String>) -> Result<Arc<Self>, VaultError> {
        let path = std::path::Path::new(&path);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| core::valid_attachment_name(n))
            .ok_or(VaultError::Invalid)?;
        let data = std::fs::read(path).map_err(|_| VaultError::Access)?;
        Ok(Arc::new(Self {
            name: core::unique_attachment_name(&taken, name),
            data: data.into(),
        }))
    }
    pub fn name(&self) -> String {
        self.name.clone()
    }
    pub fn size(&self) -> u64 {
        self.data.len() as u64
    }
}

#[derive(uniffi::Enum)]
pub enum IconChoice {
    Standard { id: u32 },
    Existing { id: String },
    Image { data: Vec<u8>, name: Option<String> },
}

#[derive(uniffi::Record, Clone, Copy)]
pub struct PasswordOptions {
    pub length: u32,
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_similar: bool,
}

impl From<PasswordOptions> for core::generator::PasswordOptions {
    fn from(o: PasswordOptions) -> Self {
        Self {
            length: o.length,
            upper: o.upper,
            lower: o.lower,
            digits: o.digits,
            symbols: o.symbols,
            exclude_similar: o.exclude_similar,
        }
    }
}

/// A password from the system random source, with every selected class.
#[uniffi::export]
pub fn generate_password(options: PasswordOptions) -> Result<String, VaultError> {
    Ok(core::generator::generate(&options.into())?.to_string())
}

/// Estimated bits of an existing password.
#[uniffi::export]
pub fn password_entropy(password: String) -> f64 {
    core::generator::entropy(&zeroize::Zeroizing::new(password))
}

/// Bits of any password generated with these options.
#[uniffi::export]
pub fn options_entropy(options: PasswordOptions) -> f64 {
    core::generator::PasswordOptions::from(options).entropy()
}

#[uniffi::export]
pub fn password_strength(bits: f64) -> String {
    core::generator::strength(bits).into()
}

/// At launch: removes previews of processes that are no longer running.
#[uniffi::export]
pub fn clear_previews(root: String) -> Result<(), VaultError> {
    core::storage::preview::clear(root.as_ref()).map_err(|_| VaultError::Access)
}

/// Removes one preview written by `preview_attachment`.
#[uniffi::export]
pub fn discard_preview(root: String, file: String) -> Result<(), VaultError> {
    core::storage::preview::discard(root.as_ref(), file.as_ref()).map_err(|_| VaultError::Access)
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveState {
    Saved,
    Pending,
    Saving,
    Failed,
    Conflict,
    Reloading,
    Unsaved,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveProblem {
    Conflict,
    Locked,
    Access,
    NoSpace,
    Verification,
    Link,
    Backup,
    Rollback,
    Unconfirmed,
}

#[derive(uniffi::Record)]
pub struct SaveStatus {
    pub epoch: u64,
    pub revision: u64,
    pub saved: u64,
    pub state: SaveState,
    pub problem: Option<SaveProblem>,
    pub detail: Option<String>,
    pub autosave: bool,
    pub credentials_pending: bool,
}

impl From<core::SaveStatus> for SaveStatus {
    fn from(s: core::SaveStatus) -> Self {
        use core::{Problem as P, SaveState as S};
        Self {
            epoch: s.epoch,
            revision: s.revision,
            saved: s.saved,
            state: match s.state {
                S::Saved => SaveState::Saved,
                S::Pending => SaveState::Pending,
                S::Saving => SaveState::Saving,
                S::Failed => SaveState::Failed,
                S::Conflict => SaveState::Conflict,
                S::Reloading => SaveState::Reloading,
                S::Unsaved => SaveState::Unsaved,
            },
            problem: s.problem.map(|p| match p {
                P::Conflict => SaveProblem::Conflict,
                P::Locked => SaveProblem::Locked,
                P::Access => SaveProblem::Access,
                P::NoSpace => SaveProblem::NoSpace,
                P::Verification => SaveProblem::Verification,
                P::Link => SaveProblem::Link,
                P::Backup => SaveProblem::Backup,
                P::Rollback => SaveProblem::Rollback,
                P::Unconfirmed => SaveProblem::Unconfirmed,
            }),
            detail: s.detail,
            autosave: s.autosave,
            credentials_pending: s.credentials_pending,
        }
    }
}

#[derive(uniffi::Record)]
pub struct BackupFile {
    pub path: String,
    /// Milliseconds since 1970, if the file system reports a date.
    pub modified_ms: Option<i64>,
    pub size: u64,
}

/// Key file part of a credential change. Paths are read by Rust.
#[derive(uniffi::Enum)]
pub enum KeyFileChange {
    Keep,
    Remove,
    Replace { path: String },
}

/// A decoded backup, ready to be accepted by the session that prepared it.
#[derive(uniffi::Object)]
pub struct RestoreCandidate {
    inner: core::Restore,
}

#[uniffi::export]
impl RestoreCandidate {
    pub fn format(&self) -> String {
        self.inner.format.clone()
    }
    pub fn group_count(&self) -> u64 {
        self.inner.groups
    }
    pub fn entry_count(&self) -> u64 {
        self.inner.entries
    }
}

fn read_key(path: Option<String>) -> Result<Option<Vec<u8>>, VaultError> {
    path.map(std::fs::read)
        .transpose()
        .map_err(|_| VaultError::Access)
}

#[derive(uniffi::Object)]
pub struct VaultSession {
    inner: core::Session,
}

#[uniffi::export]
impl VaultSession {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: core::Session::default(),
        })
    }

    pub fn open_file(
        &self,
        path: String,
        password: Option<String>,
        key_path: Option<String>,
    ) -> Result<VaultInfo, VaultError> {
        let key = key_path
            .map(std::fs::read)
            .transpose()
            .map_err(|_| VaultError::Access)?;
        self.open_vault(path, password, key)
    }

    pub fn open_vault(
        &self,
        path: String,
        password: Option<String>,
        key_file: Option<Vec<u8>>,
    ) -> Result<VaultInfo, VaultError> {
        let info = self.inner.open_vault(path.as_ref(), password, key_file)?;
        Ok(info.into())
    }

    pub fn create(&self, name: String, password: String) -> Result<VaultInfo, VaultError> {
        Ok(self.inner.create(name, password)?.into())
    }

    pub fn copy_from(
        &self,
        source: Arc<VaultSession>,
        path: String,
    ) -> Result<VaultInfo, VaultError> {
        Ok(self.inner.copy_from(&source.inner, path.as_ref())?.into())
    }

    /// Writes the session as it is in memory to a new file, leaving the
    /// session and its autosave target unchanged.
    pub fn write_recovery(&self, path: String) -> Result<(), VaultError> {
        Ok(self.inner.write_recovery(path.as_ref())?)
    }

    pub fn save_group(
        &self,
        id: Option<String>,
        parent: String,
        name: String,
    ) -> Result<String, VaultError> {
        Ok(self.inner.save_group(id, parent, name)?)
    }

    pub fn save_entry(
        &self,
        id: Option<String>,
        parent: String,
        fields: std::collections::HashMap<String, String>,
    ) -> Result<String, VaultError> {
        Ok(self.inner.save_entry(id, parent, fields)?)
    }

    pub fn relocate(
        &self,
        id: String,
        is_group: bool,
        action: VaultAction,
    ) -> Result<String, VaultError> {
        let action = match action {
            VaultAction::Move { target } => core::Action::Move(target),
            VaultAction::Restore => core::Action::Restore,
            VaultAction::Trash => core::Action::Trash,
            VaultAction::Permanent => core::Action::Permanent,
        };
        Ok(self.inner.relocate(id, is_group, action)?)
    }

    pub fn list_groups(&self) -> Result<Vec<GroupRow>, VaultError> {
        Ok(self
            .inner
            .list_groups()?
            .into_iter()
            .map(|g| GroupRow {
                id: g.id,
                parent_id: g.parent_id,
                name: g.name,
                count: g.count,
                custom_icon: g.custom_icon,
                recycle_bin: g.recycle_bin,
                trash_enabled: g.trash_enabled,
            })
            .collect())
    }

    pub fn list_entries(
        &self,
        group_id: String,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<EntryRow>, VaultError> {
        Ok(self
            .inner
            .list_entries(&group_id, offset, limit)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn search(&self, query: String) -> Result<Vec<EntryRow>, VaultError> {
        Ok(self
            .inner
            .search(&query)?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub fn reveal(&self, entry_id: String, name: String) -> Result<String, VaultError> {
        Ok(self.inner.reveal(&entry_id, &name)?)
    }

    pub fn get_entry(&self, entry_id: String) -> Result<EntryDetail, VaultError> {
        let d = self.inner.get_entry(&entry_id)?;
        Ok(EntryDetail {
            fields: d
                .fields
                .into_iter()
                .map(|f| DisplayField {
                    name: f.name,
                    value: f.value,
                })
                .collect(),
            row: d.row.into(),
            url: d.url,
            notes: d.notes,
            masked_count: d.masked_count,
            history_count: d.history_count,
            attachment_count: d.attachment_count,
            attachment_bytes: d.attachment_bytes,
            attachments: d
                .attachments
                .into_iter()
                .map(|a| AttachmentInfo {
                    name: a.name,
                    size: a.size,
                })
                .collect(),
            template: d.template,
            modified_ms: d.modified_ms,
        })
    }

    pub fn update_entry(
        &self,
        id: Option<String>,
        parent: String,
        changes: EntryChanges,
    ) -> Result<String, VaultError> {
        let changes = core::EntryChanges {
            fields: changes.fields,
            removed: changes.removed,
            renamed: changes.renamed,
            protection: changes.protection,
            template: changes.template,
            detached: changes.detached,
            // Copied: after a refused save the draft still has its files.
            attached: changes
                .attached
                .iter()
                .map(|f| (f.name.clone(), f.data.clone()))
                .collect(),
        };
        Ok(self.inner.update_entry(id, parent, changes)?)
    }

    pub fn history(&self, entry_id: String) -> Result<Vec<HistoryVersion>, VaultError> {
        Ok(self
            .inner
            .history(&entry_id)?
            .into_iter()
            .map(|v| HistoryVersion {
                index: v.index,
                modified_ms: v.modified_ms,
                title: v.title,
                changes: v
                    .changes
                    .into_iter()
                    .map(|c| HistoryChange {
                        kind: match c.kind {
                            core::ChangeKind::Field => ChangeKind::Field,
                            core::ChangeKind::Attachment => ChangeKind::Attachment,
                            core::ChangeKind::Icon => ChangeKind::Icon,
                        },
                        name: c.name,
                        before: c.before,
                        after: c.after,
                        secret: c.secret,
                    })
                    .collect(),
            })
            .collect())
    }

    pub fn restore_version(&self, entry_id: String, index: u32) -> Result<(), VaultError> {
        Ok(self.inner.restore_version(&entry_id, index)?)
    }

    /// Reads the file at `path` (the caller confirmed its size first) and
    /// attaches it; returns the name used, `name (2).ext` on a clash.
    pub fn add_attachment(
        &self,
        entry_id: String,
        name: String,
        path: String,
    ) -> Result<String, VaultError> {
        let data = std::fs::read(path).map_err(|_| VaultError::Access)?;
        Ok(self.inner.add_attachment(&entry_id, &name, data)?)
    }

    pub fn rename_attachment(
        &self,
        entry_id: String,
        old: String,
        new: String,
    ) -> Result<(), VaultError> {
        Ok(self.inner.rename_attachment(&entry_id, &old, &new)?)
    }

    pub fn remove_attachment(&self, entry_id: String, name: String) -> Result<(), VaultError> {
        Ok(self.inner.remove_attachment(&entry_id, &name)?)
    }

    /// Fails with `Invalid` if `path` is the open vault, one of its backups
    /// or a file in `keep`.
    pub fn export_attachment(
        &self,
        entry_id: String,
        name: String,
        path: String,
        keep: Vec<String>,
    ) -> Result<(), VaultError> {
        let keep: Vec<_> = keep.into_iter().map(Into::into).collect();
        Ok(self
            .inner
            .export_attachment(&entry_id, &name, path.as_ref(), &keep)?)
    }

    /// Writes the attachment into a private directory under `root` for
    /// Quick Look; returns the file. Fails with `Closed` after a lock.
    pub fn preview_attachment(
        &self,
        entry_id: String,
        name: String,
        root: String,
    ) -> Result<String, VaultError> {
        let file = self
            .inner
            .preview_attachment(&entry_id, &name, root.as_ref())?;
        Ok(file.to_string_lossy().into_owned())
    }

    /// Returns the custom icon's id when the entry now has one.
    pub fn set_icon(
        &self,
        entry_id: String,
        choice: IconChoice,
    ) -> Result<Option<String>, VaultError> {
        let choice = match choice {
            IconChoice::Standard { id } => core::IconChoice::Standard(id),
            IconChoice::Existing { id } => core::IconChoice::Existing(id),
            IconChoice::Image { data, name } => core::IconChoice::Image { data, name },
        };
        Ok(self.inner.set_icon(&entry_id, choice)?)
    }

    pub fn custom_icon(&self, icon_id: String) -> Result<Vec<u8>, VaultError> {
        Ok(self.inner.custom_icon_data(&icon_id)?)
    }

    pub fn lock(&self) {
        self.inner.lock();
    }

    pub fn save_status(&self) -> Result<SaveStatus, VaultError> {
        Ok(self.inner.save_status()?.into())
    }

    /// Blocks until the status changes after `epoch`, or for `timeout_ms`.
    pub fn wait_status(&self, epoch: u64, timeout_ms: u32) -> Result<SaveStatus, VaultError> {
        let timeout = std::time::Duration::from_millis(timeout_ms.into());
        Ok(self.inner.wait_status(epoch, timeout)?.into())
    }

    /// Blocks until every queued change is written or a problem stops it.
    pub fn flush(&self) -> Result<SaveStatus, VaultError> {
        Ok(self.inner.flush()?.into())
    }

    /// `flush` that gives up waiting after `timeout_ms`; the write goes on.
    pub fn flush_within(&self, timeout_ms: u32) -> Result<SaveStatus, VaultError> {
        let limit = std::time::Duration::from_millis(timeout_ms.into());
        Ok(self.inner.flush_within(limit)?.into())
    }

    pub fn retry(&self) -> Result<(), VaultError> {
        Ok(self.inner.retry()?)
    }

    pub fn overwrite(&self) -> Result<(), VaultError> {
        Ok(self.inner.overwrite()?)
    }

    /// Allows changes to a KDBX 4.0 file; the first one converts it to 4.1.
    pub fn enable_editing(&self) -> Result<VaultInfo, VaultError> {
        Ok(self.inner.enable_editing()?.into())
    }

    /// Returns the last revision that was written before the reload.
    pub fn reload(&self) -> Result<u64, VaultError> {
        Ok(self.inner.reload()?)
    }

    pub fn set_backup_depth(&self, depth: u32) {
        self.inner.set_backup_depth(depth);
    }

    pub fn backups(&self) -> Result<Vec<BackupFile>, VaultError> {
        Ok(self
            .inner
            .backups()?
            .into_iter()
            .map(|b| BackupFile {
                path: b.path.to_string_lossy().into_owned(),
                modified_ms: core::millis(b.modified),
                size: b.size,
            })
            .collect())
    }

    pub fn prepare_restore(
        &self,
        path: String,
        password: Option<String>,
        key_path: Option<String>,
    ) -> Result<Arc<RestoreCandidate>, VaultError> {
        let key = read_key(key_path)?;
        let inner = self.inner.prepare_restore(path.as_ref(), password, key)?;
        Ok(Arc::new(RestoreCandidate { inner }))
    }

    /// Fails with `Unsaved` if a failed write left changes only in memory
    /// and `discard` does not give them up.
    pub fn accept_restore(
        &self,
        candidate: Arc<RestoreCandidate>,
        discard: bool,
    ) -> Result<(), VaultError> {
        Ok(self.inner.accept_restore(&candidate.inner, discard)?)
    }

    /// Returns the revision whose successful write makes the new key real,
    /// or nothing when the requested key equals the current one.
    pub fn change_key(
        &self,
        current_password: Option<String>,
        current_key_path: Option<String>,
        new_password: Option<String>,
        key_file: KeyFileChange,
    ) -> Result<Option<u64>, VaultError> {
        let current_key = read_key(current_key_path)?;
        let change = match key_file {
            KeyFileChange::Keep => core::KeyChange::Keep,
            KeyFileChange::Remove => core::KeyChange::Remove,
            KeyFileChange::Replace { path } => core::KeyChange::Replace(
                std::fs::read(path).map_err(|_| VaultError::Access)?.into(),
            ),
        };
        Ok(self
            .inner
            .change_key(current_password, current_key, new_password, change)?)
    }
}

#[derive(uniffi::Enum)]
pub enum VaultAction {
    Move { target: String },
    Trash,
    Restore,
    Permanent,
}

impl From<core::Info> for VaultInfo {
    fn from(info: core::Info) -> Self {
        Self {
            session_id: info.id,
            format: info.format,
            group_count: info.groups,
            entry_count: info.entries,
            read_only: !info.editable,
            can_copy: info.can_copy,
            can_convert: info.can_convert,
            autosave: info.autosave,
        }
    }
}
