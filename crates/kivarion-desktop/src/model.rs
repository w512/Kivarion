//! What the windows show, without GPUI: opening, the group tree, the order of
//! the list and the text of fields.
use crate::card;
use kivarion_core::{Error, Group, Info, Problem, Row, SaveState, SaveStatus, Session};
use std::{
    cmp::Ordering,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Opened {
    pub info: Info,
    pub groups: Vec<Group>,
}

/// Blocks for the time of the key derivation.
pub fn open(
    session: &Arc<Session>,
    file: &Path,
    password: Option<String>,
    key: Option<PathBuf>,
) -> Result<Opened, Error> {
    let key = match key {
        Some(path) => Some(std::fs::read(path).map_err(|_| Error::Access)?),
        None => None,
    };
    let info = session.open_vault(file, password, key)?;
    Ok(Opened {
        info,
        groups: session.list_groups()?,
    })
}

pub fn message(error: Error) -> &'static str {
    match error {
        Error::Access => "Cannot access this file. Check the path and permissions.",
        Error::Credentials => "Incorrect password or key file. Check both and try again.",
        Error::Format => "Unsupported file. Choose a KDBX 3.1, 4.0 or 4.1 database.",
        Error::Corrupt => "The database appears damaged. Try a backup copy.",
        Error::Costly => {
            "Unlocking this file would take too much memory or time. Lower its key derivation \
             settings in another KeePass program."
        }
        Error::Closed | Error::Cancelled => "The database is locked.",
        Error::System => {
            "The system could not start background saving. Close some apps and try again."
        }
        Error::Exists => "This name is taken. Field names must differ in more than letter case.",
        Error::ReadOnly => "This database is read-only.",
        Error::Busy => "Wait for the current operation to finish.",
        Error::Invalid => "This change is not possible here.",
        Error::Unsaved => "There are unsaved changes.",
        Error::Verification => "The written data did not match. Nothing was replaced.",
        Error::NotFound => "Could not find the selected item.",
    }
}

fn parent<'a>(groups: &'a [Group], id: &str) -> Option<&'a Group> {
    let id = groups.iter().find(|g| g.id == id)?.parent_id.as_ref()?;
    groups.iter().find(|g| &g.id == id)
}

/// The group itself and everything above it. The list is in tree order, so a
/// damaged one cannot make this endless.
fn chain<'a>(groups: &'a [Group], id: &str) -> Vec<&'a Group> {
    let mut chain: Vec<&Group> = groups.iter().filter(|g| g.id == id).collect();
    while let Some(next) = chain.last().and_then(|g| parent(groups, &g.id)) {
        if chain.len() > groups.len() {
            break;
        }
        chain.push(next);
    }
    chain
}

/// In the Recycle Bin, or the bin itself.
pub fn deleted(groups: &[Group], id: &str) -> bool {
    chain(groups, id)
        .iter()
        .any(|g| g.recycle_bin && g.trash_enabled)
}

pub fn path(groups: &[Group], id: &str) -> String {
    let mut names: Vec<_> = chain(groups, id).iter().map(|g| g.name.as_str()).collect();
    names.reverse();
    names.join(" › ")
}

/// The root, the bin with all in it and what holds the bin stay in place.
pub fn movable(groups: &[Group], id: &str) -> bool {
    let bins = groups.iter().filter(|g| g.recycle_bin && g.trash_enabled);
    let holds = |bin: &Group| chain(groups, &bin.id).iter().any(|g| g.id == id);
    parent(groups, id).is_some() && !deleted(groups, id) && !bins.into_iter().any(holds)
}

/// Whether an entry of `parent`, or the group `moved`, can go to `target`.
pub fn accepts(groups: &[Group], parent: &str, moved: Option<&str>, target: &str) -> bool {
    let chain = chain(groups, target);
    !chain.is_empty()
        && target != parent
        && !deleted(groups, target)
        && moved.is_none_or(|moved| chain.iter().all(|g| g.id != moved))
}

/// Where an entry of `parent`, or the group `moved`, can go.
pub fn targets(groups: &[Group], parent: &str, moved: Option<&str>) -> Vec<(String, String)> {
    groups
        .iter()
        .filter(|g| accepts(groups, parent, moved, &g.id))
        .map(|g| (g.id.clone(), path(groups, &g.id)))
        .collect()
}

pub fn save_label(info: &Info, status: &SaveStatus) -> &'static str {
    if info.can_convert {
        return "KDBX 4.0";
    }
    if !info.editable {
        return "Read-only";
    }
    match status.state {
        SaveState::Saved if status.autosave => "Saved",
        SaveState::Saved => "In memory",
        SaveState::Pending => "Unsaved changes",
        SaveState::Saving => "Saving…",
        SaveState::Failed => "Save failed",
        SaveState::Conflict => "Conflict",
        SaveState::Reloading => "Reloading…",
        SaveState::Unsaved => "Not saved",
    }
}

/// Why nothing can be changed here.
pub fn read_only(info: &Info) -> Option<&'static str> {
    if info.editable || info.can_convert {
        return None;
    }
    Some(if info.format.starts_with("KDBX4") {
        "This database is read-only: it has data that Kivarion does not know, and saving would \
         lose it."
    } else {
        "This database is read-only: Kivarion changes only KDBX 4 files. Another KeePass program \
         can save it as KDBX 4."
    })
}

pub fn problem(status: &SaveStatus) -> Option<String> {
    let detail = status.detail.as_deref().unwrap_or_default();
    Some(match status.problem? {
        Problem::Conflict => {
            "The file was changed by another program. Nothing was overwritten.".into()
        }
        Problem::Locked => {
            "Another Kivarion window or app is saving this file. Wait a moment, then retry.".into()
        }
        Problem::Access => {
            "Could not write the file. The file and its backups are unchanged.".into()
        }
        Problem::NoSpace => "The disk is full. The file and its backups are unchanged.".into(),
        Problem::Verification => {
            "The written data did not match. The file is unchanged.".into()
        }
        Problem::Link => {
            format!("A link or folder is in the way: {detail}. Nothing was changed.")
        }
        Problem::Backup => {
            "Backup rotation failed. The file and all backups were left as they were.".into()
        }
        Problem::Rollback => {
            format!("Backup rotation failed and some backups could not be put back: {detail}")
        }
        Problem::Unconfirmed => {
            "The file was saved, but the system did not confirm it is on disk. Retry to write it again.".into()
        }
    })
}

/// A database name as a file name that all three systems accept.
pub fn file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches(['.', ' ']);
    let name = if name.is_empty() { "Database" } else { name };
    format!("{name}.kdbx")
}

pub fn bytes(size: u64) -> String {
    let units = ["KB", "MB", "GB"];
    let (mut value, mut unit) = (size as f64 / 1000., 0);
    while value >= 1000. && unit + 1 < units.len() {
        value /= 1000.;
        unit += 1;
    }
    if size < 1000 {
        format!("{size} bytes")
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// One visible line of the group tree.
#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub index: usize,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
}

/// Groups come in tree order, parents first. Children of a collapsed group
/// are left out.
pub fn lines(groups: &[Group], collapsed: &HashSet<String>) -> Vec<Line> {
    let parents: HashSet<&str> = groups
        .iter()
        .filter_map(|g| g.parent_id.as_deref())
        .collect();
    let mut depths = std::collections::HashMap::new();
    let mut lines = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let depth = match &group.parent_id {
            None => 0,
            Some(parent) => match depths.get(parent.as_str()) {
                Some(depth) if !collapsed.contains(parent) => depth + 1,
                _ => continue,
            },
        };
        depths.insert(group.id.as_str(), depth);
        lines.push(Line {
            index,
            depth,
            folder: parents.contains(group.id.as_str()),
            open: !collapsed.contains(&group.id),
        });
    }
    lines
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Order {
    #[default]
    Title,
    Created,
    Modified,
}

impl Order {
    pub const ALL: [Self; 3] = [Self::Title, Self::Created, Self::Modified];

    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Created => "Date Added",
            Self::Modified => "Date Modified",
        }
    }

    /// The usual direction, then the reversed one.
    pub fn directions(self) -> [&'static str; 2] {
        match self {
            Self::Title => ["A to Z", "Z to A"],
            Self::Created | Self::Modified => ["Newest First", "Oldest First"],
        }
    }

    /// Whether the direction stays when `next` is chosen: only between dates.
    pub fn keeps_direction(self, next: Self) -> bool {
        self == next || (self != Self::Title && next != Self::Title)
    }

    /// Titles from A and dates from the newest, unless `reversed`. Entries
    /// without a date count as the oldest. Those of one date go by title,
    /// equal titles keep the order of the file.
    pub fn sort(self, reversed: bool, rows: &mut [Row]) {
        let titles = |a: &Row, b: &Row| natural(&a.title, &b.title);
        let turn = |order: Ordering| if reversed { order.reverse() } else { order };
        let date = |row: &Row| match self {
            Self::Created => row.created_ms,
            _ => row.modified_ms,
        };
        if self == Self::Title {
            rows.sort_by(|a, b| turn(titles(a, b)));
        } else {
            rows.sort_by(|a, b| turn(date(b).cmp(&date(a))).then_with(|| titles(a, b)));
        }
    }
}

/// Without regard to case, and numbers by value: "Item 9" before "Item 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut a, mut b) = (a.as_str(), b.as_str());
    loop {
        let (Some(x), Some(y)) = (a.chars().next(), b.chars().next()) else {
            return a.len().cmp(&b.len());
        };
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let split = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
            let ((m, rest_a), (n, rest_b)) = (a.split_at(split(a)), b.split_at(split(b)));
            let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
            let order = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
            if order.is_ne() {
                return order;
            }
            (a, b) = (rest_a, rest_b);
        } else {
            if x != y {
                return x.cmp(&y);
            }
            (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
        }
    }
}

pub fn title(row: &Row) -> &str {
    if row.title.is_empty() {
        "Untitled"
    } else {
        &row.title
    }
}

pub fn label(name: &str) -> &str {
    match name {
        "UserName" => "Username",
        "URL" => "Website",
        other => other,
    }
}

/// A card number in groups of four; anything else as it is stored.
pub fn shown(card: bool, name: &str, value: &str) -> String {
    if card && name == card::NUMBER {
        card::format_number(value)
    } else {
        value.to_owned()
    }
}

pub fn for_copy(card: bool, name: &str, value: String) -> String {
    if card && name == card::NUMBER {
        card::number_for_copy(value)
    } else {
        value
    }
}

/// An address that opens in the browser: http(s), with a host and without
/// credentials. Anything else is only shown and copied.
pub fn web(text: &str) -> Option<String> {
    let text = text.trim();
    if text
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let (scheme, rest) = text.split_once("://").unwrap_or(("https", text));
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#']).next()?;
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.ends_with(']') => (host, port),
        _ => (authority, ""),
    };
    let sound = matches!(scheme.as_str(), "http" | "https")
        && !host.is_empty()
        && !authority.contains('@')
        && port.bytes().all(|b| b.is_ascii_digit());
    sound.then(|| format!("{scheme}://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, parent: Option<&str>) -> Group {
        Group {
            id: id.into(),
            parent_id: parent.map(Into::into),
            name: id.into(),
            count: 0,
            custom_icon: None,
            recycle_bin: false,
            trash_enabled: true,
        }
    }

    fn row(title: &str, created: Option<i64>) -> Row {
        Row {
            id: title.into(),
            group_id: String::new(),
            title: title.into(),
            username: String::new(),
            icon: 0,
            custom_icon: None,
            created_ms: created,
            modified_ms: None,
        }
    }

    #[test]
    fn collapsed_groups_hide_everything_below() {
        let groups = [
            group("root", None),
            group("a", Some("root")),
            group("b", Some("a")),
            group("c", Some("b")),
            group("d", Some("root")),
        ];
        let shown = |closed: &[&str]| {
            lines(&groups, &closed.iter().map(|s| s.to_string()).collect())
                .iter()
                .map(|l| (groups[l.index].name.clone(), l.depth, l.folder, l.open))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&[]).len(), 5);
        assert_eq!(shown(&[])[3], ("c".into(), 3, false, true));
        assert_eq!(
            shown(&["a"]),
            [
                ("root".into(), 0, true, true),
                ("a".into(), 1, true, false),
                ("d".into(), 1, false, true)
            ]
        );
        assert_eq!(shown(&["root"]).len(), 1);
    }

    #[test]
    fn a_name_becomes_a_safe_file_name() {
        assert_eq!(file_name("Work"), "Work.kdbx");
        assert_eq!(file_name("../a\\b:c"), "-a-b-c.kdbx");
        assert_eq!(file_name(" .. "), "Database.kdbx");
    }

    #[test]
    fn deleted_groups_and_the_moved_branch_are_no_targets() {
        let mut bin = group("bin", Some("root"));
        bin.recycle_bin = true;
        let groups = [
            group("root", None),
            group("a", Some("root")),
            group("b", Some("a")),
            bin,
            group("old", Some("bin")),
        ];
        assert!(deleted(&groups, "old") && deleted(&groups, "bin") && !deleted(&groups, "b"));
        assert_eq!(path(&groups, "b"), "root › a › b");
        let ids = |parent, moved| {
            let found = targets(&groups, parent, moved);
            found.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(ids("a", None), ["root", "b"]);
        assert!(ids("root", Some("a")).is_empty());
    }

    #[test]
    fn rows_are_sorted_naturally_and_newest_first() {
        let titles = |rows: &[Row]| rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>();
        let mut rows = [
            row("item 10", Some(1)),
            row("Item 9", None),
            row("Банк", Some(3)),
            row("apple", Some(3)),
        ];
        Order::Title.sort(false, &mut rows);
        assert_eq!(titles(&rows), ["apple", "Item 9", "item 10", "Банк"]);
        Order::Title.sort(true, &mut rows);
        assert_eq!(titles(&rows), ["Банк", "item 10", "Item 9", "apple"]);
        Order::Created.sort(false, &mut rows);
        assert_eq!(titles(&rows), ["apple", "Банк", "item 10", "Item 9"]);
        // Equal dates go by title from A in both directions.
        Order::Created.sort(true, &mut rows);
        assert_eq!(titles(&rows), ["Item 9", "item 10", "apple", "Банк"]);
        assert!(Order::Created.keeps_direction(Order::Modified));
        assert!(!Order::Modified.keeps_direction(Order::Title));
    }

    #[test]
    fn a_read_only_file_says_why() {
        let info = |format: &str, editable, can_convert| Info {
            id: String::new(),
            format: format.into(),
            editable,
            can_copy: editable,
            can_convert,
            autosave: editable,
            groups: 1,
            entries: 0,
        };
        assert_eq!(read_only(&info("KDBX4.1", true, false)), None);
        assert_eq!(read_only(&info("KDBX4.0", false, true)), None);
        let unknown = read_only(&info("KDBX4.1", false, false)).unwrap();
        assert!(unknown.contains("does not know"));
        let old = read_only(&info("KDBX3.1", false, false)).unwrap();
        assert!(old.contains("only KDBX 4"));
    }

    #[test]
    fn card_numbers_keep_leading_zeros() {
        assert_eq!(
            shown(true, "Card Number", "0012-34567890"),
            "0012 3456 7890"
        );
        assert_eq!(
            for_copy(true, "Card Number", "0012 3456".into()),
            "00123456"
        );
        assert_eq!(shown(true, "PIN", "00123"), "00123");
        assert_eq!(for_copy(false, "Card Number", "1 2".into()), "1 2");
        assert_eq!(shown(true, "Card Number", "ask me"), "ask me");
    }

    #[test]
    fn only_web_addresses_open() {
        for (text, url) in [
            ("example.com/login", "https://example.com/login"),
            (" HTTP://a.b", "http://a.b"),
            ("https://[::1]:8080/x", "https://[::1]:8080/x"),
            ("host:8443/?q=a@b", "https://host:8443/?q=a@b"),
        ] {
            assert_eq!(web(text).as_deref(), Some(url));
        }
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pw@example.com",
            "https://example.com\\@evil.com",
            "ftp://x",
            "https://",
            "a b",
            "",
        ] {
            assert!(web(bad).is_none(), "{bad}");
        }
    }
}
