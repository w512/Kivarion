//! Where the window was, for the next start.
use crate::desk::Desk;
use gpui::{App, Bounds, Context, DisplayId, Pixels, Size, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Of a window that was never moved.
const FIRST: (f32, f32) = (1120., 720.);
pub const LEAST: (f32, f32) = (760., 460.);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    /// macOS counts from the corner of this screen.
    screen: Option<String>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Place {
    fn new(bounds: Bounds<Pixels>, maximized: bool, screen: Option<String>) -> Self {
        Self {
            screen,
            x: bounds.origin.x.as_f32(),
            y: bounds.origin.y.as_f32(),
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
            maximized,
        }
    }

    /// The whole window on this screen, or nothing for damaged numbers.
    fn within(&self, screen: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let numbers = [self.x, self.y, self.width, self.height];
        if !numbers.iter().all(|n| n.is_finite()) {
            return None;
        }
        let fit = |at: f32, length: f32, least: f32, from: Pixels, room: Pixels| {
            let (from, room) = (from.as_f32(), room.as_f32());
            let length = length.min(room).max(least);
            (px(at.min(from + room - length).max(from)), px(length))
        };
        let (from, room) = (screen.origin, screen.size);
        let (x, width) = fit(self.x, self.width, LEAST.0, from.x, room.width);
        let (y, height) = fit(self.y, self.height, LEAST.1, from.y, room.height);
        Some(Bounds::new(point(x, y), size(width, height)))
    }
}

/// How to open the window. One whose screen is gone keeps its size and opens
/// in the middle of the main screen.
pub fn restored(place: Option<&Place>, cx: &App) -> (Option<DisplayId>, WindowBounds) {
    let centered = |size: Size<Pixels>| WindowBounds::centered(None, size, cx);
    let first = || centered(size(px(FIRST.0), px(FIRST.1)));
    let Some(place) = place else {
        return (None, first());
    };
    let same = cx.displays().into_iter().find(|display| {
        let id = display.uuid().ok().map(|id| id.to_string());
        id.is_some() && id == place.screen
    });
    let Some(display) = same.clone().or_else(|| cx.primary_display()) else {
        return (None, first());
    };
    let Some(bounds) = place.within(display.visible_bounds()) else {
        return (None, first());
    };
    let bounds = match same {
        Some(_) => bounds,
        None => centered(bounds.size).get_bounds(),
    };
    let state = if place.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    (same.map(|display| display.id()), state)
}

impl Desk {
    /// The window moved, or changed its size.
    pub fn moved(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.place = Some(self.placed(w, cx));
        // Once it rests, not on every step.
        self.settling = Some(cx.spawn_in(w, async move |desk, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            _ = desk.update_in(cx, |desk, w, cx| {
                // X11 may tell that it is maximized after its new size.
                desk.place = Some(desk.placed(w, cx));
                desk.keep_place();
            });
        }));
    }

    fn placed(&self, w: &Window, cx: &App) -> Place {
        let screen = w.display(cx).and_then(|display| display.uuid().ok());
        let screen = screen.map(|id| id.to_string());
        match w.window_bounds() {
            WindowBounds::Windowed(bounds) | WindowBounds::Fullscreen(bounds) => {
                Place::new(bounds, false, screen)
            }
            WindowBounds::Maximized(bounds) => match &self.settings.values().window {
                // X11 gives the size of the maximized window, not the one
                // it returns to.
                Some(last) if cfg!(target_os = "linux") => Place {
                    maximized: true,
                    ..last.clone()
                },
                _ => Place::new(bounds, true, screen),
            },
        }
    }

    /// Writes what is not written yet. Only a convenience for the next start.
    pub fn keep_place(&mut self) {
        self.settling = None;
        let Some(place) = self.place.take() else {
            return;
        };
        if self.settings.values().window.as_ref() != Some(&place) {
            _ = self.settings.change(|values| values.window = Some(place));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Place;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_window_returns_whole_to_its_screen() {
        let bounds =
            |x, y, width, height| Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        // Left of the main screen, under a menu bar.
        let screen = bounds(-1920., 25., 1920., 1055.);
        let within = |x, y, width, height| {
            Place::new(bounds(x, y, width, height), false, None).within(screen)
        };
        let same = bounds(-1800., 100., 1000., 700.);
        assert_eq!(within(-1800., 100., 1000., 700.), Some(same));
        // Partly outside, too large, too small.
        let moved = bounds(-1000., 380., 1000., 700.);
        assert_eq!(within(-300., 900., 1000., 700.), Some(moved));
        assert_eq!(within(-3000., -50., 9000., 9000.), Some(screen));
        let least = bounds(-1920., 25., 760., 460.);
        assert_eq!(within(-1920., 25., 0., -5.), Some(least));
        assert_eq!(within(f32::NAN, 0., 1000., 700.), None);
        assert_eq!(within(0., 0., f32::INFINITY, 700.), None);
    }
}
