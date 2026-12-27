//! New versions. In the packaged app for macOS Sparkle looks for them, asks
//! and installs; it is in the bundle only and loaded at run time. An update
//! goes the same way as Quit, so it cannot pass the write queue.
use crate::{desk::Desk, sparkle::Install};
use futures::{StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui::*;

pub const RELEASES: &str = "https://github.com/w512/Kivarion/releases";

#[cfg(target_os = "macos")]
pub use crate::sparkle::Updater;

/// Other systems have a link to the releases.
#[cfg(not(target_os = "macos"))]
pub struct Updater;

#[cfg(not(target_os = "macos"))]
impl Updater {
    pub fn check(&self) {}
    pub fn automatic(&self) -> bool {
        false
    }
    pub fn set_automatic(&self, _: bool) {}
}

/// Whether there is an updater, for the menu.
pub fn packaged() -> bool {
    #[cfg(target_os = "macos")]
    return !cfg!(test) && crate::sparkle::packaged();
    #[cfg(not(target_os = "macos"))]
    false
}

impl Desk {
    pub fn start_updates(&mut self, w: &Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if packaged() {
            let (tell, asked) = futures::channel::mpsc::unbounded();
            self.updater = Updater::start(tell);
            Self::heed_updates(asked, w, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (w, cx);
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn heed_updates(mut asked: UnboundedReceiver<Install>, w: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |desk, cx| {
            while let Some(install) = asked.next().await {
                if desk
                    .update_in(cx, |desk, w, cx| desk.quit_for_update(install, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn quit_for_update(&mut self, install: Install, w: &mut Window, cx: &mut Context<Self>) {
        let busy = self.covered || self.opening.is_some() || self.touching;
        if busy || self.prompt.is_some() || self.dialogs > 0 {
            self.error = Some(
                "The update was not installed. Close the open dialog, then check for updates \
                 again."
                    .into(),
            );
            return cx.notify();
        }
        self.leave("Update and Discard", w, cx, |desk, w, cx| {
            desk.lock(w, cx);
            install.go_on();
        });
    }

    pub fn check_updates(&mut self) {
        if let Some(updater) = &self.updater {
            updater.check();
        }
    }
}
