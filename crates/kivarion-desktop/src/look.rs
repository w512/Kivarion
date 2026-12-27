//! Colours, symbols and the tiles that stand for entries.
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{ActiveTheme as _, Icon, StyledExt as _, Theme, ThemeSet};
use gpui_kit_assets::{Assets, IconName, icon_assets};
use kivarion_core::image_type;
use std::{
    borrow::Cow,
    rc::Rc,
    sync::{Arc, OnceLock},
};

/// The 69 standard KDBX icons (`IconID` 0–68). The file stores only the
/// number; every client uses its own artwork.
macro_rules! standard {
    ($($name:ident),* $(,)?) => {
        const STANDARD: [IconName; 69] = [$(IconName::$name),*];
    };
}
standard![
    Key,
    Globe,
    TriangleAlert,
    Server,
    FolderCog,
    MessagesSquare,
    Puzzle,
    NotebookPen,
    Plug,
    Contact,
    FileText,
    Camera,
    Antenna,
    KeyRound,
    Zap,
    Scan,
    Star,
    Disc3,
    Monitor,
    Mail,
    SlidersHorizontal,
    ClipboardCheck,
    FilePlus,
    Tv,
    BatteryWarning,
    Inbox,
    Save,
    HardDrive,
    FileQuestionMark,
    SquareTerminal,
    Terminal,
    Printer,
    LayoutGrid,
    Play,
    Settings,
    Network,
    Archive,
    Landmark,
    Database,
    Clock,
    MailSearch,
    Flag,
    MemoryStick,
    Trash,
    StickyNote,
    CalendarX2,
    Info,
    Package,
    Folder,
    FolderOpen,
    FolderArchive,
    LockOpen,
    FileLock,
    CircleCheck,
    Pencil,
    Image,
    Book,
    List,
    UserKey,
    Wrench,
    House,
    Star,
    Bird,
    Feather,
    Apple,
    Library,
    Banknote,
    BadgeCheck,
    Smartphone,
];

icon_assets!(
    Symbols,
    [
        Key,
        Globe,
        TriangleAlert,
        Server,
        FolderCog,
        MessagesSquare,
        Puzzle,
        NotebookPen,
        Plug,
        Contact,
        FileText,
        Camera,
        Antenna,
        KeyRound,
        Zap,
        Scan,
        Star,
        Disc3,
        Monitor,
        Mail,
        SlidersHorizontal,
        ClipboardCheck,
        FilePlus,
        Tv,
        BatteryWarning,
        Inbox,
        Save,
        HardDrive,
        FileQuestionMark,
        SquareTerminal,
        Terminal,
        Printer,
        LayoutGrid,
        Play,
        Settings,
        Network,
        Archive,
        Landmark,
        Database,
        Clock,
        MailSearch,
        Flag,
        MemoryStick,
        Trash,
        StickyNote,
        CalendarX2,
        Info,
        Package,
        Folder,
        FolderOpen,
        FolderArchive,
        LockOpen,
        FileLock,
        CircleCheck,
        Pencil,
        Image,
        Book,
        List,
        UserKey,
        Wrench,
        House,
        Bird,
        Feather,
        Apple,
        Library,
        Banknote,
        BadgeCheck,
        Smartphone,
        CreditCard,
        Layers,
        Lock,
        Paperclip,
        ArrowUpDown,
        Dices,
        RefreshCw,
    ]
);

/// The symbols of the component library, then ours.
pub struct Art;

impl AssetSource for Art {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match Symbols.load(path)? {
            Some(data) => Ok(Some(data)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut all = Assets.list(path)?;
        all.extend(Symbols.list(path)?);
        Ok(all)
    }
}

/// What the standard icons are called, by their number in the file.
pub const NAMES: [&str; 69] = [
    "Key",
    "World",
    "Warning",
    "Network Server",
    "Marked Directory",
    "User Communication",
    "Parts",
    "Notepad",
    "World Socket",
    "Identity",
    "Paper Ready",
    "Digicam",
    "IR Communication",
    "Multi Keys",
    "Energy",
    "Scanner",
    "World Star",
    "CD-ROM",
    "Monitor",
    "E-Mail",
    "Configuration",
    "Clipboard Ready",
    "Paper New",
    "Screen",
    "Energy Careful",
    "E-Mail Box",
    "Disk",
    "Drive",
    "Paper Q",
    "Terminal Encrypted",
    "Console",
    "Printer",
    "Program Icons",
    "Run",
    "Settings",
    "World Computer",
    "Archive",
    "Homebanking",
    "Drive Windows",
    "Clock",
    "E-Mail Search",
    "Paper Flag",
    "Memory",
    "Trash Bin",
    "Note",
    "Expired",
    "Info",
    "Package",
    "Folder",
    "Folder Open",
    "Folder Package",
    "Lock Open",
    "Paper Locked",
    "Checked",
    "Pen",
    "Thumbnail",
    "Book",
    "List",
    "User Key",
    "Tool",
    "Home",
    "Star",
    "Tux",
    "Feather",
    "Apple",
    "Wiki",
    "Money",
    "Certificate",
    "BlackBerry",
];

pub fn symbol(name: IconName) -> Icon {
    Icon::default().path(name.path())
}

/// A file from another program may hold a number outside the range.
pub fn standard(icon: u32) -> IconName {
    STANDARD
        .get(icon as usize)
        .copied()
        .unwrap_or(IconName::Key)
}

pub fn init(cx: &mut App) {
    let set: ThemeSet = serde_json::from_str(include_str!("theme.json")).expect("A valid theme");
    Theme::update(cx, |theme| {
        for config in set.themes {
            theme.apply_config(&Rc::new(config));
        }
    });
    Theme::sync_system_appearance(None, cx);
}

pub fn app_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../assets/icon.png").to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
    })
    .clone()
}

pub fn picture(data: Vec<u8>) -> Option<Arc<Image>> {
    let format = ImageFormat::from_mime_type(image_type(&data)?)?;
    Some(Arc::new(Image::from_bytes(format, data)))
}

/// Hues that stay apart from each other and from the red of an error.
const HUES: [f32; 8] = [242., 205., 178., 145., 85., 35., 318., 275.];

fn hue(title: &str) -> f32 {
    // Not a cryptographic hash: the same title keeps its colour everywhere.
    let sum = title
        .to_lowercase()
        .bytes()
        .fold(2_166_136_261_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16_777_619)
        });
    HUES[(sum >> 13) as usize % HUES.len()]
}

/// The first letter or digit, for an entry that has no icon of its own.
fn letter(title: &str) -> Option<String> {
    let first = title.chars().find(|c| c.is_alphanumeric())?;
    Some(first.to_uppercase().collect())
}

/// A custom icon, a standard one, or a letter where the file has only the
/// default key. `size` is in rems, so that it follows the font size.
pub fn tile(
    title: &str,
    icon: u32,
    picture: Option<Arc<Image>>,
    size: f32,
    cx: &App,
) -> impl IntoElement {
    let dark = cx.theme().is_dark();
    let hue = hue(title) / 360.;
    let (back, front) = if dark {
        (hsla(hue, 0.42, 0.62, 0.22), hsla(hue, 0.72, 0.78, 1.))
    } else {
        (hsla(hue, 0.62, 0.52, 0.14), hsla(hue, 0.62, 0.38, 1.))
    };
    let letter = (icon == 0).then(|| letter(title)).flatten();
    let base = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(rems(size))
        .rounded(rems(size * 0.27));
    match (picture, letter) {
        (Some(picture), _) => base.bg(cx.theme().muted).child(
            img(picture)
                .size(rems(size * 0.72))
                .object_fit(ObjectFit::Contain),
        ),
        (None, letter) => base.bg(back).text_color(front).map(|tile| match letter {
            Some(letter) => tile
                .text_size(rems(size * 0.46))
                .line_height(rems(size))
                .font_semibold()
                .child(letter),
            None => tile.child(symbol(standard(icon)).size(rems(size * 0.52))),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Art, IconName, STANDARD, hue, letter, picture, standard};
    use gpui::AssetSource as _;

    #[test]
    fn every_symbol_is_bundled() {
        for (id, icon) in STANDARD.into_iter().enumerate() {
            assert!(Art.load(&icon.path()).unwrap().is_some(), "{id}");
        }
        assert_eq!(standard(500).path(), IconName::Key.path());
    }

    #[test]
    fn letters_skip_punctuation() {
        assert_eq!(letter("+380").as_deref(), Some("3"));
        assert_eq!(letter("(\u{451})").as_deref(), Some("\u{401}"));
        assert_eq!(letter("…"), None);
        assert_eq!(hue("Mail"), hue("mail"));
    }

    #[test]
    fn pictures_are_known_by_content() {
        assert!(picture(b"\x89PNG\r\n".to_vec()).is_some());
        assert!(picture(b"text".to_vec()).is_none());
    }
}
