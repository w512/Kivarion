//! Attachments, icons and history of the entry on screen.
use crate::{
    browser::Browser,
    desk::Desk,
    look::{self, NAMES},
    model,
    site::{self, Source},
    vault::{KeyForm, RestoreForm},
    view::View,
};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as Symbol;
use kivarion_core::{Attachment, Change, ChangeKind, Error, IconChoice, Version};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// An attachment above this is worth a question: every save encrypts it again.
const LARGE: u64 = 10 * 1024 * 1024;
const ICON_LIMIT: u64 = site::LIMIT;
const NOT_AN_IMAGE: &str =
    "This file is not a supported image (PNG, JPEG, GIF, WebP, BMP, ICO or SVG) under 256 KB.";

/// A window over the database; it goes away with it.
pub enum Panel {
    History {
        entry: String,
        title: String,
        versions: Vec<Version>,
        selected: usize,
    },
    Icons {
        /// The request for a site icon whose answer is awaited.
        asking: Option<usize>,
    },
    Restore(RestoreForm),
    Key(KeyForm),
    File {
        name: String,
        view: View,
    },
}

pub fn date(ms: Option<i64>) -> String {
    ms.and_then(chrono::DateTime::from_timestamp_millis)
        .map_or("Unknown date".into(), |date| {
            let local = date.with_timezone(&chrono::Local);
            local.format("%-d %b %Y, %H:%M").to_string()
        })
}

fn shown(change: &Change, value: Option<&String>) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    match change.kind {
        ChangeKind::Field if change.secret => "••••••••".into(),
        ChangeKind::Field => value.clone(),
        ChangeKind::Attachment => model::bytes(value.parse().unwrap_or(0)),
        ChangeKind::Icon => match value.strip_prefix("standard:") {
            Some(id) => {
                let name = id.parse().ok().and_then(|id: usize| NAMES.get(id));
                name.copied().unwrap_or("Key").into()
            }
            None => "Custom icon".into(),
        },
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

impl Desk {
    pub fn same(&self, session: &Arc<kivarion_core::Session>) -> bool {
        let same = |b: &Browser| Arc::ptr_eq(&b.session, session);
        self.browser.as_ref().is_some_and(same)
    }

    /// The entry on screen, unless it is in the Recycle Bin.
    fn subject(&self) -> Option<(Arc<kivarion_core::Session>, String)> {
        let browser = self.browser.as_ref()?;
        let row = &browser.detail.as_ref()?.row;
        let live = !browser.deleted(&row.group_id);
        live.then(|| (browser.session.clone(), row.id.clone()))
    }

    /// Runs `then` with the chosen file if the same database is still open.
    pub fn choose_file(
        &mut self,
        button: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, PathBuf, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        let Some(session) = self.browser.as_ref().map(|b| b.session.clone()) else {
            return;
        };
        self.dialog_opened();
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(button.into()),
        });
        cx.spawn_in(w, async move |desk, cx| {
            let chosen = answer.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.dialog_closed(w, cx);
                match chosen {
                    _ if !desk.same(&session) => {}
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            then(desk, path, w, cx);
                        }
                    }
                    Ok(Err(_)) => desk.tell("The system file dialog is not available.", cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub fn tell(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(text.into());
        cx.notify();
    }

    /// Runs `then` with the name for a file that can be attached.
    pub fn attachable(
        &mut self,
        path: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, String, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        if self.prompt.is_some() {
            return;
        }
        let name = file_name(path);
        if !kivarion_core::valid_attachment_name(&name) {
            return self.tell("This file name cannot be used for an attachment.", cx);
        }
        let size = match std::fs::metadata(path) {
            Ok(file) if file.is_file() => file.len(),
            _ => return self.fail(Error::Access, cx),
        };
        if size <= LARGE {
            return then(self, name, w, cx);
        }
        let text = format!(
            "“{name}” is {}. The whole database is written again with every change, \
             so a large file makes each save slower.",
            model::bytes(size)
        );
        self.ask(
            ("Add a large file?", text),
            &["Add", "Cancel"],
            None,
            w,
            cx,
            |desk, choice, _, w, cx| {
                if choice == 0 {
                    then(desk, name, w, cx);
                }
            },
        );
    }

    /// The questions about a draft and an old format come before the dialog.
    pub fn choose_entry_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, |desk, w, cx| {
            let Some((_, id)) = desk.subject() else {
                return;
            };
            desk.choose_file("Add", w, cx, move |desk, path, w, cx| {
                desk.attach_to_entry(id, path, w, cx);
            });
        });
    }

    pub fn attach_to_entry(
        &mut self,
        id: String,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = path.clone();
        self.attachable(&from, w, cx, move |desk, name, w, cx| {
            desk.read_file(path, w, cx, move |desk, data, w, cx| {
                desk.change_entry(id, w, cx, move |session, id| {
                    session.add_attachment(id, &name, data).map(|_| ())
                });
            });
        });
    }

    fn read_file(
        &mut self,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, Vec<u8>, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        let Some(session) = self.browser.as_ref().map(|b| b.session.clone()) else {
            return;
        };
        let work = cx.background_spawn(async move { std::fs::read(path) });
        cx.spawn_in(w, async move |desk, cx| {
            let data = work.await;
            _ = desk.update_in(cx, |desk, w, cx| match data {
                _ if !desk.same(&session) => {}
                Ok(data) => then(desk, data, w, cx),
                Err(_) => desk.fail(Error::Access, cx),
            });
        })
        .detach();
    }

    /// Changes this entry, and only while it is the one on screen: the
    /// person may have opened another one while a file was being chosen.
    fn change_entry(
        &mut self,
        id: String,
        w: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&kivarion_core::Session, &str) -> Result<(), Error> + 'static,
    ) {
        if !self.free() {
            return self.fail(Error::Busy, cx);
        }
        self.edit(w, cx, move |desk, w, cx| {
            let Some((session, _)) = desk.subject().filter(|(_, shown)| *shown == id) else {
                return desk.tell("Another entry was opened. Nothing was changed.", cx);
            };
            match change(&session, &id) {
                Ok(()) => desk.renewed(id, w, cx),
                Err(error) => desk.fail(error, cx),
            }
        });
    }

    pub fn ask_rename(&mut self, old: String, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, move |desk, w, cx| {
            let Some((_, id)) = desk.subject() else {
                return;
            };
            desk.ask_name(
                "Rename Attachment",
                ("Name", old.clone()),
                &["Rename", "Cancel"],
                w,
                cx,
                move |desk, choice, new, w, cx| {
                    if choice != 0 || new == old {
                        return;
                    }
                    if !kivarion_core::valid_attachment_name(&new) {
                        return desk.tell("This name cannot be used for an attachment.", cx);
                    }
                    let taken = desk.browser.as_ref().and_then(|b| b.detail.as_ref());
                    let taken = taken.is_some_and(|d| {
                        let same = |a: &Attachment| a.name.to_lowercase() == new.to_lowercase();
                        d.attachments.iter().any(|a| a.name != old && same(a))
                    });
                    if taken {
                        let text = format!("Another attachment is already named “{new}”.");
                        return desk.tell(text, cx);
                    }
                    desk.change_entry(id, w, cx, move |session, id| {
                        session.rename_attachment(id, &old, &new)
                    });
                },
            );
        });
    }

    pub fn ask_remove(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, move |desk, w, cx| {
            let Some((_, id)) = desk.subject() else {
                return;
            };
            desk.ask(
                (
                    format!("Delete “{name}”?"),
                    "It stays in the history of the entry and can be restored from there.",
                ),
                &["Delete", "Cancel"],
                Some(0),
                w,
                cx,
                move |desk, choice, _, w, cx| {
                    if choice == 0 {
                        desk.change_entry(id, w, cx, move |session, id| {
                            session.remove_attachment(id, &name)
                        });
                    }
                },
            );
        });
    }

    pub fn choose_export(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser.as_ref().filter(|_| self.free()) else {
            return;
        };
        let session = browser.session.clone();
        let Some(id) = browser.entry.clone() else {
            return;
        };
        // Not the folder of the database: that one is often synchronised.
        let home = std::env::home_dir().unwrap_or_else(|| ".".into());
        let folder = Some(home.join("Downloads")).filter(|f| f.is_dir());
        self.dialog_opened();
        let answer = cx.prompt_for_new_path(&folder.unwrap_or(home), Some(&name));
        cx.spawn_in(w, async move |desk, cx| {
            let chosen = answer.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.dialog_closed(w, cx);
                match chosen {
                    _ if !desk.same(&session) => {}
                    Ok(Ok(Some(path))) => desk.export(id, name, path, w, cx),
                    Ok(Err(_)) => desk.tell("The system file dialog is not available.", cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub fn export(
        &mut self,
        id: String,
        name: String,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.browser.as_ref().map(|b| b.session.clone()) else {
            return;
        };
        self.error = None;
        let file = file_name(&path);
        let mut keep = self.keys.clone();
        keep.extend(self.settings.values().key_files().cloned());
        let work = cx.background_spawn({
            let session = session.clone();
            async move { session.export_attachment(&id, &name, &path, &keep) }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            _ = desk.update(cx, |desk, cx| match result {
                _ if !desk.same(&session) => {}
                Ok(()) => {}
                Err(Error::Access) => desk.tell(
                    format!("Could not write “{file}”. Check the folder and permissions."),
                    cx,
                ),
                Err(Error::Invalid) => desk.tell(
                    format!(
                        "“{file}” belongs to the open database, its backups or a key file. \
                         Nothing was replaced. Choose another name or folder."
                    ),
                    cx,
                ),
                Err(error) => desk.fail(error, cx),
            });
        })
        .detach();
    }

    pub fn open_panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.panel_focus.focus(w, cx);
        if let Some(browser) = &mut self.browser {
            browser.panel = Some(panel);
        }
        cx.notify();
    }

    pub fn close_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser {
            browser.panel = None;
            browser.focus.focus(w, cx);
        }
        cx.notify();
    }

    /// Reading it changes nothing, so a read-only database has it too.
    pub fn open_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.free() {
            return;
        }
        self.settle(w, cx, |desk, w, cx| {
            let Some(browser) = &desk.browser else { return };
            let Some(detail) = &browser.detail else {
                return;
            };
            let entry = detail.row.id.clone();
            let title = model::title(&detail.row).to_owned();
            match browser.session.history(&entry) {
                Ok(versions) => {
                    let panel = Panel::History {
                        entry,
                        title,
                        versions,
                        selected: 0,
                    };
                    desk.open_panel(panel, w, cx);
                }
                Err(error) => desk.fail(error, cx),
            }
        });
    }

    pub fn ask_restore(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let panel = self.browser.as_ref().and_then(|b| b.panel.as_ref());
        let Some(Panel::History {
            entry,
            versions,
            selected,
            ..
        }) = panel
        else {
            return;
        };
        let Some(version) = versions.get(*selected) else {
            return;
        };
        let (id, index) = (entry.clone(), version.index);
        let text = format!(
            "The entry gets the fields, attachments and icon it had on {}. \
             Its current state is kept as the newest history version.",
            date(version.modified_ms)
        );
        self.ask(
            ("Restore this version?", text),
            &["Restore", "Cancel"],
            None,
            w,
            cx,
            move |desk, choice, _, w, cx| {
                if choice == 0 {
                    desk.close_panel(w, cx);
                    desk.change_entry(id, w, cx, move |session, id| {
                        session.restore_version(id, index)
                    });
                }
            },
        );
    }

    /// Deletes the version that is chosen, or all of them.
    pub fn ask_delete_versions(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        let panel = self.browser.as_ref().and_then(|b| b.panel.as_ref());
        let Some(Panel::History {
            entry,
            versions,
            selected,
            ..
        }) = panel
        else {
            return;
        };
        let Some(version) = versions.get(*selected) else {
            return;
        };
        let (id, at) = (entry.clone(), *selected);
        let index = (!all).then_some(version.index);
        let (title, what) = if all {
            let text = "All earlier versions of the entry are deleted".to_owned();
            ("Delete all versions?", text)
        } else {
            let when = date(version.modified_ms);
            (
                "Delete this version?",
                format!("The version of {when} is deleted"),
            )
        };
        let text = format!(
            "{what}, with the attachments only kept there. The entry itself does not change. \
             Backups made before still have what is deleted."
        );
        self.ask(
            (title, text),
            &["Delete", "Cancel"],
            Some(0),
            w,
            cx,
            move |desk, choice, _, w, cx| {
                if choice != 0 {
                    return;
                }
                desk.close_panel(w, cx);
                desk.edit(w, cx, move |desk, w, cx| {
                    let Some((session, _)) = desk.subject().filter(|(_, shown)| *shown == id)
                    else {
                        return;
                    };
                    if let Err(error) = session.delete_versions(&id, index) {
                        return desk.fail(error, cx);
                    }
                    // Its row in the list is the same as before.
                    if let Some(browser) = &mut desk.browser {
                        browser.read_status();
                        browser.show(Some(id));
                    }
                    // The next one takes its place in the list.
                    desk.open_history(w, cx);
                    desk.pick_version(at, cx);
                });
            },
        );
    }

    pub fn open_icons(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit(w, cx, |desk, w, cx| {
            if desk.subject().is_some() {
                desk.open_panel(Panel::Icons { asking: None }, w, cx);
            }
        });
    }

    pub fn set_icon(&mut self, choice: IconChoice, w: &mut Window, cx: &mut Context<Self>) {
        self.close_panel(w, cx);
        if let Some((_, id)) = self.subject() {
            self.change_entry(id, w, cx, move |session, id| {
                session.set_icon(id, choice).map(|_| ())
            });
        }
    }

    fn choose_icon(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_panel(w, cx);
        let Some((_, id)) = self.subject() else {
            return;
        };
        self.choose_file("Choose", w, cx, move |desk, path, w, cx| {
            desk.icon_from(id, path, w, cx);
        });
    }

    fn domain(&self) -> Option<String> {
        site::domain(&self.browser.as_ref()?.detail.as_ref()?.url)
    }

    /// The panel stays open meanwhile; closing it drops the answer.
    pub fn download_icon(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.download_from(Source::Service, w, cx);
    }

    fn download_from(&mut self, source: Source, w: &mut Window, cx: &mut Context<Self>) {
        let Some(domain) = self.domain().filter(|_| self.settings.values().site_icons) else {
            return;
        };
        let Some((session, id)) = self.subject() else {
            return;
        };
        self.requests += 1;
        let (number, fetch) = (self.requests, self.fetch.clone());
        let panel = self.browser.as_mut().and_then(|b| b.panel.as_mut());
        let Some(Panel::Icons { asking }) = panel else {
            return;
        };
        if asking.replace(number).is_some() {
            return;
        }
        cx.notify();
        let asked = domain.clone();
        let direct = self.settings.values().site_direct;
        let work = cx.background_spawn(async move {
            let ask = |source| fetch(&asked, source).filter(|d| look::picture(d.clone()).is_some());
            let first = ask(source);
            if first.is_none() && source == Source::Service && direct {
                ask(Source::Site)
            } else {
                first
            }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let data = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                let panel = desk.browser.as_ref().and_then(|b| b.panel.as_ref());
                let ours =
                    matches!(panel, Some(Panel::Icons { asking }) if *asking == Some(number));
                if !desk.same(&session) || !ours {
                    return;
                }
                desk.close_panel(w, cx);
                if desk.domain().as_ref() != Some(&domain) || !desk.settings.values().site_icons {
                    return;
                }
                match data {
                    Some(data) => desk.change_entry(id, w, cx, move |session, id| {
                        let name = Some(domain);
                        let choice = IconChoice::Image { data, name };
                        session.set_icon(id, choice).map(|_| ())
                    }),
                    None if source == Source::Service && !direct => {
                        desk.ask_site(domain, id, w, cx);
                    }
                    None => desk.no_icon(&domain, cx),
                }
            });
        })
        .detach();
    }

    fn no_icon(&mut self, domain: &str, cx: &mut Context<Self>) {
        self.tell(format!("No icon of {domain} could be downloaded."), cx);
    }

    /// Once, for those who agreed to icon.horse only.
    fn ask_site(&mut self, domain: String, id: String, w: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            (
                format!("Look for an icon on {domain}?"),
                "icon.horse has no icon of this site. Kivarion can ask the site itself, which \
                 then sees the address of your computer. Nothing else of the entry is sent. \
                 You will not be asked again.",
            ),
            &["Ask the Site", "Cancel"],
            None,
            w,
            cx,
            move |desk, choice, _, w, cx| {
                if choice != 0 {
                    return desk.no_icon(&domain, cx);
                }
                desk.set_option(w, cx, |v| v.site_direct = true);
                let same = desk.subject().is_some_and(|(_, now)| now == id);
                if same && desk.free() && desk.domain().as_ref() == Some(&domain) {
                    desk.open_panel(Panel::Icons { asking: None }, w, cx);
                    desk.download_from(Source::Site, w, cx);
                }
            },
        );
    }

    /// The size is checked before the file is read.
    pub fn icon_from(&mut self, id: String, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        match std::fs::metadata(&path) {
            Ok(file) if file.is_file() && file.len() <= ICON_LIMIT => {}
            Ok(_) => return self.tell(NOT_AN_IMAGE, cx),
            Err(_) => return self.fail(Error::Access, cx),
        }
        self.read_file(path, w, cx, move |desk, data, w, cx| {
            if look::picture(data.clone()).is_none() {
                return desk.tell(NOT_AN_IMAGE, cx);
            }
            desk.change_entry(id, w, cx, move |session, id| {
                let choice = IconChoice::Image { data, name: None };
                session.set_icon(id, choice).map(|_| ())
            });
        });
    }

    pub fn render_files(
        &self,
        files: &[Attachment],
        editable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, border, link) = (theme.muted_foreground, theme.border, theme.link);
        let desk = cx.entity().downgrade();
        v_flex()
            .rounded_xl()
            .border_1()
            .border_color(border)
            .bg(theme.group_box)
            .child(
                h_flex()
                    .pl_4()
                    .pr_2()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .child(div().flex_1().child("Attachments"))
                    .when(editable, |row| {
                        row.child(
                            Button::new("add-attachment")
                                .label("Add File…")
                                .ghost()
                                .xsmall()
                                .on_click(cx.listener(|d, _, w, cx| d.choose_entry_file(w, cx))),
                        )
                    }),
            )
            .children(files.iter().enumerate().map(|(i, file)| {
                let (desk, name) = (desk.clone(), file.name.clone());
                h_flex()
                    .gap_2()
                    .pl_4()
                    .pr_2()
                    .py_1p5()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        h_flex()
                            .id(("view", i))
                            .role(Role::Button)
                            .aria_label(format!("View {name}"))
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .cursor_pointer()
                            .child(look::symbol(Symbol::Paperclip).small().text_color(muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .hover(move |name| name.text_color(link))
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(model::bytes(file.size)),
                            )
                            .on_click({
                                let name = name.clone();
                                cx.listener(move |d, _, w, cx| d.view_file(name.clone(), w, cx))
                            }),
                    )
                    .child(
                        Button::new(("file", i))
                            .icon(gpui_component::IconName::Ellipsis)
                            .tooltip(format!("Actions for {name}"))
                            .ghost()
                            .small()
                            .dropdown_menu(move |menu, _, _| {
                                type Run = fn(&mut Desk, String, &mut Window, &mut Context<Desk>);
                                let item = |label: &'static str, run: Run| {
                                    let (desk, name) = (desk.clone(), name.clone());
                                    PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                        let name = name.clone();
                                        _ = desk.update(cx, |d, cx| run(d, name, w, cx));
                                    })
                                };
                                let menu = menu
                                    .item(item("View", Desk::view_file))
                                    .item(item("Export Unencrypted…", Desk::choose_export));
                                if !editable {
                                    return menu;
                                }
                                menu.item(item("Rename…", Desk::ask_rename))
                                    .separator()
                                    .item(item("Delete…", Desk::ask_remove))
                            }),
                    )
            }))
    }

    fn render_versions(
        &self,
        versions: &[Version],
        selected: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let (active, hover) = (theme.sidebar_accent, theme.list_hover);
        let Some(version) = versions.get(selected) else {
            let text = "No earlier versions. One is kept each time the entry changes.";
            return div().text_color(muted).child(text).into_any_element();
        };
        let list = versions.iter().enumerate().map(|(i, version)| {
            let title = Some(version.title.as_str()).filter(|t| !t.is_empty());
            v_flex()
                .id(("version", i))
                .px_3()
                .py_1p5()
                .rounded_lg()
                .when(i == selected, |row| row.bg(active))
                .when(i != selected, |row| row.hover(|row| row.bg(hover)))
                .child(
                    div()
                        .text_sm()
                        .child(format!("Changed {}", date(version.modified_ms))),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(title.unwrap_or("Untitled").to_owned()),
                )
                .on_click(cx.listener(move |d, _, _, cx| d.pick_version(i, cx)))
        });
        let line = |a: String, b: String, c: String| {
            let cell = |text: String| div().flex_1().min_w_0().line_clamp(3).child(text);
            h_flex()
                .items_start()
                .gap_3()
                .py_2()
                .text_sm()
                .child(cell(a).text_color(muted))
                .child(cell(b))
                .child(cell(c))
        };
        h_flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(
                v_flex()
                    .id("versions")
                    .w(rems(14.))
                    .h_full()
                    .flex_shrink_0()
                    .gap_0p5()
                    .overflow_y_scroll()
                    .children(list),
            )
            .child(
                v_flex()
                    .id("changes")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .when(version.changes.is_empty(), |list| {
                        let text = "Same as the current entry.";
                        list.child(div().py_2().text_color(muted).child(text))
                    })
                    .when(!version.changes.is_empty(), |list| {
                        list.child(
                            line("Field".into(), "This version".into(), "Current".into())
                                .font_semibold(),
                        )
                    })
                    .children(version.changes.iter().map(|change| {
                        let name = match change.kind {
                            ChangeKind::Attachment => format!("File: {}", change.name),
                            _ => model::label(&change.name).to_owned(),
                        };
                        line(
                            name,
                            shown(change, change.before.as_ref()),
                            shown(change, change.after.as_ref()),
                        )
                        .border_t_1()
                        .border_color(border)
                    })),
            )
            .into_any_element()
    }

    fn pick_version(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Panel::History {
            versions, selected, ..
        }) = self.browser.as_mut().and_then(|b| b.panel.as_mut())
        {
            *selected = index.min(versions.len().saturating_sub(1));
            cx.notify();
        }
    }

    fn render_icons(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, accent) = (theme.muted, theme.primary);
        let row = self
            .browser
            .as_ref()
            .and_then(|b| b.detail.as_ref())
            .map(|d| &d.row);
        let current = row
            .filter(|r| r.custom_icon.is_none())
            .map(|r| r.icon as usize);
        h_flex()
            .id("icons")
            .flex_wrap()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_2()
            .children(NAMES.iter().enumerate().map(|(i, name)| {
                div()
                    .id(("icon", i))
                    .role(Role::Button)
                    .aria_label(*name)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(rems(2.75))
                    .rounded_lg()
                    .border_2()
                    .border_color(if current == Some(i) {
                        accent
                    } else {
                        transparent_black()
                    })
                    .bg(muted)
                    .hover(|tile| tile.border_color(accent))
                    .child(look::symbol(look::standard(i as u32)).size(rems(1.4)))
                    .tooltip(move |w, cx| Tooltip::new(*name).build(w, cx))
                    .on_click(cx.listener(move |d, _, w, cx| {
                        d.set_icon(IconChoice::Standard(i as u32), w, cx);
                    }))
            }))
            .into_any_element()
    }

    pub fn render_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let browser = self.browser.as_ref()?;
        let panel = browser.panel.as_ref()?;
        let editable =
            (browser.info.editable || browser.info.can_convert) && self.subject().is_some();
        let (title, hint, body, action) = match panel {
            Panel::History {
                title,
                versions,
                selected,
                ..
            } => (
                format!("History of {title}"),
                "Each version is compared with the current entry. Protected values are never shown.",
                self.render_versions(versions, *selected, cx),
                (editable && !versions.is_empty()).then(|| {
                    let delete = |id: &'static str, label: &'static str, all: bool| {
                        Button::new(id).label(label).on_click(
                            cx.listener(move |d, _, w, cx| d.ask_delete_versions(all, w, cx)),
                        )
                    };
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("restore")
                                .label("Restore This Version…")
                                .on_click(cx.listener(|d, _, w, cx| d.ask_restore(w, cx))),
                        )
                        .child(delete("delete-version", "Delete…", false))
                        .child(delete("delete-versions", "Delete All…", true))
                        .into_any_element()
                }),
            ),
            Panel::Icons { asking } => {
                let site = self.settings.values().site_icons;
                let domain = self.domain().filter(|_| site);
                (
                    "Choose Icon".into(),
                    if site {
                        "With the first icon the entry shows a letter. An image is stored inside \
                         the database, up to 256 KB. Downloading a site icon sends the domain of \
                         the entry to icon.horse. If it has no icon, the site itself is asked."
                    } else {
                        "Standard icons are stored as a number and each app draws them in its own \
                         style. With the first one the entry shows a letter. An image is stored \
                         inside the database, up to 256 KB. Icons of web sites can be turned on \
                         in Settings."
                    },
                    self.render_icons(cx),
                    Some(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("image")
                                    .label("Choose Image…")
                                    .disabled(asking.is_some())
                                    .on_click(cx.listener(|d, _, w, cx| d.choose_icon(w, cx))),
                            )
                            .when_some(domain, |row, domain| {
                                row.child(
                                    Button::new("site-icon")
                                        .label("Download Site Icon")
                                        .tooltip(format!("Asks icon.horse, then {domain}"))
                                        .loading(asking.is_some())
                                        .on_click(
                                            cx.listener(|d, _, w, cx| d.download_icon(w, cx)),
                                        ),
                                )
                            })
                            .into_any_element(),
                    ),
                )
            }
            Panel::Restore(form) => (
                "Restore Backup".into(),
                "Backups are copies of this file made before each save, newest first.",
                self.render_restore(form, cx),
                Self::restore_button(form, cx).map(IntoElement::into_any_element),
            ),
            Panel::Key(form) => (
                "Change Master Key".into(),
                "The key is replaced when the file is saved. Backups made before that still open with \
                 the old password and key file.",
                self.render_key(form, cx),
                Some(Self::key_button(form, cx).into_any_element()),
            ),
            Panel::File { name, view } => (
                name.clone(),
                "",
                self.render_view(view, cx),
                Some(Self::export_button(name, cx).into_any_element()),
            ),
        };
        let reading = matches!(panel, Panel::History { .. } | Panel::File { .. });
        let footer = h_flex()
            .pt_2()
            .gap_2()
            .children(action)
            .child(div().flex_1())
            .child(
                Button::new("close-panel")
                    .label(if reading { "Done" } else { "Cancel" })
                    .when(reading, |button| button.primary())
                    .on_click(cx.listener(|d, _, w, cx| d.close_panel(w, cx))),
            );
        Some(
            self.sheet(title, hint, body, footer, cx)
                .on_key_down(cx.listener(|d, event: &KeyDownEvent, w, cx| {
                    let panel = d.browser.as_ref().and_then(|b| b.panel.as_ref());
                    let at = match panel {
                        Some(Panel::History { selected, .. }) => *selected,
                        Some(Panel::Restore(form)) => form.selected,
                        _ => 0,
                    };
                    match event.keystroke.key.as_str() {
                        "escape" => d.close_panel(w, cx),
                        key @ ("down" | "up") => {
                            let to = if key == "up" {
                                at.saturating_sub(1)
                            } else {
                                at + 1
                            };
                            d.pick_version(to, cx);
                            d.pick_slot(to, cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                })),
        )
    }

    /// The frame of a window over the main one.
    pub fn sheet(
        &self,
        title: String,
        hint: &'static str,
        body: impl IntoElement,
        footer: impl IntoElement,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        div()
            .id("panel")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.overlay)
            .track_focus(&self.panel_focus)
            .child(
                v_flex()
                    .id("sheet")
                    .role(Role::Dialog)
                    .aria_label(title.clone())
                    .w(rems(52.))
                    .h(rems(33.))
                    .max_w(relative(0.94))
                    .max_h(relative(0.94))
                    .p_6()
                    .gap_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .shadow_lg()
                    .child(div().text_lg().font_semibold().truncate().child(title))
                    .when(!hint.is_empty(), |sheet| {
                        sheet.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hint),
                        )
                    })
                    .child(body)
                    .child(footer),
            )
    }
}
