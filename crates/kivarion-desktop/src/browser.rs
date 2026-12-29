//! An open database: groups, entries and one entry.
use crate::{
    card,
    desk::Desk,
    drag::{Dragged, Moved, draggable},
    edit::{Editor, Subject, subject_menu},
    extra::Panel,
    look,
    memory::Rekeyed,
    model::{self, Line, Opened, Order},
    quick::Preview,
    vault::vault_menu,
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_base::{SelectableText, TextSelection};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    label::Label,
    menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit_assets::IconName as Symbol;
use kivarion_core::{CARD_TEMPLATE, Detail, Group, Info, Row, SaveStatus, Session};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

pub struct Browser {
    pub session: Arc<Session>,
    pub focus: FocusHandle,
    pub search: Entity<InputState>,
    _searching: Subscription,
    pub info: Info,
    pub status: SaveStatus,
    _watch: Task<()>,
    pub groups: Vec<Group>,
    collapsed: HashSet<String>,
    lines: Vec<Line>,
    groups_focus: FocusHandle,
    pub groups_scroll: UniformListScrollHandle,
    /// `None` shows all entries.
    pub group: Option<String>,
    query: String,
    pub order: Order,
    pub reversed: bool,
    pub rows: Vec<Row>,
    rows_scroll: UniformListScrollHandle,
    pub entry: Option<String>,
    pub detail: Option<Detail>,
    pub editor: Option<Editor>,
    pub panel: Option<Panel>,
    pub preview: Option<Preview>,
    pub moved: Option<Moved>,
    pub rekeyed: Option<Rekeyed>,
    /// The one secret shown as text.
    pub revealed: Option<(String, String)>,
    /// The entry to come back to once the search is cleared.
    before_search: Option<String>,
    /// The field just copied, for as long as its button shows a check mark.
    pub copied: Option<(String, Task<()>)>,
    /// Icons kept in the file, once drawn. `None` for a missing or unknown one.
    pictures: RefCell<HashMap<String, Option<Arc<Image>>>>,
    listing: Option<Task<()>>,
    pub loading: bool,
}

impl Browser {
    pub fn new(
        session: Arc<Session>,
        opened: Opened,
        status: SaveStatus,
        collapsed: HashSet<String>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search all entries")
                .clean_on_escape()
        });
        let searching = cx.subscribe_in(&search, w, |desk, input, event, w, cx| {
            if let (InputEvent::Change, Some(browser)) = (event, &mut desk.browser) {
                let query = input.read(cx).value().to_string();
                if query == browser.query {
                    return;
                }
                // The draft comes first; until then the search stays as it was.
                if browser.editor.as_ref().is_some_and(|e| e.draft.changed()) {
                    let old = browser.query.clone();
                    input.update(cx, |input, cx| input.set_value(old, w, cx));
                }
                desk.settle(w, cx, move |desk, w, cx| {
                    let Some(browser) = &mut desk.browser else {
                        return;
                    };
                    let search = browser.search.clone();
                    if browser.query.is_empty() {
                        browser.before_search = browser.entry.clone();
                    }
                    browser.query = query.clone();
                    let back = query.is_empty().then(|| browser.before_search.take());
                    browser.refresh(back.flatten(), w, cx);
                    search.update(cx, |input, cx| {
                        if input.value() != query {
                            input.set_value(query, w, cx);
                        }
                        input.focus(w, cx);
                    });
                });
            }
        });
        Self {
            lines: model::lines(&opened.groups, &collapsed),
            _watch: crate::save::watch(&session, w, cx),
            status,
            session,
            focus: cx.focus_handle(),
            search,
            _searching: searching,
            info: opened.info,
            groups: opened.groups,
            collapsed,
            groups_focus: cx.focus_handle(),
            groups_scroll: UniformListScrollHandle::new(),
            group: None,
            query: String::new(),
            order: Order::default(),
            reversed: false,
            before_search: None,
            copied: None,
            rows: vec![],
            rows_scroll: UniformListScrollHandle::new(),
            entry: None,
            detail: None,
            editor: None,
            panel: None,
            preview: None,
            moved: None,
            rekeyed: None,
            revealed: None,
            pictures: RefCell::default(),
            listing: None,
            loading: false,
        }
    }

    fn picture(&self, id: Option<&String>) -> Option<Arc<Image>> {
        let id = id?;
        let mut known = self.pictures.borrow_mut();
        if let Some(picture) = known.get(id) {
            return picture.clone();
        }
        let picture = self
            .session
            .custom_icon_data(id)
            .ok()
            .and_then(look::picture);
        known.insert(id.clone(), picture.clone());
        picture
    }

    /// The group new items go to: the root while all entries are shown.
    pub fn parent(&self) -> Option<String> {
        let root = self.groups.first().map(|g| g.id.clone());
        self.group.clone().or(root)
    }

    pub fn deleted(&self, group: &str) -> bool {
        model::deleted(&self.groups, group)
    }

    pub fn group_name(&self, id: &str) -> &str {
        let group = self.groups.iter().find(|g| g.id == id);
        group.map_or("", |g| g.name.as_str())
    }

    pub fn reload_groups(&mut self) -> Result<(), kivarion_core::Error> {
        self.groups = self.session.list_groups()?;
        self.lines = model::lines(&self.groups, &self.collapsed);
        if self
            .group
            .as_ref()
            .is_some_and(|id| self.group_name(id).is_empty())
        {
            self.group = None;
        }
        Ok(())
    }

    /// Ends a search and lists a group, with `entry` selected if it is there.
    pub fn open_group(
        &mut self,
        group: Option<String>,
        entry: Option<String>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        self.group = group.filter(|id| self.groups.iter().any(|g| &g.id == id));
        self.query.clear();
        self.before_search = None;
        self.refresh(entry, w, cx);
        self.search
            .update(cx, |input, cx| input.set_value("", w, cx));
    }

    /// Lists again. Replacing the task drops the answer of the previous one.
    pub fn refresh(&mut self, entry: Option<String>, w: &mut Window, cx: &mut Context<Desk>) {
        self.show(None);
        self.rows.clear();
        self.pictures.borrow_mut().clear();
        self.loading = true;
        let (session, group, query, order, reversed) = (
            self.session.clone(),
            self.group.clone(),
            self.query.clone(),
            self.order,
            self.reversed,
        );
        self.listing = Some(cx.spawn_in(w, async move |desk, cx| {
            let searching = !query.trim().is_empty();
            if searching {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
            let rows = cx
                .background_spawn(async move {
                    let mut rows = match group {
                        Some(group) if !searching => session.list_entries(&group, 0, u32::MAX)?,
                        _ => session.search(&query)?,
                    };
                    order.sort(reversed, &mut rows);
                    Ok::<_, kivarion_core::Error>(rows)
                })
                .await;
            _ = desk.update_in(cx, |desk, _, cx| {
                let Some(browser) = &mut desk.browser else {
                    return;
                };
                browser.loading = false;
                match rows {
                    Ok(rows) => {
                        browser.rows = rows;
                        browser.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
                        // Only a search opens its first result by itself.
                        if searching {
                            let first = browser.rows.first().map(|r| r.id.clone());
                            browser.show(first);
                        } else if let Some(at) = browser
                            .rows
                            .iter()
                            .position(|r| Some(&r.id) == entry.as_ref())
                        {
                            browser.show(entry);
                            browser
                                .rows_scroll
                                .scroll_to_item(at, ScrollStrategy::Center);
                        }
                    }
                    Err(error) => desk.error = Some(model::message(error).into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The entry is in memory already, so this does not wait.
    pub fn show(&mut self, id: Option<String>) {
        self.revealed = None;
        self.copied = None;
        self.detail = id.as_deref().and_then(|id| self.session.get_entry(id).ok());
        self.entry = id.filter(|_| self.detail.is_some());
    }

    fn toggle(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
        self.lines = model::lines(&self.groups, &self.collapsed);
    }

    /// Only for now: what is remembered changes with a click.
    pub fn expand(&mut self, id: &str) {
        if self.collapsed.remove(id) {
            self.lines = model::lines(&self.groups, &self.collapsed);
        }
    }

    /// The list stays where it is: an entry leaves only the list of its old
    /// group and comes back into it.
    pub fn moved_entry(&mut self, id: &str, target: &str, w: &mut Window, cx: &mut Context<Desk>) {
        let whole = self.group.is_none() || !self.query.trim().is_empty();
        let here = whole || self.group.as_deref() == Some(target);
        let row = self.rows.iter().position(|r| r.id == id);
        if self.loading || (here && row.is_none()) {
            return self.refresh(Some(id.to_owned()), w, cx);
        }
        let Some(row) = row else { return };
        if here {
            self.rows[row].group_id = target.to_owned();
        } else {
            self.rows.remove(row);
        }
        if self.entry.as_deref() == Some(id) {
            self.show(here.then(|| id.to_owned()));
        }
    }

    #[cfg(test)]
    pub fn shown(&self) -> usize {
        self.lines.len()
    }

    /// Leaves out groups deleted since.
    fn collapsed(&self) -> impl Iterator<Item = &str> {
        let ids = self.groups.iter().map(|g| g.id.as_str());
        ids.filter(|id| self.collapsed.contains(*id))
    }

    /// Line 0 is "All Entries".
    fn group_line(&self) -> usize {
        self.group.as_ref().map_or(0, |id| {
            self.lines
                .iter()
                .position(|l| &self.groups[l.index].id == id)
                .map_or(0, |i| i + 1)
        })
    }
}

fn step(key: &str, at: Option<usize>, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    match key {
        "down" => Some(at.map_or(0, |i| (i + 1).min(last))),
        "up" => Some(at.map_or(last, |i| i.saturating_sub(1))),
        "home" => Some(0),
        "end" => Some(last),
        "pagedown" => Some(at.map_or(0, |i| (i + 10).min(last))),
        "pageup" => Some(at.map_or(last, |i| i.saturating_sub(10))),
        _ => None,
    }
}

/// An address that opens with a click. A drag selects a part of it instead,
/// and the second click of two selects a word.
fn linked(url: String) -> Stateful<Div> {
    div()
        .id("address")
        .debug_selector(|| "address".into())
        .min_w_0()
        .cursor_pointer()
        .on_click(move |event, _, cx| {
            let still = match event {
                ClickEvent::Mouse(click) => {
                    let way = click.up.position - click.down.position;
                    way.x.abs() < px(3.) && way.y.abs() < px(3.)
                }
                _ => true,
            };
            if still && event.click_count() == 1 {
                cx.open_url(&url);
            }
        })
}

impl Desk {
    pub fn select_group(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.settle(w, cx, move |desk, w, cx| {
            if let Some(browser) = &mut desk.browser
                && (browser.group != id || !browser.query.is_empty())
            {
                browser.open_group(id, None, w, cx);
            }
        });
    }

    pub fn sort_by(&mut self, order: Order, reversed: bool, cx: &mut Context<Self>) {
        _ = self
            .settings
            .change(|values| (values.order, values.reversed) = (order, reversed));
        self.sort_as_chosen(cx);
    }

    pub fn sort_as_chosen(&mut self, cx: &mut Context<Self>) {
        let values = self.settings.values();
        let (order, reversed) = (values.order, values.reversed);
        if let Some(browser) = &mut self.browser {
            (browser.order, browser.reversed) = (order, reversed);
            order.sort(reversed, &mut browser.rows);
            cx.notify();
        }
    }

    fn open_entry(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.settle(w, cx, move |desk, _, cx| {
            if let Some(browser) = &mut desk.browser {
                browser.show(id);
                cx.notify();
            }
        });
    }

    pub fn toggle_group(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        browser.toggle(id);
        if let Some(root) = browser.groups.first() {
            // Only a convenience for the next time.
            _ = self
                .settings
                .change(|values| values.keep_collapsed(&root.id, browser.collapsed()));
        }
        cx.notify();
    }

    fn group_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        let (key, line) = (event.keystroke.key.as_str(), browser.group_line());
        if let ("left" | "right", Some(at)) = (key, line.checked_sub(1)) {
            let Line {
                index,
                folder,
                open,
                ..
            } = browser.lines[at];
            if folder && open == (key == "left") {
                let id = browser.groups[index].id.clone();
                self.toggle_group(&id, cx);
            }
            cx.stop_propagation();
        } else if let Some(next) = step(key, Some(line), browser.lines.len() + 1) {
            let id = next
                .checked_sub(1)
                .map(|i| browser.groups[browser.lines[i].index].id.clone());
            browser
                .groups_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
            self.select_group(id, w, cx);
            cx.stop_propagation();
        }
    }

    pub fn entry_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.open_entry(None, w, cx);
        } else {
            let at = browser
                .entry
                .as_ref()
                .and_then(|id| browser.rows.iter().position(|r| &r.id == id));
            let Some(next) = step(key, at, browser.rows.len()) else {
                return;
            };
            let id = browser.rows[next].id.clone();
            browser
                .rows_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
            self.open_entry(Some(id), w, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub fn reveal(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        let shown = browser.revealed.take();
        if shown.is_none_or(|(old, _)| old != name)
            && let Some(id) = &browser.entry
            && let Ok(value) = browser.session.reveal(id, name)
        {
            browser.revealed = Some((name.to_owned(), value));
        }
        cx.notify();
    }

    pub fn copy_field(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(browser) = &self.browser else { return };
        let (Some(id), Some(detail)) = (&browser.entry, &browser.detail) else {
            return;
        };
        let Some(field) = detail.fields.iter().find(|f| f.name == name) else {
            return;
        };
        let card = detail.template.as_deref() == Some(CARD_TEMPLATE);
        let (value, secret) = match &field.value {
            Some(value) => (value.clone(), false),
            None => match browser.session.reveal(id, name) {
                Ok(value) => (value, true),
                Err(_) => return,
            },
        };
        if self.copy(model::for_copy(card, name, value), secret, cx) {
            self.mark_copied(name, cx);
        }
    }

    fn mark_copied(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        let shown = cx.spawn(async move |desk, cx| {
            cx.background_executor().timer(MARK).await;
            _ = desk.update(cx, |desk, cx| {
                if let Some(browser) = &mut desk.browser {
                    browser.copied = None;
                    cx.notify();
                }
            });
        });
        browser.copied = Some((name.to_owned(), shown));
        cx.notify();
    }

    /// From the menu or the keyboard, for the entry on screen.
    pub fn copy_shown(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.free() && self.editor().is_none() {
            self.copy_field(name, cx);
        }
    }

    /// Text selected in the entry. While a secret is shown the selection may
    /// be a part of it, so the copy is marked and cleared like one.
    pub fn copy_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let shown = self.browser.as_ref().is_some_and(|b| b.revealed.is_some());
        let text = TextSelection::selected_text(w, cx).trim().to_owned();
        if shown && !text.is_empty() {
            self.copy(text, true, cx);
        } else {
            cx.propagate();
        }
    }

    fn copy_button(&self, id: impl Into<ElementId>, name: &str, cx: &mut Context<Self>) -> Button {
        let copied = self.browser.as_ref().and_then(|b| b.copied.as_ref());
        let done = copied.is_some_and(|(copied, _)| copied == name);
        let label = model::label(name);
        let name = name.to_owned();
        Button::new(id)
            .icon(if done {
                IconName::Check
            } else {
                IconName::Copy
            })
            .tooltip(if done {
                format!("{label} copied")
            } else {
                format!("Copy {label}")
            })
            .ghost()
            .small()
            .on_click(cx.listener(move |d, _, _, cx| d.copy_field(&name, cx)))
    }

    fn group_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(browser) = &self.browser else {
            return vec![];
        };
        let counts = self.settings.values().counts;
        let theme = cx.theme();
        let (active, chosen) = (theme.sidebar_accent, theme.sidebar_accent_foreground);
        let hover = active.opacity(0.45);
        let (muted, accent) = (theme.muted_foreground, theme.link);
        let current = browser.group_line();
        let editable = browser.info.editable || browser.info.can_convert;
        range
            .map(|i| {
                let line = i.checked_sub(1).and_then(|i| browser.lines.get(i));
                let group = line.map(|l| &browser.groups[l.index]);
                let id = group.map(|g| g.id.clone());
                let (name, count) =
                    group.map_or(("All Entries", None), |g| (g.name.as_str(), Some(g.count)));
                let count = count.filter(|_| counts);
                let name = SharedString::from(name.to_owned());
                let toggle = id.clone();
                let target = id.clone().filter(|_| editable);
                let item = group
                    .filter(|g| editable && model::movable(&browser.groups, &g.id))
                    .and_then(|g| {
                        Some(Dragged {
                            id: g.id.clone(),
                            group: true,
                            parent: g.parent_id.clone()?,
                            name: name.clone(),
                        })
                    });
                let row = h_flex()
                    .id(("group", i))
                    .debug_selector(|| format!("group-{name}"))
                    .border_1()
                    .border_color(transparent_black())
                    .role(Role::TreeItem)
                    .aria_label(name.clone())
                    .aria_selected(i == current)
                    .when_some(line.filter(|l| l.folder), |row, l| {
                        row.aria_expanded(l.open)
                    })
                    .h(rems(2.))
                    .w_full()
                    .px_2()
                    .pl(px(8. + 14. * line.map_or(0, |l| l.depth) as f32))
                    .gap_1p5()
                    .rounded_md()
                    .when(i == current, |row| {
                        row.bg(active).text_color(chosen).font_medium()
                    })
                    .when(i != current, |row| row.hover(move |s| s.bg(hover)))
                    .child(div().id(("toggle", i)).size_4().flex_shrink_0().when_some(
                        line.filter(|l| l.folder),
                        |arrow, l| {
                            arrow
                                .child(
                                    Icon::new(if l.open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .small()
                                    .text_color(muted),
                                )
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(id) = &toggle {
                                        d.toggle_group(id, cx);
                                    }
                                }))
                        },
                    ))
                    .child(
                        match group.and_then(|g| browser.picture(g.custom_icon.as_ref())) {
                            Some(picture) => img(picture).size_4().into_any_element(),
                            None => look::symbol(match group {
                                None => Symbol::Layers,
                                Some(g) if g.recycle_bin => Symbol::Trash,
                                Some(_) => Symbol::Folder,
                            })
                            .small()
                            .text_color(accent)
                            .into_any_element(),
                        },
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .children(
                        count
                            .filter(|c| *c > 0)
                            .map(|c| div().text_xs().text_color(muted).child(c.to_string())),
                    )
                    .on_click(cx.listener(move |d, _, w, cx| {
                        if let Some(b) = &d.browser {
                            b.groups_focus.focus(w, cx);
                        }
                        d.select_group(id.clone(), w, cx);
                    }));
                let Some(target) = target else {
                    return row.into_any_element();
                };
                let row = Self::accepting(row, target.clone(), cx);
                let row = draggable(row, item);
                if group.is_some_and(|g| g.recycle_bin && g.trash_enabled) {
                    return row.into_any_element();
                }
                let desk = cx.entity().downgrade();
                row.context_menu(move |menu, w, cx| {
                    let subject = desk.upgrade().and_then(|desk| {
                        let browser = desk.read(cx).browser.as_ref()?;
                        Subject::listed(&target, &browser.groups)
                    });
                    match subject {
                        Some(subject) => subject_menu(menu, &subject, &desk, w, cx),
                        None => menu,
                    }
                })
                .into_any_element()
            })
            .collect()
    }

    fn entry_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(browser) = &self.browser else {
            return vec![];
        };
        let theme = cx.theme();
        // The library makes its own list selection almost transparent.
        let (active, hover) = (theme.sidebar_accent, theme.list_hover);
        let muted = theme.muted_foreground;
        let editable = browser.info.editable || browser.info.can_convert;
        range
            .filter_map(|i| Some((i, browser.rows.get(i)?)))
            .map(|(i, row)| {
                let selected = browser.entry.as_ref() == Some(&row.id);
                let id = row.id.clone();
                let title = SharedString::from(model::title(row).to_owned());
                let movable = editable && !browser.deleted(&row.group_id);
                let item = movable.then(|| Dragged {
                    id: id.clone(),
                    group: false,
                    parent: row.group_id.clone(),
                    name: title.clone(),
                });
                let line = h_flex()
                    .id(("entry", i))
                    .debug_selector(|| format!("entry-{title}"))
                    .role(Role::ListBoxOption)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .h(rems(3.5))
                    .w_full()
                    .px_2()
                    .gap_2p5()
                    .rounded_lg()
                    .when(selected, |row| row.bg(active))
                    .when(!selected, |row| row.hover(move |s| s.bg(hover)))
                    .child(look::tile(
                        model::title(row),
                        row.icon,
                        browser.picture(row.custom_icon.as_ref()),
                        2.25,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_medium().child(title))
                            .when(!row.username.is_empty(), |text| {
                                text.child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(row.username.clone()),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |d, event: &ClickEvent, w, cx| {
                        // The space around the rows would clear the selection.
                        cx.stop_propagation();
                        if let Some(b) = &d.browser {
                            b.focus.focus(w, cx);
                            let off =
                                event.modifiers().secondary(cx) && b.entry.as_ref() == Some(&id);
                            d.open_entry((!off).then(|| id.clone()), w, cx);
                        }
                    }));
                draggable(line, item).into_any_element()
            })
            .collect()
    }

    fn render_detail(&self, detail: &Detail, cx: &mut Context<Self>) -> impl IntoElement {
        let browser = self.browser.as_ref();
        let theme = cx.theme();
        let (muted, border, mono) = (
            theme.muted_foreground,
            theme.border,
            theme.mono_font_family.clone(),
        );
        let card = detail.template.as_deref() == Some(CARD_TEMPLATE);
        let (surface, link_color, warning) = (theme.group_box, theme.link, theme.warning);
        let wide = self.settings.values().wide;
        let mut list = v_flex()
            .gap_4()
            .p_6()
            .w_full()
            .when(!wide, |list| list.max_w(rems(50.)))
            .debug_selector(|| "details".into());
        let subject = browser
            .filter(|b| b.info.editable || b.info.can_convert)
            .map(|b| Rc::new(Subject::entry(detail, &b.groups)));
        let live = subject.as_ref().is_some_and(|s| !s.deleted);
        let desk = cx.entity().downgrade();
        list = list.child(
            h_flex()
                .gap_3()
                .pb_1()
                .child(look::tile(
                    model::title(&detail.row),
                    detail.row.icon,
                    browser.and_then(|b| b.picture(detail.row.custom_icon.as_ref())),
                    3.5,
                    cx,
                ))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            h_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_xl()
                                        .font_semibold()
                                        .debug_selector(|| "title".into())
                                        .child(
                                            Label::new(model::title(&detail.row).to_owned())
                                                .id(format!("title-{}", detail.row.id))
                                                .line_height(phi())
                                                .selectable(true),
                                        ),
                                )
                                .when(!detail.row.title.is_empty(), |row| {
                                    row.child(self.copy_button("copy-title", "Title", cx))
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .text_sm()
                                .text_color(muted)
                                .child(
                                    look::symbol(if card {
                                        Symbol::CreditCard
                                    } else {
                                        Symbol::Folder
                                    })
                                    .xsmall(),
                                )
                                .child(div().min_w_0().truncate().child(
                                    browser.map_or(String::new(), |b| {
                                        model::path(&b.groups, &detail.row.group_id)
                                    }),
                                )),
                        ),
                )
                .when(live, |row| {
                    row.child(
                        Button::new("edit")
                            .label("Edit")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.edit_entry(w, cx))),
                    )
                })
                .child(
                    Button::new("entry-actions")
                        .icon(IconName::Ellipsis)
                        .tooltip("Entry actions")
                        .ghost()
                        .small()
                        .dropdown_menu(move |menu, w, cx| {
                            type Run = fn(&mut Desk, &mut Window, &mut Context<Desk>);
                            let item = |label: &'static str, run: Run| {
                                let desk = desk.clone();
                                PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                    _ = desk.update(cx, |d, cx| run(d, w, cx));
                                })
                            };
                            let menu = if live {
                                menu.item(item("Attach File…", Desk::choose_entry_file))
                                    .item(item("Choose Icon…", Desk::open_icons))
                            } else {
                                menu
                            };
                            let menu = menu.item(item("History…", Desk::open_history));
                            match &subject {
                                Some(subject) => {
                                    subject_menu(menu.separator(), subject, &desk, w, cx)
                                }
                                None => menu,
                            }
                        }),
                ),
        );
        let mut fields: Vec<_> = detail.fields.iter().collect();
        if card {
            let place = |name: &str| card::FIELDS.iter().position(|f| f.key == name);
            fields.sort_by_key(|f| place(&f.name).unwrap_or(card::FIELDS.len()));
        }
        let block = || {
            v_flex()
                .rounded_xl()
                .border_1()
                .border_color(border)
                .bg(surface)
        };
        // Notes stand alone, the rest share a block.
        let (notes, fields): (Vec<_>, Vec<_>) = fields.into_iter().partition(|f| f.name == "Notes");
        let split = fields.len();
        let mut blocks = [block(), block()];
        for (i, field) in fields.into_iter().chain(notes).enumerate() {
            let secret = field.value.is_none();
            let revealed = browser
                .and_then(|b| b.revealed.as_ref())
                .filter(|(name, _)| *name == field.name)
                .map(|(_, value)| value);
            let text = match field.value.as_ref().or(revealed) {
                Some(value) => model::shown(card, &field.name, value),
                None => "••••••••".into(),
            };
            let label = model::label(&field.name);
            let link = (field.name == "URL")
                .then(|| field.value.as_deref().and_then(model::web))
                .flatten();
            let show = field.name.clone();
            let note = field.value.as_deref().filter(|_| card);
            let note = note.and_then(|v| card::warning(&field.name, v, card::this_month()));
            let address = link.clone();
            let place = usize::from(i >= split);
            let filled = std::mem::replace(&mut blocks[place], div());
            blocks[place] = filled.child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .pl_4()
                    .pr_2()
                    .py_2p5()
                    .when(i > 0 && i != split, |row| {
                        row.border_t_1().border_color(border)
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_xs().text_color(muted).child(label.to_owned()))
                            .child(
                                div()
                                    .when(secret, |value| value.font_family(mono.clone()))
                                    .map(|value| {
                                        // Any part can be selected and copied, except of
                                        // dots. The selection does not pass to another entry.
                                        let id = format!("{}-{}", field.name, detail.row.id);
                                        let value = value
                                            .debug_selector(|| format!("value-{}", field.name));
                                        if secret && revealed.is_none() {
                                            value.child(text)
                                        } else if secret && !card {
                                            // The digits of a card need no colours.
                                            let colors = look::password_colors(&text, cx);
                                            value.child(
                                                div().id(id).child(
                                                    SelectableText::new("selection", text)
                                                        .in_paint_order()
                                                        .highlights(colors),
                                                ),
                                            )
                                        } else {
                                            let text = Label::new(text)
                                                .id(id)
                                                .line_height(phi())
                                                .selectable(true);
                                            match address {
                                                Some(url) => value.flex().child(
                                                    linked(url).child(text.text_color(link_color)),
                                                ),
                                                None => value.child(text),
                                            }
                                        }
                                    }),
                            )
                            .children(note.map(|n| div().text_xs().text_color(warning).child(n))),
                    )
                    .when_some(link, |row, url| {
                        row.child(
                            Button::new(("web", i))
                                .icon(IconName::ExternalLink)
                                .tooltip("Open in browser")
                                .ghost()
                                .small()
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                    })
                    .when(secret, |row| {
                        row.child(
                            Button::new(("show", i))
                                .icon(if revealed.is_some() {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                })
                                .tooltip(format!(
                                    "{} {label}",
                                    if revealed.is_some() { "Hide" } else { "Show" }
                                ))
                                .ghost()
                                .small()
                                .on_click(cx.listener(move |d, _, _, cx| d.reveal(&show, cx))),
                        )
                    })
                    .child(self.copy_button(("copy", i), &field.name, cx)),
            );
        }
        let [main, notes] = blocks;
        list = list
            .when(split > 0, |list| list.child(main))
            .when(detail.fields.len() > split, |list| list.child(notes));
        if !detail.attachments.is_empty() {
            let files = self.render_files(&detail.attachments, live, cx);
            list = list.child(files);
        }
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .child(list)
    }

    pub fn render_browser(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(browser) = &self.browser else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let (muted, border, danger) = (theme.muted_foreground, theme.border, theme.danger);
        let name = if !browser.query.trim().is_empty() {
            "Search Results"
        } else {
            browser
                .group
                .as_ref()
                .and_then(|id| browser.groups.iter().find(|g| &g.id == id))
                .map_or("All Entries", |g| g.name.as_str())
        };
        let (side, side_text, side_border) = (
            theme.sidebar,
            theme.sidebar_foreground,
            theme.sidebar_border,
        );
        let list_background = theme.colors.list;
        let settled = browser.status.problem.is_none();
        let state_color = if settled { theme.success } else { theme.danger };
        let groups = v_flex()
            .size_full()
            .p_2()
            .bg(side)
            .text_color(side_text)
            .track_focus(&browser.groups_focus)
            .on_key_down(cx.listener(Self::group_key))
            .on_drag_move(cx.listener(Self::drag_scroll))
            .child(
                uniform_list(
                    "groups",
                    browser.lines.len() + 1,
                    cx.processor(Self::group_rows),
                )
                .track_scroll(&browser.groups_scroll)
                .flex_1(),
            )
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(side_border)
                    .text_xs()
                    .text_color(muted)
                    .child(div().size_1p5().rounded_full().bg(state_color))
                    .child(
                        div()
                            .flex_1()
                            .child(model::save_label(&browser.info, &browser.status)),
                    )
                    .child(browser.info.format.clone()),
            );
        let editable = browser.info.editable || browser.info.can_convert;
        let current = browser.group.as_ref().filter(|_| editable);
        let subject = current.and_then(|id| Subject::listed(id, &browser.groups));
        let desk = cx.entity().downgrade();
        let sorting = cx.entity().downgrade();
        let (order, reversed) = (browser.order, browser.reversed);
        let entries = v_flex()
            .size_full()
            .bg(list_background)
            .track_focus(&browser.focus)
            .on_key_down(cx.listener(Self::entry_key))
            .child(
                h_flex()
                    .px_3()
                    .h_10()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_semibold()
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(browser.rows.len().to_string()),
                    )
                    .child(
                        Button::new("order")
                            .icon(look::symbol(Symbol::ArrowUpDown))
                            .tooltip(format!(
                                "Sorted by {}, {}",
                                order.name(),
                                order.directions()[usize::from(reversed)]
                            ))
                            .ghost()
                            .xsmall()
                            .dropdown_menu(move |menu, _, _| {
                                let item = |name, on, (next, turned): (Order, bool)| {
                                    let desk = sorting.clone();
                                    PopupMenuItem::new(name).checked(on).on_click(
                                        move |_, _, cx| {
                                            _ = desk
                                                .update(cx, |d, cx| d.sort_by(next, turned, cx));
                                        },
                                    )
                                };
                                let menu = Order::ALL.into_iter().fold(menu, |menu, next| {
                                    let turned = reversed && order.keeps_direction(next);
                                    menu.item(item(next.name(), next == order, (next, turned)))
                                });
                                let [usual, other] = order.directions();
                                menu.separator()
                                    .item(item(usual, !reversed, (order, false)))
                                    .item(item(other, reversed, (order, true)))
                            }),
                    )
                    .when_some(subject, |row, subject| {
                        row.child(
                            Button::new("group-actions")
                                .icon(IconName::Ellipsis)
                                .tooltip("Group actions")
                                .ghost()
                                .xsmall()
                                .dropdown_menu(move |menu, w, cx| {
                                    subject_menu(menu, &subject, &desk, w, cx)
                                }),
                        )
                    }),
            )
            .child(if browser.rows.is_empty() {
                div()
                    .flex_1()
                    .p_5()
                    .text_color(muted)
                    .child(match (browser.loading, browser.query.trim().is_empty()) {
                        (true, _) => "",
                        (_, true) => "No entries",
                        _ => "No results",
                    })
                    .into_any_element()
            } else {
                v_flex()
                    .id("around-entries")
                    .debug_selector(|| "entries".into())
                    .flex_1()
                    .min_h_0()
                    .on_click(cx.listener(|d, _, w, cx| {
                        if let Some(browser) = &d.browser {
                            browser.focus.focus(w, cx);
                            d.open_entry(None, w, cx);
                        }
                    }))
                    .child(
                        uniform_list(
                            "entries",
                            browser.rows.len(),
                            cx.processor(Self::entry_rows),
                        )
                        .track_scroll(&browser.rows_scroll)
                        .flex_1()
                        .p_1(),
                    )
                    .into_any_element()
            });
        let detail = match (&browser.editor, &browser.detail) {
            (Some(editor), _) => self.render_editor(editor, cx).into_any_element(),
            (None, Some(detail)) => self.render_detail(detail, cx).into_any_element(),
            (None, None) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("Select an entry")
                .into_any_element(),
        };
        let widths = self.settings.values().widths();
        let window = w.viewport_size().width.as_f32();
        let widest = self.settings.values().widest(window);
        let column = |name: &'static str, child: AnyElement| {
            div()
                .size_full()
                .debug_selector(move || name.into())
                .child(child)
        };
        let desk = cx.entity().downgrade();
        v_flex()
            .size_full()
            .relative()
            .children(self.render_problem(cx))
            .children(model::read_only(&browser.info).map(|text| {
                div()
                    .id("read-only")
                    .role(Role::Status)
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .text_color(muted)
                    .child(text)
            }))
            .children(
                self.render_notice(cx)
                    .map(|notice| div().p_2().child(notice)),
            )
            .when_some(self.error.clone(), |body, error| {
                body.child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_2()
                        .child(div().flex_1().min_w_0().text_color(danger).child(error))
                        .child(
                            div().debug_selector(|| "close-error".into()).child(
                                Button::new("close-error")
                                    .icon(IconName::Close)
                                    .tooltip("Dismiss")
                                    .ghost()
                                    .xsmall()
                                    .on_click(cx.listener(|d, _, _, cx| {
                                        d.error = None;
                                        cx.notify();
                                    })),
                            ),
                        ),
                )
            })
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable(("columns", self.layout))
                        .on_resize(move |state, _, cx| {
                            let sizes = state.read(cx).sizes();
                            if let [groups, entries, ..] = sizes[..] {
                                let widths = (groups.as_f32(), entries.as_f32());
                                _ = desk.update(cx, |desk, _| desk.resized(widths));
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(px(widths.0))
                                .size_range(px(170.)..px(widest.0))
                                .fixed()
                                .child(column("column-groups", groups.into_any_element())),
                        )
                        .child(
                            resizable_panel()
                                .size(px(widths.1))
                                .size_range(px(215.)..px(widest.1))
                                .fixed()
                                .child(column("column-entries", entries.into_any_element())),
                        )
                        .child(resizable_panel().child(column("column-detail", detail))),
                ),
            )
            .children(self.render_moved(cx))
            .into_any_element()
    }

    /// Search and commands, inside the title bar. A press on them must not
    /// move the window.
    pub fn render_tools(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let browser = self.browser.as_ref()?;
        let editable = browser.info.editable || browser.info.can_convert;
        let adding = cx.entity().downgrade();
        let whole = adding.clone();
        let can_add = editable && browser.parent().is_some_and(|id| !browser.deleted(&id));
        Some(
            h_flex()
                .id("tools")
                .gap_1p5()
                .w(rems(24.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(self.file.is_none(), |row| {
                    row.child(
                        Button::new("save-database")
                            .label("Save…")
                            .primary()
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.choose_copy(None, w, cx))),
                    )
                })
                .child(
                    div().flex_1().child(
                        Input::new(&browser.search)
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true)
                            .small(),
                    ),
                )
                .when(can_add, |row| {
                    row.child(
                        Button::new("add")
                            .icon(IconName::Plus)
                            .ghost()
                            .tooltip("New entry or group")
                            .small()
                            .dropdown_menu(move |menu, _, _| {
                                let item =
                                    |label, run: fn(&mut Desk, &mut Window, &mut Context<Desk>)| {
                                        let desk = adding.clone();
                                        PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                            _ = desk.update(cx, |d, cx| run(d, w, cx));
                                        })
                                    };
                                menu.item(item("New Entry", |d, w, cx| d.new_entry(false, w, cx)))
                                    .item(item("New Credit Card", |d, w, cx| {
                                        d.new_entry(true, w, cx)
                                    }))
                                    .separator()
                                    .item(item("New Group…", |d, w, cx| {
                                        d.name_group(None, w, cx)
                                    }))
                            }),
                    )
                })
                .child(
                    Button::new("lock")
                        .icon(look::symbol(Symbol::Lock))
                        .tooltip("Lock")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|d, _, w, cx| d.request_lock(w, cx))),
                )
                .child(
                    Button::new("database")
                        .icon(IconName::Ellipsis)
                        .tooltip("Database")
                        .ghost()
                        .small()
                        .dropdown_menu(move |menu, _, _| vault_menu(menu, &whole, editable)),
                ),
        )
    }
}

/// How long the button of a copied field says so.
const MARK: Duration = Duration::from_millis(1500);
