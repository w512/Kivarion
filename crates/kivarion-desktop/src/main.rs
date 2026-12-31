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
mod image;
mod kept;
mod legacy;
mod licenses;
mod look;
mod memory;
mod model;
mod options;
mod place;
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
        CopyUsername,
        CopyPassword,
        Hide,
        HideOthers,
        ShowAll,
        Minimize,
        Zoom,
        CloseWindow,
        ShowWindow,
        Quit
    ]
);

fn bind(cx: &mut App) {
    // Cmd on macOS, Ctrl elsewhere.
    let mut keys: Vec<(&str, Box<dyn Action>)> = vec![
        ("secondary-,", Box::new(OpenSettings)),
        ("secondary-o", Box::new(OpenFile)),
        ("secondary-n", Box::new(NewEntry)),
        ("secondary-e", Box::new(EditEntry)),
        ("secondary-s", Box::new(SaveEntry)),
        ("secondary-l", Box::new(Lock)),
        ("secondary-f", Box::new(Find)),
        ("secondary-q", Box::new(Quit)),
        ("secondary-w", Box::new(CloseWindow)),
        ("secondary-b", Box::new(CopyUsername)),
        ("secondary-shift-c", Box::new(CopyPassword)),
    ];
    if cfg!(target_os = "macos") {
        keys.push(("cmd-h", Box::new(Hide)));
        keys.push(("alt-cmd-h", Box::new(HideOthers)));
        keys.push(("cmd-m", Box::new(Minimize)));
    }
    let bindings: Vec<_> = keys
        .into_iter()
        .map(|(key, action)| KeyBinding::load(key, action, None, false, None, cx))
        .collect::<Result<_, _>>()
        .expect("Invalid shortcut");
    cx.bind_keys(bindings);
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &About, _| system::about());
}

/// What still works while the window is hidden and nothing in it can answer.
fn without_window(window: AnyWindowHandle, desk: WeakEntity<Desk>, cx: &mut App) {
    type Run = fn(&mut Desk, &mut Window, &mut Context<Desk>);
    let run = move |run: Run, cx: &mut App| {
        let desk = desk.clone();
        // Later, as the window may be at work itself.
        cx.defer(move |cx| {
            let done = window.update(cx, |_, w, cx| desk.update(cx, |d, cx| run(d, w, cx)));
            if !done.is_ok_and(|done| done.is_ok()) {
                cx.quit();
            }
        });
    };
    let lock = run.clone();
    cx.on_action(move |_: &Quit, cx| run(Desk::request_quit, cx));
    cx.on_action(move |_: &Lock, cx| lock(Desk::request_lock, cx));
    cx.on_action(|_: &ShowWindow, cx| show(cx));
}

fn show(cx: &mut App) {
    for window in cx.windows() {
        _ = window.update(cx, |_, w, _| w.activate_window());
    }
    cx.activate(true);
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
                Some(MenuItem::action("Hide Kivarion", Hide)),
                Some(MenuItem::action("Hide Others", HideOthers)),
                Some(MenuItem::action("Show All", ShowAll)),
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
            MenuItem::action("Copy Username", CopyUsername),
            MenuItem::action("Copy Password", CopyPassword),
            MenuItem::separator(),
            MenuItem::action("Edit Entry", EditEntry),
            MenuItem::action("Save Entry", SaveEntry),
            MenuItem::action("Find", Find),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::action("Close Window", CloseWindow),
            MenuItem::separator(),
            MenuItem::action("Show Kivarion", ShowWindow),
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
    let app = gpui_platform::application()
        .with_assets(look::Art)
        .with_quit_mode(QuitMode::LastWindowClosed);
    app.on_reopen(show);
    app.run(move |cx| {
        gpui_component::init(cx);
        look::init(cx);
        quick::clear_stale();
        bind(cx);
        menus(cx);
        let settings = settings::Settings::load();
        let (display_id, bounds) = place::restored(settings.values().window.as_ref(), cx);
        let options = WindowOptions {
            focus: !cfg!(feature = "smoke"),
            titlebar: Some(TitlebarOptions {
                traffic_light_position: Some(point(px(16.), px(15.))),
                ..TitleBar::title_bar_options()
            }),
            app_owns_titlebar_drag: true,
            app_id: Some(APP_ID.into()),
            window_bounds: Some(bounds),
            display_id,
            window_min_size: Some(size(px(place::LEAST.0), px(place::LEAST.1))),
            ..Default::default()
        };
        let opened = cx.open_window(options, |w, cx| {
            w.set_window_title(NAME);
            let desk = cx.new(|cx| Desk::new(file, w, cx));
            without_window(w.window_handle(), desk.downgrade(), cx);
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
