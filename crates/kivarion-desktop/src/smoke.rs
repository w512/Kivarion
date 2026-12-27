//! Opens a disposable database in a real window, walks through it and prints
//! how long that took. Never takes the focus.
//!
//!     KIVARION_SMOKE_PASSWORD=123 kivarion-desktop copy.kdbx
use crate::{desk::Desk, edit::Text, look::Mode};
use gpui::*;
use std::time::{Duration, Instant};

/// How often the window was drawn.
pub static FRAMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The window is off the screen, the system goes to sleep: the database is
/// locked and the window drawn without it.
#[cfg(target_os = "macos")]
async fn sleep(desk: &Entity<Desk>, cx: &mut AsyncWindowContext) {
    let count = || FRAMES.load(std::sync::atomic::Ordering::Relaxed);
    if let Ok(Some(view)) = cx.update(|w, _| crate::system::view(w)) {
        let before = count();
        crate::system::pretend_sleep(&view);
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        let open = desk.read_with(cx, |d, _| d.browser.is_some());
        println!("smoke: sleep, open {open}, frames {}", count() - before);
    }
}

/// The window goes to the Dock and back, then is closed and brought back.
#[cfg(target_os = "macos")]
async fn window(desk: &Entity<Desk>, cx: &mut AsyncWindowContext) {
    use crate::system;
    let Ok(Some(view)) = cx.update(|w, _| system::view(w)) else {
        return;
    };
    for (name, step) in [
        ("minimised", 0),
        ("restored", 1),
        ("closed", 2),
        ("shown", 3),
    ] {
        _ = desk.update_in(cx, |d, w, cx| match step {
            0 => system::minimize(w),
            1 => system::restore(&view),
            2 => d.request_close(w, cx),
            _ => w.activate_window(),
        });
        let pause = Duration::from_millis(1500);
        cx.background_executor().timer(pause).await;
        let open = desk.read_with(cx, |d, _| d.browser.is_some());
        let seen = system::seen(&view);
        println!("smoke: {name}, open {open}, [visible, in the Dock, covered] {seen:?}");
    }
    system::about();
    let pause = Duration::from_millis(700);
    cx.background_executor().timer(pause).await;
    println!("smoke: about");
}

async fn frame(cx: &mut AsyncWindowContext) {
    let (tx, rx) = futures_channel();
    _ = cx.update(|w, _| {
        w.on_next_frame(move |_, _| tx());
        w.refresh();
    });
    // The system sends no frames to a window that others cover.
    let late = cx.background_executor().timer(Duration::from_millis(50));
    futures::future::select(std::pin::pin!(rx), std::pin::pin!(late)).await;
}

fn futures_channel() -> (impl FnOnce() + 'static, impl Future<Output = ()>) {
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let waker = std::rc::Rc::new(std::cell::RefCell::new(None::<std::task::Waker>));
    let (set, wake) = (done.clone(), waker.clone());
    (
        move || {
            set.set(true);
            if let Some(waker) = wake.borrow_mut().take() {
                waker.wake();
            }
        },
        std::future::poll_fn(move |cx| {
            if done.get() {
                return std::task::Poll::Ready(());
            }
            *waker.borrow_mut() = Some(cx.waker().clone());
            std::task::Poll::Pending
        }),
    )
}

/// Draws the window into a file, whether or not anything covers it.
async fn picture(name: &str, cx: &mut AsyncWindowContext) {
    // Images are decoded in the background after the first drawing.
    for _ in 0..3 {
        _ = cx.update(|w, cx| w.draw(cx).clear(cx));
        let pause = Duration::from_millis(300);
        cx.background_executor().timer(pause).await;
    }
    let folder = std::env::var("KIVARION_SMOKE_PICTURES").unwrap_or_default();
    let path = std::path::Path::new(&folder).join(format!("{name}.png"));
    let saved = cx.update(|w, cx| {
        w.draw(cx).clear(cx);
        text(w.render_to_image())?
            .save(path)
            .map_err(|e| e.to_string())
    });
    println!("smoke: {name} {saved:?}");
}

fn text<T, E: std::fmt::Display>(result: Result<T, E>) -> Result<T, String> {
    result.map_err(|error| error.to_string())
}

pub fn start(desk: &Entity<Desk>, w: &mut Window, cx: &mut App) {
    let password = std::env::var("KIVARION_SMOKE_PASSWORD").unwrap_or_default();
    let desk = desk.clone();
    w.spawn(cx, async move |cx| {
        frame(cx).await;
        let begun = Instant::now();
        _ = desk.update_in(cx, |d, w, cx| {
            d.password
                .update(cx, |input, cx| input.set_value(password, w, cx));
            d.unlock(w, cx);
        });
        let rows = loop {
            cx.background_executor()
                .timer(Duration::from_millis(5))
                .await;
            let state = desk.read_with(cx, |d, _| {
                let ready = d.browser.as_ref().filter(|b| !b.loading);
                (ready.map(|b| b.rows.len()), d.error.clone())
            });
            match state {
                (Some(rows), _) => break rows,
                (_, Some(error)) => {
                    println!("smoke: {error}");
                    std::process::exit(1);
                }
                _ if begun.elapsed() > Duration::from_secs(30) => {
                    println!("smoke: no answer");
                    std::process::exit(1);
                }
                _ => {}
            }
        };
        println!("smoke: {rows} rows after {:?}", begun.elapsed());
        #[cfg(target_os = "macos")]
        if std::env::var_os("KIVARION_SMOKE_SLEEP").is_some() {
            sleep(&desk, cx).await;
            _ = cx.update(|_, cx| cx.quit());
            return;
        }
        #[cfg(target_os = "macos")]
        if std::env::var_os("KIVARION_SMOKE_WINDOW").is_some() {
            window(&desk, cx).await;
            _ = cx.update(|_, cx| cx.quit());
            return;
        }
        if let Ok(title) = std::env::var("KIVARION_SMOKE_SHOW") {
            _ = desk.update_in(cx, |d, w, cx| {
                let dark = std::env::var_os("KIVARION_SMOKE_DARK").is_some();
                let mode = if dark { Mode::Dark } else { Mode::Light };
                d.set_option(w, cx, |v| v.mode = mode);
                if let Some(b) = &mut d.browser {
                    let row = b.rows.iter().find(|r| r.title == title);
                    let id = row.map(|r| r.id.clone());
                    b.show(id);
                }
                cx.notify();
            });
            picture("shown", cx).await;
            // The first entry goes to the group on the fourth line and back.
            let send = |event: PlatformInput, cx: &mut AsyncWindowContext| {
                _ = cx.update(|w, cx| _ = w.dispatch_event(event, cx));
            };
            let (from, to) = (point(px(300.), px(110.)), point(px(90.), px(152.)));
            let down = MouseDownEvent {
                position: from,
                click_count: 1,
                ..Default::default()
            };
            send(PlatformInput::MouseDown(down), cx);
            for position in [from + point(px(8.), px(8.)), to] {
                let step = MouseMoveEvent {
                    position,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                };
                send(PlatformInput::MouseMove(step), cx);
            }
            picture("dragged", cx).await;
            let up = MouseUpEvent {
                position: to,
                click_count: 1,
                ..Default::default()
            };
            send(PlatformInput::MouseUp(up), cx);
            picture("moved", cx).await;
            _ = desk.update_in(cx, |d, w, cx| d.undo_move(w, cx));
            let right = MouseDownEvent {
                button: MouseButton::Right,
                position: to,
                click_count: 1,
                ..Default::default()
            };
            send(PlatformInput::MouseDown(right), cx);
            picture("commands", cx).await;
            _ = cx.update(|w, cx| w.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx));
            _ = desk.update_in(cx, |d, w, cx| {
                d.edit_entry(w, cx);
                d.toggle_generator(cx);
            });
            picture("edited", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                if let Some(Text::Line(line)) = d.editor().and_then(|e| e.input("Password")) {
                    // Only the field changes, not the draft.
                    line.update(cx, |line, cx| {
                        line.set_value("K$X4mJ^7!L]c<_Zo?aP0Ilh", w, cx);
                        line.set_masked(false, w, cx);
                    });
                    cx.notify();
                }
            });
            picture("typed", cx).await;
            _ = desk.update_in(cx, |d, w, cx| d.settle(w, cx, |_, _, _| {}));
            _ = desk.update_in(cx, |d, w, cx| {
                let Some(browser) = &mut d.browser else {
                    return;
                };
                let icon = include_bytes!("../assets/icon.png").to_vec();
                let pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
                    2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
                    3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]>>endobj\n\
                    trailer<</Root 1 0 R>>\n%%EOF"
                    .to_vec();
                let id = browser.entry.clone().unwrap_or_default();
                for (name, data) in [("photo.png", icon), ("page.pdf", pdf)] {
                    _ = browser.session.add_attachment(&id, name, data);
                }
                browser.show(Some(id));
                w.refresh();
                cx.notify();
            });
            let files = desk.read_with(cx, |d, _| {
                let detail = d.browser.as_ref().and_then(|b| b.detail.as_ref());
                let files = detail.map_or(&[][..], |d| &d.attachments);
                files.iter().map(|f| f.name.clone()).collect::<Vec<_>>()
            });
            for file in files {
                _ = desk.update_in(cx, |d, w, cx| d.view_file(file.clone(), w, cx));
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let quick = desk.read_with(cx, |d, _| {
                    let preview = d.browser.as_ref()?.preview.as_ref()?;
                    Some((preview.visible(), preview.file.clone()))
                });
                if let Some((visible, path)) = quick {
                    println!("smoke: quick look {visible}, file {}", path.exists());
                    _ = desk.update(cx, |d, _| d.browser.as_mut().map(|b| b.preview = None));
                    println!("smoke: file left {}", path.exists());
                } else {
                    picture(&format!("view {file}"), cx).await;
                }
                _ = desk.update_in(cx, |d, w, cx| d.close_panel(w, cx));
            }
            _ = desk.update_in(cx, |d, w, cx| {
                d.settle(w, cx, |_, _, _| {});
                d.set_option(w, cx, |v| v.site_icons = true);
                d.open_icons(w, cx);
            });
            picture("icons", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.set_icon(kivarion_core::IconChoice::Standard(19), w, cx);
            });
            picture("changed", cx).await;
            _ = desk.update_in(cx, |d, w, cx| d.open_history(w, cx));
            picture("history", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.close_panel(w, cx);
                d.open_restore(w, cx);
            });
            picture("restore", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.close_panel(w, cx);
                d.open_key(w, cx);
            });
            picture("key", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.close_panel(w, cx);
                d.open_settings(w, cx);
            });
            picture("settings", cx).await;
            let wheel = |lines: f32| ScrollEvent {
                position: point(px(560.), px(360.)),
                delta: ScrollDelta::Lines(point(0., lines)),
                ..Default::default()
            };
            send(PlatformInput::Scroll(wheel(-100.)), cx);
            picture("settings end", cx).await;
            send(PlatformInput::Scroll(wheel(100.)), cx);
            _ = desk.update_in(cx, |d, w, cx| d.show_licenses(w, cx));
            picture("licenses", cx).await;
            _ = desk.update_in(cx, |d, w, cx| d.close_settings(w, cx));
            for accent in crate::look::Accent::ALL {
                _ = desk.update_in(cx, |d, w, cx| d.set_option(w, cx, |v| v.accent = accent));
                picture(accent.name(), cx).await;
            }
            _ = desk.update_in(cx, |d, w, cx| {
                d.set_option(w, cx, |v| v.font_size = 20);
                d.close_settings(w, cx);
            });
            picture("largest", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.close_panel(w, cx);
                d.request_lock(w, cx);
            });
            desk.update(cx, |d, cx| {
                // As on a computer with Touch ID.
                d.touch_ready = true;
                d.want_touch(true, cx);
                if let Some(file) = d.file.clone() {
                    _ = d.settings.change(|v| v.bind(&file, |b| b.touch_id = true));
                }
            });
            picture("locked", cx).await;
            _ = desk.update_in(cx, |d, w, cx| d.begin_database(w, cx));
            picture("new", cx).await;
            _ = cx.update(|_, cx| cx.quit());
            return;
        }
        let mut work = Vec::new();
        for step in 0..200 {
            let key = if step < 150 { "down" } else { "pagedown" };
            let event = KeyDownEvent {
                keystroke: Keystroke::parse(key).expect("a key"),
                is_held: false,
                prefer_character_input: false,
            };
            _ = desk.update_in(cx, |d, w, cx| d.entry_key(&event, w, cx));
            let started = Instant::now();
            _ = cx.update(|w, cx| w.draw(cx).clear(cx));
            work.push(started.elapsed());
            frame(cx).await;
        }
        work.sort();
        println!(
            "smoke: draw median {:?}, 95% {:?}, worst {:?}",
            work[100], work[190], work[199]
        );
        cx.background_executor().timer(Duration::from_secs(4)).await;
        // The editor, then a question over it.
        _ = desk.update_in(cx, |d, w, cx| {
            d.edit_entry(w, cx);
            if d.prompt.is_some() {
                d.answer(0, w, cx);
            }
        });
        println!("smoke: editor");
        cx.background_executor().timer(Duration::from_secs(4)).await;
        _ = desk.update_in(cx, |d, w, cx| d.name_group(None, w, cx));
        println!("smoke: question");
        cx.background_executor().timer(Duration::from_secs(4)).await;
        _ = cx.update(|_, cx| cx.quit());
    })
    .detach();
}
