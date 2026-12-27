//! Kivarion for macOS, Windows and Linux. A trial client: it only reads.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod browser;
mod desk;
mod model;
mod secure;
#[cfg(feature = "smoke")]
mod smoke;

use desk::Desk;
use gpui::*;
use gpui_component::{Root, TitleBar};
use std::path::PathBuf;

const NAME: &str = "Kivarion";
const APP_ID: &str = "us.blokhin.kivarion";

actions!(kivarion, [OpenFile, Lock, Find, Quit]);

fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-o", OpenFile, None),
        KeyBinding::new("secondary-l", Lock, None),
        KeyBinding::new("secondary-f", Find, None),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-w", Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

fn menus(cx: &mut App) {
    use gpui_component::input;
    cx.set_menus([
        Menu::new(NAME).items([MenuItem::action("Quit Kivarion", Quit)]),
        Menu::new("File").items([
            MenuItem::action("Open Database…", OpenFile),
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
            MenuItem::action("Find", Find),
        ]),
    ]);
}

fn main() {
    let file = std::env::args_os()
        .nth(1)
        .and_then(|path| std::path::absolute(PathBuf::from(path)).ok());
    gpui_platform::application()
        .with_assets(gpui_component_assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_component::init(cx);
            bind(cx);
            menus(cx);
            let options = WindowOptions {
                focus: !cfg!(feature = "smoke"),
                titlebar: Some(TitleBar::title_bar_options()),
                app_id: Some(APP_ID.into()),
                window_bounds: Some(WindowBounds::centered(size(px(1080.), px(700.)), cx)),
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
            if let Err(error) = opened {
                eprintln!("Cannot open a window · {error}");
                cx.quit();
                return;
            }
            if !cfg!(feature = "smoke") {
                cx.activate(true);
            }
        });
}

#[cfg(test)]
mod tests;
