//! An entry being created or edited. Nothing here reaches the database until
//! the whole draft is saved as one change.
use crate::{card, model::natural};
use kivarion_core::{Attachment, CARD_TEMPLATE, Detail, EntryChanges, Parcel};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use zeroize::{Zeroize as _, Zeroizing};

pub const STANDARD: [&str; 5] = ["Title", "UserName", "Password", "URL", "Notes"];

#[derive(Serialize, Deserialize)]
pub struct Draft {
    pub id: Option<String>,
    /// When the entry was last changed before this draft.
    pub modified_ms: Option<i64>,
    pub parent: String,
    /// `credit-card:v1` for a card. Sent for a new entry only.
    pub template: Option<String>,
    original: BTreeMap<String, String>,
    /// Fields whose value stayed in the core.
    masked: BTreeSet<String>,
    fields: BTreeMap<String, String>,
    /// Protection as the entry has it, for the names as they are now.
    baseline: BTreeMap<String, bool>,
    protected: BTreeSet<String>,
    /// Names that exist in the entry, followed through renames.
    existing: BTreeSet<String>,
    removed: BTreeSet<String>,
    /// Old name to new name.
    renamed: BTreeMap<String, String>,
    attachments: Vec<String>,
    detached: BTreeSet<String>,
    /// Packed beside the rest.
    #[serde(skip)]
    attached: Vec<(String, Zeroizing<Vec<u8>>)>,
    /// Files still being read.
    #[serde(skip)]
    pub reading: usize,
}

struct Counter(usize);

impl std::io::Write for Counter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 += data.len();
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        for value in self.fields.values_mut().chain(self.original.values_mut()) {
            value.zeroize();
        }
    }
}

impl Draft {
    pub fn new(parent: String, card: bool) -> Self {
        let secrets = BTreeSet::from(["Password".to_owned()]);
        Self {
            id: None,
            modified_ms: None,
            parent,
            template: card.then(|| CARD_TEMPLATE.to_owned()),
            original: BTreeMap::new(),
            masked: secrets.clone(),
            fields: BTreeMap::new(),
            baseline: BTreeMap::new(),
            protected: secrets,
            existing: BTreeSet::new(),
            removed: BTreeSet::new(),
            renamed: BTreeMap::new(),
            attachments: vec![],
            detached: BTreeSet::new(),
            attached: vec![],
            reading: 0,
        }
    }

    /// `reveal` reads a protected value, which the editor then holds behind
    /// dots. One that cannot be read, or has several lines and would lose its
    /// breaks in a single line, stays in the core until it is typed over.
    pub fn edit(entry: &Detail, reveal: impl Fn(&str) -> Option<String>) -> Self {
        let mut draft = Self::new(entry.row.group_id.clone(), false);
        draft.id = Some(entry.row.id.clone());
        draft.modified_ms = entry.modified_ms;
        draft.template = entry.template.clone();
        draft
            .original
            .insert("Title".into(), entry.row.title.clone());
        for field in &entry.fields {
            match &field.value {
                Some(value) => {
                    draft.original.insert(field.name.clone(), value.clone());
                }
                None => {
                    draft.original.remove(&field.name);
                    draft.masked.insert(field.name.clone());
                    match reveal(&field.name).map(Zeroizing::new) {
                        Some(value) if !value.contains(['\n', '\r']) => {
                            draft.original.insert(field.name.clone(), value.to_string());
                        }
                        _ => {}
                    }
                }
            }
        }
        draft.fields = draft.original.clone();
        draft.protected = draft.masked.clone();
        draft.existing = draft.names();
        draft.baseline = draft
            .existing
            .iter()
            .map(|n| (n.clone(), draft.masked.contains(n)))
            .collect();
        draft.attachments = entry
            .attachments
            .iter()
            .map(|a: &Attachment| a.name.clone())
            .collect();
        draft
    }

    /// For the time of a lock. A file that is still being read is left out.
    pub fn pack(mut self) -> Option<Parcel> {
        let attached = std::mem::take(&mut self.attached);
        let (names, files): (Vec<_>, Vec<_>) = attached.into_iter().unzip();
        let packed = (&self, names);
        // The size first: a buffer that grows leaves copies of secrets behind.
        let mut size = Counter(0);
        serde_json::to_writer(&mut size, &packed).ok()?;
        let mut text = Zeroizing::new(Vec::with_capacity(size.0));
        serde_json::to_writer(&mut *text, &packed).ok()?;
        Some(Parcel { text, files })
    }

    pub fn unpack(parcel: Parcel) -> Option<Self> {
        let (mut draft, names): (Self, Vec<String>) = serde_json::from_slice(&parcel.text).ok()?;
        if names.len() != parcel.files.len() {
            return None;
        }
        draft.attached = names.into_iter().zip(parcel.files).collect();
        Some(draft)
    }

    /// Its entry is gone: all that is known of it makes a new one.
    pub fn become_new(&mut self) {
        (self.id, self.modified_ms) = (None, None);
        for value in self.original.values_mut() {
            value.zeroize();
        }
        self.original.clear();
        self.baseline.clear();
        self.existing.clear();
        self.removed.clear();
        self.renamed.clear();
        self.attachments.clear();
        self.detached.clear();
        self.template = self.template.take().filter(|t| t == CARD_TEMPLATE);
        let fields = &self.fields;
        for names in [&mut self.masked, &mut self.protected] {
            names.retain(|name| name == "Password" || fields.contains_key(name));
        }
    }

    pub fn is_card(&self) -> bool {
        self.template.as_deref() == Some(CARD_TEMPLATE)
    }

    /// `None` when the value was never loaded or typed.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    pub fn is_protected(&self, name: &str) -> bool {
        self.protected.contains(name)
    }

    /// The value is the one the entry has.
    pub fn is_untouched(&self, name: &str) -> bool {
        self.original.contains_key(name) && self.original.get(name) == self.fields.get(name)
    }

    /// A secret the entry has, and the editor could not load.
    pub fn is_kept(&self, name: &str) -> bool {
        self.existing.contains(name)
            && self.masked.contains(name)
            && !self.fields.contains_key(name)
    }

    /// Text from the editor. An empty secret that was not loaded means "leave
    /// it as it is", and an empty standard field that was never there is not a
    /// change.
    pub fn set(&mut self, name: &str, value: String) {
        let kept = self.existing.contains(name) && self.masked.contains(name);
        let missing = !self.original.contains_key(name);
        if value.is_empty() && missing && (kept || STANDARD.contains(&name)) {
            return self.keep(name);
        }
        if let Some(mut old) = self.fields.insert(name.to_owned(), value) {
            old.zeroize();
        }
    }

    /// Back to the value the entry has.
    fn keep(&mut self, name: &str) {
        let original = self.original.get(name).cloned();
        let old = match original {
            Some(value) => self.fields.insert(name.to_owned(), value),
            None => self.fields.remove(name),
        };
        if let Some(mut old) = old {
            old.zeroize();
        }
    }

    pub fn protect(&mut self, name: &str, secret: bool) {
        if STANDARD.contains(&name) || !self.names().contains(name) {
            return;
        }
        if secret {
            self.protected.insert(name.to_owned());
        } else {
            self.protected.remove(name);
        }
    }

    fn names(&self) -> BTreeSet<String> {
        self.fields
            .keys()
            .chain(self.original.keys())
            .chain(&self.masked)
            .cloned()
            .collect()
    }

    pub fn custom_names(&self) -> Vec<String> {
        let card = |name: &str| self.is_card() && card::FIELDS.iter().any(|f| f.key == name);
        let mut names: Vec<_> = self
            .names()
            .into_iter()
            .filter(|n| !STANDARD.contains(&n.as_str()) && !card(n))
            .collect();
        names.sort_by(|a, b| natural(a, b));
        names
    }

    fn values(&self) -> HashMap<String, String> {
        self.fields
            .iter()
            .filter(|(name, value)| self.original.get(*name) != Some(*value))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }

    /// Fields whose protection differs from the entry; every new field.
    fn protection(&self) -> HashMap<String, bool> {
        self.names()
            .into_iter()
            .filter(|name| !STANDARD.contains(&name.as_str()))
            .map(|name| {
                let wanted = self.protected.contains(&name);
                (name, wanted)
            })
            .filter(|(name, wanted)| self.baseline.get(name) != Some(wanted))
            .collect()
    }

    pub fn changed(&self) -> bool {
        self.fields
            .iter()
            .any(|(name, value)| self.original.get(name) != Some(value))
            || !self.removed.is_empty()
            || !self.renamed.is_empty()
            || !self.protection().is_empty()
            || (self.id.is_none() && self.template.is_some())
            || !self.detached.is_empty()
            || !self.attached.is_empty()
            || self.reading > 0
    }

    /// Copies, so that a save the core refuses loses nothing.
    pub fn changes(&self) -> EntryChanges {
        EntryChanges {
            fields: self.values(),
            removed: self.removed.iter().cloned().collect(),
            renamed: self.renamed.clone().into_iter().collect(),
            protection: self.protection(),
            template: self.template.clone().filter(|_| self.id.is_none()),
            detached: self.detached.iter().cloned().collect(),
            attached: self.attached.clone(),
        }
    }

    /// What keeps the draft from being saved.
    pub fn problem(&self) -> Option<&'static str> {
        if self.reading > 0 {
            return Some("Wait until the attachment is read, then save again.");
        }
        if !self.is_card() {
            return None;
        }
        card::FIELDS
            .iter()
            .filter(|f| !self.is_untouched(f.key))
            .find_map(|f| card::error(f.key, self.value(f.key).unwrap_or_default()))
    }

    /// Why a field name cannot be used, or `None`.
    pub fn name_problem(&self, name: &str, renaming: Option<&str>) -> Option<String> {
        if name.is_empty() || name.trim() != name {
            return Some("Enter a name without leading or trailing spaces.".into());
        }
        let lower = name.to_lowercase();
        if STANDARD.iter().any(|s| s.to_lowercase() == lower) {
            return Some(format!("{name} is a standard field."));
        }
        self.names()
            .iter()
            .any(|n| Some(n.as_str()) != renaming && n.to_lowercase() == lower)
            .then(|| format!("A field named {name} already exists."))
    }

    pub fn add_field(&mut self, name: &str, secret: bool) -> bool {
        if self.name_problem(name, None).is_some() {
            return false;
        }
        self.fields.insert(name.to_owned(), String::new());
        if secret {
            self.protected.insert(name.to_owned());
        }
        true
    }

    /// The name the entry has for a field that was renamed here.
    fn renamed_from(&self, name: &str) -> Option<String> {
        let mut pairs = self.renamed.iter();
        pairs
            .find(|(_, new)| *new == name)
            .map(|(old, _)| old.clone())
    }

    pub fn remove_field(&mut self, name: &str) {
        if STANDARD.contains(&name) {
            return;
        }
        if self.existing.remove(name) {
            let old = self.renamed_from(name);
            if let Some(old) = &old {
                self.renamed.remove(old);
            }
            self.removed.insert(old.unwrap_or_else(|| name.to_owned()));
        }
        for map in [&mut self.fields, &mut self.original] {
            if let Some(mut value) = map.remove(name) {
                value.zeroize();
            }
        }
        self.masked.remove(name);
        self.protected.remove(name);
        self.baseline.remove(name);
    }

    pub fn rename_field(&mut self, old: &str, new: &str) -> bool {
        if old == new {
            return true;
        }
        if STANDARD.contains(&old)
            || !self.names().contains(old)
            || self.name_problem(new, Some(old)).is_some()
        {
            return false;
        }
        if self.existing.remove(old) {
            let first = self.renamed_from(old).unwrap_or_else(|| old.to_owned());
            if first == new {
                self.renamed.remove(&first);
            } else {
                self.renamed.insert(first, new.to_owned());
            }
            self.existing.insert(new.to_owned());
        }
        for map in [&mut self.fields, &mut self.original] {
            if let Some(value) = map.remove(old) {
                map.insert(new.to_owned(), value);
            }
        }
        for set in [&mut self.masked, &mut self.protected] {
            if set.remove(old) {
                set.insert(new.to_owned());
            }
        }
        if let Some(secret) = self.baseline.remove(old) {
            self.baseline.insert(new.to_owned(), secret);
        }
        true
    }

    /// Names a new file must not take.
    pub fn attachment_names(&self) -> Vec<String> {
        let kept = self
            .attachments
            .iter()
            .filter(|n| !self.detached.contains(*n));
        kept.chain(self.attached.iter().map(|(n, _)| n))
            .cloned()
            .collect()
    }

    pub fn attach(&mut self, name: &str, data: Zeroizing<Vec<u8>>) {
        let name = kivarion_core::unique_attachment_name(&self.attachment_names(), name);
        self.attached.push((name, data));
    }

    /// Drops a file added here, or marks one of the entry for removal.
    pub fn detach(&mut self, name: &str) {
        if let Some(i) = self.attached.iter().position(|(n, _)| n == name) {
            self.attached.remove(i);
        } else if self.attachments.iter().any(|n| n == name) {
            self.detached.insert(name.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kivarion_core::{Field, Row, Session};

    fn entry(fields: &[(&str, Option<&str>)]) -> Detail {
        Detail {
            fields: fields
                .iter()
                .map(|(name, value)| Field {
                    name: (*name).into(),
                    value: value.map(Into::into),
                })
                .collect(),
            row: Row {
                id: "entry".into(),
                group_id: "group".into(),
                title: "T".into(),
                username: String::new(),
                icon: 0,
                custom_icon: None,
                created_ms: None,
                modified_ms: None,
            },
            url: String::new(),
            notes: String::new(),
            history_count: 0,
            masked_count: 0,
            attachment_count: 0,
            attachment_bytes: 0,
            attachments: vec![],
            template: None,
            modified_ms: None,
        }
    }

    #[test]
    fn a_packed_draft_is_the_same_draft() {
        let given = [("Password", None), ("PIN", None), ("Old", Some("v"))];
        let mut draft = Draft::edit(&entry(&given), |name| {
            (name == "PIN").then(|| "0042".into())
        });
        draft.set("Notes", "two\nlines \u{1} 🔑".into());
        assert!(draft.add_field("Code", true) && draft.rename_field("Old", "New"));
        draft.set("Code", "00".into());
        draft.attach("a.bin", vec![0, 255].into());
        draft.reading = 1;
        let changes = |draft: &Draft| {
            let c = draft.changes();
            let files: Vec<_> = c
                .attached
                .iter()
                .map(|(n, d)| (n.clone(), d.to_vec()))
                .collect();
            (c.fields, c.renamed, c.protection, files)
        };
        let before = changes(&draft);
        let mut again = Draft::unpack(draft.pack().unwrap()).unwrap();
        assert!(changes(&again) == before && again.changed() && again.reading == 0);
        assert!(again.is_kept("Password") && again.is_untouched("PIN"));

        // Without its entry everything known is new, and nothing is left out
        // in silence as "unchanged".
        again.become_new();
        let new = again.changes();
        assert!(again.id.is_none() && new.renamed.is_empty());
        assert_eq!(
            (new.fields["PIN"].as_str(), new.fields["New"].as_str()),
            ("0042", "v")
        );
        assert!(new.protection["PIN"] && new.protection["Code"] && !new.protection["New"]);
        assert!(!again.is_kept("Password") && again.is_protected("Password"));
    }

    #[test]
    fn custom_fields_renames_and_protection() {
        let mut draft = Draft::edit(
            &entry(&[("Password", None), ("Secret", None), ("Visible", Some("v"))]),
            |_| None,
        );
        assert!(!draft.changed() && draft.is_kept("Secret"));
        assert_eq!(draft.custom_names(), ["Secret", "Visible"]);
        for bad in ["title", "SECRET", " x", ""] {
            assert!(draft.name_problem(bad, None).is_some(), "{bad:?}");
        }
        assert!(!draft.add_field("Visible", false));
        // A value that was never loaded is renamed in the core.
        assert!(draft.rename_field("Secret", "Token") && draft.rename_field("Token", "Key"));
        assert_eq!(
            draft.changes().renamed,
            HashMap::from([("Secret".into(), "Key".into())])
        );
        assert!(draft.changes().protection.is_empty());
        assert!(draft.rename_field("Key", "Secret") && !draft.changed());
        draft.protect("Visible", true);
        assert_eq!(
            draft.changes().protection,
            [("Visible".into(), true)].into()
        );
        assert!(draft.add_field("New", true));
        assert_eq!(
            draft.changes().fields,
            [("New".into(), String::new())].into()
        );
        assert_eq!(draft.changes().protection.len(), 2);
        draft.remove_field("New");
        assert!(draft.changes().fields.is_empty());
        assert!(draft.rename_field("Visible", "Shown"));
        draft.remove_field("Shown");
        assert_eq!(draft.changes().removed, ["Visible"]);
        assert!(draft.changes().renamed.is_empty());
        draft.remove_field("Title");
        assert_eq!(draft.value("Title"), Some("T"));
    }

    #[test]
    fn typing_back_is_not_a_change() {
        let mut draft = Draft::edit(&entry(&[("Password", None), ("URL", Some("a"))]), |_| None);
        draft.set("URL", "b".into());
        assert!(draft.changed());
        draft.set("URL", "a".into());
        draft.set("Notes", String::new());
        assert!(!draft.changed());
        // Typing over a secret and erasing that keeps the old one.
        draft.set("Password", "x".into());
        assert!(draft.changed());
        draft.set("Password", String::new());
        assert!(!draft.changed() && draft.is_kept("Password"));
    }

    #[test]
    fn a_loaded_secret_is_edited_like_any_text() {
        let detail = entry(&[("Password", None), ("Keys", None), ("Token", None)]);
        let reveal = |name: &str| match name {
            "Password" => Some("old".to_owned()),
            "Keys" => Some("one\ntwo".to_owned()),
            _ => None,
        };
        let mut draft = Draft::edit(&detail, reveal);
        assert!(!draft.changed() && draft.changes().fields.is_empty());
        assert_eq!(draft.value("Password"), Some("old"));
        assert!(draft.is_protected("Password") && draft.changes().protection.is_empty());
        // Line breaks would be lost in a single line, so the text stays away.
        assert!(draft.is_kept("Keys") && draft.is_kept("Token"));
        // Erasing means an empty password; typing it back is no change.
        draft.set("Password", String::new());
        assert_eq!(
            draft.changes().fields,
            [("Password".into(), String::new())].into()
        );
        draft.set("Password", "old".into());
        assert!(!draft.changed());
    }

    #[test]
    fn a_draft_is_saved_as_one_change() {
        let session = Session::default();
        session.create("Example".into(), "123".into()).unwrap();
        let root = session.list_groups().unwrap()[0].id.clone();
        let save = |draft: &Draft| {
            session
                .update_entry(draft.id.clone(), draft.parent.clone(), draft.changes())
                .unwrap()
        };
        let mut draft = Draft::new(root, false);
        assert!(!draft.changed());
        draft.set("Title", "Fields".into());
        assert!(draft.add_field("Recovery", true));
        draft.set("Recovery", "r3c".into());
        draft.attach("a.txt", Zeroizing::new(b"one".to_vec()));
        draft.attach("a.txt", Zeroizing::new(b"two".to_vec()));
        let id = save(&draft);
        let detail = session.get_entry(&id).unwrap();
        assert_eq!(detail.attachments.len(), 2);

        // Renamed and unprotected without loading the value.
        let mut draft = Draft::edit(&detail, |_| None);
        assert!(draft.rename_field("Recovery", "Backup code"));
        draft.protect("Backup code", false);
        draft.detach("a.txt");
        save(&draft);
        let detail = session.get_entry(&id).unwrap();
        let field = detail.fields.iter().find(|f| f.name == "Backup code");
        assert_eq!(field.unwrap().value.as_deref(), Some("r3c"));
        assert_eq!((detail.attachments.len(), detail.history_count), (1, 1));
    }

    #[test]
    fn cards_and_files_being_read_hold_the_save() {
        let mut draft = Draft::new("group".into(), true);
        assert!(draft.changed() && draft.problem().is_none());
        draft.set(card::EXPIRY, "8/29".into());
        assert!(draft.problem().is_some());
        draft.set(card::EXPIRY, "08/29".into());
        assert!(draft.problem().is_none() && draft.custom_names().is_empty());
        draft.reading = 1;
        assert!(draft.problem().is_some());
    }
}
