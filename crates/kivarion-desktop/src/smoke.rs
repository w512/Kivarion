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
    rx.await;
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
        _ = cx.update(|_, cx| cx.quit());
    })
    .detach();
}
