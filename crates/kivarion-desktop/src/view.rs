//! Looking at an attachment. Text and images are drawn here and never reach
//! the disk; the rest goes to Quick Look where there is one.
use crate::{
    desk::Desk,
    extra::Panel,
    quick::{self, Preview},
};
use futures::{FutureExt as _, channel::oneshot};
use gpui::*;
use gpui_component::{
    button::Button,
    input::{Textarea, TextareaState},
};
use kivarion_core::image_type;
use std::{sync::Arc, time::Duration};
use zeroize::Zeroizing;

/// More than anyone reads in a window, and still quick to lay out.
const TEXT_LIMIT: usize = 1024 * 1024;
const IMAGE_LIMIT: usize = 32 * 1024 * 1024;

pub enum View {
    Text(Entity<TextareaState>),
    Picture(Entity<Picture>),
    /// Nothing on this system can show it.
    Unknown,
}

/// Leaves the memory of the graphics card together with the window over it.
pub struct Picture(Arc<RenderImage>);

/// Text without the control characters that mark any other file.
pub fn text(data: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(data.get(..data.len().min(TEXT_LIMIT + 1))?).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Text to the letter, but written for programs.
    let marked = ["%PDF-", "{\\rtf"]
        .iter()
        .any(|mark| text.starts_with(mark));
    let plain = |c: char| !c.is_control() || matches!(c, '\n' | '\r' | '\t');
    (data.len() <= TEXT_LIMIT && !marked && text.chars().all(plain)).then_some(text)
}

enum Found {
    Text(String),
    Picture(Arc<RenderImage>),
    File(std::path::PathBuf),
    Unknown,
}

impl Desk {
    /// Reading it changes nothing, so a read-only database has it too.
    pub fn view_file(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(browser) = self.browser.as_mut().filter(|b| b.panel.is_none()) else {
            return;
        };
        browser.preview = None;
        let session = browser.session.clone();
        let Some(id) = browser.entry.clone().filter(|_| self.free()) else {
            return;
        };
        self.error = None;
        let work = cx.background_spawn({
            let (session, id, name) = (session.clone(), id.clone(), name.clone());
            let renderer = cx.svg_renderer();
            async move {
                let data: Zeroizing<Vec<u8>> = session.attachment_data(&id, &name)?;
                let format = image_type(&data).filter(|_| data.len() <= IMAGE_LIMIT);
                if let Some(format) = format.and_then(ImageFormat::from_mime_type)
                    && let Ok(picture) =
                        Image::from_bytes(format, data.to_vec()).to_image_data(renderer)
                {
                    return Ok(Found::Picture(picture));
                }
                if let Some(text) = text(&data) {
                    return Ok(Found::Text(text.to_owned()));
                }
                drop(data);
                if !quick::AVAILABLE {
                    return Ok(Found::Unknown);
                }
                let file = session.preview_attachment(&id, &name, &quick::root())?;
                Ok(Found::File(file))
            }
        });
        cx.spawn_in(w, async move |desk, cx| {
            let found = work.await;
            let mut file = None;
            if let Ok(Found::File(path)) = &found {
                file = Some(path.clone());
            }
            let shown = desk.update_in(cx, |desk, w, cx| {
                // Another entry, a panel or a lock came first.
                let here = desk.same(&session)
                    && desk.free()
                    && desk
                        .browser
                        .as_ref()
                        .is_some_and(|b| b.entry.as_ref() == Some(&id));
                if !here {
                    return false;
                }
                let view = match found {
                    Ok(Found::Text(text)) => {
                        View::Text(cx.new(|cx| TextareaState::new(w, cx).default_value(text)))
                    }
                    Ok(Found::Picture(picture)) => View::Picture(cx.new(|cx| {
                        cx.on_release(|picture: &mut Picture, cx| {
                            cx.drop_image(picture.0.clone(), None);
                        })
                        .detach();
                        Picture(picture)
                    })),
                    Ok(Found::File(path)) => {
                        desk.quick_look(path, w, cx);
                        return true;
                    }
                    Ok(Found::Unknown) => View::Unknown,
                    Err(error) => {
                        desk.fail(error, cx);
                        return true;
                    }
                };
                desk.open_panel(Panel::File { name, view }, w, cx);
                true
            });
            if let Some(file) = file.filter(|_| !matches!(shown, Ok(true))) {
                _ = kivarion_core::storage::preview::discard(&quick::root(), &file);
            }
        })
        .detach();
    }

    fn quick_look(&mut self, file: std::path::PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let (preview, over) = Preview::show(file);
        let Some(browser) = &mut self.browser else {
            return;
        };
        browser.preview = Some(preview);
        self.dialog_opened();
        cx.spawn_in(w, async move |desk, cx| {
            let ended = Self::looking(&desk, over, cx).await;
            _ = desk.update_in(cx, |desk, w, cx| {
                // One that was replaced or locked away is gone already.
                if ended && let Some(browser) = &mut desk.browser {
                    browser.preview = None;
                }
                desk.dialog_closed(w, cx);
            });
        })
        .detach();
    }

    /// Waits for the end of a preview; true when it still has to be dropped.
    async fn looking(
        desk: &WeakEntity<Self>,
        over: oneshot::Receiver<()>,
        cx: &mut AsyncWindowContext,
    ) -> bool {
        let mut over = over.fuse();
        loop {
            let mut pause = cx
                .background_executor()
                .timer(Duration::from_secs(1))
                .fuse();
            futures::select_biased! {
                closed = over => return closed.is_ok(),
                () = pause => {}
            }
            // The panel holds the focus, so leaving the app is seen here.
            let leaving = desk.read_with(cx, |desk, _| {
                desk.settings.values().lock_on_focus_loss && !quick::in_front()
            });
            if leaving.unwrap_or(true) {
                return true;
            }
        }
    }

    pub fn render_view(&self, view: &View, cx: &App) -> AnyElement {
        let body = div().relative().flex_1().min_h_0().w_full();
        match view {
            View::Text(text) => body
                .child(
                    Textarea::new(text)
                        .readonly(true)
                        .aria_label("Text of the attachment")
                        .h(relative(1.)),
                )
                .into_any_element(),
            View::Picture(picture) => body
                .child(
                    // Out of the flow, or its own proportions would stretch the sheet.
                    img(ImageSource::Render(picture.read(cx).0.clone()))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::ScaleDown),
                )
                .into_any_element(),
            View::Unknown => body
                .child("Kivarion cannot show files of this kind. Export it to open it elsewhere.")
                .into_any_element(),
        }
    }

    pub fn export_button(name: &str, cx: &mut Context<Self>) -> Button {
        let name = name.to_owned();
        Button::new("export-file")
            .label("Export Unencrypted…")
            .on_click(cx.listener(move |d, _, w, cx| {
                d.close_panel(w, cx);
                d.choose_export(name.clone(), w, cx);
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::text;

    #[test]
    fn only_text_is_taken_for_text() {
        assert_eq!(text(b"\xef\xbb\xbfone\r\n\ttwo"), Some("one\r\n\ttwo"));
        assert_eq!(text(b""), Some(""));
        for other in [
            &b"a\0b"[..],
            b"{\\rtf1 x}",
            b"%PDF-1.7\n",
            b"\xff\xfe1\0",
            b"PK\x03\x04",
        ] {
            assert!(text(other).is_none());
        }
        assert!(text(&vec![b'a'; super::TEXT_LIMIT]).is_some());
        assert!(text(&vec![b'a'; super::TEXT_LIMIT + 1]).is_none());
    }
}
