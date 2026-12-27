//! The settings of Kivarion 1.8, read from the storage of its web view without
//! changing it. Nothing about particular databases is taken.
use crate::{
    look::Mode,
    model::Order,
    settings::{Values, private_data},
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

type Found = HashMap<String, String>;

const WANTED: [&str; 9] = [
    "kivarion-autolock-timeout",
    "kivarion-lock-on-focus-loss",
    "kivarion-clipboard-timeout",
    "kivarion-download-site-icons",
    "kivarion-password-generator-options",
    "kivarion-theme",
    "kivarion-backup-depth",
    "kivarion-sort-by",
    "kivarion-sort-desc",
];

fn folder() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let web = std::env::home_dir()?.join("Library/WebKit");
        Some(web.join(crate::APP_ID).join("WebsiteData"))
    } else if cfg!(windows) {
        Some(private_data()?.join("EBWebView/Default/Local Storage/leveldb"))
    } else {
        private_data()
    }
}

/// Blocks. `None` if this user has no settings of 1.8.
pub fn read() -> Option<Found> {
    let folder = folder()?;
    #[cfg(windows)]
    return level(&folder);
    #[cfg(unix)]
    return storages(&folder, 5).iter().find_map(|file| sqlite(file));
}

/// `LocalStorage/*.localstorage` in older versions of WebKit, and
/// `Default/<hash>/<hash>/LocalStorage/localstorage.sqlite3` in newer ones.
#[cfg(unix)]
fn storages(folder: &Path, depth: usize) -> Vec<PathBuf> {
    let (mut found, mut inner) = (vec![], vec![]);
    for item in fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, kind) = (item.path(), item.file_type());
        let named = path.extension().is_some_and(|e| e == "localstorage")
            || path
                .file_name()
                .is_some_and(|n| n == "localstorage.sqlite3");
        match kind {
            Ok(kind) if kind.is_file() && named => found.push(path),
            Ok(kind) if kind.is_dir() && depth > 0 => inner.push(path),
            _ => {}
        }
    }
    found.extend(inner.iter().flat_map(|path| storages(path, depth - 1)));
    found
}

/// Works on a copy: opening the original could write to it.
#[cfg(unix)]
fn sqlite(file: &Path) -> Option<Found> {
    let copy = tempfile::tempdir().ok()?;
    let main = copy.path().join("storage");
    fs::copy(file, &main).ok()?;
    // What was not moved into the main file yet.
    let mut log = file.as_os_str().to_owned();
    log.push("-wal");
    if Path::new(&log).exists() {
        fs::copy(&log, copy.path().join("storage-wal")).ok()?;
    }
    let storage = rusqlite::Connection::open(&main).ok()?;
    let mut query = storage.prepare("SELECT key, value FROM ItemTable").ok()?;
    let rows = query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .ok()?;
    kept(rows.flatten().map(|(key, value)| (key, wide(&value))))
}

/// The storage of WebView2 on Windows. Also a copy: LevelDB tidies its folder
/// when it is opened.
#[cfg(any(windows, test))]
fn level(folder: &Path) -> Option<Found> {
    use rusty_leveldb::{DB, LdbIterator as _, Options};
    let copy = tempfile::tempdir().ok()?;
    for item in fs::read_dir(folder).ok()?.flatten() {
        if item.file_type().is_ok_and(|kind| kind.is_file()) && item.file_name() != "LOCK" {
            fs::copy(item.path(), copy.path().join(item.file_name())).ok()?;
        }
    }
    let options = Options {
        create_if_missing: false,
        ..Options::default()
    };
    let mut storage = DB::open(copy.path(), options).ok()?;
    let mut items = storage.new_iter().ok()?;
    let mut all = vec![];
    while items.advance() {
        // `_<origin>\0\x01<key>`; a value starts with its encoding.
        if let Some((key, value)) = items.current()
            && let Some(at) = key.windows(2).position(|pair| pair == [0, 1])
            && let Some((encoding, value)) = value.split_first()
        {
            let latin = |bytes: &[u8]| bytes.iter().map(|b| char::from(*b)).collect();
            let value = if *encoding == 0 {
                wide(value)
            } else {
                latin(value)
            };
            all.push((latin(&key[at + 2..]), value));
        }
    }
    kept(all.into_iter())
}

/// UTF-16, the low byte first.
fn wide(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks();
    let units = pairs.iter().map(|pair| u16::from_le_bytes(*pair));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect()
}

fn kept(all: impl Iterator<Item = (String, String)>) -> Option<Found> {
    let found: Found = all
        .filter(|(key, _)| WANTED.contains(&key.as_str()))
        .collect();
    (!found.is_empty()).then_some(found)
}

/// Returns what was taken, in words. Unknown values are left out.
pub fn apply(found: &Found, values: &mut Values) -> Vec<&'static str> {
    let text = |key: &str| found.get(&format!("kivarion-{key}")).map(String::as_str);
    let number = |key| text(key).and_then(|text| text.parse::<u32>().ok());
    let mut taken = vec![];
    let mode = match text("theme") {
        Some("system") => Some(Mode::System),
        Some("light") => Some(Mode::Light),
        Some("dark") => Some(Mode::Dark),
        _ => None,
    };
    if let Some(mode) = mode {
        values.mode = mode;
        taken.push("theme");
    }
    if let Some(depth) = number("backup-depth") {
        values.backup_depth = depth;
        values.backup_depth = values.backups();
        taken.push("number of backups");
    }
    let order = match text("sort-by") {
        Some("title") => Some(Order::Title),
        // The name in early versions.
        Some("created" | "date") => Some(Order::Created),
        Some("modified") => Some(Order::Modified),
        _ => None,
    };
    if let Some(order) = order {
        values.order = order;
        // Anything but "true" was ascending there, dates too.
        let descending = text("sort-desc") == Some("true");
        values.reversed = descending == (order == Order::Title);
        taken.push("sort order");
    }
    if let Some(minutes) = number("autolock-timeout") {
        values.auto_lock_minutes = minutes;
        values.auto_lock_minutes = values.auto_lock();
        taken.push("automatic lock");
    }
    if let Some(on) = text("lock-on-focus-loss") {
        values.lock_on_focus_loss = on == "true";
        taken.push("lock when switching apps");
    }
    if let Some(seconds) = number("clipboard-timeout") {
        values.clipboard_seconds = seconds;
        values.clipboard_seconds = values.clipboard();
        taken.push("clipboard time");
    }
    if let Some(on) = text("download-site-icons") {
        values.site_icons = on != "false";
        taken.push("site icons");
    }
    let saved = text("password-generator-options")
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(serde_json::Value::is_object);
    if let Some(saved) = saved {
        let options = &mut values.generator;
        if let Some(length) = saved["length"].as_u64() {
            options.length = length.clamp(4, 128) as u32;
        }
        for (key, flag) in [
            ("upper", &mut options.upper),
            ("lower", &mut options.lower),
            ("numbers", &mut options.digits),
            ("symbols", &mut options.symbols),
            ("excludeSimilar", &mut options.exclude_similar),
        ] {
            *flag = saved[key].as_bool().unwrap_or(*flag);
        }
        taken.push("password generator");
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[cfg(unix)]
    #[test]
    fn settings_of_1_8_are_read_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Default/a/b/LocalStorage");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("localstorage.sqlite3");
        let storage = rusqlite::Connection::open(&file).unwrap();
        storage
            .execute_batch(
                "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
                 CREATE TABLE ItemTable (key TEXT UNIQUE, value BLOB NOT NULL)",
            )
            .unwrap();
        for (key, value) in [
            ("kivarion-theme", "dark"),
            ("kivarion-autolock-timeout", "15"),
            ("kivarion-backup-depth", "99"),
            ("kivarion-sort-by", "date"),
            ("kivarion-sort-desc", "false"),
            ("kivarion-download-site-icons", "true"),
            ("kivarion-clipboard-timeout", "soon"),
            ("kivarion-biometrics-/home/a.kdbx", "true"),
            (
                "kivarion-password-generator-options",
                r#"{"length": 32, "symbols": false}"#,
            ),
        ] {
            let row = (key, bytes(value));
            storage
                .execute("INSERT INTO ItemTable VALUES (?1, ?2)", row)
                .unwrap();
        }
        let before = fs::read(&file).unwrap();
        let files = storages(dir.path(), 5);
        assert_eq!(files, std::slice::from_ref(&file));
        // The program may still be running, with the rows in its log.
        let found = sqlite(&files[0]).unwrap();
        assert_eq!(fs::read(&file).unwrap(), before);
        assert!(!found.keys().any(|key| key.contains("a.kdbx")));

        let mut values = Values::default();
        let taken = apply(&found, &mut values);
        assert_eq!(taken.len(), 6, "{taken:?}");
        assert_eq!((values.mode, values.order), (Mode::Dark, Order::Created));
        assert!(values.reversed, "from the oldest");
        for (by, descending, reversed) in [
            ("title", "false", false),
            ("title", "true", true),
            ("modified", "true", false),
        ] {
            let pairs = [("kivarion-sort-by", by), ("kivarion-sort-desc", descending)];
            let found = pairs.map(|(key, value)| (key.to_owned(), value.to_owned()));
            apply(&found.into_iter().collect(), &mut values);
            assert_eq!(values.reversed, reversed, "{by} {descending}");
        }
        assert_eq!((values.auto_lock(), values.backups()), (15, 20));
        assert_eq!(values.clipboard(), 30, "nonsense is left out");
        assert!(values.site_icons);
        assert_eq!(values.generator.length, 32);
        assert!(!values.generator.symbols && values.generator.upper);
    }

    #[test]
    fn the_storage_on_windows_is_read_too() {
        let dir = tempfile::tempdir().unwrap();
        let mut storage =
            rusty_leveldb::DB::open(dir.path(), rusty_leveldb::Options::default()).unwrap();
        let key = |key: &str| format!("_http://tauri.localhost\0\u{1}{key}").into_bytes();
        storage.put(b"VERSION", b"1").unwrap();
        storage.put(&key("kivarion-theme"), b"\x01light").unwrap();
        let wide = [vec![0], bytes("modified")].concat();
        storage.put(&key("kivarion-sort-by"), &wide).unwrap();
        storage.put(&key("other"), b"\x01x").unwrap();
        storage.close().unwrap();
        let found = level(dir.path()).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found["kivarion-theme"], "light");
        assert_eq!(found["kivarion-sort-by"], "modified");
        assert_eq!(level(&dir.path().join("none")), None);
    }
}
