//! Locking without a question after a time without input. What cannot be
//! written to the file goes to an encrypted copy, and a notice tells so.
use crate::{
    desk::Desk,
    draft::Draft,
    extra::date,
    model,
    settings::{self, Notice},
    system::{self, Leaving},
};
use futures::{StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
};
use kivarion_core::{SaveStatus, Session};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};

/// How long the lock waits for the queue.
const WAIT: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(5);
const SYSTEM: &str =
    "The database was locked when the computer went to sleep or its screen was locked.";
const QUIT: &str = "Kivarion was closed before the last changes were saved.";
const IDLE: &str = "The database was locked after a period of inactivity.";

/// The last input. One clock may stand still while the computer sleeps, the
/// other one may be set back, so the longer time counts.
#[derive(Clone, Copy)]
pub struct Activity(Instant, SystemTime);

impl Activity {
    pub fn now() -> Self {
        Self(Instant::now(), SystemTime::now())
    }

    pub fn idle(&self) -> Duration {
        self.0.elapsed().max(self.1.elapsed().unwrap_or_default())
    }

    #[cfg(test)]
    pub fn ago(time: Duration) -> Self {
        Self(Instant::now(), SystemTime::now() - time)
    }
}

/// What went wrong, if known, and the copy, unless that failed too.
type Lost = (Option<String>, Option<PathBuf>);

/// A database on its way out of the window.
pub struct Locking {
    session: Arc<Session>,
    lost: Mutex<Option<Lost>>,
    /// What was being typed, then the same encrypted.
    draft: Mutex<Option<Draft>>,
    sealed: Mutex<Option<Vec<u8>>>,
}

impl Locking {
    fn lost(&self) -> MutexGuard<'_, Option<Lost>> {
        held(&self.lost)
    }

    /// The end of the app may come while the lock is still at work. Whoever is
    /// second waits here and finds the session closed.
    fn finish(&self, name: &str, folder: Option<PathBuf>) {
        let mut lost = self.lost();
        if !self.session.closed() {
            *lost = rescue(&self.session, name, folder);
            let parcel = held(&self.draft).take().and_then(Draft::pack);
            let sealed = parcel.and_then(|parcel| self.session.seal(parcel).ok());
            *held(&self.sealed) = sealed;
            self.session.lock();
        }
    }
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits for the queue. What it cannot write goes to an encrypted copy.
fn rescue(session: &Session, name: &str, folder: Option<PathBuf>) -> Option<Lost> {
    let written = |s: &SaveStatus| s.revision <= s.saved && s.problem.is_none();
    let mut status = session.save_status();
    if status
        .as_ref()
        .is_ok_and(|s| !written(s) && s.autosave && s.problem.is_none())
    {
        status = session.flush_within(WAIT);
    }
    let problem = match &status {
        Ok(status) if written(status) => return None,
        Ok(status) => model::problem(status),
        Err(_) => None,
    };
    let copy = folder.and_then(|folder| {
        settings::private_folder(&folder).ok()?;
        let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
        // A lock and the end of the app may come in the same second.
        ["", " 2", " 3"].into_iter().find_map(|more| {
            let file = model::file_name(&format!("{name} recovery {stamp}{more}"));
            let path = folder.join(file);
            session.write_recovery(&path).ok().map(|()| path)
        })
    });
    Some((problem, copy))
}

fn now_ms() -> i64 {
    kivarion_core::millis(Some(SystemTime::now())).unwrap_or_default()
}

impl Desk {
    /// Counts the mouse anywhere in the window, menus and questions included.
    /// Keys are counted by the root element.
    pub fn listen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let desk = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, w, _| {
                let seen = move |phase: DispatchPhase, cx: &mut App| {
                    if phase == DispatchPhase::Capture {
                        _ = desk.update(cx, |desk, _| desk.activity = Activity::now());
                    }
                };
                let (moved, pressed) = (seen.clone(), seen.clone());
                w.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| moved(phase, cx));
                w.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| pressed(phase, cx));
                w.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| seen(phase, cx));
            },
        )
        .absolute()
        .size_0()
    }

    pub fn watch_idle(w: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |desk, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let going = desk.update_in(cx, |desk, w, cx| {
                    let after =
                        Duration::from_secs(60 * u64::from(desk.settings.values().auto_lock()));
                    if !after.is_zero() && desk.activity.idle() >= after {
                        desk.auto_lock(IDLE, w, cx);
                    }
                });
                if going.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn watch_system(w: &Window, cx: &mut Context<Self>) {
        let (watch, events) = system::watch();
        Self::heed(events, w, cx);
        // For as long as the desk itself is there.
        cx.on_release(move |_, _| _ = &watch).detach();
    }

    pub fn heed(mut events: UnboundedReceiver<Leaving>, w: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |desk, cx| {
            while let Some(leaving) = events.next().await {
                let locked = desk.update_in(cx, |desk, w, cx| {
                    let wanted = desk.settings.values().lock_on_system_lock;
                    if wanted {
                        desk.auto_lock(SYSTEM, w, cx);
                    }
                    wanted
                });
                match locked {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => break,
                }
                // A covered window is not drawn by itself, and would show the
                // last picture for a moment once the screen is back.
                system::redraw(cx.update(|w, _| system::view(w)).ok().flatten());
                // The system may wait for the last write.
                while desk.update(cx, |d, _| d.locking.is_some()).unwrap_or(false) {
                    let soon = Duration::from_millis(20);
                    cx.background_executor().timer(soon).await;
                }
                drop(leaving);
            }
        })
        .detach();
    }

    /// Everything on screen goes at once. The database leaves the window, so
    /// a late answer of any other operation finds nothing to change.
    pub fn auto_lock(&mut self, reason: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.forget_copied(cx);
        self.lock_keeping_copied(reason, w, cx);
    }

    /// A password copied to be pasted elsewhere keeps its own time.
    pub fn lock_keeping_copied(&mut self, reason: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.locking.is_some() {
            return;
        }
        self.end_drag(w, cx);
        let Some(mut browser) = self.browser.take() else {
            if self.opening.is_some() || self.touching {
                self.lock(w, cx);
            } else if self.fresh.is_some() {
                self.select(None, w, cx);
            }
            return;
        };
        self.prompt = None;
        self.error = None;
        let draft = browser.editor.take().map(|editor| editor.draft);
        let draft = draft.filter(Draft::changed);
        let drafted = draft.is_some();
        browser.read_status();
        let session = browser.session.clone();
        let rekeyed = browser.rekeyed.take();
        if !browser.dirty() && !drafted {
            session.lock();
            return self.locked(None, w, cx);
        }
        drop(browser);
        let locking = Arc::new(Locking {
            session,
            lost: Mutex::default(),
            draft: Mutex::new(draft),
            sealed: Mutex::default(),
        });
        self.locking = Some(locking.clone());
        self.covered = true;
        self.focus.focus(w, cx);
        cx.notify();
        let (name, folder) = (self.copy_name(), self.settings.recovery_folder());
        let work = cx.background_spawn(async move {
            locking.finish(&name, folder);
            locking
        });
        let reason = reason.to_owned();
        cx.spawn_in(w, async move |desk, cx| {
            let locking = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.locking = None;
                let lost = locking.lost().take();
                // Nobody is asked for a finger now. A password kept for Touch
                // ID that is too old is noticed at the next unlock.
                if let Some((new, file)) = rekeyed.zip(desk.file.clone())
                    && lost.is_none()
                {
                    desk.key_changed(&file, &new);
                }
                if let Some(lost) = lost {
                    desk.tell_lost(&reason, lost);
                }
                let sealed = held(&locking.sealed).take();
                desk.locked(drafted.then_some(sealed), w, cx);
            });
        })
        .detach();
    }

    fn copy_name(&self) -> String {
        match self.file.as_ref().and_then(|f| f.file_stem()) {
            Some(stem) => stem.to_string_lossy().into_owned(),
            None => self.new_name.clone(),
        }
    }

    fn tell_lost(&mut self, reason: &str, (problem, recovery): Lost) {
        let problem =
            problem.unwrap_or_else(|| "The last changes were not saved to the file.".into());
        let notice = Notice {
            vault: self.file.as_deref().map(settings::identity),
            recovery,
            date_ms: now_ms(),
            reason: format!("{reason} {problem}"),
        };
        // It stays in memory and on screen even if this fails.
        _ = self.settings.add_notice(notice);
    }

    /// The system ends the app without asking: the last chance to write. The
    /// notice is shown at the next start.
    pub fn write_last(&mut self) {
        let (name, folder) = (self.copy_name(), self.settings.recovery_folder());
        let lost = if let Some(browser) = &self.browser {
            rescue(&browser.session, &name, folder)
        } else if let Some(locking) = &self.locking {
            // Nobody will unlock it, so there is no need to encrypt it.
            held(&locking.draft).take();
            locking.finish(&name, folder);
            locking.lost().take()
        } else {
            None
        };
        if let Some(lost) = lost {
            self.tell_lost(QUIT, lost);
        }
    }

    /// `draft` is what became of the entry that was being edited, if any.
    fn locked(&mut self, draft: Option<Option<Vec<u8>>>, w: &mut Window, cx: &mut Context<Self>) {
        let file = self.file.take();
        self.select(file, w, cx);
        if let Some(sealed) = draft {
            let kept = sealed.is_some_and(|sealed| self.keep_draft(sealed));
            let text = if kept {
                "The database was locked while you were editing an entry. Your changes are kept, \
                 encrypted, until you unlock it or quit Kivarion."
            } else {
                "The database was locked. Entry changes not saved by then were dropped."
            };
            self.error = Some(text.into());
        }
    }

    pub fn read_notice(&mut self) {
        self.notice = self.settings.notice(self.file.as_deref());
    }

    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        if let Some(notice) = self.notice.take() {
            if self.settings.drop_notice(&notice).is_err() {
                self.error = Some("The notice will be shown again after a restart.".into());
            }
            self.read_notice();
        }
        cx.notify();
    }

    pub fn render_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let notice = self.notice.as_ref()?;
        let when = date(Some(notice.date_ms));
        let text = match &notice.recovery {
            Some(path) => format!(
                "{} Changes made before {when} are in an encrypted recovery copy that opens \
                 with the password and key file used then: {}",
                notice.reason,
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            None => format!(
                "{} Changes made before {when} could not be saved and were lost.",
                notice.reason
            ),
        };
        let theme = cx.theme();
        let copy = notice.recovery.clone();
        Some(
            div()
                .id("notice")
                .role(Role::Alert)
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(theme.warning)
                .text_sm()
                .child(text)
                .child(
                    h_flex()
                        .gap_2()
                        .when_some(copy, |row, copy| {
                            row.child(
                                Button::new("show-copy")
                                    .label("Show File")
                                    .small()
                                    .on_click(move |_, _, cx| cx.reveal_path(&copy)),
                            )
                        })
                        .child(
                            Button::new("dismiss")
                                .label("Dismiss")
                                .ghost()
                                .small()
                                .on_click(cx.listener(|d, _, _, cx| d.dismiss_notice(cx))),
                        ),
                ),
        )
    }
}
