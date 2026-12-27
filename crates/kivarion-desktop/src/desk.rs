//! The window: choosing and unlocking a database, locking it, the clipboard.
use crate::{Find, Lock, OpenFile, browser::Browser, model, secure::SecureInput};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _, Theme, TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use kivarion_core::Session;
use std::{
    hash::{BuildHasher as _, RandomState},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

const CLEAR_AFTER: Duration = Duration::from_secs(30);

pub struct Desk {
    pub focus: FocusHandle,
    pub file: Option<PathBuf>,
    pub key: Option<PathBuf>,
    pub password: Entity<InputState>,
    typing: Subscription,
    /// The attempt under way. Dropping it makes a late answer worthless.
    pub opening: Option<Arc<Session>>,
    pub browser: Option<Browser>,
    pub error: Option<SharedString>,
    pub secure: SecureInput,
    hasher: RandomState,
    /// Hash of a secret this window put on the clipboard.
    copied: Option<u64>,
    clearing: Option<Task<()>>,
}

impl Desk {
    pub fn new(file: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let (password, typing) = Self::field(w, cx);
        cx.observe_window_appearance(w, |_, w, cx| {
            Theme::sync_system_appearance(Some(w), cx);
        })
        .detach();
        // What is shown on request is hidden once another app comes forward.
        cx.observe_window_activation(w, |desk, w, cx| {
            if !w.is_window_active() {
                desk.conceal(w, cx);
            }
            cx.notify();
        })
        .detach();
        cx.on_app_quit(|desk, cx| {
            desk.forget_copied(cx);
            desk.close();
            async {}
        })
        .detach();
        Theme::sync_system_appearance(Some(w), cx);
        let mut desk = Self {
            focus: cx.focus_handle(),
            file: None,
            key: None,
            password,
            typing,
            opening: None,
            browser: None,
            error: None,
            secure: SecureInput::default(),
            hasher: RandomState::new(),
            copied: None,
            clearing: None,
        };
        if file.is_some() {
            desk.select(file, w, cx);
        } else {
            desk.focus.focus(w, cx);
        }
        desk
    }

    /// A new field for every attempt: text and undo of the old one go with it.
    fn field(w: &mut Window, cx: &mut Context<Self>) -> (Entity<InputState>, Subscription) {
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .masked(true)
                .placeholder("Master password")
        });
        let typing = cx.subscribe_in(&input, w, |desk, _, event, w, cx| match event {
            InputEvent::PressEnter { .. } => desk.unlock(w, cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        });
        (input, typing)
    }

    fn renew(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        (self.password, self.typing) = Self::field(w, cx);
    }

    fn close(&mut self) {
        if let Some(session) = self.opening.take() {
            session.lock();
        }
        if let Some(browser) = self.browser.take() {
            browser.session.lock();
        }
    }

    pub fn conceal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser {
            browser.revealed = None;
        }
        self.password
            .update(cx, |input, cx| input.set_masked(true, w, cx));
        cx.notify();
    }

    pub fn select(&mut self, file: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        self.close();
        self.renew(w, cx);
        self.file = file;
        self.key = None;
        self.error = None;
        self.password.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub fn lock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_copied(cx);
        let file = self.file.take();
        self.select(file, w, cx);
    }

    fn choose(&mut self, key: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if key { "Choose Key File" } else { "Open" }.into()),
        });
        cx.spawn_in(w, async move |desk, cx| {
            let chosen = answer.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                let path = match chosen {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    Ok(Ok(None)) | Err(_) => None,
                    Ok(Err(_)) => {
                        desk.error = Some("The system file dialog is not available.".into());
                        cx.notify();
                        None
                    }
                };
                // An unlock may have started while the dialog was open.
                let Some(path) = path.filter(|_| desk.opening.is_none()) else {
                    return;
                };
                if !key {
                    desk.select(Some(path), w, cx);
                } else if desk.browser.is_none() {
                    desk.key = Some(path);
                    desk.error = None;
                    desk.password.update(cx, |input, cx| input.focus(w, cx));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn unlock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone() else {
            return;
        };
        if self.opening.is_some() || self.browser.is_some() {
            return;
        }
        let password = self.password.read(cx).value();
        if password.is_empty() && self.key.is_none() {
            self.error = Some("Enter a password or choose a key file.".into());
            cx.notify();
            return;
        }
        let password = (!password.is_empty()).then(|| password.to_string());
        let key = self.key.clone();
        let session = Arc::new(Session::default());
        self.opening = Some(session.clone());
        self.error = None;
        self.conceal(w, cx);
        let work = cx.background_spawn({
            let session = session.clone();
            async move { model::open(&session, &file, password, key) }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            let answered = desk.update_in(cx, |desk, w, cx| {
                if !desk
                    .opening
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(s, &session))
                {
                    session.lock();
                    return;
                }
                desk.opening = None;
                match result {
                    Ok(opened) => {
                        desk.renew(w, cx);
                        desk.key = None;
                        let mut browser = Browser::new(session.clone(), opened, w, cx);
                        browser.focus.focus(w, cx);
                        browser.refresh(w, cx);
                        desk.browser = Some(browser);
                    }
                    Err(error) => {
                        session.lock();
                        desk.error = Some(model::message(error).into());
                        desk.password.update(cx, |input, cx| input.focus(w, cx));
                    }
                }
                cx.notify();
            });
            if answered.is_err() {
                session.lock();
            }
        })
        .detach();
        cx.notify();
    }

    pub fn copy(&mut self, text: String, secret: bool, cx: &mut Context<Self>) {
        self.copied = secret.then(|| self.hasher.hash_one(&text));
        self.clearing = secret.then(|| {
            cx.spawn(async move |desk, cx| {
                cx.background_executor().timer(CLEAR_AFTER).await;
                _ = desk.update(cx, |desk, cx| desk.forget_copied(cx));
            })
        });
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
    }

    /// Clears the clipboard only if it still holds the secret put there.
    pub fn forget_copied(&mut self, cx: &mut App) {
        let Some(hash) = self.copied.take() else {
            return;
        };
        let current = cx.read_from_clipboard().and_then(|item| item.text());
        if current.is_some_and(|text| self.hasher.hash_one(&text) == hash) {
            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        }
    }

    fn render_unlock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.opening.is_some();
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let name = |path: &PathBuf| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        v_flex().size_full().items_center().justify_center().child(
            v_flex()
                .w(px(360.))
                .p_8()
                .gap_4()
                .rounded_xl()
                .border_1()
                .border_color(theme.border)
                .child(
                    v_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_2xl().font_semibold().child("Kivarion"))
                        .child(div().text_color(muted).child(if self.file.is_some() {
                            "Unlock your database"
                        } else {
                            "Open a KeePass database"
                        })),
                )
                .when_some(self.file.as_ref(), |card, file| {
                    card.child(
                        h_flex()
                            .gap_2()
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
                            ),
                    )
                    .child(Input::new(&self.password).mask_toggle().disabled(busy))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("key")
                                    .label(
                                        self.key.as_ref().map_or("Choose key file…".into(), name),
                                    )
                                    .ghost()
                                    .small()
                                    .disabled(busy)
                                    .on_click(cx.listener(|d, _, w, cx| d.choose(true, w, cx))),
                            )
                            .child(div().flex_1())
                            .when(self.key.is_some(), |row| {
                                row.child(
                                    Button::new("no-key")
                                        .icon(IconName::Close)
                                        .tooltip("Remove key file")
                                        .ghost()
                                        .small()
                                        .disabled(busy)
                                        .on_click(cx.listener(|d, _, _, cx| {
                                            d.key = None;
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                })
                .when_some(self.error.clone(), |card, error| {
                    card.child(div().text_sm().text_color(danger).child(error))
                })
                .child(if busy {
                    Button::new("cancel")
                        .label("Unlocking… Cancel")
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
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Trial version. It only reads and never changes your file."),
                ),
        )
    }
}

impl Focusable for Desk {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typing = self.browser.is_none()
            && w.is_window_active()
            && self.password.focus_handle(cx).is_focused(w);
        self.secure.set(typing);
        let title = self
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .map_or("Kivarion".into(), |n| n.to_string_lossy().into_owned());
        let body = if self.browser.is_some() {
            self.render_browser(w, cx).into_any_element()
        } else {
            self.render_unlock(cx).into_any_element()
        };
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|d, _: &OpenFile, w, cx| d.choose(false, w, cx)))
            .on_action(cx.listener(|d, _: &Lock, w, cx| {
                if d.browser.is_some() || d.opening.is_some() {
                    d.lock(w, cx);
                }
            }))
            .on_action(cx.listener(|d, _: &Find, w, cx| {
                if let Some(browser) = &d.browser {
                    browser.search.update(cx, |input, cx| input.focus(w, cx));
                }
            }))
            .child(TitleBar::new().child(div().text_sm().child(title)))
            .child(div().flex_1().min_h_0().child(body))
    }
}
