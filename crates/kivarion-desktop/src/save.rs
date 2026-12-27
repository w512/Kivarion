//! The write queue as the person sees it, leaving with unsaved changes, and
//! copies. The core decides when and what to write.
use crate::{ask::Then, browser::Browser, desk::Desk, model};
use futures::StreamExt as _;
use gpui::*;
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use kivarion_core::{Problem, SaveStatus, Session};
use std::{path::PathBuf, sync::Arc, time::Duration};

/// How long quitting from outside the window may wait for the last write.
const LAST_WRITE: Duration = Duration::from_secs(10);

/// Follows the queue of one session until it closes. A thread, because the
/// wait blocks; it ends with the session.
pub fn watch(session: &Arc<Session>, w: &Window, cx: &mut Context<Desk>) -> Task<()> {
    let (send, mut statuses) = futures::channel::mpsc::unbounded::<SaveStatus>();
    let reader = session.clone();
    let started = std::thread::Builder::new()
        .name("save-status".into())
        .spawn(move || {
            let mut epoch = u64::MAX;
            while let Ok(status) = reader.wait_status(epoch, Duration::from_secs(60)) {
                if status.epoch != epoch {
                    epoch = status.epoch;
                    if send.unbounded_send(status).is_err() {
                        break;
                    }
                }
            }
        });
    if started.is_err() {
        return Task::ready(());
    }
    let session = session.clone();
    cx.spawn_in(w, async move |desk, cx| {
        while let Some(status) = statuses.next().await {
            let followed = desk.update_in(cx, |desk, w, cx| {
                let browser = desk.browser.as_mut();
                let Some(browser) = browser.filter(|b| Arc::ptr_eq(&b.session, &session)) else {
                    return false;
                };
                browser.apply(status);
                desk.key_saved(w, cx);
                cx.notify();
                true
            });
            if !followed.unwrap_or(false) {
                break;
            }
        }
    })
}

impl Browser {
    /// A status read before a newer one must not replace it.
    fn apply(&mut self, next: SaveStatus) {
        if self.status.epoch <= next.epoch {
            self.status = next;
        }
    }

    pub fn read_status(&mut self) {
        if let Ok(status) = self.session.save_status() {
            self.apply(status);
        }
    }

    pub fn dirty(&self) -> bool {
        self.status.revision > self.status.saved || self.status.problem.is_some()
    }
}

impl Desk {
    /// Locks, opens another file or quits: hides the data at once, writes
    /// what is queued and only then runs `then`. If the queue cannot be
    /// written, the person chooses between a copy, staying and losing it.
    pub fn leave(
        &mut self,
        losing: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        if self.covered || self.prompt.is_some() {
            return;
        }
        if self.browser.is_none() {
            return then(self, w, cx);
        }
        self.settle(w, cx, move |desk, w, cx| {
            desk.conceal(w, cx);
            let Some(browser) = &mut desk.browser else {
                return then(desk, w, cx);
            };
            browser.read_status();
            desk.key_saved(w, cx);
            let Some(browser) = &mut desk.browser else {
                return then(desk, w, cx);
            };
            if !browser.dirty() {
                return then(desk, w, cx);
            }
            if !browser.status.autosave || browser.status.problem.is_some() {
                return desk.ask_leave(losing, Box::new(then), w, cx);
            }
            desk.covered = true;
            cx.notify();
            let session = browser.session.clone();
            let work = cx.background_spawn({
                let session = session.clone();
                async move { session.flush() }
            });
            cx.spawn_in(w, async move |desk, cx| {
                let result = work.await;
                _ = desk.update_in(cx, |desk, w, cx| {
                    let browser = desk.browser.as_mut();
                    let Some(browser) = browser.filter(|b| Arc::ptr_eq(&b.session, &session))
                    else {
                        return;
                    };
                    if let Ok(status) = result {
                        browser.apply(status);
                    }
                    let dirty = browser.dirty();
                    desk.covered = false;
                    desk.key_saved(w, cx);
                    cx.notify();
                    if dirty {
                        desk.ask_leave(losing, Box::new(then), w, cx);
                    } else {
                        then(desk, w, cx);
                    }
                });
            })
            .detach();
        });
    }

    fn ask_leave(
        &mut self,
        losing: &'static str,
        then: Then,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = &self.browser else { return };
        let (title, text) = if browser.status.autosave {
            let problem = model::problem(&browser.status)
                .unwrap_or_else(|| "The last changes are not in the file.".into());
            (
                "Changes could not be saved to the file",
                format!("{problem} The file keeps its last saved version."),
            )
        } else {
            (
                "Save your changes to a new file?",
                "Changes are only in memory.".into(),
            )
        };
        self.ask(
            (title, text),
            &["Save Copy…", losing, "Cancel"],
            Some(1),
            w,
            cx,
            move |desk, choice, _, w, cx| match choice {
                0 => desk.choose_copy(Some(then), w, cx),
                1 => then(desk, w, cx),
                _ => {}
            },
        );
    }

    /// The system ends the app without asking: the last chance to write.
    pub fn write_last(&mut self) {
        let open = self.browser.as_ref().map(|b| &b.session);
        if let Some(session) = open.or(self.locking.as_ref()) {
            _ = session.flush_within(LAST_WRITE);
        }
    }

    pub fn choose_copy(&mut self, then: Option<Then>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.free() {
            return;
        }
        self.settle(w, cx, move |desk, w, cx| {
            let Some(browser) = desk.browser.as_ref().filter(|b| b.info.can_copy) else {
                return;
            };
            let session = browser.session.clone();
            let folder = desk.file.as_ref().and_then(|f| f.parent());
            let folder = folder.map_or_else(|| PathBuf::from("."), Into::into);
            let stem = desk.file.as_ref().and_then(|f| f.file_stem());
            let name = stem.map_or_else(
                || model::file_name(&desk.new_name),
                |stem| format!("{} copy.kdbx", stem.to_string_lossy()),
            );
            desk.dialog_opened();
            let answer = cx.prompt_for_new_path(&folder, Some(&name));
            cx.spawn_in(w, async move |desk, cx| {
                let chosen = answer.await;
                _ = desk.update_in(cx, |desk, w, cx| {
                    desk.dialog_closed(w, cx);
                    let same = |b: &Browser| Arc::ptr_eq(&b.session, &session);
                    if !desk.browser.as_ref().is_some_and(same) {
                        return;
                    }
                    match chosen {
                        Ok(Ok(Some(path))) => desk.copy_to(path, then, w, cx),
                        Ok(Err(_)) => {
                            desk.error = Some("The system file dialog is not available.".into());
                            cx.notify();
                        }
                        _ => {}
                    }
                });
            })
            .detach();
        });
    }

    /// Writes a new file and goes on with it. The original is not touched.
    pub fn copy_to(
        &mut self,
        path: PathBuf,
        then: Option<Then>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = self.browser.as_ref().filter(|_| self.free()) else {
            return;
        };
        let (source, next) = (browser.session.clone(), Arc::new(Session::default()));
        self.covered = true;
        self.error = None;
        cx.notify();
        let work = cx.background_spawn({
            let (source, next, path) = (source.clone(), next.clone(), path.clone());
            async move {
                let info = next.copy_from(&source, &path)?;
                let groups = next.list_groups()?;
                Ok::<_, kivarion_core::Error>(model::Opened { info, groups })
            }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let result = work.await;
            let answered = desk.update_in(cx, |desk, w, cx| {
                let same = |b: &Browser| Arc::ptr_eq(&b.session, &source);
                if !desk.browser.as_ref().is_some_and(same) {
                    next.lock();
                    return;
                }
                desk.covered = false;
                match result {
                    Ok(opened) => {
                        let old = desk.browser.take();
                        let (group, entry) =
                            old.map_or((None, None), |b| (b.group.clone(), b.entry.clone()));
                        source.lock();
                        if let Some(key) = desk.keys.last().cloned() {
                            desk.bind_key(&path, Some(key));
                        }
                        desk.file = Some(path);
                        desk.show_browser(next.clone(), opened, w, cx);
                        if let Some(browser) = &mut desk.browser {
                            browser.open_group(group, entry, w, cx);
                        }
                        if let Some(then) = then {
                            then(desk, w, cx);
                        }
                    }
                    Err(error) => {
                        next.lock();
                        desk.error = Some(match error {
                            kivarion_core::Error::Exists => {
                                "This file exists already. Choose an unused name.".into()
                            }
                            error => model::message(error).into(),
                        });
                    }
                }
                cx.notify();
            });
            if answered.is_err() {
                next.lock();
            }
        })
        .detach();
    }

    fn queue(
        &mut self,
        cx: &mut Context<Self>,
        command: impl FnOnce(&Session) -> Result<(), kivarion_core::Error>,
    ) {
        if let Some(browser) = &mut self.browser {
            let result = command(&browser.session);
            browser.read_status();
            self.error = result.err().map(|e| model::message(e).into());
            cx.notify();
        }
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.queue(cx, Session::retry);
    }

    pub fn overwrite(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.free() {
            self.ask(
                (
                    "Replace the file changed by another program?",
                    "Your version replaces theirs. Their version becomes the newest backup.",
                ),
                &["Overwrite", "Cancel"],
                Some(0),
                w,
                cx,
                |desk, choice, _, _, cx| {
                    if choice == 0 {
                        desk.queue(cx, Session::overwrite);
                    }
                },
            );
        }
    }

    /// Takes the file as it is on disk, without the unsaved changes.
    pub fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.free() {
            return;
        }
        self.ask(
            (
                "Discard unsaved changes and reload the file?",
                "Changes that are not in the file, an open draft included, are lost.",
            ),
            &["Reload", "Cancel"],
            Some(0),
            w,
            cx,
            |desk, choice, _, w, cx| {
                let Some(browser) = desk.browser.as_mut().filter(|_| choice == 0) else {
                    return;
                };
                browser.editor = None;
                browser.show(None);
                // The key goes back to that of the file as well.
                browser.rekeyed = None;
                desk.covered = true;
                desk.error = None;
                let session = browser.session.clone();
                let work = cx.background_spawn({
                    let session = session.clone();
                    async move { session.reload() }
                });
                cx.spawn_in(w, async move |desk, cx| {
                    let result = work.await;
                    _ = desk.update_in(cx, |desk, w, cx| {
                        let browser = desk.browser.as_mut();
                        let Some(browser) = browser.filter(|b| Arc::ptr_eq(&b.session, &session))
                        else {
                            return;
                        };
                        browser.read_status();
                        if let Err(error) = result.and_then(|_| browser.reload_groups()) {
                            desk.error = Some(model::message(error).into());
                        }
                        let group = browser.group.clone();
                        browser.open_group(group, None, w, cx);
                        desk.covered = false;
                        cx.notify();
                    });
                })
                .detach();
            },
        );
    }

    pub fn render_problem(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let status = &self.browser.as_ref()?.status;
        let text = model::problem(status)?;
        let text = if status.credentials_pending {
            format!("{text} The file still opens with the previous password or key file.")
        } else {
            text
        };
        let conflict = status.problem == Some(Problem::Conflict);
        let button = |id: &'static str, label: &'static str| Button::new(id).label(label).small();
        let row = h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .id("problem")
            .role(Role::Alert)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(cx.theme().danger)
                    .child(text),
            );
        let row = if conflict {
            row.child(
                button("reload", "Reload…").on_click(cx.listener(|d, _, w, cx| d.reload(w, cx))),
            )
            .child(
                button("overwrite", "Overwrite…")
                    .danger()
                    .on_click(cx.listener(|d, _, w, cx| d.overwrite(w, cx))),
            )
        } else {
            row.child(button("retry", "Retry").on_click(cx.listener(|d, _, _, cx| d.retry(cx))))
        };
        Some(
            row.child(
                button("save-copy", "Save Copy…")
                    .on_click(cx.listener(|d, _, w, cx| d.choose_copy(None, w, cx))),
            ),
        )
    }
}
