use keepass::{Database, DatabaseKey, DatabaseVersion, db::DatabaseSaveError};
use kivarion_core::policy;
use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::Write,
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// These credentials belong only to the public and generated test fixtures.
fn key(mode: &str) -> Result<DatabaseKey> {
    let mut k = DatabaseKey::new();
    if mode != "key" {
        k = k.with_password(if mode == "changed" {
            "test-rotated"
        } else {
            "123"
        });
    }
    if matches!(mode, "paired" | "key") {
        k = k.with_keyfile(&mut &[42u8; 32][..])?;
    }
    Ok(k)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [input, output, action, rest @ ..] = args.as_slice() else {
        return Err("expected INPUT OUTPUT ACTION [FACTOR]".into());
    };
    let (action, factor) = match rest {
        [] if action == "paired" => ("edit", "paired"),
        [] => (action.as_str(), "password"),
        [f] if matches!(f.as_str(), "password" | "key" | "paired" | "changed") => {
            (action.as_str(), f.as_str())
        }
        _ => return Err("unknown test factor".into()),
    };
    let output_factor = if action == "rekey" { "changed" } else { factor };
    let bytes = fs::read(input)?;
    let start = Instant::now();
    let mut db = kivarion_core::decode(&bytes, key(factor)?).map_err(|error| match error {
        kivarion_core::Error::Credentials => "INCORRECT_KEY",
        kivarion_core::Error::Corrupt => "CORRUPT_BLOCK",
        _ => "OPEN_FAILED",
    })?;
    if !matches!(db.config.version, DatabaseVersion::KDB4(0 | 1)) {
        return Err("READ_ONLY_VERSION: доступно только чтение этой версии".into());
    }
    if !policy::recognized(&Database::get_xml(&mut bytes.as_slice(), key(factor)?)?)? {
        return Err("READ_ONLY_XML: обнаружены неподдерживаемые элементы или атрибуты".into());
    }
    let opened = start.elapsed();
    let version = db.config.version.clone();
    if version == DatabaseVersion::KDB4(0) {
        if !matches!(
            db.save(&mut Vec::new(), key(output_factor)?),
            Err(DatabaseSaveError::UnsupportedVersion(_))
        ) {
            return Err("unexpected 4.0 write behavior".into());
        }
        db.upgrade()?;
    }
    if db.config.version != DatabaseVersion::KDB4(1) {
        return Err("expected KDBX 4.1".into());
    }
    match action {
        "fixture" | "copy" | "rekey" => {}
        "move" => {
            let find = |name| {
                db.iter_all_groups()
                    .find(|g| g.name == name)
                    .map(|g| g.id())
                    .ok_or("missing group")
            };
            let target = find("Target")?;
            let source = find("Карты")?;
            db.group_mut(source)
                .ok_or("missing group")?
                .move_to(target)?;
        }
        "edit" | "restore" => {
            let id = db
                .iter_all_entries()
                .find(|e| e.get_title() == Some("Prototype card"))
                .ok_or("missing synthetic entry")?
                .id();
            let mut entry = db.entry_mut(id).ok_or("missing id")?;
            // keepass prepends new versions. Kivarion expects oldest first.
            let mut history = keepass::db::History::default();
            history.add_entry((*entry).clone());
            if let Some(old) = &entry.history {
                for item in old.get_entries().iter().rev() {
                    history.add_entry(item.clone());
                }
            }
            if action == "restore" {
                let restored = entry
                    .history
                    .as_ref()
                    .ok_or("missing history")?
                    .get_entries()
                    .first()
                    .ok_or("empty history")?
                    .clone();
                *entry = restored;
            } else {
                entry.set_unprotected("Title", "Edited card");
            }
            entry.history = Some(history);
            entry.times.last_modification = Some(keepass::db::Times::now());
            // This single operation is followed immediately by serialization and
            // a fresh parse. Do not garbage-collect unreferenced binaries here.
        }
        _ => return Err("unknown test action".into()),
    }
    let start = Instant::now();
    let mut encoded = Vec::new();
    db.save(&mut encoded, key(output_factor)?)?;
    let saved = start.elapsed();
    let check = Database::parse(&encoded, key(output_factor)?)?;
    if check.num_entries() != db.num_entries()
        || check.num_groups() != db.num_groups()
        || check.config.version != db.config.version
        || (output_factor != "password" && Database::parse(&encoded, key("password")?).is_ok())
        || (action == "rekey" && Database::parse(&encoded, key(factor)?).is_ok())
    {
        return Err("reopen check failed".into());
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(output)?;
    file.write_all(&encoded)?;
    file.sync_all()?;
    println!(
        "{version} -> {} | groups={} entries={} attachments={} icons={} open={}ms save={}ms",
        check.config.version,
        check.num_groups(),
        check.num_entries(),
        check.num_attachments(),
        check.num_custom_icons(),
        opened.as_millis(),
        saved.as_millis()
    );
    Ok(())
}
