//! Colours, symbols and the tiles that stand for entries.
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{ActiveTheme as _, Icon, StyledExt as _, Theme, ThemeMode, ThemeSet};
use gpui_kit_assets::{Assets, IconName, icon_assets};
use serde::{Deserialize, Serialize};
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
    load(&Appearance::default(), cx);
    Theme::sync_system_appearance(None, cx);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Accent {
    #[default]
    Indigo,
    Blue,
    Teal,
    Green,
    Orange,
    Red,
    Pink,
    Graphite,
}

impl Accent {
    pub const ALL: [Self; 8] = [
        Self::Indigo,
        Self::Blue,
        Self::Teal,
        Self::Green,
        Self::Orange,
        Self::Red,
        Self::Pink,
        Self::Graphite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Indigo => "Indigo",
            Self::Blue => "Blue",
            Self::Teal => "Teal",
            Self::Green => "Green",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Pink => "Pink",
            Self::Graphite => "Graphite",
        }
    }

    /// The same colour in this hue and as bright to the eye, so that text
    /// stays as readable on it as in the original theme.
    fn tint(self, color: Rgba) -> Rgba {
        let hue = match self {
            Self::Indigo => return color,
            Self::Blue => 214.,
            Self::Teal => 182.,
            Self::Green => 145.,
            Self::Orange => 26.,
            Self::Red => 356.,
            Self::Pink => 326.,
            Self::Graphite => 230.,
        };
        // As vivid as the original: equal saturation would turn the pale
        // shades behind selected rows into bright ones.
        let mut vivid = color.r.max(color.g).max(color.b) - color.r.min(color.g).min(color.b);
        if self == Self::Graphite {
            vivid *= 0.12;
        }
        let mut tinted = Hsla::from(color);
        tinted.h = hue / 360.;
        let bright = luminance(color);
        let (mut low, mut high) = (0., 1.);
        for _ in 0..20 {
            tinted.l = (low + high) / 2.;
            tinted.s = (vivid / (1. - (2. * tinted.l - 1.).abs()).max(0.001)).min(1.);
            if luminance(Rgba::from(tinted)) < bright {
                low = tinted.l;
            } else {
                high = tinted.l;
            }
        }
        Rgba::from(tinted)
    }

    pub fn color(self, dark: bool) -> Rgba {
        self.tint(rgb(if dark { 0x6361e8 } else { 0x5b59de }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Plain,
    Upper,
    Digit,
    Symbol,
}

/// Neighbours of one kind together, with the bytes they take.
fn kinds(text: &str) -> Vec<(std::ops::Range<usize>, Kind)> {
    let mut runs: Vec<(std::ops::Range<usize>, Kind)> = vec![];
    for (at, c) in text.char_indices() {
        let kind = match c {
            _ if c.is_numeric() => Kind::Digit,
            _ if c.is_uppercase() => Kind::Upper,
            _ if c.is_alphabetic() || c.is_whitespace() => Kind::Plain,
            _ => Kind::Symbol,
        };
        let end = at + c.len_utf8();
        match runs.last_mut() {
            Some((range, last)) if *last == kind => range.end = end,
            _ => runs.push((at..end, kind)),
        }
    }
    runs
}

/// Capitals, digits and symbols of a password in colours of their own, so that
/// I and l or O and 0 are not taken for each other.
pub fn password_colors(text: &str, cx: &App) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let dark = cx.theme().is_dark();
    let colored = kinds(text).into_iter().filter_map(|(range, kind)| {
        let color = match (kind, dark) {
            (Kind::Plain, _) => return None,
            (Kind::Upper, false) => 0x15803d,
            (Kind::Upper, true) => 0x6fdc8c,
            (Kind::Digit, false) => 0x1d5fd6,
            (Kind::Digit, true) => 0x82b1ff,
            (Kind::Symbol, false) => 0xc2410c,
            (Kind::Symbol, true) => 0xffa366,
        };
        Some((range, HighlightStyle::color(rgb(color).into())))
    });
    colored.collect()
}

pub fn password(text: impl Into<SharedString>, cx: &App) -> StyledText {
    let text = text.into();
    let colored = password_colors(&text, cx);
    StyledText::new(text).with_highlights(colored)
}

fn luminance(color: Rgba) -> f32 {
    let linear = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance {
    pub mode: Mode,
    pub accent: Accent,
    pub size: u32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            accent: Accent::Indigo,
            size: 14,
        }
    }
}

impl Appearance {
    pub const MODES: [(Mode, &'static str); 3] = [
        (Mode::System, "System"),
        (Mode::Light, "Light"),
        (Mode::Dark, "Dark"),
    ];
}

/// The colours of theme.json that carry the accent.
fn accented(key: &str) -> bool {
    let starts = ["primary.", "link", "list.active.", "sidebar.accent."];
    let whole = ["caret", "ring", "drag.border", "selection.background"];
    key != "primary.foreground"
        && (whole.contains(&key) || starts.iter().any(|s| key.starts_with(s)))
}

fn themes(look: &Appearance) -> ThemeSet {
    let mut set: serde_json::Value =
        serde_json::from_str(include_str!("theme.json")).expect("A valid theme");
    for theme in set["themes"].as_array_mut().into_iter().flatten() {
        theme["font.size"] = look.size.into();
        for (key, value) in theme["colors"].as_object_mut().into_iter().flatten() {
            if let Some(color) = value.as_str().filter(|_| accented(key)) {
                let color = look.accent.tint(Rgba::try_from(color).expect("A colour"));
                let [r, g, b, a] =
                    [color.r, color.g, color.b, color.a].map(|c| (c * 255.).round() as u8);
                *value = format!("#{r:02x}{g:02x}{b:02x}{a:02x}").into();
            }
        }
    }
    serde_json::from_value(set).expect("A valid theme")
}

fn load(look: &Appearance, cx: &mut App) {
    let set = themes(look);
    Theme::update(cx, |theme| {
        for config in set.themes {
            theme.apply_config(&Rc::new(config));
        }
    });
}

pub fn apply(look: &Appearance, w: &mut Window, cx: &mut App) {
    load(look, cx);
    follow(look.mode, w, cx);
}

/// Takes the light or the dark theme, by choice or after the system.
pub fn follow(mode: Mode, w: &mut Window, cx: &mut App) {
    match mode {
        Mode::System => Theme::sync_system_appearance(Some(w), cx),
        Mode::Light => Theme::change(ThemeMode::Light, Some(w), cx),
        Mode::Dark => Theme::change(ThemeMode::Dark, Some(w), cx),
    }
}

pub fn app_icon() -> Arc<Image> {
    static ICON: OnceLock<Arc<Image>> = OnceLock::new();
    ICON.get_or_init(|| {
        let bytes = include_bytes!("../assets/icon.png").to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Png, bytes))
    })
    .clone()
}

/// An icon, unless it is damaged or not safe to draw.
pub fn picture(data: Vec<u8>) -> Option<Arc<Image>> {
    let format = crate::image::check(&data, crate::image::ICON)?;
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
    fn a_password_is_split_by_the_kind_of_its_characters() {
        use super::Kind::{Digit, Plain, Symbol, Upper};
        let runs = super::kinds("aB\u{416}10\u{20ac}!l");
        let expected = vec![
            (0..1, Plain),
            (1..4, Upper),
            (4..6, Digit),
            (6..10, Symbol),
            (10..11, Plain),
        ];
        assert_eq!(runs, expected);
        assert!(super::kinds("").is_empty());
    }

    #[test]
    fn every_accent_is_as_readable_as_the_original() {
        for accent in super::Accent::ALL {
            for dark in [false, true] {
                let (own, first) = (accent.color(dark), super::Accent::Indigo.color(dark));
                let gap = super::luminance(own) - super::luminance(first);
                assert!(gap.abs() < 0.01, "{accent:?}");
            }
            let look = super::Appearance {
                accent,
                ..Default::default()
            };
            assert_eq!(super::themes(&look).themes.len(), 2);
        }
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
        assert!(picture(include_bytes!("../assets/icon.png").to_vec()).is_some());
        assert!(picture(b"\x89PNG\r\n".to_vec()).is_none());
        assert!(picture(b"text".to_vec()).is_none());
    }
}
