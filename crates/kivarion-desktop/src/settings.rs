//! What the client remembers between runs. Never a secret: paths, dates and
//! choices only. What is kept of a tree of groups cannot be read without the
//! database itself.
use crate::{
    look::{Accent, Appearance, Mode},
    model::Order,
    place::Place,
    update::Version,
};
use kivarion_core::generator::PasswordOptions;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

/// What became of changes an automatic lock could not write to the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// `None` for a database that never had a file.
    pub vault: Option<PathBuf>,
    /// `None` when the copy could not be written either.
    pub recovery: Option<PathBuf>,
    pub date_ms: i64,
    pub reason: String,
}

/// The collapsed groups of one database. No name, path or identifier of it is
/// kept, only digests that take the opened database to be recognized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Tree {
    database: String,
    collapsed: Vec<String>,
}

/// What is remembered about one database, found by its path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Bond {
    vault: PathBuf,
    /// The key file it was opened with last.
    pub key_file: Option<PathBuf>,
    /// Changes may turn it from KDBX 4.0 into 4.1.
    pub converts: bool,
    /// Its master password is in the keychain.
    pub touch_id: bool,
}

/// How many databases have their groups remembered.
const TREES: usize = 30;

fn digest(root: &str, group: &str) -> String {
    let mut hash = Sha256::new();
    for part in ["kivarion groups", root, group] {
        hash.update(part);
        hash.update([0]);
    }
    let bytes = hash.finalize();
    bytes[..16].iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "PasswordOptions", rename_all = "camelCase")]
struct Generator {
    length: u32,
    upper: bool,
    lower: bool,
    digits: bool,
    symbols: bool,
    exclude_similar: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Values {
    pub mode: Mode,
    pub accent: Accent,
    pub font_size: u32,
    pub counts: bool,
    /// Entries take the whole width of the window.
    pub wide: bool,
    pub order: Order,
    /// Titles from Z, dates from the oldest.
    pub reversed: bool,
    #[serde(with = "Generator")]
    pub generator: PasswordOptions,
    /// Zero turns it off.
    pub auto_lock_minutes: u32,
    pub lock_on_focus_loss: bool,
    /// When the computer sleeps or its screen is locked.
    pub lock_on_system_lock: bool,
    /// Zero keeps a copied secret until the lock, or for 30 seconds after a
    /// lock on the way to another app.
    pub clipboard_seconds: u32,
    pub backup_depth: u32,
    pub reopen: bool,
    pub last_database: Option<PathBuf>,
    /// The height given to the notes by hand, in units of the text size.
    pub notes_height: Option<f32>,
    /// On macOS the closed window is only hidden, as in Kivarion 1.8. The
    /// other systems have no Dock to bring it back.
    pub keep_running: bool,
    pub remember_groups: bool,
    pub remember_keys: bool,
    /// The columns of groups and entries, once resized.
    pub widths: Option<(f32, f32)>,
    pub window: Option<Place>,
    /// Sends the domain of an entry to icon.horse on request.
    pub site_icons: bool,
    /// Asks the site itself when icon.horse has no icon.
    pub site_direct: bool,
    /// Asks for the newest version every day, where Sparkle does not.
    pub check_updates: bool,
    /// When that was answered last.
    pub checked_ms: i64,
    pub newest: Option<Version>,
    /// The person does not want to hear of this one again.
    pub skipped: Option<Version>,
    bonds: Vec<Bond>,
    /// The database changed last comes first.
    trees: Vec<Tree>,
    notices: Vec<Notice>,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            accent: Accent::default(),
            font_size: 14,
            counts: true,
            wide: false,
            order: Order::default(),
            reversed: false,
            keep_running: true,
            generator: PasswordOptions::default(),
            auto_lock_minutes: 0,
            lock_on_focus_loss: false,
            lock_on_system_lock: true,
            clipboard_seconds: 30,
            backup_depth: 3,
            reopen: true,
            last_database: None,
            notes_height: None,
            remember_groups: true,
            remember_keys: true,
            widths: None,
            window: None,
            site_icons: false,
            site_direct: false,
            check_updates: false,
            checked_ms: 0,
            newest: None,
            skipped: None,
            bonds: vec![],
            trees: vec![],
            notices: vec![],
        }
    }
}

/// The file can be edited by hand, so every number has its limits here.
impl Values {
    pub fn appearance(&self) -> Appearance {
        Appearance {
            mode: self.mode,
            accent: self.accent,
            size: self.text_size(),
        }
    }

    pub fn text_size(&self) -> u32 {
        self.font_size.clamp(10, 24)
    }

    pub fn auto_lock(&self) -> u32 {
        self.auto_lock_minutes.min(24 * 60)
    }

    pub fn clipboard(&self) -> u32 {
        self.clipboard_seconds.min(600)
    }

    pub fn notes_height(&self) -> Option<f32> {
        self.notes_height.map(|height| height.clamp(3., 80.))
    }

    pub fn widths(&self) -> (f32, f32) {
        let (groups, entries) = self.widths.unwrap_or((230., 320.));
        (groups.clamp(170., 420.), entries.clamp(215., 520.))
    }

    /// How wide the columns may be in a window of this width. What does not
    /// fit beside the entry is cut in proportion, but stays remembered.
    pub fn widest(&self, window: f32) -> (f32, f32) {
        let (groups, entries) = self.widths();
        let room = window - 280.;
        if groups + entries <= room {
            return (420., 520.);
        }
        let groups = (groups * room / (groups + entries)).min(room - 215.);
        let groups = groups.max(170.);
        (groups, (room - groups).max(215.))
    }

    pub fn bond(&self, vault: &Path) -> Bond {
        let vault = identity(vault);
        let bond = self.bonds.iter().find(|b| b.vault == vault);
        bond.cloned().unwrap_or_default()
    }

    pub fn bind(&mut self, vault: &Path, change: impl FnOnce(&mut Bond)) {
        let mut bond = self.bond(vault);
        bond.vault = identity(vault);
        change(&mut bond);
        self.bonds.retain(|b| b.vault != bond.vault);
        if bond.key_file.is_some() || bond.converts || bond.touch_id {
            self.bonds.push(bond);
        }
    }

    /// Key files of every database: never written over.
    pub fn key_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.bonds.iter().filter_map(|b| b.key_file.as_ref())
    }

    pub fn set_remember_keys(&mut self, on: bool) {
        self.remember_keys = on;
        if !on {
            self.bonds.iter_mut().for_each(|b| b.key_file = None);
            self.bonds.retain(|b| b.converts || b.touch_id);
        }
    }

    /// Everything about particular databases, except where their recovery
    /// copies are.
    pub fn forget_databases(&mut self) {
        self.last_database = None;
        self.trees.clear();
        self.bonds.clear();
    }

    pub fn reset(&mut self) {
        *self = Self {
            notices: std::mem::take(&mut self.notices),
            ..Self::default()
        };
    }

    pub fn backups(&self) -> u32 {
        self.backup_depth.clamp(1, 20)
    }

    /// Those of `groups` that were collapsed in the database with this root.
    pub fn collapsed<'a>(
        &self,
        root: &str,
        groups: impl Iterator<Item = &'a str>,
    ) -> HashSet<String> {
        let database = digest(root, "");
        let Some(tree) = self.trees.iter().find(|t| t.database == database) else {
            return HashSet::new();
        };
        groups
            .filter(|id| tree.collapsed.contains(&digest(root, id)))
            .map(str::to_owned)
            .collect()
    }

    pub fn keep_collapsed<'a>(&mut self, root: &str, groups: impl Iterator<Item = &'a str>) {
        if !self.remember_groups {
            return;
        }
        let database = digest(root, "");
        self.trees.retain(|t| t.database != database);
        let mut collapsed: Vec<_> = groups.map(|id| digest(root, id)).collect();
        if !collapsed.is_empty() {
            // Their order in the tree says nothing then.
            collapsed.sort();
            let tree = Tree {
                database,
                collapsed,
            };
            self.trees.insert(0, tree);
            self.trees.truncate(TREES);
        }
    }

    pub fn set_remember_groups(&mut self, on: bool) {
        self.remember_groups = on;
        if !on {
            self.trees.clear();
        }
    }
}

#[derive(Default)]
pub struct Settings {
    values: Values,
    /// `None` keeps everything in memory, as in tests.
    folder: Option<PathBuf>,
}

/// The same place under any name of the path.
pub fn identity(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

fn default_folder() -> Option<PathBuf> {
    if cfg!(any(test, feature = "smoke")) {
        return None;
    }
    private_data()
}

/// Where this user keeps the data of the app. Kivarion 1.8 used it too.
pub fn private_data() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        std::env::home_dir()?.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(std::env::home_dir()?.join(".local/share")))?
    };
    Some(base.join(crate::APP_ID))
}

/// Only its owner may look inside.
pub fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)?;
    // One made by Kivarion 1.8 was open to everyone.
    #[cfg(unix)]
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

impl Settings {
    pub fn load() -> Self {
        Self::at(default_folder())
    }

    pub fn at(folder: Option<PathBuf>) -> Self {
        let mut settings = Self {
            values: Values::default(),
            folder,
        };
        if let Some(folder) = settings.folder.as_ref().filter(|f| f.is_dir()) {
            _ = private_folder(folder);
        }
        settings.read();
        settings
    }

    fn file(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("settings.json"))
    }

    /// A missing or damaged file leaves what is in memory. A damaged one is
    /// kept aside, as it may hold notices about recovery copies.
    fn read(&mut self) {
        let Some(file) = self.file() else { return };
        let Ok(text) = std::fs::read(&file) else {
            return;
        };
        match serde_json::from_slice(&text) {
            Ok(values) => self.values = values,
            Err(_) => _ = std::fs::rename(&file, file.with_extension("damaged.json")),
        }
    }

    /// Reads the file first: another window may have added a notice to it.
    pub fn change(&mut self, change: impl FnOnce(&mut Values)) -> io::Result<()> {
        self.read();
        change(&mut self.values);
        let Some((folder, file)) = self.folder.clone().zip(self.file()) else {
            return Ok(());
        };
        private_folder(&folder)?;
        let new = folder.join(format!("settings.{}.new", std::process::id()));
        std::fs::write(&new, serde_json::to_vec_pretty(&self.values)?)?;
        std::fs::rename(&new, file).inspect_err(|_| _ = std::fs::remove_file(&new))
    }

    pub fn recovery_folder(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("Recovery"))
    }

    pub fn values(&self) -> &Values {
        &self.values
    }

    pub fn add_notice(&mut self, notice: Notice) -> io::Result<()> {
        self.change(|values| values.notices.push(notice))
    }

    pub fn drop_notice(&mut self, notice: &Notice) -> io::Result<()> {
        self.change(|values| values.notices.retain(|n| n != notice))
    }

    pub fn notice(&self, vault: Option<&Path>) -> Option<Notice> {
        let vault = vault.map(identity);
        let notices = self.values.notices.iter();
        notices.rev().find(|n| n.vault == vault).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::{Notice, Settings};

    #[test]
    fn notices_survive_a_restart_and_a_second_window() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Some(dir.path().join("new/folder"));
        let notice = |reason: &str| Notice {
            vault: None,
            recovery: Some("copy.kdbx".into()),
            date_ms: 1,
            reason: reason.into(),
        };
        let mut first = Settings::at(folder.clone());
        let mut second = Settings::at(folder.clone());
        first.add_notice(notice("a")).unwrap();
        second.change(|v| v.auto_lock_minutes = 5).unwrap();
        let mut third = Settings::at(folder.clone());
        assert_eq!(third.notice(None), Some(notice("a")));
        assert_eq!(third.values().auto_lock(), 5);
        third.drop_notice(&notice("a")).unwrap();
        assert_eq!(Settings::at(folder.clone()).notice(None), None);

        std::fs::write(folder.clone().unwrap().join("settings.json"), "{").unwrap();
        assert_eq!(Settings::at(folder).values().auto_lock(), 0);
        let aside = dir.path().join("new/folder/settings.damaged.json");
        assert_eq!(std::fs::read(aside).unwrap(), b"{");
    }

    #[cfg(unix)]
    #[test]
    fn an_old_folder_is_closed_to_others() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("old");
        std::fs::create_dir(&folder).unwrap();
        let mode = || std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        Settings::at(Some(folder.clone()));
        assert_eq!(mode(), 0o700);
    }

    #[test]
    fn collapsed_groups_are_kept_without_naming_them() {
        let mut values = super::Values::default();
        values.keep_collapsed("root", ["bank", "work"].into_iter());
        let all = || ["root", "bank", "mail", "work"].into_iter();
        assert_eq!(
            values.collapsed("root", all()),
            ["bank".to_owned(), "work".to_owned()].into()
        );
        assert!(values.collapsed("other", all()).is_empty());
        let text = serde_json::to_string(&values).unwrap();
        assert!(!text.contains("bank") && !text.contains("root"), "{text}");

        values.keep_collapsed("root", std::iter::empty());
        assert!(values.trees.is_empty());
        for n in 0..40 {
            values.keep_collapsed(&n.to_string(), ["bank"].into_iter());
        }
        assert_eq!(values.trees.len(), super::TREES);
        assert_eq!(values.collapsed("39", all()).len(), 1);
        values.set_remember_groups(false);
        values.keep_collapsed("root", ["bank"].into_iter());
        assert!(values.trees.is_empty());
    }

    #[test]
    fn a_database_is_bound_to_its_key_until_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let vault = dir.path().join("a.kdbx");
        std::fs::write(&vault, "").unwrap();
        let mut values = super::Values::default();
        values.bind(&vault, |b| {
            b.key_file = Some("a.key".into());
            b.converts = true;
        });
        // The same file by another path.
        let again = dir.path().join(".").join("a.kdbx");
        assert_eq!(values.bond(&again).key_file, Some("a.key".into()));
        values.set_remember_keys(false);
        assert_eq!(values.bond(&vault).key_file, None);
        assert!(values.bond(&vault).converts);
        values.bind(&vault, |b| b.converts = false);
        assert!(values.bonds.is_empty());

        values.bind(&vault, |b| b.touch_id = true);
        values.last_database = Some(vault.clone());
        values.notices.push(Notice {
            vault: None,
            recovery: None,
            date_ms: 1,
            reason: "kept".into(),
        });
        values.site_icons = true;
        values.forget_databases();
        assert_eq!(values.last_database, None);
        assert!(!values.bond(&vault).touch_id && values.site_icons);
        values.reset();
        assert!(!values.site_icons && values.notices.len() == 1);
        values.widths = Some((9999., 0.));
        assert_eq!(values.widths(), (420., 215.));
    }

    #[test]
    fn values_from_an_older_or_edited_file_stay_in_their_limits() {
        let old = r#"{"autoLockMinutes": 99999, "fontSize": 400, "backupDepth": 0}"#;
        let values: super::Values = serde_json::from_str(old).unwrap();
        assert_eq!(values.auto_lock(), 1440);
        assert_eq!((values.text_size(), values.backups()), (24, 1));
        assert!(values.counts && values.reopen && values.clipboard() == 30);
    }
}
