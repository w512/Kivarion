//! Entry features: protected custom fields, the credit card template,
//! history with a comparison that never carries a secret, attachments and
//! icons. Every change that alters an entry keeps the previous state as a
//! history version, as KeePass does, at most [`MAX_HISTORY`] of them.
use super::*;
use editing::{bin, inside, uuid};
use keepass::db::{
    AutoType, CustomDataItem, CustomDataValue, CustomIconId, EntryRef, History, Icon, Times,
};
use std::collections::{BTreeSet, HashMap};

pub const TEMPLATE_KEY: &str = "Kivarion.EntryTemplate";
pub const CARD_TEMPLATE: &str = "credit-card:v1";
/// The fields of a card that are protected whatever the file says.
const CARD_SECRETS: [&str; 5] = ["card number", "cvv/cvc", "cvv", "cvc", "pin"];
pub const STANDARD_FIELDS: [&str; 5] = ["Title", "UserName", "Password", "URL", "Notes"];
pub const MAX_HISTORY: usize = 10;
/// A custom icon is re-encrypted with every save and copied into every
/// backup and history version; anything larger is not an icon.
pub const MAX_ICON_BYTES: usize = 256 * 1024;
pub const MAX_STANDARD_ICON: u32 = 68;
/// `PwIcon.Money`, which KeePass clients draw for a card.
const CARD_ICON: usize = 66;
const MAX_ATTACHMENT_NAME: usize = 255;

pub struct Attachment {
    pub name: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Field,
    Attachment,
    Icon,
}

/// One difference between a history version and the current entry. For a
/// secret, `before` and `after` are `Some("")` when a value is present and
/// `None` when it is empty: whether it changed, never what it is.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub kind: ChangeKind,
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub secret: bool,
}

pub struct Version {
    /// Position in the file's history, oldest first; pass it to restore or delete.
    pub index: u32,
    pub modified_ms: Option<i64>,
    pub title: String,
    pub changes: Vec<Change>,
}

pub enum IconChoice {
    Standard(u32),
    Existing(String),
    Image { data: Vec<u8>, name: Option<String> },
}

/// What an editor changed. Values the editor never saw (protected fields
/// left blank) are simply absent.
#[derive(Default)]
pub struct EntryChanges {
    pub fields: HashMap<String, String>,
    pub removed: Vec<String>,
    /// Old name to new name; the value and its protection move along.
    pub renamed: HashMap<String, String>,
    /// Explicit protection for a field; Password and the secrets of a card
    /// stay protected regardless.
    pub protection: HashMap<String, bool>,
    /// Only for a new entry: `credit-card:v1`.
    pub template: Option<String>,
    /// Names of attachments to remove; the history version keeps them.
    pub detached: Vec<String>,
    /// Attachments to add after that. A taken name gets a number.
    pub attached: Vec<(String, Zeroizing<Vec<u8>>)>,
}

pub(crate) fn template(entry: &Entry) -> Option<&str> {
    match entry.custom_data.get(TEMPLATE_KEY)?.value.as_ref()? {
        CustomDataValue::String(value) => Some(value),
        _ => None,
    }
}

fn is_card(entry: &Entry) -> bool {
    template(entry) == Some(CARD_TEMPLATE)
}

/// Fields that are protected by their role: the type of entry comes from
/// its template marker, never from the field name alone.
fn always_secret(entry: &Entry, name: &str) -> bool {
    secret_name(is_card(entry), name)
}

fn secret_name(card: bool, name: &str) -> bool {
    name.eq_ignore_ascii_case("Password")
        || card && CARD_SECRETS.contains(&name.to_ascii_lowercase().as_str())
}

pub(crate) fn hidden(entry: &Entry, name: &str, value: &Value<String>) -> bool {
    value.is_protected() || always_secret(entry, name)
}

pub(crate) fn is_email(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "email" | "e-mail" | "e mail" | "mail"
    )
}

pub(crate) fn icon_of(entry: &Entry) -> (u32, Option<String>) {
    match entry.icon() {
        Some(Icon::BuiltIn(n)) => (u32::try_from(*n).unwrap_or(0), None),
        Some(Icon::Custom(id)) => (
            entry
                .fallback_icon()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            Some(id.uuid().to_string()),
        ),
        None => (0, None),
    }
}

pub(crate) fn attachments(entry: &EntryRef<'_>) -> Vec<Attachment> {
    let mut list: Vec<_> = entry
        .attachments_named()
        .map(|(name, a)| Attachment {
            name: name.to_owned(),
            size: a.data.get().len() as u64,
        })
        .collect();
    list.sort_by_key(|a| a.name.to_lowercase());
    list
}

fn entry_id(db: &Database, id: &str) -> Result<EntryId> {
    let id = EntryId::from_uuid(uuid(id)?);
    db.entry(id).ok_or(Error::NotFound)?;
    Ok(id)
}

/// An entry that may change: not in the recycle bin.
fn live(db: &Database, id: &str) -> Result<EntryId> {
    let id = entry_id(db, id)?;
    let parent = db.entry(id).ok_or(Error::NotFound)?.parent().id();
    if inside(db, parent, bin(db))? {
        return Err(Error::Invalid);
    }
    Ok(id)
}

fn custom_icon_used(db: &Database, id: CustomIconId) -> bool {
    let icon = Some(&Icon::Custom(id));
    db.iter_all_entries().any(|e| {
        e.icon() == icon
            || e.history
                .as_ref()
                .is_some_and(|h| h.get_entries().iter().any(|v| v.icon() == icon))
    }) || db.iter_all_groups().any(|g| g.icon() == icon)
}

/// Removes custom icons nothing refers to any more, history included, and
/// records them as deleted so a merge from a synced copy does not bring
/// them back.
fn prune_icons(db: &mut Database, candidates: impl IntoIterator<Item = CustomIconId>) {
    for id in candidates {
        if db.custom_icon(id).is_some() && !custom_icon_used(db, id) {
            if let Some(icon) = db.custom_icon_mut(id) {
                icon.remove();
            }
            db.deleted_objects.insert(id.uuid(), Some(Times::now()));
        }
    }
}

fn custom_icon(entry: &Entry) -> Option<CustomIconId> {
    match entry.icon() {
        Some(Icon::Custom(id)) => Some(*id),
        _ => None,
    }
}

/// Makes `previous` the newest history version, keeping at most
/// [`MAX_HISTORY`], and drops icons only the trimmed versions used.
pub(crate) fn push_history(db: &mut Database, id: EntryId, previous: Entry) {
    let old = db
        .entry(id)
        .and_then(|e| e.history.as_ref().map(|h| h.get_entries().clone()))
        .unwrap_or_default();
    let mut history = History::default();
    history.add_entry(previous);
    for version in old.iter().rev().take(MAX_HISTORY - 1) {
        history.add_entry(version.clone());
    }
    let dropped: Vec<_> = old
        .iter()
        .rev()
        .skip(MAX_HISTORY - 1)
        .filter_map(custom_icon)
        .collect();
    db.replace_history(id, history);
    prune_icons(db, dropped);
}

/// Keeps the entry as it is now as the newest history version and marks
/// it modified. Called before an edit is applied, so an attachment the edit
/// removes stays referenced by that version; only once the edit is known
/// to change something.
fn record(db: &mut Database, id: EntryId) -> Result<()> {
    let previous = (*db.entry(id).ok_or(Error::NotFound)?).clone();
    push_history(db, id, previous);
    db.entry_mut(id)
        .ok_or(Error::NotFound)?
        .times
        .last_modification = Some(Times::now());
    Ok(())
}

pub fn valid_attachment_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_ATTACHMENT_NAME
        && !name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
}

/// `name`, or `name (2).ext`, `name (3).ext`… whichever no attachment of
/// the entry uses, ignoring case.
pub fn unique_attachment_name(taken: &[String], name: &str) -> String {
    let used = |candidate: &str| {
        taken
            .iter()
            .any(|t| t.to_lowercase() == candidate.to_lowercase())
    };
    if !used(name) {
        return name.to_owned();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !used(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// The image type of icon bytes by their signature, as Kivarion 1.8 checks
/// both picked files and downloaded favicons.
pub fn image_type(data: &[u8]) -> Option<&'static str> {
    let at = |offset: usize, signature: &[u8]| {
        data.get(offset..offset + signature.len()) == Some(signature)
    };
    if at(0, b"\x89PNG") {
        Some("image/png")
    } else if at(0, b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if at(0, b"GIF8") {
        Some("image/gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("image/webp")
    } else if at(0, b"BM") {
        Some("image/bmp")
    } else if at(0, b"\x00\x00\x01\x00") {
        Some("image/x-icon")
    } else {
        let head = String::from_utf8_lossy(&data[..data.len().min(1024)]);
        let head = head.trim_start_matches('\u{feff}').trim_start();
        let lower = head.to_ascii_lowercase();
        (head.starts_with('<')
            && lower.match_indices("<svg").any(|(i, _)| {
                matches!(
                    lower.as_bytes().get(i + 4),
                    Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')
                )
            }))
        .then_some("image/svg+xml")
    }
}

fn field_text(value: Option<&Value<String>>) -> &str {
    value.map_or("", |v| v.get().as_str())
}

fn shown(text: &str, secret: bool) -> Option<String> {
    match (text.is_empty(), secret) {
        (true, _) => None,
        (false, true) => Some(String::new()),
        (false, false) => Some(text.to_owned()),
    }
}

fn icon_label(entry: &Entry) -> String {
    match icon_of(entry) {
        (_, Some(_)) => "custom".into(),
        (n, None) => format!("standard:{n}"),
    }
}

/// What restoring `old` would change in `current`.
fn compare(old: &EntryRef<'_>, current: &EntryRef<'_>) -> Vec<Change> {
    let mut names: BTreeSet<&str> = old
        .fields
        .keys()
        .chain(current.fields.keys())
        .map(String::as_str)
        .collect();
    let standard: Vec<&str> = STANDARD_FIELDS
        .iter()
        .copied()
        .filter(|s| names.remove(s))
        .collect();
    let mut custom: Vec<&str> = names.into_iter().collect();
    custom.sort_by_key(|n| n.to_lowercase());
    let mut changes = Vec::new();
    for name in standard.into_iter().chain(custom) {
        let (a, b) = (old.fields.get(name), current.fields.get(name));
        if field_text(a) == field_text(b) {
            continue;
        }
        let secret = a.is_some_and(|v| hidden(old, name, v))
            || b.is_some_and(|v| hidden(current, name, v))
            || always_secret(old, name)
            || always_secret(current, name);
        changes.push(Change {
            kind: ChangeKind::Field,
            name: name.to_owned(),
            before: shown(field_text(a), secret),
            after: shown(field_text(b), secret),
            secret,
        });
    }
    let files = |e: &EntryRef<'_>| -> HashMap<String, (keepass::db::AttachmentId, Vec<u8>)> {
        e.attachments_named()
            .map(|(n, a)| (n.to_owned(), (a.id(), a.data.get().clone())))
            .collect()
    };
    let (before, after) = (files(old), files(current));
    let mut names: Vec<&String> = before.keys().chain(after.keys()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    for name in names {
        let (a, b) = (before.get(name), after.get(name));
        let same = match (a, b) {
            (Some(a), Some(b)) => a.0 == b.0 || a.1 == b.1,
            _ => false,
        };
        if !same {
            changes.push(Change {
                kind: ChangeKind::Attachment,
                name: name.clone(),
                before: a.map(|a| a.1.len().to_string()),
                after: b.map(|b| b.1.len().to_string()),
                secret: false,
            });
        }
    }
    if old.icon() != current.icon() {
        changes.push(Change {
            kind: ChangeKind::Icon,
            name: "Icon".into(),
            before: Some(icon_label(old)),
            after: Some(icon_label(current)),
            secret: false,
        });
    }
    changes
}

fn check_name(name: &str) -> Result<()> {
    let standard = STANDARD_FIELDS
        .iter()
        .find(|s| s.eq_ignore_ascii_case(name.trim()));
    if name.trim().is_empty() || standard.is_some_and(|s| *s != name) {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Session {
    /// Creates or edits an entry. A new entry may carry the card template,
    /// which also sets the card icon and turns Auto-Type off.
    pub fn update_entry(
        &self,
        id: Option<String>,
        parent: String,
        mut changes: EntryChanges,
    ) -> Result<String> {
        let attached = std::mem::take(&mut changes.attached);
        if !attached.iter().all(|(name, _)| valid_attachment_name(name)) {
            return Err(Error::Invalid);
        }
        self.change(|db| {
            let names = changes
                .fields
                .keys()
                .chain(&changes.removed)
                .chain(changes.renamed.keys())
                .chain(changes.renamed.values())
                .chain(changes.protection.keys());
            for name in names {
                check_name(name)?;
            }
            let standard = |n: &String| STANDARD_FIELDS.contains(&n.as_str());
            if changes.removed.iter().any(standard)
                || changes
                    .renamed
                    .keys()
                    .chain(changes.renamed.values())
                    .any(standard)
            {
                return Err(Error::Invalid);
            }
            if changes
                .template
                .as_deref()
                .is_some_and(|t| id.is_some() || t != CARD_TEMPLATE)
            {
                return Err(Error::Invalid);
            }
            let existing = match &id {
                Some(id) => Some(live(db, id)?),
                None => None,
            };
            let parent = match existing {
                Some(_) => None,
                None => Some(editing::destination(db, &parent)?),
            };
            // `change` does not undo a failed closure, so the final fields are
            // worked out on a copy and the database changes only after the
            // last check.
            let (mut fields, card) = match existing {
                Some(eid) => {
                    let entry = db.entry(eid).ok_or(Error::NotFound)?;
                    (entry.fields.clone(), is_card(&entry))
                }
                None => (HashMap::new(), changes.template.is_some()),
            };
            let entry = existing.and_then(|eid| db.entry(eid));
            for name in &changes.detached {
                entry
                    .as_ref()
                    .and_then(|e| e.attachment_by_name(name))
                    .ok_or(Error::NotFound)?;
            }
            let files = !attached.is_empty() || !changes.detached.is_empty();
            for name in &changes.removed {
                fields.remove(name).ok_or(Error::NotFound)?;
            }
            // All old names leave before any new name arrives: a rename may
            // take a name that another rename gives up.
            let renamed = changes
                .renamed
                .iter()
                .map(|(old, new)| Ok((new, fields.remove(old).ok_or(Error::NotFound)?)))
                .collect::<Result<Vec<_>>>()?;
            for (name, value) in renamed {
                if fields.insert(name.clone(), value).is_some() {
                    return Err(Error::Exists);
                }
            }
            // A name that differs from another field only in case would be a
            // second field the user cannot tell apart.
            let names: BTreeSet<&String> = fields.keys().chain(changes.fields.keys()).collect();
            let mut seen = std::collections::HashSet::new();
            if !names.iter().all(|name| seen.insert(name.to_lowercase())) {
                return Err(Error::Exists);
            }
            let value_of = |name: &str, text: String, current: Option<&Value<String>>| {
                let secret = secret_name(card, name)
                    || changes
                        .protection
                        .get(name)
                        .copied()
                        .unwrap_or_else(|| current.is_some_and(Value::is_protected));
                if secret {
                    Value::protected(text)
                } else {
                    Value::unprotected(text)
                }
            };
            for (name, text) in &changes.fields {
                let value = value_of(name, text.clone(), fields.get(name));
                fields.insert(name.clone(), value);
            }
            for name in changes.protection.keys() {
                let current = fields.get(name).ok_or(Error::NotFound)?;
                let value = value_of(name, current.get().clone(), Some(current));
                fields.insert(name.clone(), value);
            }

            let eid = match (existing, parent) {
                (Some(eid), _) => eid,
                (None, Some(parent)) => db
                    .group_mut(parent)
                    .ok_or(Error::NotFound)?
                    .add_entry()
                    .id(),
                (None, None) => return Err(Error::NotFound),
            };
            let mut entry = db.entry_mut(eid).ok_or(Error::NotFound)?;
            let previous = (*entry).clone();
            if let Some(template) = &changes.template {
                entry.custom_data.insert(
                    TEMPLATE_KEY.into(),
                    CustomDataItem {
                        value: Some(CustomDataValue::String(template.clone())),
                        last_modification_time: Some(Times::now()),
                    },
                );
                entry.set_icon_builtin(CARD_ICON);
                entry.autotype = Some(AutoType {
                    enabled: false,
                    ..entry.autotype.clone().unwrap_or_default()
                });
            }
            entry.fields = fields;
            let changed = files || *entry != previous;
            if changed {
                entry.times.last_modification = Some(Times::now());
                if existing.is_some() {
                    push_history(db, eid, previous);
                }
            }
            // After the history: a removed attachment stays in the file only
            // because that version refers to it.
            let mut entry = db.entry_mut(eid).ok_or(Error::NotFound)?;
            for name in &changes.detached {
                entry.remove_attachment_by_name(name);
            }
            for (name, mut data) in attached {
                let taken: Vec<String> = entry
                    .as_ref()
                    .attachments_named()
                    .map(|(n, _)| n.to_owned())
                    .collect();
                let name = unique_attachment_name(&taken, &name);
                entry.add_attachment(name, Value::protected(std::mem::take(&mut *data)));
            }
            Ok((eid.uuid().to_string(), changed || existing.is_none()))
        })
    }

    /// Versions newest first, each compared with the current entry.
    pub fn history(&self, id: &str) -> Result<Vec<Version>> {
        self.read(|db| {
            let entry = db.entry(entry_id(db, id)?).ok_or(Error::NotFound)?;
            let count = entry.history.as_ref().map_or(0, |h| h.get_entries().len());
            Ok((0..count)
                .rev()
                .filter_map(|index| {
                    let version = entry.historical(index)?;
                    Some(Version {
                        index: index as u32,
                        modified_ms: version
                            .times
                            .last_modification
                            .map(|t| t.and_utc().timestamp_millis()),
                        title: match version.fields.get("Title") {
                            Some(Value::Unprotected(title)) => title.clone(),
                            _ => String::new(),
                        },
                        changes: compare(&version, &entry),
                    })
                })
                .collect())
        })
    }

    /// Makes a history version current; the current state is kept as the
    /// newest version.
    pub fn restore_version(&self, entry_id: &str, index: u32) -> Result<()> {
        self.change(|db| {
            let id = live(db, entry_id)?;
            let versions = db
                .entry(id)
                .and_then(|e| e.history.as_ref().map(|h| h.get_entries().clone()))
                .unwrap_or_default();
            if index as usize >= versions.len() {
                return Err(Error::NotFound);
            }
            let excess = (versions.len() + 1).saturating_sub(MAX_HISTORY);
            let dropped: Vec<_> = versions
                .iter()
                .take(excess)
                .filter_map(custom_icon)
                .collect();
            if !db.restore_entry_version(id, index as usize, MAX_HISTORY) {
                return Err(Error::NotFound);
            }
            if let Some(mut entry) = db.entry_mut(id) {
                entry.times.last_modification = Some(Times::now());
            }
            prune_icons(db, dropped);
            Ok(((), true))
        })
    }

    /// Removes one history version, or all of them without an index, with the
    /// attachments and icons only they used. The entry itself stays as it is,
    /// its modification date too.
    pub fn delete_versions(&self, entry_id: &str, index: Option<u32>) -> Result<()> {
        self.change(|db| {
            let id = live(db, entry_id)?;
            let versions = db
                .entry(id)
                .and_then(|e| e.history.as_ref().map(|h| h.get_entries().clone()))
                .unwrap_or_default();
            if index.is_some_and(|index| index as usize >= versions.len()) {
                return Err(Error::NotFound);
            }
            if versions.is_empty() {
                return Ok(((), false));
            }
            let (mut history, mut dropped) = (History::default(), vec![]);
            // The newest first: each one added goes before the others.
            for (i, version) in versions.into_iter().enumerate().rev() {
                if index.is_none_or(|index| index as usize == i) {
                    dropped.extend(custom_icon(&version));
                } else {
                    history.add_entry(version);
                }
            }
            db.replace_history(id, history);
            prune_icons(db, dropped);
            Ok(((), true))
        })
    }

    /// Adds an attachment, renamed `name (2).ext` if the entry already has
    /// one by that name; returns the name used.
    pub fn add_attachment(&self, entry_id: &str, name: &str, data: Vec<u8>) -> Result<String> {
        if !valid_attachment_name(name) {
            return Err(Error::Invalid);
        }
        self.change(|db| {
            let id = live(db, entry_id)?;
            let taken: Vec<String> = db
                .entry(id)
                .ok_or(Error::NotFound)?
                .attachments_named()
                .map(|(n, _)| n.to_owned())
                .collect();
            let name = unique_attachment_name(&taken, name);
            record(db, id)?;
            db.entry_mut(id)
                .ok_or(Error::NotFound)?
                .add_attachment(name.clone(), Value::protected(data));
            Ok((name, true))
        })
    }

    pub fn rename_attachment(&self, entry_id: &str, old: &str, new: &str) -> Result<()> {
        if !valid_attachment_name(new) {
            return Err(Error::Invalid);
        }
        self.change(|db| {
            let id = live(db, entry_id)?;
            let entry = db.entry(id).ok_or(Error::NotFound)?;
            entry.attachment_by_name(old).ok_or(Error::NotFound)?;
            if old == new {
                return Ok(((), false));
            }
            let clash = entry
                .attachments_named()
                .any(|(n, _)| n != old && n.to_lowercase() == new.to_lowercase());
            if clash {
                return Err(Error::Exists);
            }
            record(db, id)?;
            db.rename_entry_attachment(id, old, new);
            Ok(((), true))
        })
    }

    pub fn remove_attachment(&self, entry_id: &str, name: &str) -> Result<()> {
        self.change(|db| {
            let id = live(db, entry_id)?;
            db.entry(id)
                .ok_or(Error::NotFound)?
                .attachment_by_name(name)
                .ok_or(Error::NotFound)?;
            record(db, id)?;
            db.entry_mut(id)
                .ok_or(Error::NotFound)?
                .remove_attachment_by_name(name);
            Ok(((), true))
        })
    }

    /// A copy of the attachment's bytes, taken under the session lock and
    /// used after it is released.
    pub fn attachment_data(&self, id: &str, name: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.read(|db| {
            let entry = db.entry(entry_id(db, id)?).ok_or(Error::NotFound)?;
            let attachment = entry.attachment_by_name(name).ok_or(Error::NotFound)?;
            Ok(Zeroizing::new(attachment.data.get().clone()))
        })
    }

    /// Writes the attachment to a path the user chose in a save panel. The
    /// open vault, its backups and `keep` (key files the caller knows of)
    /// are refused as `Invalid`, by whatever path they are given.
    pub fn export_attachment(
        &self,
        entry_id: &str,
        name: &str,
        path: &Path,
        keep: &[std::path::PathBuf],
    ) -> Result<()> {
        let data = self.attachment_data(entry_id, name)?;
        let source = match &*self.shared.state.lock().map_err(|_| Error::Closed)? {
            State::Ready(w) => w.source.clone(),
            _ => return Err(Error::Closed),
        };
        // Unresolvable: its folder is gone, and nothing there can be replaced.
        let vault = source.and_then(|source| storage::Target::new(&source).ok());
        if vault.is_some_and(|vault| vault.owns(path))
            || keep.iter().any(|kept| storage::same_file(kept, path))
        {
            return Err(Error::Invalid);
        }
        storage::export(path, &data).map_err(|_| Error::Access)
    }

    /// Writes the attachment into a private preview directory under `root`
    /// and returns the file. If the vault locked meanwhile, the file is
    /// removed again and nothing is returned.
    pub fn preview_attachment(
        &self,
        entry_id: &str,
        name: &str,
        root: &Path,
    ) -> Result<std::path::PathBuf> {
        let data = self.attachment_data(entry_id, name)?;
        let file = storage::preview::write(root, name, &data).map_err(|_| Error::Access)?;
        drop(data);
        if self.closed() {
            let _ = storage::preview::discard(root, &file);
            return Err(Error::Closed);
        }
        Ok(file)
    }

    /// Sets the entry's icon. An image is checked (an image signature, at
    /// most [`MAX_ICON_BYTES`]) and stored once: identical bytes already in
    /// the file are reused. Returns the custom icon's id, if any.
    pub fn set_icon(&self, entry_id: &str, choice: IconChoice) -> Result<Option<String>> {
        if let IconChoice::Image { data, .. } = &choice
            && (data.is_empty() || data.len() > MAX_ICON_BYTES || image_type(data).is_none())
        {
            return Err(Error::Invalid);
        }
        self.change(|db| {
            let id = live(db, entry_id)?;
            let current = db.entry(id).ok_or(Error::NotFound)?.icon().cloned();
            let existing = |db: &Database, wanted: &dyn Fn(&keepass::db::CustomIcon) -> bool| {
                db.iter_all_custom_icons()
                    .find(|i| wanted(i))
                    .map(|i| i.id())
            };
            enum Target {
                Standard(usize),
                Custom(CustomIconId),
                New(Vec<u8>, Option<String>),
            }
            let target = match choice {
                IconChoice::Standard(n) if n <= MAX_STANDARD_ICON => Target::Standard(n as usize),
                IconChoice::Standard(_) => return Err(Error::Invalid),
                IconChoice::Existing(wanted) => Target::Custom(
                    existing(db, &|i| i.id().uuid().to_string() == wanted)
                        .ok_or(Error::NotFound)?,
                ),
                IconChoice::Image { data, name } => match existing(db, &|i| i.data == data) {
                    Some(icon) => Target::Custom(icon),
                    None => Target::New(data, name),
                },
            };
            let unchanged = match (&target, &current) {
                (Target::Standard(n), Some(Icon::BuiltIn(m))) => n == m,
                (Target::Standard(0), None) => false,
                (Target::Custom(a), Some(Icon::Custom(b))) => a == b,
                _ => false,
            };
            if unchanged {
                let custom = match current {
                    Some(Icon::Custom(c)) => Some(c.uuid().to_string()),
                    _ => None,
                };
                return Ok((custom, false));
            }
            record(db, id)?;
            let mut entry = db.entry_mut(id).ok_or(Error::NotFound)?;
            let custom = match target {
                Target::Standard(n) => {
                    entry.set_icon_builtin(n);
                    None
                }
                Target::Custom(icon) => {
                    entry.set_icon_custom(icon).map_err(|_| Error::NotFound)?;
                    Some(icon)
                }
                Target::New(data, name) => {
                    let mut icon = entry.set_icon_custom_new(data);
                    icon.name = name;
                    Some(icon.id())
                }
            };
            Ok((custom.map(|c| c.uuid().to_string()), true))
        })
    }

    /// The bytes of a custom icon, for display.
    pub fn custom_icon_data(&self, icon_id: &str) -> Result<Vec<u8>> {
        self.read(|db| {
            db.iter_all_custom_icons()
                .find(|i| i.id().uuid().to_string() == icon_id)
                .map(|i| i.data.clone())
                .ok_or(Error::NotFound)
        })
    }
}

#[cfg(test)]
mod tests;
