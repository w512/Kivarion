//! The window: choosing and unlocking a database, locking it, the clipboard.
use crate::{
    ChangeKey, EditEntry, Find, Lock, NewCard, NewDatabase, NewEntry, NewGroup, OpenFile, Quit,
    RestoreBackup, SaveCopy, SaveEntry,
    ask::Prompt,
    browser::Browser,
    guard::Activity,
    model::{self, Opened},
    secure::SecureInput,
    settings::{Notice, Settings},
    start::Fresh,
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, StyledExt as _, Theme, TitleBar,
    input::{InputEvent, InputState},
    v_flex,
};
use kivarion_core::Session;
use std::{
    hash::{BuildHasher as _, RandomState},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

/// Room for the search field in the title bar.
pub const BAR: Pixels = px(46.);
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
    /// The form for a new database.
    pub fresh: Option<Fresh>,
    pub panel_focus: FocusHandle,
    /// Suggested as the file name of a database that has no file yet.
    pub new_name: String,
    pub error: Option<SharedString>,
    pub prompt: Option<Prompt>,
    /// Data is hidden and commands wait while a write or a copy finishes.
    pub covered: bool,
    /// Being written by an automatic lock, already out of the window.
    pub locking: Option<Arc<Session>>,
    pub activity: Activity,
    pub settings: Settings,
    pub notice: Option<Notice>,
    /// Key files used with the open database: never written over.
    pub keys: Vec<PathBuf>,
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
            let away = !w.is_window_active();
            if away {
                desk.conceal(w, cx);
            }
            if let Some(generator) = desk.editor().and_then(|e| e.generator.as_mut()) {
                generator.hidden = away;
            }
            cx.notify();
        })
        .detach();
        cx.on_app_quit(|desk, cx| {
            desk.forget_copied(cx);
            desk.write_last();
            desk.close();
            async {}
        })
        .detach();
        let desk = cx.entity().downgrade();
        w.on_window_should_close(cx, move |w, cx| {
            // The window closes by quitting, after the last write.
            desk.update(cx, |desk, cx| desk.request_quit(w, cx))
                .is_err()
        });
        Theme::sync_system_appearance(Some(w), cx);
        let mut desk = Self {
            focus: cx.focus_handle(),
            file: None,
            key: None,
            password,
            typing,
            opening: None,
            browser: None,
            fresh: None,
            panel_focus: cx.focus_handle(),
            new_name: String::new(),
            error: None,
            prompt: None,
            covered: false,
            locking: None,
            activity: Activity::now(),
            settings: Settings::load(),
            notice: None,
            keys: vec![],
            secure: SecureInput::default(),
            hasher: RandomState::new(),
            copied: None,
            clearing: None,
        };
        Self::watch_idle(w, cx);
        desk.read_notice();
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

    fn panel_secrets(&self) -> Vec<Entity<InputState>> {
        let panel = self.browser.as_ref().and_then(|b| b.panel.as_ref());
        panel.map_or(vec![], |p| p.secrets().into_iter().cloned().collect())
    }

    pub fn conceal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser {
            browser.revealed = None;
        }
        if let Some(editor) = self.browser.as_ref().and_then(|b| b.editor.as_ref()) {
            editor.conceal(w, cx);
        }
        for input in self.panel_secrets() {
            input.update(cx, |input, cx| input.set_masked(true, w, cx));
        }
        if let Some(fresh) = &self.fresh {
            fresh.conceal(w, cx);
        }
        self.password
            .update(cx, |input, cx| input.set_masked(true, w, cx));
        cx.notify();
    }

    pub fn select(&mut self, file: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        self.close();
        self.fresh = None;
        self.prompt = None;
        self.covered = false;
        self.renew(w, cx);
        self.file = file;
        self.key = None;
        self.keys.clear();
        self.read_notice();
        self.error = None;
        self.password.update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    pub fn lock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_copied(cx);
        let file = self.file.take();
        self.select(file, w, cx);
    }

    /// Locks after the last write, or asks what to do without one.
    pub fn request_lock(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.browser.is_some() || self.opening.is_some() {
            self.leave("Lock and Discard", w, cx, |desk, w, cx| desk.lock(w, cx));
        }
    }

    pub fn request_quit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.leave("Quit and Discard", w, cx, |desk, w, cx| {
            desk.lock(w, cx);
            cx.quit();
        });
    }

    pub fn show_browser(
        &mut self,
        session: Arc<Session>,
        opened: Opened,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match session.save_status() {
            Ok(status) => {
                let mut browser = Browser::new(session, opened, status, w, cx);
                browser.focus.focus(w, cx);
                browser.refresh(None, w, cx);
                self.browser = Some(browser);
                self.read_notice();
                // A database without a file is not the one of the notice.
                self.notice = self.notice.take().filter(|n| n.vault.is_some());
            }
            Err(error) => self.error = Some(model::message(error).into()),
        }
    }

    pub fn choose(&mut self, key: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() || self.prompt.is_some() || self.covered {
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
                    desk.leave("Open and Discard", w, cx, |desk, w, cx| {
                        desk.forget_copied(cx);
                        desk.select(Some(path), w, cx);
                    });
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
                        desk.keys = desk.key.take().into_iter().collect();
                        desk.show_browser(session.clone(), opened, w, cx);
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
}

impl Focusable for Desk {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typing = match &self.browser {
            None => match &self.fresh {
                Some(fresh) => fresh.typing_secret(w, cx),
                None => self.password.focus_handle(cx).is_focused(w),
            },
            Some(browser) => {
                let editor = browser.editor.as_ref();
                let mut secrets = self.panel_secrets().into_iter();
                editor.is_some_and(|editor| editor.typing_secret(w, cx))
                    || secrets.any(|input| input.focus_handle(cx).is_focused(w))
            }
        };
        self.secure.set(typing && w.is_window_active());
        let title = self
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let title = title.unwrap_or_else(|| match &self.browser {
            Some(_) => self.new_name.clone(),
            None => "Kivarion".into(),
        });
        let body = if self.covered {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("Saving changes…")
                .into_any_element()
        } else if self.browser.is_some() {
            self.render_browser(w, cx).into_any_element()
        } else {
            self.render_start(cx).into_any_element()
        };
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|d, _, _, _| d.activity = Activity::now()))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|d, _: &OpenFile, w, cx| d.choose(false, w, cx)))
            .on_action(cx.listener(|d, _: &Lock, w, cx| d.request_lock(w, cx)))
            .on_action(cx.listener(|d, _: &Quit, w, cx| d.request_quit(w, cx)))
            .on_action(cx.listener(|d, _: &NewDatabase, w, cx| d.begin_database(w, cx)))
            .on_action(cx.listener(|d, _: &NewEntry, w, cx| d.new_entry(false, w, cx)))
            .on_action(cx.listener(|d, _: &NewCard, w, cx| d.new_entry(true, w, cx)))
            .on_action(cx.listener(|d, _: &NewGroup, w, cx| d.name_group(false, w, cx)))
            .on_action(cx.listener(|d, _: &EditEntry, w, cx| d.edit_entry(w, cx)))
            .on_action(cx.listener(|d, _: &RestoreBackup, w, cx| d.open_restore(w, cx)))
            .on_action(cx.listener(|d, _: &ChangeKey, w, cx| d.open_key(w, cx)))
            .on_action(cx.listener(|d, _: &SaveCopy, w, cx| d.choose_copy(None, w, cx)))
            .on_action(cx.listener(|d, _: &SaveEntry, w, cx| {
                if d.free() {
                    d.save_entry(w, cx);
                }
            }))
            .on_action(cx.listener(|d, _: &Find, w, cx| {
                if let Some(browser) = d.browser.as_ref().filter(|_| d.free()) {
                    browser.search.update(cx, |input, cx| input.focus(w, cx));
                }
            }))
            .child(
                TitleBar::new()
                    .h(BAR)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl_1()
                            .truncate()
                            .font_semibold()
                            .child(title),
                    )
                    .when(!self.covered, |bar| bar.children(self.render_tools(cx)))
                    .child(div().w_3().flex_shrink_0()),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(self.listen(cx))
            .children(self.render_panel(cx))
            .children(self.render_prompt(cx))
    }
}
