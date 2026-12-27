//! What the client remembers between runs. Never a secret: paths, dates and
//! choices only.
use serde::{Deserialize, Serialize};
use std::{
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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Values {
    /// Zero turns it off.
    auto_lock_minutes: u32,
    notices: Vec<Notice>,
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
    builder.create(path)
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
        settings.read();
        settings
    }

    fn file(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join("settings.json"))
    }

    /// A missing or damaged file leaves what is in memory.
    fn read(&mut self) {
        let text = self.file().and_then(|file| std::fs::read(file).ok());
        if let Some(values) = text.and_then(|text| serde_json::from_slice(&text).ok()) {
            self.values = values;
        }
    }

    /// Reads the file first: another window may have added a notice to it.
    fn change(&mut self, change: impl FnOnce(&mut Values)) -> io::Result<()> {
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

    pub fn auto_lock(&self) -> u32 {
        self.values.auto_lock_minutes.min(24 * 60)
    }

    pub fn set_auto_lock(&mut self, minutes: u32) -> io::Result<()> {
        self.change(|values| values.auto_lock_minutes = minutes)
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
        second.set_auto_lock(5).unwrap();
        let mut third = Settings::at(folder.clone());
        assert_eq!(third.notice(None), Some(notice("a")));
        assert_eq!(third.auto_lock(), 5);
        third.drop_notice(&notice("a")).unwrap();
        assert_eq!(Settings::at(folder.clone()).notice(None), None);

        std::fs::write(folder.clone().unwrap().join("settings.json"), "{").unwrap();
        assert_eq!(Settings::at(folder).auto_lock(), 0);
    }
}
