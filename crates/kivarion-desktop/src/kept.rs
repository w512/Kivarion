//! A draft that an automatic lock met. It is sealed with the key of its
//! database, stays in memory only and is back in the editor after the unlock.
use crate::{desk::Desk, draft::Draft, settings::identity};
use gpui::{Context, Window};
use kivarion_core::{Error, Session};
use std::{path::PathBuf, sync::Arc};

pub struct Kept {
    file: PathBuf,
    sealed: Arc<Vec<u8>>,
}

/// What an unlock found: nothing, a draft, or one that does not open.
pub type Found = Option<Result<Draft, Error>>;

pub fn open(session: &Session, sealed: Option<Arc<Vec<u8>>>) -> Found {
    let sealed = sealed?;
    let draft = session.unseal(&sealed);
    Some(draft.and_then(|parcel| Draft::unpack(parcel).ok_or(Error::Corrupt)))
}

impl Desk {
    /// Keeps the draft of the database that has just been locked.
    pub fn keep_draft(&mut self, sealed: Vec<u8>) -> bool {
        let Some(file) = self.file.as_deref().map(identity) else {
            return false;
        };
        self.kept.retain(|kept| kept.file != file);
        self.kept.push(Kept {
            file,
            sealed: Arc::new(sealed),
        });
        true
    }

    pub fn kept_draft(&self) -> Option<Arc<Vec<u8>>> {
        let file = self.file.as_deref().map(identity)?;
        let kept = self.kept.iter().find(|kept| kept.file == file)?;
        Some(kept.sealed.clone())
    }

    /// Goes on with the draft in the database that has just been opened.
    pub fn resume(&mut self, found: Found, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(found), Some(browser)) = (found, &mut self.browser) else {
            return;
        };
        if let Some(file) = self.file.as_deref().map(identity) {
            self.kept.retain(|kept| kept.file != file);
        }
        let mut draft = match found {
            Ok(draft) if browser.info.editable || browser.info.can_convert => draft,
            _ => {
                let text = "The entry changes kept during the lock could not be opened again.";
                return self.tell(text, cx);
            }
        };
        let mut told = None;
        if let Some(id) = draft.id.clone() {
            let now = browser.session.get_entry(&id).ok();
            match now.filter(|now| !browser.deleted(&now.row.group_id)) {
                Some(now) => {
                    if now.modified_ms != draft.modified_ms {
                        told = Some(
                            "This entry was changed elsewhere during the lock. Saving replaces \
                             only the fields you changed here.",
                        );
                    }
                    browser.refresh(Some(id), w, cx);
                }
                None => {
                    draft.become_new();
                    told = Some(
                        "This entry was deleted during the lock. Your changes are kept as a new \
                         entry, without the attachments and hidden fields that were not open here.",
                    );
                }
            }
        }
        let gone =
            |group: &str| browser.deleted(group) || !browser.groups.iter().any(|g| g.id == group);
        if gone(&draft.parent)
            && let Some(root) = browser.groups.first()
        {
            draft.parent = root.id.clone();
        }
        self.allow_editing(
            w,
            cx,
            Box::new(move |desk, w, cx| {
                desk.begin(draft, w, cx);
                if let Some(text) = told {
                    desk.tell(text, cx);
                }
            }),
        );
    }

    /// Asks before drafts that wait for an unlock are lost with the app.
    pub fn ask_kept(
        &mut self,
        go: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) {
        if self.covered || self.prompt.is_some() {
            return;
        }
        let names: Vec<_> = self
            .kept
            .iter()
            .filter_map(|kept| kept.file.file_name())
            .map(|name| format!("“{}”", name.to_string_lossy()))
            .collect();
        if names.is_empty() {
            return then(self, w, cx);
        }
        let text = format!(
            "An entry was being edited when {} was locked. Its changes are kept only while \
             Kivarion is running. Unlock the database to save them.",
            names.join(" and ")
        );
        self.ask(
            ("Lose unsaved entry changes?", text),
            &[go, "Cancel"],
            Some(0),
            w,
            cx,
            move |desk, choice, _, w, cx| {
                if choice == 0 {
                    desk.kept.clear();
                    then(desk, w, cx);
                }
            },
        );
    }
}
