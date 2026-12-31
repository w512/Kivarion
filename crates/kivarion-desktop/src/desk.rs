//! The window: choosing and unlocking a database, locking it, the clipboard.
use crate::{
    ChangeKey, CheckUpdates, CloseWindow, CopyPassword, CopyUsername, EditEntry, Find, Lock,
    Minimize, NewCard, NewDatabase, NewEntry, NewGroup, OpenFile, OpenSettings, Quit,
    RestoreBackup, SaveCopy, SaveEntry, ShowLicenses, Zoom,
    ask::Prompt,
    browser::Browser,
    guard::Activity,
    licenses::Licenses,
    look,
    model::{self, Opened},
    place::Place,
    secure::SecureInput,
    settings::{Notice, Settings},
    site,
    start::Fresh,
    system,
    touch::{self, Keeper},
    update::{self, Updater},
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, StyledExt as _, TitleBar,
    input::{self, InputEvent, InputState},
    v_flex,
};
use kivarion_core::Session;
use std::{
    hash::{BuildHasher as _, RandomState},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use zeroize::Zeroizing;

/// Room for the search field in the title bar.
pub const BAR: Pixels = px(46.);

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
    /// Closed by the person, with the app still running.
    pub hidden: bool,
    _cover: Option<system::Cover>,
    /// Being written by an automatic lock, already out of the window.
    pub locking: Option<Arc<crate::guard::Locking>>,
    /// Drafts of locked databases, encrypted.
    pub kept: Vec<crate::kept::Kept>,
    pub activity: Activity,
    pub settings: Settings,
    /// The settings window is open.
    pub options: bool,
    /// System dialogs of ours that hold the focus.
    pub dialogs: usize,
    pub notice: Option<Notice>,
    /// Key files used with the open database: never written over.
    pub keys: Vec<PathBuf>,
    pub secure: SecureInput,
    hasher: RandomState,
    /// Hash of a secret this window put on the clipboard.
    copied: Option<u64>,
    clearing: Option<Task<()>>,
    /// Keeps the height of the notes a moment after the last move.
    pub stretching: Option<Task<()>>,
    /// Where the window is now, until that is written.
    pub place: Option<Place>,
    pub settling: Option<Task<()>>,
    pub hover: crate::drag::Hover,
    pub keeper: Arc<dyn Keeper>,
    /// This computer can ask for a finger.
    pub touch_ready: bool,
    /// The person wants to open this file with Touch ID.
    pub touch_id: bool,
    /// The question about a finger is open.
    pub touching: bool,
    /// Changes with every file and lock, so late answers are recognized.
    pub ticket: usize,
    pub fetch: site::Fetch,
    pub requests: usize,
    pub updater: Option<Updater>,
    pub latest: update::Latest,
    /// Waiting for the number of the newest version.
    pub looking: bool,
    /// Changes when the columns return to their first widths.
    pub layout: usize,
    /// What came of the last command in the settings window.
    pub outcome: Option<SharedString>,
    pub licenses: Option<Licenses>,
}

impl Desk {
    pub fn new(file: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let (password, typing) = Self::field(w, cx);
        cx.observe_window_appearance(w, |desk, w, cx| {
            look::follow(desk.settings.values().mode, w, cx);
        })
        .detach();
        // What is shown on request is hidden once another app comes forward.
        cx.observe_window_activation(w, |desk, w, cx| {
            let away = !w.is_window_active();
            desk.hidden &= away;
            if away {
                desk.conceal(w, cx);
            }
            if let Some(generator) = desk.editor().and_then(|e| e.generator.as_mut()) {
                generator.hidden = away;
            }
            if away {
                desk.focus_lost(w, cx);
            }
            cx.notify();
        })
        .detach();
        cx.observe_window_bounds(w, Self::moved).detach();
        cx.on_app_quit(|desk, cx| {
            desk.keep_place();
            desk.forget_copied(cx);
            desk.write_last();
            desk.close();
            async {}
        })
        .detach();
        let desk = cx.entity().downgrade();
        w.on_window_should_close(cx, move |w, cx| {
            // It hides or quits by itself, after the last write.
            desk.update(cx, |desk, cx| desk.request_close(w, cx))
                .is_err()
        });
        let settings = Settings::load();
        look::apply(&settings.values().appearance(), w, cx);
        let last = settings.values().last_database.clone();
        let file = file.or(last.filter(|path| path.is_file()));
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
            hidden: false,
            _cover: system::cover(w),
            locking: None,
            kept: vec![],
            activity: Activity::now(),
            settings,
            options: false,
            dialogs: 0,
            notice: None,
            keys: vec![],
            secure: SecureInput::default(),
            hasher: RandomState::new(),
            copied: None,
            clearing: None,
            stretching: None,
            place: None,
            settling: None,
            hover: Default::default(),
            keeper: touch::keeper(),
            touch_ready: false,
            touch_id: false,
            touching: false,
            ticket: 0,
            fetch: Arc::new(site::fetch),
            requests: 0,
            updater: None,
            latest: Arc::new(update::latest),
            looking: false,
            layout: 0,
            outcome: None,
            licenses: None,
        };
        desk.start_updates(w, cx);
        Self::watch_idle(w, cx);
        Self::watch_system(w, cx);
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
        self.end_drag(w, cx);
        self.close();
        self.fresh = None;
        self.prompt = None;
        self.covered = false;
        self.options = false;
        self.licenses = None;
        self.renew(w, cx);
        self.file = file;
        self.ticket += 1;
        self.touching = false;
        self.recall();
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
        self.ask_kept("Quit and Lose", w, cx, |desk, w, cx| {
            desk.leave("Quit and Discard", w, cx, |desk, w, cx| {
                desk.lock(w, cx);
                cx.quit();
            });
        });
    }

    /// Hides the window and keeps the database open, or quits.
    pub fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !(cfg!(target_os = "macos") && self.settings.values().keep_running) {
            return self.request_quit(w, cx);
        }
        self.leave("Hide Window", w, cx, |desk, w, cx| {
            if desk.browser.is_none() {
                // Nothing typed waits behind a hidden window.
                let file = desk.file.take();
                desk.select(file, w, cx);
            }
            desk.conceal(w, cx);
            desk.hidden = true;
            desk.keep_place();
            system::hide(w);
        });
    }

    /// A question needs a window to be seen in.
    pub fn show_window(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.hidden) {
            w.activate_window();
            cx.activate(true);
        }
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
                session.set_backup_depth(self.settings.values().backups());
                let ids = || opened.groups.iter().map(|g| g.id.as_str());
                let root = ids().next().unwrap_or_default();
                let collapsed = self.settings.values().collapsed(root, ids());
                let mut browser = Browser::new(session, opened, status, collapsed, w, cx);
                let values = self.settings.values();
                (browser.order, browser.reversed) = (values.order, values.reversed);
                let last = self.file.clone().filter(|_| self.settings.values().reopen);
                if last.is_some() && last != self.settings.values().last_database {
                    // Only a convenience at the next start.
                    _ = self.settings.change(|values| values.last_database = last);
                }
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
        let busy = self.opening.is_some() || self.touching;
        if busy || self.prompt.is_some() || self.covered || self.options {
            return;
        }
        self.dialog_opened();
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(if key { "Choose Key File" } else { "Open" }.into()),
        });
        cx.spawn_in(w, async move |desk, cx| {
            let chosen = answer.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.dialog_closed(w, cx);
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
        let password = self.password.read(cx).value();
        let password = (!password.is_empty()).then(|| Zeroizing::new(password.to_string()));
        self.open_with(password, false, w, cx);
    }

    pub fn open_with(
        &mut self,
        password: Option<Zeroizing<String>>,
        by_touch: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.file.clone() else {
            return;
        };
        if self.opening.is_some() || self.browser.is_some() || self.touching {
            return;
        }
        if password.is_none() && self.key.is_none() {
            self.error = Some("Enter a password or choose a key file.".into());
            cx.notify();
            return;
        }
        let bond = self.settings.values().bond(&file);
        let new = self.touch_id && !bond.touch_id && !by_touch;
        let keep = password.clone().filter(|_| new);
        let password = password.map(|password| password.to_string());
        let key = self.key.clone();
        let session = Arc::new(Session::default());
        self.opening = Some(session.clone());
        self.error = None;
        self.conceal(w, cx);
        let work = cx.background_spawn({
            let (session, file) = (session.clone(), file.clone());
            let kept = self.kept_draft();
            async move {
                let opened = model::open(&session, &file, password, key)?;
                let found = crate::kept::open(&session, kept);
                Ok::<_, kivarion_core::Error>((opened, found))
            }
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
                    Ok((mut opened, found)) => {
                        desk.renew(w, cx);
                        let key = desk.key.take();
                        desk.keys = key.clone().into_iter().collect();
                        desk.bind_key(&file, key);
                        // Agreed to earlier. Writes nothing before a change.
                        if opened.info.can_convert
                            && bond.converts
                            && let Ok(info) = session.enable_editing()
                        {
                            opened.info = info;
                        }
                        desk.show_browser(session.clone(), opened, w, cx);
                        if let Some(password) = keep {
                            desk.save_touch(file, password, w, cx);
                        }
                        desk.resume(found, w, cx);
                    }
                    Err(error) => {
                        session.lock();
                        if by_touch && matches!(error, kivarion_core::Error::Credentials) {
                            desk.stale_touch(&file, cx);
                        } else {
                            desk.error = Some(model::message(error).into());
                        }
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

    /// False if nothing was copied, which is told.
    pub fn copy(&mut self, text: String, secret: bool, cx: &mut Context<Self>) -> bool {
        let hash = secret.then(|| self.hasher.hash_one(&text));
        // Clipboard managers are asked not to keep a secret.
        if !(secret && crate::system::copy_secret(&text)) {
            // Cutting in a field has put it there already.
            let there = |cx: &App| {
                let found = cx.read_from_clipboard().and_then(|item| item.text());
                found.is_some_and(|found| found == text)
            };
            if !(secret && cfg!(windows)) || cfg!(test) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            } else if !there(cx) {
                // Without the marks it would stay in the history of Windows.
                self.error = Some("Another program is using the clipboard. Try again.".into());
                cx.notify();
                return false;
            }
        }
        self.copied = hash;
        self.clearing = None;
        let after = self.settings.values().clipboard();
        if secret && after > 0 {
            self.clear_after(after, cx);
        }
        cx.notify();
        true
    }

    fn clear_after(&mut self, seconds: u32, cx: &mut Context<Self>) {
        self.clearing = Some(cx.spawn(async move |desk, cx| {
            let after = Duration::from_secs(seconds.into());
            cx.background_executor().timer(after).await;
            _ = desk.update(cx, |desk, cx| desk.forget_copied(cx));
        }));
    }

    /// The lock would have cleared the clipboard; a timer does it instead.
    pub fn clear_later(&mut self, cx: &mut Context<Self>) {
        if self.copied.is_some() && self.clearing.is_none() {
            self.clear_after(30, cx);
        }
    }

    /// Clears the clipboard only if it still holds the secret put there.
    pub fn forget_copied(&mut self, cx: &mut App) {
        let Some(hash) = self.copied.take() else {
            return;
        };
        if crate::system::clear_secret(|text| self.hasher.hash_one(text) == hash) {
            return;
        }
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
        #[cfg(feature = "smoke")]
        crate::smoke::FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
            .capture_key_down(cx.listener(|d, event: &KeyDownEvent, w, cx| {
                d.activity = Activity::now();
                if event.keystroke.key == "escape" && d.end_drag(w, cx) {
                    cx.stop_propagation();
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|d, _: &OpenFile, w, cx| d.choose(false, w, cx)))
            .on_action(cx.listener(|d, _: &Lock, w, cx| d.request_lock(w, cx)))
            .on_action(cx.listener(|d, _: &Quit, w, cx| d.request_quit(w, cx)))
            .on_action(cx.listener(|d, _: &CloseWindow, w, cx| d.request_close(w, cx)))
            .on_action(cx.listener(|_, _: &Minimize, w, _| system::minimize(w)))
            .on_action(cx.listener(|_, _: &Zoom, w, _| w.zoom_window()))
            .on_action(cx.listener(|d, _: &CopyUsername, _, cx| d.copy_shown("UserName", cx)))
            .on_action(cx.listener(|d, _: &CopyPassword, _, cx| d.copy_shown("Password", cx)))
            .on_action(cx.listener(|d, _: &input::Copy, w, cx| d.copy_selected(w, cx)))
            .on_action(cx.listener(|d, _: &NewDatabase, w, cx| d.begin_database(w, cx)))
            .on_action(cx.listener(|d, _: &NewEntry, w, cx| d.new_entry(false, w, cx)))
            .on_action(cx.listener(|d, _: &NewCard, w, cx| d.new_entry(true, w, cx)))
            .on_action(cx.listener(|d, _: &NewGroup, w, cx| d.name_group(None, w, cx)))
            .on_action(cx.listener(|d, _: &EditEntry, w, cx| d.edit_entry(w, cx)))
            .on_action(cx.listener(|d, _: &RestoreBackup, w, cx| d.open_restore(w, cx)))
            .on_action(cx.listener(|d, _: &ChangeKey, w, cx| d.open_key(w, cx)))
            .on_action(cx.listener(|d, _: &OpenSettings, w, cx| d.open_settings(w, cx)))
            .on_action(cx.listener(|d, _: &ShowLicenses, w, cx| d.show_licenses(w, cx)))
            .on_action(cx.listener(|d, _: &CheckUpdates, _, cx| d.check_updates(cx)))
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
            .when(!self.covered, |all| all.children(self.render_newer(cx)))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.listen(cx))
            .children(self.render_panel(cx))
            .children(self.render_settings(cx))
            .children(self.render_prompt(cx))
    }
}
