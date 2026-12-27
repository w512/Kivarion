//! Kivarion for macOS, Windows and Linux.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod ask;
mod browser;
mod card;
mod desk;
mod draft;
mod drag;
mod edit;
mod extra;
mod generate;
mod guard;
mod legacy;
mod licenses;
mod look;
mod memory;
mod model;
mod options;
mod quick;
mod save;
mod secure;
mod settings;
mod site;
#[cfg(feature = "smoke")]
mod smoke;
mod sparkle;
mod start;
mod system;
mod touch;
mod update;
mod vault;
mod view;

use desk::Desk;
use gpui::*;
use gpui_component::{Root, TitleBar};
use std::path::PathBuf;

const NAME: &str = "Kivarion";
const APP_ID: &str = "us.blokhin.kivarion";

actions!(
    kivarion,
    [
        NewDatabase,
        OpenFile,
        SaveCopy,
        RestoreBackup,
        ChangeKey,
        About,
        ShowLicenses,
        OpenSettings,
        CheckUpdates,
        NewEntry,
        NewCard,
        NewGroup,
        EditEntry,
        SaveEntry,
        Lock,
        Find,
        Quit
    ]
);

fn bind(cx: &mut App) {
    // Cmd on macOS, Ctrl elsewhere.
    let keys: [(&str, Box<dyn Action>); 9] = [
        ("secondary-,", Box::new(OpenSettings)),
        ("secondary-o", Box::new(OpenFile)),
        ("secondary-n", Box::new(NewEntry)),
        ("secondary-e", Box::new(EditEntry)),
        ("secondary-s", Box::new(SaveEntry)),
        ("secondary-l", Box::new(Lock)),
        ("secondary-f", Box::new(Find)),
        ("secondary-q", Box::new(Quit)),
        ("secondary-w", Box::new(Quit)),
    ];
    let bindings: Vec<_> = keys
        .into_iter()
        .map(|(key, action)| KeyBinding::load(key, action, None, false, None, cx))
        .collect::<Result<_, _>>()
        .expect("Invalid shortcut");
    cx.bind_keys(bindings);
    cx.on_action(|_: &Quit, cx| cx.quit());
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &About, _| system::about());
}

fn menus(cx: &mut App) {
    use gpui_component::input;
    cx.set_menus([
        Menu::new(NAME).items(
            [
                Some(MenuItem::action("About Kivarion", About)),
                Some(MenuItem::action("Open Source Licenses…", ShowLicenses)),
                Some(MenuItem::separator()),
                Some(MenuItem::action("Settings…", OpenSettings)),
                update::packaged().then(|| MenuItem::action("Check for Updates…", CheckUpdates)),
                Some(MenuItem::separator()),
                Some(MenuItem::action("Quit Kivarion", Quit)),
            ]
            .into_iter()
            .flatten(),
        ),
        Menu::new("File").items([
            MenuItem::action("New Entry", NewEntry),
            MenuItem::action("New Credit Card", NewCard),
            MenuItem::action("New Group…", NewGroup),
            MenuItem::separator(),
            MenuItem::action("New Database…", NewDatabase),
            MenuItem::action("Open Database…", OpenFile),
            MenuItem::action("Save Copy…", SaveCopy),
            MenuItem::action("Restore Backup…", RestoreBackup),
            MenuItem::action("Change Master Key…", ChangeKey),
            MenuItem::separator(),
            MenuItem::action("Lock", Lock),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Edit Entry", EditEntry),
            MenuItem::action("Save Entry", SaveEntry),
            MenuItem::action("Find", Find),
        ]),
    ]);
}

fn main() {
    // Asked by the package scripts: the app starts and finds its files.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        let count = licenses::count();
        return println!("{NAME} {}, {count} components", env!("CARGO_PKG_VERSION"));
    }
    // Asked by scripts/check-dmg-macos.py. They open no window.
    #[cfg(target_os = "macos")]
    match std::env::args().nth(1).as_deref() {
        Some("--keychain-selftest") => return println!("{}", touch::self_test()),
        Some("--keychain-probe") => return println!("{}", touch::storage()),
        Some("--updater-probe") => {
            let loads = sparkle::packaged() && sparkle::load();
            return println!("updater: {}", if loads { "ok" } else { "FAIL" });
        }
        _ => {}
    }
    let file = std::env::args_os()
        .nth(1)
        .and_then(|path| std::path::absolute(PathBuf::from(path)).ok());
    gpui_platform::application()
        .with_assets(look::Art)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_component::init(cx);
            look::init(cx);
            quick::clear_stale();
            bind(cx);
            menus(cx);
            let options = WindowOptions {
                focus: !cfg!(feature = "smoke"),
                titlebar: Some(TitlebarOptions {
                    traffic_light_position: Some(point(px(16.), px(15.))),
                    ..TitleBar::title_bar_options()
                }),
                app_owns_titlebar_drag: true,
                app_id: Some(APP_ID.into()),
                window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(720.)), cx)),
                window_min_size: Some(size(px(760.), px(460.))),
                ..Default::default()
            };
            let opened = cx.open_window(options, |w, cx| {
                w.set_window_title(NAME);
                let desk = cx.new(|cx| Desk::new(file, w, cx));
                #[cfg(feature = "smoke")]
                smoke::start(&desk, w, cx);
                cx.new(|cx| Root::new(desk, w, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(error) = opened.await {
                    eprintln!("Cannot open a window · {error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            if !cfg!(feature = "smoke") {
                cx.activate(true);
            }
        });
}

#[cfg(test)]
mod tests;
