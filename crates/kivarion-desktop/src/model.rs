//! What the windows show, without GPUI: opening, the group tree, the order of
//! the list and the text of fields. Rules follow the Swift client.
use kivarion_core::{Error, Group, Info, Row, Session};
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
        Error::Closed | Error::Cancelled => "The database is locked.",
        Error::System => {
            "The system could not start background saving. Close some apps and try again."
        }
        _ => "Could not read the selected item.",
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Title,
    Created,
    Modified,
}

impl Order {
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Created => "Date Added",
            Self::Modified => "Date Modified",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Title => Self::Created,
            Self::Created => Self::Modified,
            Self::Modified => Self::Title,
        }
    }

    /// Titles from A, dates from the newest. Entries without a date count as
    /// the oldest; equal ones keep the order of the file.
    pub fn sort(self, rows: &mut [Row]) {
        let titles = |a: &Row, b: &Row| natural(&a.title, &b.title);
        match self {
            Self::Title => rows.sort_by(titles),
            Self::Created => {
                rows.sort_by(|a, b| b.created_ms.cmp(&a.created_ms).then_with(|| titles(a, b)))
            }
            Self::Modified => {
                rows.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| titles(a, b)))
            }
        }
    }
}

/// Without regard to case, and numbers by value: "Item 9" before "Item 10".
fn natural(a: &str, b: &str) -> Ordering {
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

fn plain_number(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-'))
}

/// A card number in groups of four; anything else as it is stored.
pub fn shown(card: bool, name: &str, value: &str) -> String {
    if !card || name != "Card Number" || !plain_number(value) {
        return value.to_owned();
    }
    let mut out = String::new();
    for (i, digit) in value.chars().filter(char::is_ascii_digit).enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(digit);
    }
    out
}

/// What a payment form expects: the digits alone.
pub fn for_copy(card: bool, name: &str, value: String) -> String {
    if card && name == "Card Number" && plain_number(&value) {
        value.chars().filter(char::is_ascii_digit).collect()
    } else {
        value
    }
}

/// Only web addresses are opened, never another scheme from a database.
pub fn web(url: &str) -> Option<String> {
    let lower = url.trim().to_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")).then(|| url.trim().to_owned())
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
    fn rows_are_sorted_naturally_and_newest_first() {
        let titles = |rows: &[Row]| rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>();
        let mut rows = [
            row("item 10", Some(1)),
            row("Item 9", None),
            row("Банк", Some(3)),
            row("apple", Some(3)),
        ];
        Order::Title.sort(&mut rows);
        assert_eq!(titles(&rows), ["apple", "Item 9", "item 10", "Банк"]);
        Order::Created.sort(&mut rows);
        assert_eq!(titles(&rows), ["apple", "Банк", "item 10", "Item 9"]);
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
        assert!(web("https://example.com").is_some() && web(" HTTP://a.b").is_some());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "example.com",
            "",
        ] {
            assert!(web(bad).is_none(), "{bad}");
        }
    }
}
