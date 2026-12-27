//! The first screen: unlocking a database or making a new one.
use crate::{desk::Desk, generate::typed_meter, look, model::Opened};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as Symbol;
use kivarion_core::Session;
use std::{path::Path, sync::Arc};

/// A database being named, before it exists.
pub struct Fresh {
    pub name: Entity<InputState>,
    pub password: Entity<InputState>,
    pub again: Entity<InputState>,
    _typing: Vec<Subscription>,
}

impl Fresh {
    fn problem(&self, cx: &App) -> Option<&'static str> {
        let (password, again) = (self.password.read(cx).value(), self.again.read(cx).value());
        if self.name.read(cx).value().trim().is_empty() {
            Some("Enter a name for the database.")
        } else if password.is_empty() {
            Some("Enter a master password.")
        } else if password != again {
            Some("Passwords do not match.")
        } else {
            None
        }
    }

    pub fn conceal(&self, w: &mut Window, cx: &mut Context<Desk>) {
        for input in [&self.password, &self.again] {
            input.update(cx, |input, cx| input.set_masked(true, w, cx));
        }
    }

    pub fn typing_secret(&self, w: &Window, cx: &App) -> bool {
        [&self.password, &self.again]
            .iter()
            .any(|input| input.focus_handle(cx).is_focused(w))
    }
}

impl Desk {
    pub fn begin_database(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.leave("Continue and Discard", w, cx, |desk, w, cx| {
            desk.forget_copied(cx);
            desk.select(None, w, cx);
            let line = |value: &'static str, secret, w: &mut Window, cx: &mut App| {
                cx.new(|cx| InputState::new(w, cx).masked(secret).default_value(value))
            };
            let name = line("New Database", false, w, cx);
            let password = line("", true, w, cx);
            let again = line("", true, w, cx);
            let typing = [&name, &password, &again]
                .into_iter()
                .map(|input| {
                    cx.subscribe_in(input, w, |desk, _, event, w, cx| match event {
                        InputEvent::PressEnter { .. } => desk.create_database(w, cx),
                        _ => cx.notify(),
                    })
                })
                .collect();
            password.update(cx, |input, cx| input.focus(w, cx));
            desk.fresh = Some(Fresh {
                name,
                password,
                again,
                _typing: typing,
            });
            cx.notify();
        });
    }

    /// The new database is only in memory until it is saved to a file.
    pub fn create_database(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(fresh) = &self.fresh else { return };
        if let Some(problem) = fresh.problem(cx) {
            self.error = Some(problem.into());
            return cx.notify();
        }
        let name = fresh.name.read(cx).value().trim().to_owned();
        let password = fresh.password.read(cx).value().to_string();
        let session = Arc::new(Session::default());
        let created = session
            .create(name.clone(), password)
            .and_then(|info| Ok((info, session.list_groups()?)));
        match created {
            Ok((info, groups)) => {
                self.fresh = None;
                self.error = None;
                self.new_name = name;
                self.show_browser(session, Opened { info, groups }, w, cx);
            }
            Err(error) => self.error = Some(crate::model::message(error).into()),
        }
        cx.notify();
    }

    fn render_fresh(&self, fresh: &Fresh, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let muted = cx.theme().muted_foreground;
        let password = fresh.password.read(cx).value();
        let again = fresh.again.read(cx).value();
        let differ = !again.is_empty() && password != again;
        let field = |label: &'static str, input: Input| {
            v_flex()
                .gap_1()
                .child(div().text_sm().text_color(muted).child(label))
                .child(input.aria_label(label))
                .into_any_element()
        };
        let mut rows = vec![
            field("Name", Input::new(&fresh.name)),
            field("Master password", Input::new(&fresh.password).mask_toggle()),
        ];
        rows.extend(typed_meter("strength", &password, cx).map(IntoElement::into_any_element));
        rows.push(field("Repeat the password", Input::new(&fresh.again)));
        if differ {
            rows.push(
                div()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child("Passwords do not match.")
                    .into_any_element(),
            );
        }
        let ready = fresh.problem(cx).is_none();
        rows.push(
            h_flex()
                .pt_1()
                .gap_2()
                .child(
                    Button::new("no-database")
                        .label("Cancel")
                        .flex_1()
                        .on_click(cx.listener(|d, _, w, cx| d.select(None, w, cx))),
                )
                .child(
                    Button::new("create")
                        .label("Create")
                        .primary()
                        .flex_1()
                        .disabled(!ready)
                        .on_click(cx.listener(|d, _, w, cx| d.create_database(w, cx))),
                )
                .into_any_element(),
        );
        rows
    }

    fn render_file(&self, file: &Path, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let busy = self.opening.is_some() || self.touching;
        let (muted, accent) = (cx.theme().muted_foreground, cx.theme().link);
        let (back, border) = (cx.theme().muted, cx.theme().border);
        let name = |path: &Path| {
            let name = path.file_name().unwrap_or_default();
            name.to_string_lossy().into_owned()
        };
        let row = || {
            h_flex()
                .gap_2()
                .pl_3()
                .pr_1()
                .h_9()
                .rounded_lg()
                .border_1()
                .border_color(border)
        };
        let mut rows = vec![
            row()
                .bg(back)
                .child(look::symbol(Symbol::Database).small().text_color(accent))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_medium()
                        .child(name(file)),
                )
                .child(
                    Button::new("change")
                        .label("Change…")
                        .ghost()
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(|d, _, w, cx| d.choose(false, w, cx))),
                )
                .into_any_element(),
            Input::new(&self.password)
                .aria_label("Master password")
                .mask_toggle()
                .disabled(busy)
                .into_any_element(),
            row()
                .child(look::symbol(Symbol::KeyRound).small().text_color(muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(self.key.is_none(), |text| text.text_color(muted))
                        .child(self.key.as_deref().map_or("No key file".into(), name)),
                )
                .child(if self.key.is_some() {
                    Button::new("no-key")
                        .icon(IconName::Close)
                        .tooltip("Remove key file")
                        .ghost()
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.key = None;
                            cx.notify();
                        }))
                } else {
                    Button::new("key")
                        .label("Choose…")
                        .ghost()
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(|d, _, w, cx| d.choose(true, w, cx)))
                })
                .into_any_element(),
        ];
        if self.touch_ready {
            rows.push(
                Checkbox::new("touch")
                    .label("Unlock with Touch ID")
                    .checked(self.touch_id)
                    .disabled(busy)
                    .on_change(cx.listener(|d, on: &bool, _, cx| d.want_touch(*on, cx)))
                    .into_any_element(),
            );
        }
        rows
    }

    pub fn render_start(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.opening.is_some() || self.touching;
        let kept = self.file.as_deref().filter(|_| self.touch_id);
        let kept = kept.is_some_and(|file| self.settings.values().bond(file).touch_id);
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (side, back, border) = (theme.sidebar, theme.background, theme.border);
        let hint = match (&self.fresh, &self.file) {
            (Some(_), _) => "Create a new database",
            (None, Some(_)) => "Unlock your database",
            (None, None) => "Open a KeePass database",
        };
        let rows = match (&self.fresh, &self.file) {
            (Some(fresh), _) => self.render_fresh(fresh, cx),
            (None, Some(file)) => self.render_file(file, cx),
            (None, None) => vec![],
        };
        let card = v_flex()
            .w(rems(27.))
            .p_8()
            .gap_3()
            .rounded_2xl()
            .border_1()
            .border_color(border)
            .bg(back)
            .shadow_lg()
            .child(
                v_flex()
                    .items_center()
                    .pb_3()
                    .child(img(look::app_icon()).size(rems(5.5)))
                    .child(div().text_2xl().font_semibold().child("Kivarion"))
                    .child(div().text_color(muted).child(hint)),
            )
            .children(self.render_notice(cx))
            .children(rows)
            .when_some(self.error.clone(), |card, error| {
                card.child(div().text_sm().text_color(danger).child(error))
            })
            .when(self.fresh.is_none(), |card| {
                card.child(if busy {
                    Button::new("cancel")
                        .label("Cancel")
                        .loading(true)
                        .on_click(cx.listener(|d, _, w, cx| d.lock(w, cx)))
                } else if self.file.is_some() {
                    Button::new("unlock")
                        .label("Unlock")
                        .primary()
                        .on_click(cx.listener(|d, _, w, cx| d.unlock(w, cx)))
                } else {
                    Button::new("open")
                        .label("Open Database…")
                        .primary()
                        .on_click(cx.listener(|d, _, w, cx| d.choose(false, w, cx)))
                })
                .when(kept && !busy, |card| {
                    card.child(
                        Button::new("use-touch")
                            .label("Use Touch ID")
                            .on_click(cx.listener(|d, _, w, cx| d.unlock_with_touch(w, cx))),
                    )
                })
                .when(!busy, |card| {
                    card.child(
                        h_flex()
                            .justify_center()
                            .gap_2()
                            .child(
                                Button::new("new-database")
                                    .label("New Database…")
                                    .ghost()
                                    .on_click(cx.listener(|d, _, w, cx| {
                                        d.begin_database(w, cx);
                                    })),
                            )
                            .child(Button::new("settings").label("Settings…").ghost().on_click(
                                cx.listener(|d, _, w, cx| {
                                    d.open_settings(w, cx);
                                }),
                            )),
                    )
                })
            })
            .child(
                div()
                    .pt_1()
                    .text_xs()
                    .text_center()
                    .text_color(muted)
                    .child("Preview version. Use it with a copy of your database."),
            );
        // Large text or a small window: the card scrolls from its top.
        div()
            .id("start")
            .size_full()
            .overflow_y_scroll()
            .bg(side)
            .child(
                v_flex()
                    .min_h_full()
                    .flex_shrink_0()
                    .py_4()
                    .items_center()
                    .justify_center()
                    .child(card),
            )
    }
}
