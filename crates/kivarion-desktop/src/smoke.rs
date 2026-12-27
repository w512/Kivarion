//! Opens a disposable database in a real window, walks through it and prints
//! how long that took. Never takes the focus.
//!
//!     KIVARION_SMOKE_PASSWORD=123 kivarion-desktop copy.kdbx
use crate::desk::Desk;
use gpui::*;
use std::time::{Duration, Instant};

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
        if let Ok(title) = std::env::var("KIVARION_SMOKE_SHOW") {
            _ = desk.update_in(cx, |d, w, cx| {
                if std::env::var_os("KIVARION_SMOKE_DARK").is_some() {
                    gpui_component::Theme::change(gpui_component::ThemeMode::Dark, Some(w), cx);
                } else {
                    gpui_component::Theme::change(gpui_component::ThemeMode::Light, Some(w), cx);
                }
                if let Some(b) = &mut d.browser {
                    let row = b.rows.iter().find(|r| r.title == title);
                    let id = row.map(|r| r.id.clone());
                    b.show(id);
                }
                cx.notify();
            });
            picture("shown", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.edit_entry(w, cx);
                d.toggle_generator(cx);
            });
            picture("edited", cx).await;
            _ = desk.update_in(cx, |d, w, cx| {
                d.settle(w, cx, |_, _, _| {});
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
                d.request_lock(w, cx);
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
        _ = desk.update_in(cx, |d, w, cx| d.name_group(false, w, cx));
        println!("smoke: question");
        cx.background_executor().timer(Duration::from_secs(4)).await;
        _ = cx.update(|_, cx| cx.quit());
    })
    .detach();
}
