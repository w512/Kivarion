//! New versions. In the packaged app for macOS Sparkle looks for them, asks
//! and installs; it is in the bundle only and loaded at run time. An update
//! goes the same way as Quit, so it cannot pass the write queue.
//!
//! Elsewhere Kivarion only asks GitHub for the number of the newest version
//! and tells about it. The person downloads it.
use crate::{desk::Desk, site, sparkle::Install};
use futures::{StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui::*;
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use std::{sync::Arc, time::Duration};

pub const RELEASES: &str = "https://github.com/w512/Kivarion/releases";

const LATEST: &str = "https://github.com/w512/Kivarion/releases/latest";
const DAY: i64 = 24 * 60 * 60 * 1000;
/// Between looks at the clock. Tests would wait for every other timer too.
pub const PAUSE: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 * 60 });

pub type Version = (u32, u32, u32);
/// Replaced in tests.
pub type Latest = Arc<dyn Fn() -> Option<Version> + Send + Sync>;

fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|part| {
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        part.parse().ok().filter(|_| digits)
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The version in an address like `…/releases/tag/v2.0.1`.
fn tagged(address: &str) -> Option<Version> {
    let (_, tag) = address.strip_prefix(RELEASES)?.split_once("/tag/v")?;
    version(tag)
}

fn current() -> Version {
    version(env!("CARGO_PKG_VERSION")).expect("a version of three numbers")
}

/// Blocks for a few seconds at most. The page of the newest release is not
/// loaded, its address has the number.
pub fn latest() -> Option<Version> {
    tagged(&site::redirect(LATEST)?)
}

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
        if self.updater.is_none() {
            cx.spawn_in(w, async move |desk, cx| {
                while desk.update(cx, |desk, cx| desk.look_daily(cx)).is_ok() {
                    cx.background_executor().timer(PAUSE).await;
                }
            })
            .detach();
        }
    }

    pub fn look_daily(&mut self, cx: &mut Context<Self>) {
        let values = self.settings.values();
        let since = chrono::Utc::now().timestamp_millis() - values.checked_ms;
        // A clock set back must not stop it for long.
        if values.check_updates && !(0..DAY).contains(&since) {
            self.look(false, cx);
        }
    }

    /// Asks for the newest version. Unless the person asked, a failure is
    /// not worth a word: the next hour brings another try.
    fn look(&mut self, asked: bool, cx: &mut Context<Self>) {
        if asked {
            self.told("Looking for new versions…", cx);
        }
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        let latest = self.latest.clone();
        let work = cx.background_spawn(async move { latest() });
        cx.spawn(async move |desk, cx| {
            let found = work.await;
            _ = desk.update(cx, |desk, cx| {
                desk.looking = false;
                // Turned off meanwhile.
                if !asked && !desk.settings.values().check_updates {
                    return;
                }
                if let Some(found) = found {
                    _ = desk.settings.change(|values| {
                        values.checked_ms = chrono::Utc::now().timestamp_millis();
                        values.newest = Some(found);
                        if asked {
                            values.skipped = None;
                        }
                    });
                }
                if asked {
                    let text = match found {
                        None => "GitHub did not answer. Try again later.".into(),
                        Some(new) if new > current() => {
                            format!("Kivarion {} is available.", spelled(new))
                        }
                        Some(_) => {
                            format!("Kivarion {} is the newest version.", spelled(current()))
                        }
                    };
                    desk.told(text, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_check_updates(&mut self, on: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.set_option(w, cx, |values| {
            values.check_updates = on;
            (values.checked_ms, values.newest) = (0, None);
        });
        self.look_daily(cx);
    }

    /// The version to tell about.
    pub fn newer(&self) -> Option<Version> {
        let values = self.settings.values();
        let newest = values.newest.filter(|new| *new > current())?;
        (self.updater.is_none() && values.skipped != Some(newest)).then_some(newest)
    }

    pub fn skip_version(&mut self, cx: &mut Context<Self>) {
        _ = self
            .settings
            .change(|values| values.skipped = values.newest);
        cx.notify();
    }

    pub fn render_newer(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let version = spelled(self.newer()?);
        Some(
            h_flex()
                .id("newer")
                .debug_selector(|| "newer".into())
                .role(Role::Status)
                .px_3()
                .py_2()
                .gap_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("Kivarion {version} is available.")),
                )
                .child(
                    div().debug_selector(|| "newer-open".into()).child(
                        Button::new("newer-open")
                            .label("Open Download Page")
                            .small()
                            .on_click(|_, _, cx| cx.open_url(LATEST)),
                    ),
                )
                .child(
                    div().debug_selector(|| "newer-skip".into()).child(
                        Button::new("newer-skip")
                            .label("Skip This Version")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|d, _, _, cx| d.skip_version(cx))),
                    ),
                ),
        )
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
        self.ask_kept("Update and Lose", w, cx, |desk, w, cx| {
            desk.leave("Update and Discard", w, cx, |desk, w, cx| {
                desk.lock(w, cx);
                install.go_on();
            });
        });
    }

    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        match &self.updater {
            Some(updater) => updater.check(),
            None => self.look(true, cx),
        }
    }
}

fn spelled((major, minor, patch): Version) -> String {
    format!("{major}.{minor}.{patch}")
}

#[cfg(test)]
mod tests {
    use super::{RELEASES, tagged};

    #[test]
    fn only_a_whole_version_of_ours_is_read() {
        for (rest, expected) in [
            ("/tag/v2.0.1", Some((2, 0, 1))),
            ("/tag/v2.10.0", Some((2, 10, 0))),
            ("/tag/v2.0", None),
            ("/tag/v2.0.1.1", None),
            ("/tag/v2.0.1-beta", None),
            ("/tag/v2.0.+1", None),
            ("/tag/v2.0.99999999999", None),
            ("/tag/last-tauri", None),
            ("", None),
        ] {
            assert_eq!(tagged(&format!("{RELEASES}{rest}")), expected, "{rest}");
        }
        assert_eq!(tagged("https://example.com/releases/tag/v9.0.0"), None);
        assert!((2, 10, 0) > (2, 9, 9));
        super::current();
    }

    #[test]
    #[ignore = "asks GitHub, run by hand"]
    fn the_real_version_arrives() {
        assert!(super::latest().is_some_and(|version| version >= (2, 0, 1)));
    }
}
