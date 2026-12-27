//! What is remembered about databases: the key file, Touch ID, the consent to
//! leave KDBX 4.0, and how all of it is forgotten.
use crate::{
    desk::Desk,
    legacy,
    settings::{Values, identity},
    touch::Refusal,
    vault::KeyFile,
};
use gpui::*;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// A new master key that is not in the file yet. Until it is, the file opens
/// with the old one, so nothing that is remembered may change.
pub struct Rekeyed {
    pub revision: u64,
    pub password: Option<Zeroizing<String>>,
    pub mode: KeyFile,
    pub key: Option<PathBuf>,
}

impl Rekeyed {
    /// A second change before the first one was written.
    pub fn after(mut self, earlier: Option<Self>) -> Self {
        if let Some(earlier) = earlier {
            self.password = self.password.or(earlier.password);
            if self.mode == KeyFile::Keep {
                (self.mode, self.key) = (earlier.mode, earlier.key);
            }
        }
        self
    }
}

fn account(vault: &Path) -> String {
    identity(vault).to_string_lossy().into_owned()
}

impl Desk {
    /// Only a convenience at the next start, so a failure is not told.
    fn remember(&mut self, change: impl FnOnce(&mut Values)) {
        _ = self.settings.change(change);
    }

    /// Reads what is known about the file on the first screen.
    pub fn recall(&mut self) {
        let bond = self.file.as_deref().map(|f| self.settings.values().bond(f));
        let bond = bond.unwrap_or_default();
        self.key = bond.key_file.filter(|key| key.is_file());
        self.touch_ready = self.file.is_some() && self.keeper.available();
        self.touch_id = self.touch_ready && bond.touch_id;
    }

    pub fn bind_key(&mut self, vault: &Path, key: Option<PathBuf>) {
        self.remember(|values| {
            let key = key.filter(|_| values.remember_keys);
            if values.bond(vault).key_file != key {
                values.bind(vault, |bond| bond.key_file = key);
            }
        });
    }

    pub fn may_convert(&mut self) {
        if let Some(file) = self.file.clone() {
            self.remember(|values| values.bind(&file, |bond| bond.converts = true));
        }
    }

    pub fn unlock_with_touch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.file.clone().filter(|_| self.touch_id) else {
            return;
        };
        let known = self.settings.values().bond(&file).touch_id;
        if !known || self.touching || self.opening.is_some() || self.browser.is_some() {
            return;
        }
        self.touching = true;
        self.error = None;
        self.dialog_opened();
        let (ticket, keeper, name) = (self.ticket, self.keeper.clone(), account(&file));
        let work = cx.background_spawn(async move { keeper.load(&name) });
        cx.spawn_in(w, async move |desk, cx| {
            let found = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.dialog_closed(w, cx);
                // A lock or another file since then: the secret is dropped.
                if desk.ticket != ticket {
                    return;
                }
                desk.touching = false;
                cx.notify();
                desk.error = match found {
                    Ok(password) => return desk.open_with(Some(password), true, w, cx),
                    Err(Refusal::Cancelled) => None,
                    Err(Refusal::Missing) => return desk.stale_touch(&file, cx),
                    Err(Refusal::Unavailable) => {
                        Some("Touch ID is not available now. Enter the master password.".into())
                    }
                    Err(Refusal::Failed(code)) => Some(
                        format!("Touch ID did not work ({code}). Enter the master password.")
                            .into(),
                    ),
                };
            });
        })
        .detach();
        cx.notify();
    }

    pub fn forget_touch(&mut self, vault: &Path, cx: &mut Context<Self>) {
        let (keeper, name) = (self.keeper.clone(), account(vault));
        cx.background_spawn(async move { keeper.delete(&name) })
            .detach();
        self.remember(|values| values.bind(vault, |bond| bond.touch_id = false));
        if self.file.as_deref() == Some(vault) {
            self.touch_id = false;
        }
        cx.notify();
    }

    pub fn stale_touch(&mut self, vault: &Path, cx: &mut Context<Self>) {
        self.forget_touch(vault, cx);
        self.error = Some(
            "The password kept for Touch ID no longer opens this database. Enter the master \
             password to turn Touch ID on again."
                .into(),
        );
    }

    /// Turning it off works at once, turning it on needs the password first.
    pub fn want_touch(&mut self, on: bool, cx: &mut Context<Self>) {
        self.touch_id = on;
        if let Some(file) = self.file.clone().filter(|_| !on)
            && self.settings.values().bond(&file).touch_id
        {
            self.forget_touch(&file, cx);
        }
        cx.notify();
    }

    pub fn save_touch(
        &mut self,
        vault: PathBuf,
        password: Zeroizing<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog_opened();
        let (keeper, name) = (self.keeper.clone(), account(&vault));
        let work = cx.background_spawn(async move { keeper.save(&password, &name) });
        cx.spawn_in(w, async move |desk, cx| {
            let saved = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                desk.dialog_closed(w, cx);
                match saved {
                    Ok(()) => {
                        desk.remember(|v| v.bind(&vault, |bond| bond.touch_id = true));
                    }
                    Err(refusal) => {
                        // What is kept may be the old password.
                        desk.forget_touch(&vault, cx);
                        if refusal != Refusal::Cancelled {
                            desk.error =
                                Some("Touch ID could not be turned on for this database.".into());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Once a write has put the new master key into the file, never before.
    pub fn key_saved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((browser, file)) = self.browser.as_mut().zip(self.file.clone()) else {
            return;
        };
        let status = &browser.status;
        let written = |new: &Rekeyed| status.saved >= new.revision && !status.credentials_pending;
        if !browser.rekeyed.as_ref().is_some_and(written) {
            return;
        }
        let Some(new) = browser.rekeyed.take() else {
            return;
        };
        self.key_changed(&file, &new);
        if let Some(password) = new.password
            && self.settings.values().bond(&file).touch_id
        {
            self.save_touch(file, password, w, cx);
        }
    }

    pub fn key_changed(&mut self, vault: &Path, new: &Rekeyed) {
        if new.mode != KeyFile::Keep {
            self.bind_key(vault, new.key.clone());
        }
    }

    pub fn resized(&mut self, widths: (f32, f32)) {
        self.remember(|values| values.widths = Some(widths));
    }

    fn told(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.outcome = Some(text.into());
        cx.notify();
    }

    pub fn ask_forget(&mut self, reset: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.touching || self.dialogs > 0 || self.prompt.is_some() {
            return;
        }
        let kept = "Databases, key files, backups and recovery copies are not touched.";
        let (title, text, button) = if reset {
            (
                "Reset all settings?",
                format!(
                    "Every setting returns to its first value. The last database, key files, \
                     collapsed groups and passwords kept for Touch ID are forgotten. {kept}"
                ),
                "Reset All",
            )
        } else {
            (
                "Forget all databases?",
                format!(
                    "The last database, key files, collapsed groups and passwords kept for \
                     Touch ID are forgotten. {kept}"
                ),
                "Forget Databases",
            )
        };
        self.ask(
            (title, text),
            &[button, "Cancel"],
            Some(0),
            w,
            cx,
            move |desk, choice, _, w, cx| {
                if choice == 0 {
                    desk.forget(reset, w, cx);
                }
            },
        );
    }

    fn forget(&mut self, reset: bool, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(browser) = &mut self.browser {
            // The new key is not remembered either.
            browser.rekeyed = None;
        }
        self.set_option(w, cx, |values| {
            values.forget_databases();
            if reset {
                values.reset();
            }
        });
        let saved = self.error.is_none();
        if reset {
            self.layout += 1;
            self.sort_by(self.settings.values().order, cx);
            if let Some(updater) = &self.updater {
                updater.set_automatic(false);
            }
        }
        self.touch_id = false;
        self.key = None;
        let keeper = self.keeper.clone();
        let work = cx.background_spawn(async move { keeper.delete_all() });
        cx.spawn(async move |desk, cx| {
            let removed = work.await;
            _ = desk.update(cx, |desk, cx| {
                let text = match (removed, saved) {
                    (false, _) => "Some passwords could not be removed from the keychain.",
                    (_, false) => "The settings file could not be written.",
                    _ if reset => "All settings were reset.",
                    _ => "The databases were forgotten.",
                };
                desk.told(text, cx);
            });
        })
        .detach();
    }

    pub fn import_legacy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async { legacy::read() });
        cx.spawn_in(w, async move |desk, cx| {
            let found = work.await;
            _ = desk.update_in(cx, |desk, w, cx| {
                let mut taken = vec![];
                if let Some(found) = found {
                    desk.set_option(w, cx, |values| taken = legacy::apply(&found, values));
                    desk.sort_by(desk.settings.values().order, cx);
                }
                let text = if taken.is_empty() {
                    "No settings of Kivarion 1.8 were found.".into()
                } else {
                    format!("Imported: {}.", taken.join(", "))
                };
                desk.told(text, cx);
            });
        })
        .detach();
    }
}
