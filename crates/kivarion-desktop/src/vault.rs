//! The database as a whole: restoring a backup and changing the master key.
use crate::{
    desk::Desk,
    extra::{Panel, date},
    generate::typed_meter,
    model,
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
    v_flex,
};
use kivarion_core::{Error, KeyChange, Restore, millis};
use std::{path::PathBuf, sync::Arc};
use zeroize::Zeroizing;

pub struct Secret {
    pub input: Entity<InputState>,
    _typing: Subscription,
}

impl Secret {
    fn new(
        hint: &'static str,
        submit: fn(&mut Desk, &mut Window, &mut Context<Desk>),
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx).masked(true).placeholder(hint));
        let typing = cx.subscribe_in(&input, w, move |desk, _, event, w, cx| match event {
            InputEvent::PressEnter { .. } => submit(desk, w, cx),
            _ => cx.notify(),
        });
        Self {
            input,
            _typing: typing,
        }
    }

    fn text(&self, cx: &App) -> Option<String> {
        let text = self.input.read(cx).value();
        (!text.is_empty()).then(|| text.to_string())
    }
}

pub struct Slot {
    path: PathBuf,
    about: String,
}

pub struct RestoreForm {
    pub slots: Vec<Slot>,
    pub selected: usize,
    pub password: Secret,
    pub key: Option<PathBuf>,
    pub message: Option<SharedString>,
    busy: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum KeyFile {
    Keep,
    Remove,
    Replace,
}

pub struct KeyForm {
    pub current: Secret,
    pub current_key: Option<PathBuf>,
    pub password: Secret,
    pub again: Secret,
    pub mode: KeyFile,
    pub key: Option<PathBuf>,
    pub message: Option<SharedString>,
    busy: bool,
}

fn read(path: Option<PathBuf>) -> Result<Option<Vec<u8>>, Error> {
    path.map(|path| std::fs::read(path).map_err(|_| Error::Access))
        .transpose()
}

fn name(path: Option<&PathBuf>, none: &'static str) -> SharedString {
    path.and_then(|p| p.file_name())
        .map_or(none.into(), |n| n.to_string_lossy().into_owned().into())
}

fn labelled(label: &'static str, input: &Secret, busy: bool, cx: &App) -> impl IntoElement {
    v_flex()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            Input::new(&input.input)
                .aria_label(label)
                .mask_toggle()
                .disabled(busy),
        )
}

pub fn vault_menu(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    minutes: u32,
    editable: bool,
) -> PopupMenu {
    type Run = fn(&mut Desk, &mut Window, &mut Context<Desk>);
    let item = |label: &'static str, run: Run| {
        let desk = desk.clone();
        PopupMenuItem::new(label).on_click(move |_, w, cx| {
            _ = desk.update(cx, |d, cx| run(d, w, cx));
        })
    };
    let mut menu = menu.item(item("Save Copy…", |d, w, cx| d.choose_copy(None, w, cx)));
    if editable {
        menu = menu
            .item(item("Restore Backup…", Desk::open_restore))
            .item(item("Change Master Key…", Desk::open_key));
    }
    menu = menu.separator().label("Lock When Idle");
    for (label, value) in [
        ("Never", 0),
        ("After 1 Minute", 1),
        ("After 5 Minutes", 5),
        ("After 15 Minutes", 15),
        ("After 1 Hour", 60),
    ] {
        let desk = desk.clone();
        menu = menu.item(
            PopupMenuItem::new(label)
                .checked(value == minutes)
                .on_click(move |_, _, cx| {
                    _ = desk.update(cx, |d, cx| d.set_auto_lock(value, cx));
                }),
        );
    }
    menu.separator()
        .item(item("New Database…", Desk::begin_database))
        .item(item("Open Database…", |d, w, cx| d.choose(false, w, cx)))
}

impl Desk {
    pub fn restore_form(&mut self) -> Option<&mut RestoreForm> {
        match self.browser.as_mut()?.panel.as_mut()? {
            Panel::Restore(form) => Some(form),
            _ => None,
        }
    }

    pub fn key_form(&mut self) -> Option<&mut KeyForm> {
        match self.browser.as_mut()?.panel.as_mut()? {
            Panel::Key(form) => Some(form),
            _ => None,
        }
    }

    pub fn open_restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, |desk, w, cx| {
            let Some(browser) = &desk.browser else { return };
            let slots = browser.session.backups().unwrap_or_default();
            let slots = slots
                .into_iter()
                .map(|slot| Slot {
                    about: format!(
                        "{} · {}",
                        date(millis(slot.modified)),
                        model::bytes(slot.size)
                    ),
                    path: slot.path,
                })
                .collect();
            let hint = "Password of the backup, if it differs";
            let form = RestoreForm {
                slots,
                selected: 0,
                password: Secret::new(hint, Desk::submit_restore, w, cx),
                key: None,
                message: None,
                busy: false,
            };
            desk.open_panel(Panel::Restore(form), w, cx);
        });
    }

    /// Reads the backup without touching the open database, then asks.
    pub fn submit_restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.browser.as_ref().map(|b| b.session.clone()) else {
            return;
        };
        let Some(form) = self.restore_form().filter(|f| !f.busy) else {
            return;
        };
        let Some(path) = form.slots.get(form.selected).map(|s| s.path.clone()) else {
            return;
        };
        form.busy = true;
        form.message = None;
        let (password, key) = (form.password.text(cx), form.key.clone());
        cx.notify();
        let work = cx.background_spawn({
            let session = session.clone();
            async move { session.prepare_restore(&path, password, read(key)?) }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                if !desk.same(&session) {
                    return;
                }
                let Some(form) = desk.restore_form().filter(|f| f.busy) else {
                    return;
                };
                form.busy = false;
                match result {
                    Ok(backup) => desk.ask_backup(Arc::new(backup), w, cx),
                    Err(error) => {
                        form.message = Some(
                            match error {
                                Error::Credentials => {
                                    "This backup uses a different password or key file. \
                                     Enter them and try again."
                                }
                                Error::Invalid => "Only backups of the open file can be restored.",
                                Error::Format => "This version cannot restore this backup.",
                                error => model::message(error),
                            }
                            .into(),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_backup(&mut self, backup: Arc<Restore>, w: &mut Window, cx: &mut Context<Self>) {
        let text = format!(
            "It has {} entries in {} groups. They replace the current groups and entries and \
             are saved with the current password and key file. The current file becomes the \
             newest backup.",
            backup.entries, backup.groups
        );
        self.ask(
            ("Restore this backup?", text),
            &["Restore", "Cancel"],
            Some(0),
            w,
            cx,
            |desk, choice, _, w, cx| {
                if choice == 0 {
                    desk.close_panel(w, cx);
                    desk.accept(backup, false, w, cx);
                }
            },
        );
    }

    fn accept(
        &mut self,
        backup: Arc<Restore>,
        discard: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        browser.show(None);
        let session = browser.session.clone();
        self.covered = true;
        self.error = None;
        cx.notify();
        let work = cx.background_spawn({
            let (session, backup) = (session.clone(), backup.clone());
            async move { session.accept_restore(&backup, discard) }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                if !desk.same(&session) {
                    return;
                }
                desk.covered = false;
                let Some(browser) = &mut desk.browser else {
                    return;
                };
                browser.read_status();
                match result.and_then(|()| browser.reload_groups()) {
                    Ok(()) => {
                        let group = browser.group.clone();
                        browser.open_group(group, None, w, cx);
                    }
                    Err(Error::Unsaved) => {
                        let problem = model::problem(&browser.status)
                            .unwrap_or_else(|| "The last changes are not in the file.".into());
                        desk.ask_discard(problem, backup, w, cx);
                    }
                    Err(error) => desk.fail(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_discard(
        &mut self,
        problem: String,
        backup: Arc<Restore>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = format!(
            "{problem} Restoring now loses these changes: they are in no file and no backup. \
             To keep them, cancel and choose Retry or Save Copy…"
        );
        self.ask(
            ("Discard changes that could not be saved?", text),
            &["Discard and Restore", "Cancel"],
            Some(0),
            w,
            cx,
            |desk, choice, _, w, cx| {
                if choice == 0 {
                    desk.accept(backup, true, w, cx);
                }
            },
        );
    }

    pub fn open_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, |desk, w, cx| {
            let form = KeyForm {
                current: Secret::new("", Desk::submit_key, w, cx),
                current_key: None,
                password: Secret::new(
                    "Leave blank to keep the current one",
                    Desk::submit_key,
                    w,
                    cx,
                ),
                again: Secret::new("", Desk::submit_key, w, cx),
                mode: KeyFile::Keep,
                key: None,
                message: None,
                busy: false,
            };
            let first = form.current.input.clone();
            desk.open_panel(Panel::Key(form), w, cx);
            first.update(cx, |input, cx| input.focus(w, cx));
        });
    }

    pub fn submit_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.browser.as_ref().map(|b| b.session.clone()) else {
            return;
        };
        let Some(form) = self.key_form().filter(|f| !f.busy) else {
            return;
        };
        let (current, password) = (form.current.text(cx), form.password.text(cx));
        let problem = if password != form.again.text(cx) {
            Some("Passwords do not match.")
        } else if form.mode == KeyFile::Replace && form.key.is_none() {
            Some("Choose the new key file.")
        } else {
            None
        };
        form.message = problem.map(Into::into);
        cx.notify();
        if problem.is_some() {
            return;
        }
        form.busy = true;
        let (mode, current_key) = (form.mode, form.current_key.clone());
        let new_key = form.key.clone().filter(|_| mode == KeyFile::Replace);
        let used: Vec<PathBuf> = current_key.iter().chain(&new_key).cloned().collect();
        let work = cx.background_spawn({
            let session = session.clone();
            async move {
                let current_key = read(current_key)?;
                let change = match (mode, read(new_key)?) {
                    (KeyFile::Remove, _) => KeyChange::Remove,
                    (KeyFile::Replace, Some(key)) => KeyChange::Replace(Zeroizing::new(key)),
                    _ => KeyChange::Keep,
                };
                session.change_key(current, current_key, password, change)
            }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                if !desk.same(&session) {
                    return;
                }
                if result.is_ok() {
                    desk.keys.extend(used);
                    if let Some(browser) = &mut desk.browser {
                        browser.read_status();
                    }
                }
                let Some(form) = desk.key_form().filter(|f| f.busy) else {
                    return;
                };
                form.busy = false;
                let message = match result {
                    Ok(Some(_)) => return desk.close_panel(w, cx),
                    Ok(None) => "The new password and key file are the same as the current ones.",
                    Err(Error::Credentials) => "The current password or key file is incorrect.",
                    Err(Error::Invalid) => {
                        "A database needs a password or a key file, and the key file must be usable."
                    }
                    Err(Error::Access) => "Cannot read the selected key file.",
                    Err(error) => model::message(error),
                };
                form.message = Some(message.into());
                cx.notify();
            });
        })
        .detach();
    }

    pub fn pick_slot(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(form) = self.restore_form().filter(|f| !f.busy) {
            form.selected = index.min(form.slots.len().saturating_sub(1));
            form.message = None;
            cx.notify();
        }
    }

    pub fn render_restore(&self, form: &RestoreForm, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let (active, hover) = (theme.sidebar_accent, theme.list_hover);
        if form.slots.is_empty() {
            let text = "No backups of this file yet. One is made before each save.";
            return div()
                .flex_1()
                .text_color(muted)
                .child(text)
                .into_any_element();
        }
        let slots = form.slots.iter().enumerate().map(|(i, slot)| {
            v_flex()
                .id(("slot", i))
                .px_3()
                .py_1p5()
                .rounded_lg()
                .when(i == form.selected, |row| row.bg(active))
                .when(i != form.selected, |row| row.hover(|row| row.bg(hover)))
                .child(div().text_sm().child(slot.about.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(name(Some(&slot.path), "")),
                )
                .on_click(cx.listener(move |d, _, _, cx| d.pick_slot(i, cx)))
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(
                v_flex()
                    .id("slots")
                    .flex_1()
                    .min_h_0()
                    .gap_0p5()
                    .overflow_y_scroll()
                    .children(slots),
            )
            .child(
                Input::new(&form.password.input)
                    .aria_label("Backup password")
                    .mask_toggle()
                    .disabled(form.busy),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(muted)
                            .child(name(
                                form.key.as_ref(),
                                "Key file of the backup, if it differs",
                            )),
                    )
                    .child(
                        Button::new("backup-key")
                            .label("Choose…")
                            .small()
                            .disabled(form.busy)
                            .on_click(cx.listener(|d, _, w, cx| {
                                d.choose_file("Choose", w, cx, |d, path, _, cx| {
                                    if let Some(form) = d.restore_form() {
                                        form.key = Some(path);
                                        cx.notify();
                                    }
                                });
                            })),
                    ),
            )
            .children(
                form.message
                    .clone()
                    .map(|text| div().text_sm().text_color(danger).child(text)),
            )
            .into_any_element()
    }

    pub fn restore_button(form: &RestoreForm, cx: &mut Context<Self>) -> Option<Button> {
        (!form.slots.is_empty()).then(|| {
            Button::new("restore-backup")
                .label("Restore…")
                .loading(form.busy)
                .on_click(cx.listener(|d, _, w, cx| d.submit_restore(w, cx)))
        })
    }

    pub fn render_key(&self, form: &KeyForm, cx: &mut Context<Self>) -> AnyElement {
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let busy = form.busy;
        type Set = fn(&mut KeyForm, PathBuf);
        let file = |id: &'static str, text: SharedString, set: Set, cx: &mut Context<Self>| {
            h_flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(muted)
                        .child(text),
                )
                .child(
                    Button::new(id)
                        .label("Choose…")
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(move |d, _, w, cx| {
                            d.choose_file("Choose", w, cx, move |d, path, _, cx| {
                                if let Some(form) = d.key_form() {
                                    set(form, path);
                                    cx.notify();
                                }
                            });
                        })),
                )
        };
        let modes = [
            ("Keep Key File", KeyFile::Keep),
            ("Remove", KeyFile::Remove),
            ("Replace", KeyFile::Replace),
        ];
        let modes = modes.into_iter().enumerate().map(|(i, (label, mode))| {
            Button::new(("mode", i))
                .label(label)
                .small()
                .selected(form.mode == mode)
                .disabled(busy)
                .on_click(cx.listener(move |d, _, _, cx| {
                    if let Some(form) = d.key_form() {
                        form.mode = mode;
                        cx.notify();
                    }
                }))
        });
        let modes: Vec<_> = modes.collect();
        let new = form.password.input.read(cx).value();
        v_flex()
            .id("key-form")
            // Room for the ring around a focused field.
            .p_1()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .child(labelled("Current password", &form.current, busy, cx))
            .child(file(
                "current-key",
                name(
                    form.current_key.as_ref(),
                    "Current key file, if there is one",
                ),
                |form, path| form.current_key = Some(path),
                cx,
            ))
            .child(labelled("New password", &form.password, busy, cx))
            .children(typed_meter("new-strength", &new, cx))
            .child(labelled("Repeat the new password", &form.again, busy, cx))
            .child(h_flex().gap_2().children(modes))
            .when(form.mode == KeyFile::Replace, |list| {
                list.child(file(
                    "new-key",
                    name(form.key.as_ref(), "New key file"),
                    |form, path| form.key = Some(path),
                    cx,
                ))
            })
            .children(
                form.message
                    .clone()
                    .map(|text| div().text_sm().text_color(danger).child(text)),
            )
            .into_any_element()
    }

    pub fn key_button(form: &KeyForm, cx: &mut Context<Self>) -> Button {
        Button::new("change-key")
            .label("Change Key")
            .primary()
            .loading(form.busy)
            .on_click(cx.listener(|d, _, w, cx| d.submit_key(w, cx)))
    }
}

impl Panel {
    pub fn secrets(&self) -> Vec<&Entity<InputState>> {
        match self {
            Panel::Restore(form) => vec![&form.password.input],
            Panel::Key(form) => [&form.current, &form.password, &form.again]
                .map(|s| &s.input)
                .into(),
            _ => vec![],
        }
    }
}
