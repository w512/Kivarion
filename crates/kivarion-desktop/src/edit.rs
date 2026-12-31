//! The entry editor, and changes to entries and groups.
use crate::{
    ask::Then,
    card,
    desk::Desk,
    draft::{Draft, STANDARD},
    generate::{Generator, typed_meter},
    look, model,
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{self, Input, InputEvent, InputState, TextDecoration, Textarea, TextareaState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as Symbol;
use kivarion_core::{Action, Detail};
use std::{path::PathBuf, rc::Rc, time::Duration};
use zeroize::Zeroizing;

/// One line, or text where line breaks have to survive.
#[derive(Clone)]
pub enum Text {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

struct Slot {
    /// Stays the same when the field is renamed.
    id: usize,
    name: String,
    secret: bool,
    text: Text,
    /// Given by hand while this editor is open; otherwise the text decides.
    height: Option<Rems>,
    _typing: Subscription,
}

/// The lower edge of a text area while it is being dragged.
struct Stretch(usize);

impl Render for Stretch {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A text area follows its text between these numbers of lines.
const ROWS: (usize, usize) = (4, 20);
/// The least height by hand: a line or two and the edges.
const LEAST: f32 = 4.5;
/// A line of a text area, and what its edges take, in rems. Slightly more than
/// they are, because a line is rounded to whole pixels.
const LINE: f32 = 1.3;
const EDGES: f32 = 1.4;

/// Numbers of lines for notes that are at least `height` high, so that the
/// text can be clicked all over the field.
fn rows(height: Option<f32>) -> (usize, usize) {
    let fit = height.map_or(0, |height| ((height - EDGES) / LINE) as usize);
    (ROWS.0.max(fit), ROWS.1.max(fit))
}

pub struct Editor {
    pub draft: Draft,
    slots: Vec<Slot>,
    next: usize,
    /// The height the notes were last given by hand, in rems.
    notes: Option<f32>,
    /// Tells a late file which draft it was chosen for.
    token: Rc<()>,
    pub generator: Option<Generator>,
}

impl Editor {
    pub fn new(draft: Draft, notes: Option<f32>, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let mut editor = Self {
            draft,
            slots: vec![],
            next: 0,
            notes,
            token: Rc::new(()),
            generator: None,
        };
        editor.sync(w, cx);
        editor
    }

    /// Fields in the order they are shown, the custom ones last.
    fn names(&self) -> Vec<String> {
        let draft = &self.draft;
        let has = |name: &&str| {
            draft.is_kept(name) || draft.value(name).is_some_and(|value| !value.is_empty())
        };
        let mut names: Vec<String> =
            if draft.is_card() {
                let more = ["UserName", "Password", "URL"];
                std::iter::once("Title")
                    .chain(card::FIELDS.iter().map(|f| f.key))
                    .chain(more.into_iter().filter(|name| {
                        has(name) || self.slots.iter().any(|slot| slot.name == *name)
                    }))
                    .chain(["Notes"])
                    .map(Into::into)
                    .collect()
            } else {
                STANDARD.map(Into::into).into()
            };
        names.extend(draft.custom_names());
        names
    }

    fn secret(&self, name: &str) -> bool {
        self.draft.is_protected(name)
            || self.draft.is_card() && card::FIELDS.iter().any(|f| f.key == name && f.secret)
    }

    /// Creates inputs for new fields, drops those of removed ones and leaves
    /// the rest alone with their text, cursor and undo.
    fn sync(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        let mut old = std::mem::take(&mut self.slots);
        for name in self.names() {
            let secret = self.secret(&name);
            let found = old
                .iter()
                .position(|slot| slot.name == name && slot.secret == secret);
            let slot = match found {
                Some(i) => old.swap_remove(i),
                None => self.slot(name, secret, w, cx),
            };
            self.slots.push(slot);
        }
    }

    fn slot(&mut self, name: String, secret: bool, w: &mut Window, cx: &mut Context<Desk>) -> Slot {
        let id = self.next;
        self.next += 1;
        let value = self.draft.value(&name).unwrap_or_default().to_owned();
        let hint = if self.draft.is_kept(&name) {
            "Leave blank to keep unchanged"
        } else {
            card::FIELDS
                .iter()
                .find(|f| self.draft.is_card() && f.key == name)
                .map_or("", |f| f.placeholder)
        };
        let (text, typing) = if !secret && (name == "Notes" || value.contains('\n')) {
            let (least, most) = rows(self.notes.filter(|_| name == "Notes"));
            let area = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .auto_grow(least, most)
                    .default_value(value)
            });
            let typing = cx.subscribe_in(&area, w, move |desk, area, event, w, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = area.read(cx).value().to_string();
                    desk.typed(id, value, w, cx);
                }
            });
            (Text::Area(area), typing)
        } else {
            let line = cx.new(|cx| {
                InputState::new(w, cx)
                    .masked(secret)
                    .placeholder(hint)
                    .default_value(value)
            });
            let typing = cx.subscribe_in(&line, w, move |desk, line, event, w, cx| match event {
                InputEvent::Change => {
                    let value = line.read(cx).value().to_string();
                    desk.typed(id, value, w, cx);
                }
                InputEvent::Blur => desk.left(id, w, cx),
                InputEvent::Focus => cx.notify(),
                InputEvent::PressEnter { .. } => {}
            });
            (Text::Line(line), typing)
        };
        Slot {
            id,
            name,
            secret,
            text,
            height: None,
            _typing: typing,
        }
    }

    pub fn input(&self, name: &str) -> Option<Text> {
        let slot = self.slots.iter().find(|slot| slot.name == name)?;
        Some(slot.text.clone())
    }

    #[cfg(test)]
    pub fn token(&self) -> Rc<()> {
        self.token.clone()
    }

    pub fn conceal(&self, w: &mut Window, cx: &mut Context<Desk>) {
        for slot in self.slots.iter().filter(|slot| slot.secret) {
            if let Text::Line(line) = &slot.text {
                line.update(cx, |line, cx| line.set_masked(true, w, cx));
            }
        }
    }

    /// Whether the cursor is in a field with a secret.
    pub fn typing_secret(&self, w: &Window, cx: &App) -> bool {
        self.slots.iter().filter(|slot| slot.secret).any(
            |slot| matches!(&slot.text, Text::Line(line) if line.focus_handle(cx).is_focused(w)),
        )
    }
}

impl Desk {
    pub fn editor(&mut self) -> Option<&mut Editor> {
        self.browser.as_mut()?.editor.as_mut()
    }

    /// No question or panel is open and nothing is being saved or copied.
    pub fn free(&self) -> bool {
        let open = self.browser.as_ref().is_some_and(|b| b.panel.is_none());
        open && self.prompt.is_none() && !self.covered && !self.options
    }

    fn typed(&mut self, id: usize, value: String, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor()
            && let Some(name) = editor
                .slots
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.name.clone())
        {
            editor.draft.set(&name, value);
            cx.notify();
        }
    }

    /// Follows the pointer, or the text again without a height. That of the
    /// notes is kept for the entries edited later.
    fn stretch(&mut self, id: usize, height: Option<Rems>, cx: &mut Context<Self>) {
        let Some(editor) = self.editor() else { return };
        let Some(slot) = editor.slots.iter_mut().find(|slot| slot.id == id) else {
            return;
        };
        let height = height.map(|height| rems(height.0.max(LEAST)));
        if (height.is_none() || slot.height.is_none())
            && let Text::Area(area) = &slot.text
        {
            // One line is the least a field asks for; given more, it fills it.
            let (least, most) = if height.is_some() { (1, 1) } else { ROWS };
            area.update(cx, |area, cx| area.set_auto_grow(least, most, cx));
        }
        slot.height = height;
        if slot.name == "Notes" {
            // Once the pointer rests, not on every move of it.
            self.stretching = Some(cx.spawn(async move |desk, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                _ = desk.update(cx, |desk, _| {
                    // Only a convenience for the next entry.
                    _ = desk
                        .settings
                        .change(|values| values.notes_height = height.map(|height| height.0));
                });
            }));
        }
        cx.notify();
    }

    fn render_area(
        &self,
        slot: &Slot,
        area: &Entity<TextareaState>,
        label: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = slot.id;
        let kept = self.settings.values().notes_height();
        let kept = kept.filter(|_| slot.name == "Notes" && slot.height.is_none());
        let grip = cx.theme().muted_foreground;
        div()
            .relative()
            .debug_selector(|| format!("area-{}", slot.name))
            .on_drag_move(
                cx.listener(move |d, event: &DragMoveEvent<Stretch>, w, cx| {
                    if event.drag(cx).0 == id {
                        let height = event.event.position.y - event.bounds.top();
                        d.stretch(id, Some(rems(height / w.rem_size())), cx);
                    }
                }),
            )
            .child(
                Textarea::new(area)
                    .aria_label(label)
                    // The library puts it in the middle of a higher field.
                    .items_start()
                    .when_some(slot.height, |area, height| area.h(height))
                    .when_some(kept, |area, height| area.min_h(rems(height))),
            )
            .child(
                div()
                    .id(("stretch", id))
                    .occlude()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(-4.))
                    .h(px(10.))
                    .cursor_row_resize()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .mt(px(1.))
                            .w(px(28.))
                            .h(px(3.))
                            .rounded_full()
                            .bg(grip.opacity(0.5)),
                    )
                    .on_drag(Stretch(id), |_, _, _, cx| cx.new(|_| Stretch(0)))
                    .on_click(cx.listener(move |d, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            d.stretch(id, None, cx);
                        }
                    })),
            )
    }

    /// What is copied out of a shown secret is a secret too: it is marked and
    /// cleared like one copied with the button. The field copies nothing from
    /// behind dots.
    fn copied_as_secret(
        line: &Entity<InputState>,
        input: Input,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chosen = |line: &Entity<InputState>, cx: &App| {
            let line = line.read(cx);
            let text = line.selected_value().to_string();
            (!text.is_empty() && !line.presentation().is_masked()).then_some(text)
        };
        let (copied, cut) = (line.clone(), line.clone());
        div()
            .capture_action(cx.listener(move |d, _: &input::Copy, _, cx| {
                if let Some(text) = chosen(&copied, cx) {
                    d.copy(text, true, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(move |_, _: &input::Cut, w, cx| {
                // The field removes the text itself, then the copy is replaced.
                if let Some(text) = chosen(&cut, cx) {
                    cx.defer_in(w, |d, _, cx| _ = d.copy(text, true, cx));
                }
            }))
            .child(input)
    }

    /// Tidies a card number and an expiry date once the cursor leaves them.
    fn left(&mut self, id: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor().filter(|e| e.draft.is_card()) else {
            return;
        };
        let Some(slot) = editor.slots.iter().find(|s| s.id == id) else {
            return;
        };
        let (name, text) = (slot.name.clone(), slot.text.clone());
        // Passing through a field must not change it.
        if editor.draft.is_untouched(&name) {
            return;
        }
        let Some(value) = editor.draft.value(&name).map(str::to_owned) else {
            return;
        };
        let tidy = match name.as_str() {
            card::NUMBER => card::number_input(&value),
            card::EXPIRY => card::normalize_expiry(&value).unwrap_or_else(|| value.clone()),
            _ => return,
        };
        if let (true, Text::Line(line)) = (tidy != value, text) {
            editor.draft.set(&name, tidy.clone());
            line.update(cx, |line, cx| line.set_value(tidy, w, cx));
        }
        cx.notify();
    }

    /// Asks once per file before the first change to a KDBX 4.0 database.
    pub fn allow_editing(&mut self, w: &mut Window, cx: &mut Context<Self>, then: Then) {
        let Some(browser) = &self.browser else { return };
        if !browser.info.can_convert {
            if browser.info.editable {
                then(self, w, cx);
            }
            return;
        }
        let name = self
            .file
            .as_ref()
            .and_then(|f| f.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.ask(
            ("Convert this database to KDBX 4.1?",
            format!(
                "Kivarion edits KDBX 4.1 only, and “{name}” is KDBX 4.0. Your first change saves \
                 it as 4.1. The file as it is now is kept beside it as “{name}.bak”, the newest \
                 backup. KeePassXC opens both versions. Some older apps cannot open 4.1."
            )),
            &["Convert and Edit", "Create 4.1 Copy…", "Cancel"],
            None,
            w,
            cx,
            |desk, choice, _, w, cx| match choice {
                0 => {
                    let Some(browser) = &mut desk.browser else {
                        return;
                    };
                    match browser.session.enable_editing() {
                        Ok(info) => {
                            browser.info = info;
                            browser.read_status();
                            desk.may_convert();
                            then(desk, w, cx);
                        }
                        Err(error) => desk.fail(error, cx),
                    }
                }
                1 => desk.choose_copy(None, w, cx),
                _ => {}
            },
        );
    }

    /// A change by the person: first the open draft, then the old format.
    pub fn edit(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        if self.free() {
            self.error = None;
            self.settle(w, cx, |desk, w, cx| {
                let then = |desk: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
                    // Only the last change can be taken back.
                    if let Some(browser) = &mut desk.browser {
                        browser.moved = None;
                    }
                    then(desk, w, cx);
                };
                desk.allow_editing(w, cx, Box::new(then));
            });
        }
    }

    pub fn new_entry(&mut self, card: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, move |desk, w, cx| {
            if let Some(browser) = &mut desk.browser
                && let Some(parent) = browser.parent().filter(|p| !browser.deleted(p))
            {
                browser.show(None);
                desk.begin(Draft::new(parent, card), w, cx);
            }
        });
    }

    pub fn edit_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, |desk, w, cx| {
            if let Some(browser) = &mut desk.browser
                && let Some(detail) = &browser.detail
                && !browser.deleted(&detail.row.group_id)
            {
                let (session, id) = (&browser.session, &detail.row.id);
                let draft = Draft::edit(detail, |name| session.reveal(id, name).ok());
                browser.revealed = None;
                desk.begin(draft, w, cx);
            }
        });
    }

    pub fn begin(&mut self, draft: Draft, w: &mut Window, cx: &mut Context<Self>) {
        let editor = Editor::new(draft, self.settings.values().notes_height(), w, cx);
        if let Some(Text::Line(title)) = editor.input("Title") {
            title.update(cx, |title, cx| title.focus(w, cx));
        }
        if let Some(browser) = &mut self.browser {
            browser.editor = Some(editor);
        }
        cx.notify();
    }

    /// Runs `then` once no unsaved draft is in the way.
    pub fn settle(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        if self.prompt.is_some() {
            return;
        }
        if self.editor().is_none_or(|e| !e.draft.changed()) {
            self.drop_editor(w, cx);
            return then(self, w, cx);
        }
        self.ask(
            ("Save entry changes?", ""),
            &["Save", "Discard", "Keep Editing"],
            None,
            w,
            cx,
            |desk, choice, _, w, cx| match choice {
                0 if !desk.save_entry(w, cx) => {}
                0 => then(desk, w, cx),
                1 => {
                    desk.drop_editor(w, cx);
                    then(desk, w, cx);
                }
                _ => {}
            },
        );
    }

    fn drop_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser
            && browser.editor.take().is_some()
        {
            browser.focus.focus(w, cx);
            cx.notify();
        }
    }

    /// Applies the draft as one change. A refused draft stays open.
    pub fn save_entry(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(browser) = &mut self.browser else {
            return false;
        };
        let Some(draft) = browser.editor.as_ref().map(|e| &e.draft) else {
            return false;
        };
        if let Some(problem) = draft.problem() {
            self.error = Some(problem.into());
            cx.notify();
            return false;
        }
        let parent = draft.parent.clone();
        let saved = browser
            .session
            .update_entry(draft.id.clone(), parent.clone(), draft.changes());
        match saved {
            Ok(id) => {
                self.error = None;
                self.drop_editor(w, cx);
                self.changed(parent, Some(id), w, cx);
                true
            }
            Err(error) => {
                self.fail(error, cx);
                false
            }
        }
    }

    pub fn fail(&mut self, error: kivarion_core::Error, cx: &mut Context<Self>) {
        self.error = Some(model::message(error).into());
        cx.notify();
    }

    /// Shows the group a change happened in, with the entry selected.
    fn changed(
        &mut self,
        group: String,
        entry: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        if let Err(error) = browser.reload_groups() {
            return self.fail(error, cx);
        }
        browser.read_status();
        browser.open_group(Some(group), entry, w, cx);
    }

    /// A group has another name; what is shown stays.
    fn renamed(&mut self, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        if let Err(error) = browser.reload_groups() {
            return self.fail(error, cx);
        }
        browser.read_status();
        // Its path is in the card.
        browser.show(browser.entry.clone());
        cx.notify();
    }

    /// The entry changed where it is: the list stays, even a search.
    pub fn renewed(&mut self, entry: String, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser {
            browser.read_status();
            browser.refresh(Some(entry), w, cx);
            cx.notify();
        }
    }

    /// Renames a group, or adds one to the group that is shown.
    pub fn name_group(&mut self, renamed: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, move |desk, w, cx| {
            let Some(browser) = &desk.browser else { return };
            let rename = renamed.is_some();
            let parent = renamed.or_else(|| browser.parent());
            let Some(parent) = parent.filter(|p| !browser.deleted(p)) else {
                return;
            };
            let old = if rename {
                browser.group_name(&parent).to_owned()
            } else {
                String::new()
            };
            let (title, action) = if rename {
                ("Rename Group", "Rename")
            } else {
                ("New Group", "Create")
            };
            desk.ask_name(
                title,
                ("Group name", old.clone()),
                &[action, "Cancel"],
                w,
                cx,
                move |desk, choice, name, w, cx| {
                    if choice != 0 || rename && name == old {
                        return;
                    }
                    let Some(browser) = &desk.browser else { return };
                    let id = rename.then(|| parent.clone());
                    match browser.session.save_group(id, parent, name) {
                        Ok(_) if rename => desk.renamed(cx),
                        Ok(id) => desk.changed(id, None, w, cx),
                        Err(kivarion_core::Error::Invalid) => {
                            desk.error = Some("Enter a name for the group.".into());
                        }
                        Err(error) => desk.fail(error, cx),
                    }
                },
            );
        });
    }

    pub fn relocate(
        &mut self,
        id: String,
        group: bool,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(w, cx, move |desk, w, cx| {
            let permanent = matches!(action, Action::Permanent);
            let question = match action {
                Action::Permanent | Action::Trash => Some(permanent),
                _ => None,
            };
            // It need not be the one that is shown.
            let name = desk.browser.as_ref().map(|b| {
                if group {
                    return b.group_name(&id).to_owned();
                }
                let entry = b.session.get_entry(&id);
                entry.map_or(String::new(), |e| model::title(&e.row).to_owned())
            });
            let name = name.unwrap_or_default();
            let work = move |desk: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
                let Some(browser) = &desk.browser else { return };
                match browser.session.relocate(id.clone(), group, action) {
                    Ok(target) if permanent => desk.changed(target, None, w, cx),
                    Ok(_) if group => desk.changed(id, None, w, cx),
                    Ok(target) => desk.changed(target, Some(id), w, cx),
                    Err(error) => desk.fail(error, cx),
                }
            };
            let (title, text, choices) = match question {
                None => return work(desk, w, cx),
                Some(true) => (
                    "Permanently delete this item?",
                    "All nested items and history are deleted. This cannot be undone.",
                    ["Delete Permanently", "Cancel"],
                ),
                Some(false) => (
                    "Move this item to the Recycle Bin?",
                    "You can restore this item later.",
                    ["Move to Recycle Bin", "Cancel"],
                ),
            };
            desk.ask(
                (title, format!("“{name}”. {text}")),
                &choices,
                Some(0),
                w,
                cx,
                move |desk, choice, _, w, cx| {
                    if choice == 0 {
                        work(desk, w, cx);
                    }
                },
            );
        });
    }

    fn name_field(&mut self, old: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.editor().is_none() {
            return;
        }
        let (title, choices): (_, &[&'static str]) = if old.is_some() {
            ("Rename Field", &["Rename", "Cancel"])
        } else {
            ("Add Field", &["Add", "Add Protected", "Cancel"])
        };
        let last = choices.len() - 1;
        let value = old.clone().unwrap_or_default();
        self.ask_name(
            title,
            ("Field name", value),
            choices,
            w,
            cx,
            move |desk, choice, name, w, cx| {
                let Some(editor) = desk.editor().filter(|_| choice != last) else {
                    return;
                };
                let problem = editor.draft.name_problem(&name, old.as_deref());
                if problem.is_none() {
                    match &old {
                        Some(old) => {
                            if editor.draft.rename_field(old, &name)
                                && let Some(slot) = editor.slots.iter_mut().find(|s| s.name == *old)
                            {
                                slot.name = name;
                            }
                        }
                        None => _ = editor.draft.add_field(&name, choice == 1),
                    }
                    editor.sync(w, cx);
                }
                desk.error = problem.map(Into::into);
            },
        );
    }

    fn choose_attachment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = self.editor().map(|e| e.token.clone()) else {
            return;
        };
        self.choose_file("Add", w, cx, |desk, path, w, cx| {
            if desk.drafting(&token).is_some() {
                let from = path.clone();
                desk.attachable(&from, w, cx, |desk, _, w, cx| {
                    desk.read_attachment(path, token, w, cx);
                });
            }
        });
    }

    fn drafting(&mut self, token: &Rc<()>) -> Option<&mut Editor> {
        self.editor().filter(|e| Rc::ptr_eq(&e.token, token))
    }

    /// The file goes into the draft; the entry gets it with the other changes.
    pub fn read_attachment(
        &mut self,
        path: PathBuf,
        token: Rc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.drafting(&token) else {
            return;
        };
        editor.draft.reading += 1;
        self.error = None;
        cx.notify();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let work = cx.background_spawn(async move { std::fs::read(path).map(Zeroizing::new) });
        cx.spawn_in(w, async move |desk, cx| {
            let data = work.await;
            _ = desk.update(cx, |desk, cx| {
                let Some(editor) = desk.drafting(&token) else {
                    return;
                };
                editor.draft.reading -= 1;
                match data {
                    Ok(data) => editor.draft.attach(&name, data),
                    Err(_) => desk.fail(kivarion_core::Error::Access, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change_field(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Draft),
    ) {
        if let Some(editor) = self.editor() {
            change(&mut editor.draft);
            editor.sync(w, cx);
            cx.notify();
        }
    }

    fn render_field(&self, editor: &Editor, slot: &Slot, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, warning) = (theme.muted_foreground, theme.danger, theme.warning);
        let (draft, name) = (&editor.draft, slot.name.clone());
        let label = model::label(&name).to_owned();
        let custom = draft.custom_names().contains(&name);
        let value = draft.value(&name);
        let note = value.filter(|_| draft.is_card()).and_then(|value| {
            let error = card::error(&name, value).map(|text| (text, danger));
            error.or_else(|| {
                card::warning(&name, value, card::this_month()).map(|text| (text, warning))
            })
        });
        let desk = cx.entity().downgrade();
        let protected = draft.is_protected(&name);
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .text_sm()
                    .text_color(muted)
                    .child(div().flex_1().child(label.clone()))
                    .when(name == "Password", |row| {
                        row.child(
                            Button::new("generate")
                                .icon(look::symbol(Symbol::Dices))
                                .label("Generate…")
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(|d, _, _, cx| d.toggle_generator(cx))),
                        )
                    })
                    .when(custom, |row| {
                        let name = name.clone();
                        row.child(
                            Button::new(("field", slot.id))
                                .icon(IconName::Ellipsis)
                                .tooltip(format!("Field actions for {name}"))
                                .ghost()
                                .xsmall()
                                .dropdown_menu(move |menu, _, _| {
                                    let item = |label: &'static str,
                                                run: fn(
                                        &mut Desk,
                                        String,
                                        &mut Window,
                                        &mut Context<Desk>,
                                    )| {
                                        let (desk, name) = (desk.clone(), name.clone());
                                        PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                            let name = name.clone();
                                            _ = desk.update(cx, |d, cx| run(d, name, w, cx));
                                        })
                                    };
                                    menu.item(if protected {
                                        item("Unprotect", |d, name, w, cx| {
                                            d.change_field(w, cx, |f| f.protect(&name, false));
                                        })
                                    } else {
                                        item("Protect", |d, name, w, cx| {
                                            d.change_field(w, cx, |f| f.protect(&name, true));
                                        })
                                    })
                                    .item(item("Rename…", |d, name, w, cx| {
                                        d.name_field(Some(name), w, cx);
                                    }))
                                    .item(item(
                                        "Remove",
                                        |d, name, w, cx| {
                                            d.change_field(w, cx, |f| f.remove_field(&name));
                                        },
                                    ))
                                }),
                        )
                    }),
            )
            .child(match &slot.text {
                Text::Line(line) => {
                    // As in the entry: the digits of a card need no colours.
                    // Set here, they follow the text and the theme; behind
                    // dots the field draws none.
                    if slot.secret && !draft.is_card() {
                        let colors = look::password_colors(&line.read(cx).value(), cx);
                        let colors = colors
                            .into_iter()
                            .map(|(range, style)| TextDecoration::new(range, style));
                        let colors = colors.collect();
                        line.update(cx, |line, cx| line.set_decorations(colors, cx));
                    }
                    let input = Input::new(line)
                        .aria_label(label)
                        .when(slot.secret, Input::mask_toggle);
                    if slot.secret {
                        Self::copied_as_secret(line, input, cx).into_any_element()
                    } else {
                        input.into_any_element()
                    }
                }
                Text::Area(area) => self.render_area(slot, area, label, cx).into_any_element(),
            })
            .when(name == "Password", |field| {
                let generator = editor.generator.as_ref();
                field
                    .children(value.and_then(|text| typed_meter("typed", text, cx)))
                    .children(generator.map(|g| self.render_generator(g, cx)))
            })
            .children(note.map(|(text, color)| div().text_xs().text_color(color).child(text)))
            .into_any_element()
    }

    pub fn render_editor(&self, editor: &Editor, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let surface = theme.group_box;
        let block = || {
            v_flex()
                .p_4()
                .gap_4()
                .rounded_xl()
                .border_1()
                .border_color(border)
                .bg(surface)
        };
        let section = || h_flex().pt_1();
        let draft = &editor.draft;
        let title = match (&draft.id, draft.is_card()) {
            (Some(_), _) => "Edit entry",
            (None, true) => "New credit card",
            (None, false) => "New entry",
        };
        let custom = draft.custom_names().len();
        let (own, extra) = editor.slots.split_at(editor.slots.len() - custom);
        let fields = |slots: &[Slot], cx: &mut Context<Self>| {
            slots
                .iter()
                .map(|slot| self.render_field(editor, slot, cx))
                .collect::<Vec<_>>()
        };
        let (own, extra) = (fields(own, cx), fields(extra, cx));
        v_flex()
            .size_full()
            .on_key_down(cx.listener(|d, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    d.settle(w, cx, |_, _, _| {});
                }
            }))
            .child(
                h_flex()
                    .px_6()
                    .py_3()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().text_lg().font_semibold().child(title))
                    .child(
                        Button::new("close-editor")
                            .label("Close")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.settle(w, cx, |_, _, _| {}))),
                    )
                    .child(
                        Button::new("save-entry")
                            .label("Save")
                            .primary()
                            .small()
                            .disabled(!draft.changed() || draft.problem().is_some())
                            .on_click(cx.listener(|d, _, w, cx| _ = d.save_entry(w, cx))),
                    ),
            )
            .child(
                div()
                    .id("editor")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .p_6()
                            .gap_3()
                            .when(!self.settings.values().wide, |list| list.max_w(rems(50.)))
                            .debug_selector(|| "editor".into())
                            .child(block().children(own))
                            .child(
                                section()
                                    .child(div().flex_1().font_medium().child("Custom fields"))
                                    .child(
                                        Button::new("add-field")
                                            .label("Add Field…")
                                            .small()
                                            .on_click(cx.listener(|d, _, w, cx| {
                                                d.name_field(None, w, cx);
                                            })),
                                    ),
                            )
                            .when(custom > 0, |list| list.child(block().children(extra)))
                            .when(custom == 0, |list| {
                                list.child(
                                    div().text_sm().text_color(muted).child("No custom fields"),
                                )
                            })
                            .child(
                                section()
                                    .child(div().flex_1().font_medium().child("Attachments"))
                                    .child(
                                        Button::new("add-file")
                                            .label(if draft.reading > 0 {
                                                "Reading…"
                                            } else {
                                                "Add File…"
                                            })
                                            .small()
                                            .disabled(draft.reading > 0)
                                            .on_click(cx.listener(|d, _, w, cx| {
                                                d.choose_attachment(w, cx)
                                            })),
                                    ),
                            )
                            .children(draft.attachment_names().into_iter().enumerate().map(
                                |(i, name)| {
                                    h_flex()
                                        .gap_2()
                                        .child(
                                            div().flex_1().min_w_0().truncate().child(name.clone()),
                                        )
                                        .child(
                                            Button::new(("detach", i))
                                                .icon(IconName::Close)
                                                .tooltip(format!("Remove {name}"))
                                                .ghost()
                                                .xsmall()
                                                .on_click(cx.listener(move |d, _, w, cx| {
                                                    d.change_field(w, cx, |f| f.detach(&name));
                                                })),
                                        )
                                },
                            )),
                    ),
            )
    }
}

/// What a menu needs to know about an entry or a group.
pub struct Subject {
    pub id: String,
    pub group: bool,
    pub deleted: bool,
    /// The root group has none: it is neither moved nor deleted.
    pub parent: Option<String>,
    pub trash: bool,
    pub targets: Vec<(String, String)>,
}

impl Subject {
    /// The commands of a group in the list. The bin itself has none.
    pub fn listed(id: &str, groups: &[kivarion_core::Group]) -> Option<Rc<Self>> {
        let group = groups.iter().find(|g| g.id == id)?;
        let bin = group.recycle_bin && group.trash_enabled;
        (!bin).then(|| Rc::new(Self::group(group, groups)))
    }

    pub fn entry(detail: &Detail, groups: &[kivarion_core::Group]) -> Self {
        let parent = &detail.row.group_id;
        Self {
            id: detail.row.id.clone(),
            group: false,
            deleted: model::deleted(groups, parent),
            parent: Some(parent.clone()),
            trash: groups.first().is_some_and(|g| g.trash_enabled),
            targets: model::targets(groups, parent, None),
        }
    }

    pub fn group(group: &kivarion_core::Group, groups: &[kivarion_core::Group]) -> Self {
        let parent = group.parent_id.clone();
        Self {
            id: group.id.clone(),
            group: true,
            deleted: model::deleted(groups, &group.id),
            trash: group.trash_enabled,
            targets: parent
                .as_deref()
                .map(|parent| model::targets(groups, parent, Some(&group.id)))
                .unwrap_or_default(),
            parent,
        }
    }
}

pub fn subject_menu(
    menu: PopupMenu,
    subject: &Rc<Subject>,
    desk: &WeakEntity<Desk>,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    fn item(
        label: impl Into<SharedString>,
        subject: &Rc<Subject>,
        desk: &WeakEntity<Desk>,
        action: impl Fn() -> Action + 'static,
    ) -> PopupMenuItem {
        let (subject, desk) = (subject.clone(), desk.clone());
        PopupMenuItem::new(label).on_click(move |_, w, cx| {
            let (id, action) = (subject.id.clone(), action());
            _ = desk.update(cx, |d, cx| d.relocate(id, subject.group, action, w, cx));
        })
    }
    if subject.deleted && subject.parent.is_none() {
        return menu;
    }
    let mut menu = menu;
    if subject.deleted {
        menu = menu.item(item("Restore", subject, desk, || Action::Restore));
    } else {
        if subject.group {
            let (desk, id) = (desk.clone(), subject.id.clone());
            menu = menu.item(
                PopupMenuItem::new("Rename Group…").on_click(move |_, w, cx| {
                    _ = desk.update(cx, |d, cx| d.name_group(Some(id.clone()), w, cx));
                }),
            );
        }
        if !subject.targets.is_empty() {
            let (subject, desk) = (subject.clone(), desk.clone());
            menu = menu.submenu("Move to", w, cx, move |menu, _, _| {
                subject.targets.iter().fold(
                    menu.scrollable(true).max_h(px(360.)),
                    |menu, (id, path)| {
                        let id = id.clone();
                        menu.item(item(path.clone(), &subject, &desk, move || {
                            Action::Move(id.clone())
                        }))
                    },
                )
            });
        }
    }
    if subject.parent.is_none() {
        return menu;
    }
    menu.separator().item(if subject.deleted || !subject.trash {
        item("Delete Permanently…", subject, desk, || Action::Permanent)
    } else {
        item("Move to Recycle Bin…", subject, desk, || Action::Trash)
    })
}
