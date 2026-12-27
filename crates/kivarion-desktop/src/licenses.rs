//! The notices of everything linked into the app. scripts/licenses.py writes
//! the list while a package is being built; other builds have none.
use crate::desk::Desk;
use gpui::*;
use gpui_component::{
    ActiveTheme as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Textarea, TextareaState},
    v_flex,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Component {
    name: String,
    version: String,
    license: String,
    url: String,
    text: String,
}

/// A page of the settings window.
pub struct Licenses {
    list: Vec<Component>,
    selected: usize,
    text: Entity<TextareaState>,
    scroll: UniformListScrollHandle,
}

fn file() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = program.parent()?;
    Some(folder.join(if cfg!(target_os = "macos") {
        "../Resources/Licenses.json"
    } else if cfg!(windows) {
        "Licenses.json"
    } else {
        "../share/kivarion/Licenses.json"
    }))
}

fn load(file: &Path) -> Vec<Component> {
    let data = std::fs::read(file).unwrap_or_default();
    serde_json::from_slice(&data).unwrap_or_default()
}

pub fn count() -> usize {
    file().map_or(0, |file| load(&file).len())
}

impl Desk {
    pub fn show_licenses(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(w, cx);
        if !self.options {
            return;
        }
        let list = file().map_or(vec![], |file| load(&file));
        self.licenses = Some(Licenses {
            text: Self::license_text(list.first(), w, cx),
            list,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        });
        cx.notify();
    }

    /// A new field for each one: the old one keeps its place in the text.
    fn license_text(
        component: Option<&Component>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        let text = component.map_or("", |c| c.text.as_str()).to_owned();
        cx.new(|cx| TextareaState::new(w, cx).default_value(text))
    }

    pub fn pick_license(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(shown) = &mut self.licenses
            && index < shown.list.len()
        {
            shown.selected = index;
            shown.text = Self::license_text(shown.list.get(index), w, cx);
            shown.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub fn license_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.licenses.as_ref().map(|shown| shown.selected) else {
            return false;
        };
        match key {
            "down" => self.pick_license(at + 1, w, cx),
            "up" => self.pick_license(at.saturating_sub(1), w, cx),
            _ => return false,
        }
        true
    }

    pub fn render_licenses(&self, shown: &Licenses, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let Some(component) = shown.list.get(shown.selected) else {
            return div()
                .flex_1()
                .text_color(theme.muted_foreground)
                .child("The list is part of the packaged app.")
                .into_any_element();
        };
        let desk = cx.entity();
        let list = uniform_list("components", shown.list.len(), move |range, _, cx| {
            let (chosen, over) = (cx.theme().list_active, cx.theme().list_hover);
            let muted = cx.theme().muted_foreground;
            let Some(shown) = &desk.read(cx).licenses else {
                return vec![];
            };
            let rows = range.filter_map(|i| {
                let item = shown.list.get(i)?;
                let (desk, on) = (desk.clone(), shown.selected == i);
                let about = format!("{} \u{b7} {}", item.version, item.license);
                let row = v_flex()
                    .id(i)
                    .role(Role::ListBoxOption)
                    .aria_selected(on)
                    .aria_label(item.name.clone())
                    .w_full()
                    .h(rems(2.75))
                    .px_2()
                    .justify_center()
                    .rounded_md()
                    .child(div().text_sm().truncate().child(item.name.clone()))
                    .child(div().text_xs().text_color(muted).truncate().child(about))
                    .on_click(move |_, w, cx| {
                        desk.update(cx, |desk, cx| desk.pick_license(i, w, cx));
                    });
                Some(if on {
                    row.bg(chosen)
                } else {
                    row.hover(|row| row.bg(over))
                })
            });
            rows.collect()
        });
        let url = component.url.clone();
        h_flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .gap_4()
            .child(
                list.track_scroll(&shown.scroll)
                    .w(rems(15.))
                    .flex_shrink_0()
                    .h_full(),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        h_flex()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .child(format!("{} {}", component.name, component.version)),
                            )
                            .child(
                                Button::new("site")
                                    .label("Website")
                                    .ghost()
                                    .small()
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            ),
                    )
                    .child(
                        div().relative().flex_1().min_h_0().text_sm().child(
                            Textarea::new(&shown.text)
                                .readonly(true)
                                .aria_label("License text")
                                .h(relative(1.)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_list_is_read_as_the_script_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Licenses.json");
        assert!(super::load(&file).is_empty());
        std::fs::write(
            &file,
            r#"[{"name": "a", "version": "1", "license": "MIT", "url": "https://a.example", "text": "A"}]"#,
        )
        .unwrap();
        assert_eq!(super::load(&file)[0].text, "A");
    }
}
