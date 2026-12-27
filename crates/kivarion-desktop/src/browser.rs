//! An open database: groups, entries and one entry.
use crate::{
    desk::Desk,
    model::{self, Line, Opened, Order},
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use kivarion_core::{CARD_TEMPLATE, Detail, Group, Info, Row, Session};
use std::{collections::HashSet, ops::Range, sync::Arc, time::Duration};

pub struct Browser {
    pub session: Arc<Session>,
    pub focus: FocusHandle,
    pub search: Entity<InputState>,
    _searching: Subscription,
    info: Info,
    groups: Vec<Group>,
    collapsed: HashSet<String>,
    lines: Vec<Line>,
    groups_focus: FocusHandle,
    groups_scroll: UniformListScrollHandle,
    /// `None` shows all entries.
    pub group: Option<String>,
    query: String,
    order: Order,
    pub rows: Vec<Row>,
    rows_scroll: UniformListScrollHandle,
    pub entry: Option<String>,
    pub detail: Option<Detail>,
    /// The one secret shown as text.
    pub revealed: Option<(String, String)>,
    listing: Option<Task<()>>,
    pub loading: bool,
}

impl Browser {
    pub fn new(
        session: Arc<Session>,
        opened: Opened,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search all entries"));
        let searching = cx.subscribe_in(&search, w, |desk, input, event, w, cx| {
            if let (InputEvent::Change, Some(browser)) = (event, &mut desk.browser) {
                let query = input.read(cx).value().to_string();
                if query != browser.query {
                    browser.query = query;
                    browser.refresh(w, cx);
                }
            }
        });
        let collapsed = HashSet::new();
        Self {
            lines: model::lines(&opened.groups, &collapsed),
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
            rows: vec![],
            rows_scroll: UniformListScrollHandle::new(),
            entry: None,
            detail: None,
            revealed: None,
            listing: None,
            loading: false,
        }
    }

    /// Lists again. Replacing the task drops the answer of the previous one.
    pub fn refresh(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        self.show(None);
        self.rows.clear();
        self.loading = true;
        let (session, group, query, order) = (
            self.session.clone(),
            self.group.clone(),
            self.query.clone(),
            self.order,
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
                    order.sort(&mut rows);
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
        self.detail = id.as_deref().and_then(|id| self.session.get_entry(id).ok());
        self.entry = id.filter(|_| self.detail.is_some());
    }

    fn toggle(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
        self.lines = model::lines(&self.groups, &self.collapsed);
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

impl Desk {
    pub fn select_group(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        if browser.group == id && browser.query.is_empty() {
            return;
        }
        browser.group = id;
        browser.query.clear();
        let search = browser.search.clone();
        browser.refresh(w, cx);
        search.update(cx, |input, cx| input.set_value("", w, cx));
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
                browser.toggle(&id);
                cx.notify();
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

    pub fn entry_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            browser.show(None);
        } else {
            let at = browser
                .entry
                .as_ref()
                .and_then(|id| browser.rows.iter().position(|r| &r.id == id));
            let Some(next) = step(key, at, browser.rows.len()) else {
                return;
            };
            let id = browser.rows[next].id.clone();
            browser.show(Some(id));
            browser
                .rows_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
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
        self.copy(model::for_copy(card, name, value), secret, cx);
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
        let theme = cx.theme();
        let (active, hover) = (theme.list_active, theme.list_hover);
        let muted = theme.muted_foreground;
        let current = browser.group_line();
        range
            .map(|i| {
                let line = i.checked_sub(1).and_then(|i| browser.lines.get(i));
                let group = line.map(|l| &browser.groups[l.index]);
                let id = group.map(|g| g.id.clone());
                let (name, count) =
                    group.map_or(("All Entries", None), |g| (g.name.as_str(), Some(g.count)));
                let name = SharedString::from(name.to_owned());
                let toggle = id.clone();
                h_flex()
                    .id(("group", i))
                    .role(Role::TreeItem)
                    .aria_label(name.clone())
                    .aria_selected(i == current)
                    .when_some(line.filter(|l| l.folder), |row, l| {
                        row.aria_expanded(l.open)
                    })
                    .h(px(30.))
                    .w_full()
                    .px_2()
                    .pl(px(8. + 14. * line.map_or(0, |l| l.depth) as f32))
                    .gap_1()
                    .rounded_md()
                    .when(i == current, |row| row.bg(active))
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
                                    if let (Some(b), Some(id)) = (&mut d.browser, &toggle) {
                                        b.toggle(id);
                                        cx.notify();
                                    }
                                }))
                        },
                    ))
                    .child(
                        Icon::new(match group {
                            None => IconName::Inbox,
                            Some(_) => IconName::Folder,
                        })
                        .small()
                        .text_color(muted),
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
                    }))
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
        let (active, hover) = (theme.list_active, theme.list_hover);
        let muted = theme.muted_foreground;
        range
            .filter_map(|i| Some((i, browser.rows.get(i)?)))
            .map(|(i, row)| {
                let selected = browser.entry.as_ref() == Some(&row.id);
                let id = row.id.clone();
                let title = SharedString::from(model::title(row).to_owned());
                v_flex()
                    .id(("entry", i))
                    .role(Role::ListBoxOption)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .h(px(48.))
                    .w_full()
                    .px_3()
                    .justify_center()
                    .rounded_md()
                    .when(selected, |row| row.bg(active))
                    .when(!selected, |row| row.hover(move |s| s.bg(hover)))
                    .child(div().truncate().child(title))
                    .when(!row.username.is_empty(), |line| {
                        line.child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(muted)
                                .child(row.username.clone()),
                        )
                    })
                    .on_click(cx.listener(move |d, event: &ClickEvent, w, cx| {
                        if let Some(b) = &mut d.browser {
                            b.focus.focus(w, cx);
                            // As in the list of the Swift client.
                            let off =
                                event.modifiers().secondary(cx) && b.entry.as_ref() == Some(&id);
                            b.show((!off).then(|| id.clone()));
                            cx.notify();
                        }
                    }))
                    .into_any_element()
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
        let mut list = v_flex().gap_3().p_5();
        list = list.child(
            div()
                .text_xl()
                .font_semibold()
                .child(model::title(&detail.row).to_owned()),
        );
        for (i, field) in detail.fields.iter().enumerate() {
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
            let (show, copy) = (field.name.clone(), field.name.clone());
            list = list.child(
                h_flex()
                    .items_start()
                    .gap_2()
                    .pb_3()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child(label.to_owned()))
                            .child(
                                div()
                                    .when(secret, |value| value.font_family(mono.clone()))
                                    .child(text),
                            ),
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
                    .child(
                        Button::new(("copy", i))
                            .icon(IconName::Copy)
                            .tooltip(format!("Copy {label}"))
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |d, _, _, cx| d.copy_field(&copy, cx))),
                    ),
            );
        }
        for file in &detail.attachments {
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::File).small().text_color(muted))
                    .child(div().truncate().child(file.name.clone())),
            );
        }
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .child(list)
    }

    pub fn render_browser(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let groups = v_flex()
            .size_full()
            .p_2()
            .track_focus(&browser.groups_focus)
            .on_key_down(cx.listener(Self::group_key))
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
                div()
                    .p_1()
                    .text_xs()
                    .text_color(muted)
                    .child(format!("{} · read-only trial", browser.info.format)),
            );
        let entries = v_flex()
            .size_full()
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
                            .label(browser.order.name())
                            .tooltip("Change the order")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|d, _, _, cx| {
                                if let Some(b) = &mut d.browser {
                                    b.order = b.order.next();
                                    b.order.sort(&mut b.rows);
                                    cx.notify();
                                }
                            })),
                    ),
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
                uniform_list(
                    "entries",
                    browser.rows.len(),
                    cx.processor(Self::entry_rows),
                )
                .track_scroll(&browser.rows_scroll)
                .flex_1()
                .p_1()
                .into_any_element()
            });
        let detail = match &browser.detail {
            Some(detail) => self.render_detail(detail, cx).into_any_element(),
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child("Select an entry")
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h_12()
                    .px_3()
                    .gap_3()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div().flex_1().child(
                            Input::new(&browser.search)
                                .prefix(Icon::new(IconName::Search).small())
                                .cleanable(true)
                                .small(),
                        ),
                    )
                    .child(
                        Button::new("lock")
                            .label("Lock")
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.lock(w, cx))),
                    ),
            )
            .when_some(self.error.clone(), |body, error| {
                body.child(div().px_3().py_1().text_color(danger).child(error))
            })
            .child(
                div().flex_1().min_h_0().child(
                    h_resizable("columns")
                        .child(
                            resizable_panel()
                                .size(px(230.))
                                .size_range(px(170.)..px(420.))
                                .child(groups),
                        )
                        .child(
                            resizable_panel()
                                .size(px(320.))
                                .size_range(px(215.)..px(520.))
                                .child(entries),
                        )
                        .child(resizable_panel().child(detail)),
                ),
            )
            .into_any_element()
    }
}
