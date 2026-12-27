//! Entries and groups dragged to another group. The move itself is the one of
//! the menu; here are its picture, its target and the way back.
use crate::{desk::Desk, model};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use kivarion_core::{Action, Group};
use std::time::Duration;

/// What is being dragged.
#[derive(Clone)]
pub struct Dragged {
    pub id: String,
    pub group: bool,
    pub parent: String,
    pub name: SharedString,
}

/// Its name under the pointer.
struct Shade {
    name: SharedString,
    at: Point<Pixels>,
}

impl Render for Shade {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pl(self.at.x + px(12.)).pt(self.at.y + px(4.)).child(
            div()
                .max_w(rems(16.))
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .text_sm()
                .shadow_md()
                .truncate()
                .child(self.name.clone()),
        )
    }
}

/// Where the pointer is while something is dragged over the groups.
#[derive(Default)]
pub struct Hover {
    over: Option<String>,
    opening: Option<Task<()>>,
    direction: f32,
    scrolling: Option<Task<()>>,
}

/// A finished move that can be taken back.
pub struct Moved {
    item: Dragged,
    text: SharedString,
    _expires: Task<()>,
}

/// How far from an edge of the groups they begin to scroll.
const EDGE: Pixels = px(24.);

fn landing(groups: &[Group], item: &Dragged, target: &str) -> Option<Action> {
    let moved = item.group.then_some(item.id.as_str());
    let bin = |g: &Group| g.id == target && g.recycle_bin && g.trash_enabled;
    if groups.iter().any(bin) {
        Some(Action::Trash)
    } else {
        model::accepts(groups, &item.parent, moved, target).then(|| Action::Move(target.to_owned()))
    }
}

/// Lets a row be dragged, with its name under the pointer.
pub fn draggable(row: Stateful<Div>, item: Option<Dragged>) -> Stateful<Div> {
    row.when_some(item, |row, item| {
        row.on_drag(item, |item, at, _, cx| {
            let name = item.name.clone();
            cx.new(|_| Shade { name, at })
        })
    })
}

impl Desk {
    /// Lets a row of a group take what is dropped on it.
    pub fn accepting(row: Stateful<Div>, id: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let (desk, target, over) = (cx.entity().downgrade(), id.clone(), id.clone());
        row.can_drop(move |item, _, cx| {
            let (Some(item), Some(desk)) = (item.downcast_ref::<Dragged>(), desk.upgrade()) else {
                return false;
            };
            let browser = desk.read(cx).browser.as_ref();
            browser.is_some_and(|b| landing(&b.groups, item, &target).is_some())
        })
        .drag_over::<Dragged>(|style, _, _, cx| {
            let accent = cx.theme().primary;
            style.bg(accent.opacity(0.18)).border_color(accent)
        })
        .on_drag_move(
            cx.listener(move |d, event: &DragMoveEvent<Dragged>, _, cx| {
                let inside = event.bounds.contains(&event.event.position);
                d.drag_over(&over, inside, cx);
            }),
        )
        .on_drop(cx.listener(move |d, item: &Dragged, w, cx| d.drop_on(item, &id, w, cx)))
    }

    /// Opens a collapsed group the pointer rests on.
    fn drag_over(&mut self, id: &str, inside: bool, cx: &mut Context<Self>) {
        let hover = &mut self.hover;
        let known = hover.over.as_deref() == Some(id);
        if inside == known {
            return;
        }
        hover.over = inside.then(|| id.to_owned());
        hover.opening = inside.then(|| {
            let id = id.to_owned();
            cx.spawn(async move |desk, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                _ = desk.update(cx, |desk, cx| {
                    if cx.has_active_drag()
                        && desk.hover.direction == 0.
                        && let Some(browser) = &mut desk.browser
                    {
                        browser.expand(&id);
                        cx.notify();
                    }
                });
            })
        });
    }

    /// Scrolls the groups while the pointer is held at their edge.
    pub fn drag_scroll(
        &mut self,
        event: &DragMoveEvent<Dragged>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = &self.browser else { return };
        let bounds = browser.groups_scroll.0.borrow().base_handle.bounds();
        let at = event.event.position;
        let direction = if at.x < bounds.left() || at.x > bounds.right() {
            0.
        } else if at.y < bounds.top() + EDGE {
            1.
        } else if at.y > bounds.bottom() - EDGE {
            -1.
        } else {
            0.
        };
        if direction == self.hover.direction {
            return;
        }
        self.hover.direction = direction;
        self.hover.scrolling = (direction != 0.).then(|| {
            cx.spawn(async move |desk, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(16))
                        .await;
                    let more = desk.update(cx, |desk, cx| desk.scroll_step(cx));
                    if !more.unwrap_or(false) {
                        break;
                    }
                }
            })
        });
    }

    fn scroll_step(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(browser) = self.browser.as_ref().filter(|_| cx.has_active_drag()) else {
            self.hover.direction = 0.;
            return false;
        };
        let handle = browser.groups_scroll.0.borrow().base_handle.clone();
        let mut offset = handle.offset();
        let next = offset.y + px(6.) * self.hover.direction;
        offset.y = next.clamp(-handle.max_offset().y, px(0.));
        handle.set_offset(offset);
        cx.notify();
        true
    }

    /// Nothing stays under the pointer, as when the database is locked.
    pub fn end_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.hover = Hover::default();
        cx.stop_active_drag(w)
    }

    pub fn drop_on(
        &mut self,
        item: &Dragged,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover = Hover::default();
        let Some(browser) = &self.browser else { return };
        let Some(action) = landing(&browser.groups, item, target) else {
            return;
        };
        if matches!(action, Action::Trash) {
            return self.relocate(item.id.clone(), item.group, action, w, cx);
        }
        let (item, target) = (item.clone(), target.to_owned());
        let text = format!("Moved “{}” to “{}”", item.name, browser.group_name(&target));
        self.edit(w, cx, move |desk, w, cx| {
            if desk.move_here(&item, &target, w, cx)
                && let Some(browser) = &mut desk.browser
            {
                let expires = cx.spawn(async move |desk, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(10))
                        .await;
                    _ = desk.update(cx, |desk, cx| {
                        if let Some(browser) = &mut desk.browser {
                            browser.moved = None;
                            cx.notify();
                        }
                    });
                });
                browser.moved = Some(Moved {
                    item,
                    text: text.into(),
                    _expires: expires,
                });
            }
        });
    }

    /// Moves without leaving the list that is shown.
    fn move_here(
        &mut self,
        item: &Dragged,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(browser) = &mut self.browser else {
            return false;
        };
        let action = Action::Move(target.to_owned());
        let result = browser
            .session
            .relocate(item.id.clone(), item.group, action)
            .and_then(|_| browser.reload_groups());
        if let Err(error) = result {
            self.fail(error, cx);
            return false;
        }
        browser.read_status();
        if item.group {
            browser.expand(target);
            // The path in the card may have changed.
            browser.show(browser.entry.clone());
        } else {
            browser.moved_entry(&item.id, target, w, cx);
        }
        cx.notify();
        true
    }

    pub fn undo_move(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(moved) = self.browser.as_ref().and_then(|b| b.moved.as_ref()) else {
            return;
        };
        let item = moved.item.clone();
        self.edit(w, cx, move |desk, w, cx| {
            let back = item.parent.clone();
            desk.move_here(&item, &back, w, cx);
        });
    }

    pub fn render_moved(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let moved = self.browser.as_ref()?.moved.as_ref()?;
        let theme = cx.theme();
        Some(
            div()
                .absolute()
                .bottom_4()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    h_flex()
                        .id("moved")
                        .role(Role::Status)
                        .aria_label(moved.text.clone())
                        .occlude()
                        .max_w(rems(32.))
                        .gap_3()
                        .pl_4()
                        .pr_2()
                        .py_1p5()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_lg()
                        .child(div().min_w_0().truncate().child(moved.text.clone()))
                        .child(
                            Button::new("undo-move")
                                .label("Undo")
                                .ghost()
                                .small()
                                .font_medium()
                                .on_click(cx.listener(|d, _, w, cx| d.undo_move(w, cx))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Dragged, Group, landing};

    #[test]
    fn a_dragged_item_lands_only_where_it_can_be_moved() {
        let group = |id: &str, parent: Option<&str>| Group {
            id: id.into(),
            parent_id: parent.map(Into::into),
            name: id.into(),
            count: 0,
            custom_icon: None,
            recycle_bin: id == "bin",
            trash_enabled: true,
        };
        let groups = [
            group("root", None),
            group("a", Some("root")),
            group("b", Some("a")),
            group("bin", Some("root")),
            group("old", Some("bin")),
        ];
        let item = |id: &str, group, parent: &str| Dragged {
            id: id.into(),
            group,
            parent: parent.into(),
            name: "".into(),
        };
        let lands = |item: &Dragged| {
            let ids = groups.iter().map(|g| g.id.as_str());
            let found = ids.filter_map(|id| match landing(&groups, item, id)? {
                Action::Move(to) => Some(to),
                Action::Trash => Some("trash".into()),
                _ => None,
            });
            found.collect::<Vec<_>>()
        };
        assert_eq!(lands(&item("entry", false, "a")), ["root", "b", "trash"]);
        assert_eq!(lands(&item("a", true, "root")), ["trash"]);
        assert_eq!(lands(&item("b", true, "a")), ["root", "trash"]);
    }
}
