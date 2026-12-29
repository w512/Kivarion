//! The settings window, open over a database or before one is unlocked.
use crate::{
    desk::Desk,
    look::{self, Accent, Appearance},
    quick,
    settings::Values,
    update,
};
use gpui::*;
use gpui_component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use std::time::Duration;

const SIZES: [(u32, &str); 5] = [
    (12, "Small"),
    (14, "Standard"),
    (16, "Large"),
    (18, "Larger"),
    (20, "Largest"),
];
const IDLE: [(u32, &str); 8] = [
    (0, "Never"),
    (1, "1 minute"),
    (5, "5 minutes"),
    (10, "10 minutes"),
    (15, "15 minutes"),
    (30, "30 minutes"),
    (60, "1 hour"),
    (240, "4 hours"),
];
const CLEAR: [(u32, &str); 6] = [
    (0, "Never"),
    (10, "10 seconds"),
    (30, "30 seconds"),
    (60, "1 minute"),
    (120, "2 minutes"),
    (300, "5 minutes"),
];
const BACKUPS: [(u32, &str); 6] = [
    (1, "1 backup"),
    (2, "2 backups"),
    (3, "3 backups"),
    (5, "5 backups"),
    (10, "10 backups"),
    (20, "20 backups"),
];

type Set<T> = fn(&mut Values, T);

fn row(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    h_flex()
        .gap_4()
        .min_h(rems(2.25))
        .child(div().flex_1().child(label))
        .child(control)
}

fn header(text: &'static str) -> impl IntoElement {
    div().pt_3().pb_1().font_semibold().child(text)
}

fn note(text: &'static str, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Desk {
    /// Keeps a choice and puts it to work at once.
    pub fn set_option(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Values),
    ) {
        let look = self.settings.values().appearance();
        if self.settings.change(change).is_err() {
            self.error = Some("The setting could not be saved for the next start.".into());
        }
        let values = self.settings.values();
        if values.appearance() != look {
            look::apply(&values.appearance(), w, cx);
        }
        if let Some(browser) = &self.browser {
            browser.session.set_backup_depth(values.backups());
        }
        cx.notify();
    }

    pub fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let blocked = self.prompt.is_some() || self.covered || self.opening.is_some();
        if blocked || (self.browser.is_some() && !self.free()) {
            return;
        }
        self.options = true;
        self.outcome = None;
        self.panel_focus.focus(w, cx);
        cx.notify();
    }

    pub fn close_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.licenses.take().is_some() {
            self.panel_focus.focus(w, cx);
            return cx.notify();
        }
        self.options = false;
        match (&self.browser, &self.fresh) {
            (Some(browser), _) => browser.focus.focus(w, cx),
            (None, Some(_)) => self.focus.focus(w, cx),
            (None, None) => self.password.update(cx, |input, cx| input.focus(w, cx)),
        }
        cx.notify();
    }

    /// A lock on the way to another app. A file dialog of ours takes the
    /// focus too, so the window looks again once it is closed.
    pub fn focus_lost(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let open = self.browser.is_some() || self.opening.is_some();
        if open && self.settings.values().lock_on_focus_loss && self.dialogs == 0 {
            // A window of Sparkle is not another app, but one may follow it.
            if cfg!(target_os = "macos") && !cfg!(test) && quick::in_front() {
                return self.look_again(w, cx);
            }
            self.clear_later(cx);
            let reason = "The database was locked when you switched to another app.";
            self.lock_keeping_copied(reason, w, cx);
        }
    }

    pub fn dialog_opened(&mut self) {
        self.dialogs += 1;
    }

    pub fn dialog_closed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dialogs = self.dialogs.saturating_sub(1);
        self.look_again(w, cx);
    }

    fn look_again(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |desk, cx| {
            // The window needs a moment to get the focus back.
            let pause = Duration::from_secs(1);
            cx.background_executor().timer(pause).await;
            _ = desk.update_in(cx, |desk, w, cx| {
                if !w.is_window_active() {
                    desk.focus_lost(w, cx);
                }
            });
        })
        .detach();
    }

    fn choice(
        &self,
        id: &'static str,
        now: u32,
        all: &'static [(u32, &'static str)],
        set: Set<u32>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let desk = cx.entity().downgrade();
        let label = all.iter().find(|(value, _)| *value == now);
        Button::new(id)
            .label(label.map_or_else(|| now.to_string(), |(_, name)| (*name).to_owned()))
            .icon(IconName::ChevronDown)
            .small()
            .dropdown_menu(move |menu, _, _| {
                all.iter().fold(menu, |menu, (value, name)| {
                    let (desk, value) = (desk.clone(), *value);
                    menu.item(PopupMenuItem::new(*name).checked(value == now).on_click(
                        move |_, w, cx| {
                            _ = desk.update(cx, |d, cx| d.set_option(w, cx, |v| set(v, value)));
                        },
                    ))
                })
            })
    }

    fn toggle(
        id: &'static str,
        label: &'static str,
        on: bool,
        set: Set<bool>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().py_1p5().child(
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_change(cx.listener(move |d, on: &bool, w, cx| {
                    let on = *on;
                    d.set_option(w, cx, |values| set(values, on));
                })),
        )
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let section = v_flex().child(header("Updates"));
        let button = |id: &'static str, label: &'static str| {
            let button = Button::new(id).label(label).small();
            div()
                .py_1()
                .child(h_flex().child(button.on_click(cx.listener(
                    |d, _, _, cx| match &d.updater {
                        Some(updater) => updater.check(),
                        None => cx.open_url(update::RELEASES),
                    },
                ))))
        };
        if let Some(updater) = &self.updater {
            let toggle = Checkbox::new("updates")
                .label("Look for new versions every day")
                .checked(updater.automatic())
                .on_change(cx.listener(|d, on: &bool, _, cx| {
                    if let Some(updater) = &d.updater {
                        updater.set_automatic(*on);
                    }
                    cx.notify();
                }));
            return Some(
                section
                    .child(div().py_1p5().child(toggle))
                    .child(note("Asks GitHub for the list of versions.", cx))
                    .child(button("check", "Check Now")),
            );
        }
        // On macOS this is a build without the updater.
        (!cfg!(target_os = "macos"))
            .then(|| section.child(button("releases", "Open Releases Page")))
    }

    pub fn render_settings(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.options {
            return None;
        }
        let values = self.settings.values();
        let modes = Appearance::MODES.into_iter().enumerate();
        let modes = modes.map(|(i, (mode, name))| {
            Button::new(("mode", i))
                .label(name)
                .small()
                .selected(values.mode == mode)
                .on_click(cx.listener(move |d, _, w, cx| d.set_option(w, cx, |v| v.mode = mode)))
        });
        let modes: Vec<_> = modes.collect();
        let (ring, dark) = (cx.theme().foreground, cx.theme().is_dark());
        let accents = Accent::ALL.into_iter().enumerate().map(|(i, accent)| {
            let chosen = values.accent == accent;
            div()
                .id(("accent", i))
                .role(Role::RadioButton)
                .aria_label(accent.name())
                .aria_selected(chosen)
                .flex()
                .items_center()
                .justify_center()
                .size(rems(1.75))
                .rounded_full()
                .border_2()
                .border_color(if chosen { ring } else { transparent_black() })
                .child(div().size(rems(1.2)).rounded_full().bg(accent.color(dark)))
                .tooltip(move |w, cx| Tooltip::new(accent.name()).build(w, cx))
                .on_click(cx.listener(move |d, _, w, cx| {
                    d.set_option(w, cx, |v| v.accent = accent);
                }))
        });
        let accents: Vec<_> = accents.collect();
        let body = v_flex()
            .id("settings")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pr_3()
            .child(header("Appearance"))
            .child(row("Theme", h_flex().gap_1().children(modes)))
            .child(row("Accent color", h_flex().gap_1().children(accents)))
            .child(row(
                "Text size",
                self.choice(
                    "size",
                    values.text_size(),
                    &SIZES,
                    |v, n| v.font_size = n,
                    cx,
                ),
            ))
            .child(Self::toggle(
                "counts",
                "Show the number of entries beside groups",
                values.counts,
                |v, on| v.counts = on,
                cx,
            ))
            .child(Self::toggle(
                "wide",
                "Use the full width for entry details",
                values.wide,
                |v, on| v.wide = on,
                cx,
            ))
            .children(cfg!(target_os = "macos").then(|| {
                let toggle = Self::toggle(
                    "keep-running",
                    "Keep the database open when the window is closed",
                    values.keep_running,
                    |v, on| v.keep_running = on,
                    cx,
                );
                v_flex().child(header("Window")).child(toggle).child(note(
                    "A click on the Dock icon brings the window back. Otherwise closing it \
                         quits Kivarion.",
                    cx,
                ))
            }))
            .child(header("Security"))
            .child(row(
                "Lock after inactivity",
                self.choice(
                    "idle",
                    values.auto_lock(),
                    &IDLE,
                    |v, n| v.auto_lock_minutes = n,
                    cx,
                ),
            ))
            .child(row(
                "Clear copied passwords after",
                self.choice(
                    "clear",
                    values.clipboard(),
                    &CLEAR,
                    |v, n| v.clipboard_seconds = n,
                    cx,
                ),
            ))
            .child(Self::toggle(
                "system-lock",
                "Lock when the computer sleeps or its screen is locked",
                values.lock_on_system_lock,
                |v, on| v.lock_on_system_lock = on,
                cx,
            ))
            .child(Self::toggle(
                "focus-lock",
                "Lock when switching to another app",
                values.lock_on_focus_loss,
                |v, on| v.lock_on_focus_loss = on,
                cx,
            ))
            .child(header("Databases"))
            .child(row(
                "Backups to keep",
                self.choice(
                    "backups",
                    values.backups(),
                    &BACKUPS,
                    |v, n| v.backup_depth = n,
                    cx,
                ),
            ))
            .child(note(
                "With a smaller number the next save removes the older backups.",
                cx,
            ))
            .child(Self::toggle(
                "last",
                "Offer the last database at start",
                values.reopen,
                |v, on| {
                    v.reopen = on;
                    if !on {
                        v.last_database = None;
                    }
                },
                cx,
            ))
            .child(Self::toggle(
                "groups",
                "Remember collapsed groups",
                values.remember_groups,
                Values::set_remember_groups,
                cx,
            ))
            .child(Self::toggle(
                "keys",
                "Remember where key files are",
                values.remember_keys,
                Values::set_remember_keys,
                cx,
            ))
            .child(header("Network"))
            .child(Self::toggle(
                "site-icons",
                "Offer to download site icons",
                values.site_icons,
                |v, on| (v.site_icons, v.site_direct) = (on, on),
                cx,
            ))
            .child(note(
                "On request the domain of the entry is sent to icon.horse, so that service \
                 learns which site it is. If it has no icon, Kivarion asks the site itself, \
                 which sees the address of your computer.",
                cx,
            ))
            .children(self.render_updates(cx))
            .child(header("Saved data"))
            .child(note(
                "Kivarion remembers paths of databases and key files on this computer, never \
                 passwords. Passwords for Touch ID are in the keychain.",
                cx,
            ))
            .child(
                h_flex()
                    .py_2()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("import")
                            .label("Import from Kivarion 1.8")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.import_legacy(w, cx))),
                    )
                    .child(
                        Button::new("forget")
                            .label("Forget Databases…")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.ask_forget(false, w, cx))),
                    )
                    .child(
                        Button::new("reset")
                            .label("Reset All…")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.ask_forget(true, w, cx))),
                    ),
            )
            .children(
                self.outcome
                    .clone()
                    .map(|text| div().id("outcome").role(Role::Status).text_sm().child(text)),
            )
            .child(header("About"))
            .child(row(
                concat!("Kivarion ", env!("CARGO_PKG_VERSION")),
                Button::new("licenses")
                    .label("Open Source Licenses…")
                    .small()
                    .on_click(cx.listener(|d, _, w, cx| d.show_licenses(w, cx))),
            ))
            .child(note(
                "Free software under the GNU General Public License, version 3, without any \
                 warranty.",
                cx,
            ));
        let done = h_flex().pt_2().child(div().flex_1()).child(
            Button::new("close-settings")
                .label("Done")
                .primary()
                .on_click(cx.listener(|d, _, w, cx| d.close_settings(w, cx))),
        );
        let (title, body) = match &self.licenses {
            Some(shown) => ("Open Source Licenses", self.render_licenses(shown, cx)),
            None => ("Settings", body.into_any_element()),
        };
        Some(
            self.sheet(title.into(), "", body, done, cx)
                .on_key_down(cx.listener(|d, event: &KeyDownEvent, w, cx| {
                    if d.license_key(&event.keystroke.key, w, cx) {
                        cx.stop_propagation();
                    } else if event.keystroke.key == "escape" {
                        d.close_settings(w, cx);
                        cx.stop_propagation();
                    }
                })),
        )
    }
}
