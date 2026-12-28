//! What each system says and takes apart from the window: that it goes to
//! sleep or locks its screen, and a secret for the clipboard that clipboard
//! managers are asked not to keep.
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// The system sleeps or its screen is locked. Where it can wait for a moment,
/// it does so until this is dropped.
pub struct Leaving {
    _done: Option<std::sync::mpsc::Sender<()>>,
}

#[derive(Clone)]
struct Tell(UnboundedSender<Leaving>);

#[cfg_attr(test, allow(dead_code))]
impl Tell {
    /// False once nobody listens.
    fn now(&self) -> bool {
        self.0.unbounded_send(Leaving { _done: None }).is_ok()
    }

    #[cfg(any(target_os = "linux", windows))]
    fn and_wait(&self, most: std::time::Duration) -> bool {
        let (done, answer) = std::sync::mpsc::channel();
        let heard = self.0.unbounded_send(Leaving { _done: Some(done) }).is_ok();
        // Dropped without a value, which ends the wait just as well.
        _ = answer.recv_timeout(most);
        heard
    }
}

/// Listens while the first value is kept.
pub fn watch() -> (Option<platform::Watch>, UnboundedReceiver<Leaving>) {
    let (tell, events) = unbounded();
    // Tests make many windows and send their own events.
    let watch = (!cfg!(test)).then(|| platform::watch(Tell(tell)));
    (watch, events)
}

/// Draws the window now, though it is covered and the system asks for no
/// frame. Only macOS stops asking. Not from inside an update of the app: the
/// frame is one itself.
pub fn redraw(window: Option<platform::View>) {
    if let Some(view) = window {
        platform::redraw(&view);
    }
}

pub fn view(w: &gpui::Window) -> Option<platform::View> {
    if cfg!(test) { None } else { platform::view(w) }
}

/// Hides a minimised window behind the icon of the app for as long as it lives.
/// Only the Dock keeps a picture of such a window.
pub use platform::Cover;

pub fn cover(w: &gpui::Window) -> Option<Cover> {
    platform::cover(&view(w)?)
}

pub fn minimize(w: &gpui::Window) {
    match view(w) {
        Some(view) => platform::minimize(&view),
        None => w.minimize_window(),
    }
}

/// Takes the window off the screen; `activate_window` brings it back.
pub fn hide(w: &gpui::Window) {
    if let Some(view) = view(w) {
        platform::hide(&view);
    }
}

/// For tests: a sender in place of the system, which can see the end of a wait.
#[cfg(test)]
pub fn leaving() -> (Leaving, std::sync::mpsc::Receiver<()>) {
    let (done, answer) = std::sync::mpsc::channel();
    (Leaving { _done: Some(done) }, answer)
}

/// Puts a secret on the clipboard with the marks this system knows. False if
/// it has none or refused; then nothing was written.
pub fn copy_secret(text: &str) -> bool {
    !cfg!(test) && platform::copy_secret(text)
}

/// Takes the text off the clipboard if it is `ours`. False if this is left to
/// the window library.
pub fn clear_secret(ours: impl Fn(&str) -> bool) -> bool {
    #[cfg(target_os = "linux")]
    return !cfg!(test) && platform::clear_secret(ours);
    #[cfg(not(target_os = "linux"))]
    {
        _ = ours;
        false
    }
}

#[cfg(target_os = "macos")]
pub use platform::about;

/// Where a window is drawn anyway.
#[cfg(not(target_os = "macos"))]
mod plain {
    pub struct View;

    pub fn view(_: &gpui::Window) -> Option<View> {
        None
    }

    pub fn redraw(_: &View) {}

    pub struct Cover;

    pub fn cover(_: &View) -> Option<Cover> {
        None
    }

    pub fn minimize(_: &View) {}

    pub fn hide(_: &View) {}
}

#[cfg(all(target_os = "macos", feature = "smoke"))]
pub use platform::{pretend_sleep, restore, seen};

#[cfg(target_os = "macos")]
mod platform {
    use super::Tell;
    use objc2::{
        AllocAnyThread as _, DefinedClass as _, class, define_class, msg_send,
        rc::Allocated,
        rc::Retained,
        runtime::{AnyObject, NSObject, Sel},
        sel,
    };
    use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{cell::RefCell, ptr};

    /// NSTextAlignmentCenter, which is another number on Intel.
    const NS_CENTER: isize = if cfg!(target_arch = "x86_64") { 2 } else { 1 };

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    define_class!(
        // SAFETY: NSObject has no requirements for a subclass, and the class
        // has no Drop of its own.
        #[unsafe(super(NSObject))]
        #[name = "KivarionSystemObserver"]
        #[ivars = Tell]
        struct Observer;

        impl Observer {
            #[unsafe(method(leaving:))]
            fn leaving(&self, _notification: *mut AnyObject) {
                self.ivars().now();
            }
        }
    );

    pub struct Watch {
        observer: Retained<Observer>,
        centers: [Retained<AnyObject>; 2],
    }

    pub fn watch(tell: Tell) -> Watch {
        let observer = Observer::alloc().set_ivars(tell);
        // SAFETY: the documented signatures; `Watch` removes the observer
        // from both centers before it lets go of it.
        unsafe {
            let observer: Retained<Observer> = msg_send![super(observer), init];
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let local: Retained<AnyObject> = msg_send![&*workspace, notificationCenter];
            let none = ptr::null::<AnyObject>();
            for name in [
                "NSWorkspaceWillSleepNotification",
                "NSWorkspaceScreensDidSleepNotification",
                "NSWorkspaceSessionDidResignActiveNotification",
            ] {
                let name = NSString::from_str(name);
                let _: () = msg_send![&*local, addObserver: &*observer, selector: sel!(leaving:),
                    name: &*name, object: none];
            }
            let shared: Retained<AnyObject> =
                msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
            for name in ["com.apple.screenIsLocked", "com.apple.screensaver.didstart"] {
                let name = NSString::from_str(name);
                // Otherwise they are held back while another app is in front.
                let at_once = 4usize;
                let _: () = msg_send![&*shared, addObserver: &*observer, selector: sel!(leaving:),
                    name: &*name, object: none, suspensionBehavior: at_once];
            }
            Watch {
                observer,
                centers: [local, shared],
            }
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            for center in &self.centers {
                // SAFETY: a documented call for an observer that is alive.
                let _: () = unsafe { msg_send![&**center, removeObserver: &*self.observer] };
            }
        }
    }

    pub type View = Retained<AnyObject>;

    pub struct Minimised {
        window: Retained<AnyObject>,
        shown: RefCell<Option<Retained<AnyObject>>>,
    }

    define_class!(
        // SAFETY: NSObject has no requirements for a subclass, and the class
        // has no Drop of its own.
        #[unsafe(super(NSObject))]
        #[name = "KivarionCoverObserver"]
        #[ivars = Minimised]
        struct CoverObserver;

        impl CoverObserver {
            #[unsafe(method(minimising:))]
            fn minimising(&self, _notification: *mut AnyObject) {
                let state = self.ivars();
                if state.shown.borrow().is_none() {
                    let cover = put_cover(&state.window);
                    state.shown.replace(cover);
                }
            }

            #[unsafe(method(restored:))]
            fn restored(&self, _notification: *mut AnyObject) {
                if let Some(cover) = self.ivars().shown.take() {
                    // SAFETY: a documented call on the main thread.
                    let _: () = unsafe { msg_send![&*cover, removeFromSuperview] };
                }
            }
        }
    );

    /// Over the content, drawn at once: the Dock takes its picture before the
    /// next frame. Asks nothing of the window library, so it does not matter
    /// what that is doing.
    fn put_cover(window: &AnyObject) -> Option<Retained<AnyObject>> {
        // SAFETY: the documented signatures, on the main thread as the
        // notification of a window is.
        unsafe {
            let content: Option<Retained<AnyObject>> = msg_send![window, contentView];
            let content = content?;
            let bounds: NSRect = msg_send![&*content, bounds];
            let all = 2usize | 16;
            let view: Allocated<AnyObject> = msg_send![class!(NSVisualEffectView), alloc];
            let view: Retained<AnyObject> = msg_send![view, initWithFrame: bounds];
            let _: () = msg_send![&*view, setAutoresizingMask: all];
            let (window_background, active) = (12isize, 1isize);
            let _: () = msg_send![&*view, setMaterial: window_background];
            let _: () = msg_send![&*view, setState: active];
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let image: Option<Retained<AnyObject>> = msg_send![&*app, applicationIconImage];
            if let Some(image) = image {
                let side = 96.;
                let place = NSRect::new(
                    NSPoint::new(
                        (bounds.size.width - side) / 2.,
                        (bounds.size.height - side) / 2.,
                    ),
                    NSSize::new(side, side),
                );
                let icon: Retained<AnyObject> =
                    msg_send![class!(NSImageView), imageViewWithImage: &*image];
                let _: () = msg_send![&*icon, setFrame: place];
                let _: () = msg_send![&*view, addSubview: &*icon];
            }
            let _: () = msg_send![&*content, addSubview: &*view];
            let _: () = msg_send![&*view, display];
            let _: () = msg_send![class!(CATransaction), flush];
            Some(view)
        }
    }

    pub struct Cover(Retained<CoverObserver>);

    fn center() -> Retained<AnyObject> {
        // SAFETY: returns the shared center.
        unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] }
    }

    pub fn cover(view: &View) -> Option<Cover> {
        let window = window(view)?;
        let observer = CoverObserver::alloc().set_ivars(Minimised {
            window: window.clone(),
            shown: RefCell::new(None),
        });
        // SAFETY: the documented signatures; `Cover` removes the observer
        // before it lets go of it.
        unsafe {
            let observer: Retained<CoverObserver> = msg_send![super(observer), init];
            for (name, act) in [
                ("NSWindowWillMiniaturizeNotification", sel!(minimising:)),
                ("NSWindowDidDeminiaturizeNotification", sel!(restored:)),
            ] {
                let name = NSString::from_str(name);
                let _: () = msg_send![&*center(), addObserver: &*observer, selector: act,
                    name: &*name, object: &*window];
            }
            Some(Cover(observer))
        }
    }

    impl Drop for Cover {
        fn drop(&mut self) {
            // SAFETY: a documented call for an observer that is alive.
            let _: () = unsafe { msg_send![&*center(), removeObserver: &*self.0] };
        }
    }

    fn window(view: &View) -> Option<Retained<AnyObject>> {
        // SAFETY: the documented signature of a view.
        unsafe { msg_send![&**view, window] }
    }

    /// Later: the app is in the middle of its work, and these call back into it.
    fn later(target: &AnyObject, action: Sel, argument: Option<&AnyObject>) {
        // SAFETY: the actions used here take one object; it is retained until
        // they have run.
        unsafe {
            let _: () = msg_send![target, performSelectorOnMainThread: action,
                withObject: argument, waitUntilDone: false];
        }
    }

    pub fn minimize(view: &View) {
        if let Some(window) = window(view) {
            later(&window, sel!(miniaturize:), None);
        }
    }

    pub fn hide(view: &View) {
        if let Some(window) = window(view) {
            later(&window, sel!(orderOut:), None);
        }
    }

    /// The license and a link to the source, as the license asks.
    fn credits() -> Retained<AnyObject> {
        let text = NSString::from_str(
            "A password manager for KeePass .kdbx files.\nFree software under the GNU General \
             Public License, version 3, without any warranty.\nSource code",
        );
        let link = NSString::from_str("Source code");
        let address = NSString::from_str("https://github.com/w512/Kivarion");
        // SAFETY: the documented signatures; the keys are the values of
        // NSFontAttributeName and the like. The link is the end of the text.
        unsafe {
            let made: Allocated<AnyObject> = msg_send![class!(NSMutableAttributedString), alloc];
            let made: Retained<AnyObject> = msg_send![made, initWithString: &*text];
            let all = NSRange::new(0, text.length());
            let set = |name: &str, value: &AnyObject, range: NSRange| {
                let name = NSString::from_str(name);
                let _: () = msg_send![&*made, addAttribute: &*name, value: value, range: range];
            };
            let size: f64 = msg_send![class!(NSFont), smallSystemFontSize];
            let font: Retained<AnyObject> = msg_send![class!(NSFont), systemFontOfSize: size];
            set("NSFont", &font, all);
            let color: Retained<AnyObject> = msg_send![class!(NSColor), labelColor];
            set("NSColor", &color, all);
            let style: Retained<AnyObject> = msg_send![class!(NSMutableParagraphStyle), new];
            let _: () = msg_send![&*style, setAlignment: NS_CENTER];
            set("NSParagraphStyle", &style, all);
            let end = NSRange::new(text.length() - link.length(), link.length());
            set("NSLink", &address, end);
            made
        }
    }

    pub fn view(w: &gpui::Window) -> Option<View> {
        let handle = HasWindowHandle::window_handle(w).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: the view of a window that exists; it is kept from here on.
        unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }
    }

    /// The panel of the system, with the name and version from Info.plist.
    /// Later, as it is a window and the app is in the middle of its work.
    pub fn about() {
        // SAFETY: the shared application exists; the action takes a dictionary.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let options: Retained<AnyObject> = msg_send![class!(NSDictionary),
                dictionaryWithObject: &*credits(), forKey: &*NSString::from_str("Credits")];
            later(
                &app,
                sel!(orderFrontStandardAboutPanelWithOptions:),
                Some(&options),
            );
        }
    }

    pub fn redraw(view: &View) {
        // SAFETY: the documented signatures, called on the main thread as all
        // of the interface.
        unsafe {
            let layer: Option<Retained<AnyObject>> = msg_send![&**view, layer];
            if let Some(layer) = layer {
                let _: () = msg_send![&*layer, setNeedsDisplay];
                let _: () = msg_send![&*layer, displayIfNeeded];
            }
        }
    }

    /// Takes the window off the screen and tells this process alone of sleep.
    #[cfg(feature = "smoke")]
    pub fn pretend_sleep(view: &View) {
        // SAFETY: the documented signatures; the center is of this process.
        unsafe {
            let none = ptr::null::<AnyObject>();
            let window: Retained<AnyObject> = msg_send![&**view, window];
            let _: () = msg_send![&*window, orderOut: none];
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let center: Retained<AnyObject> = msg_send![&*workspace, notificationCenter];
            let name = NSString::from_str("NSWorkspaceWillSleepNotification");
            let _: () = msg_send![&*center, postNotificationName: &*name, object: none];
        }
    }

    /// Brings a minimised window back.
    #[cfg(feature = "smoke")]
    pub fn restore(view: &View) {
        if let Some(window) = window(view) {
            later(&window, sel!(deminiaturize:), None);
        }
    }

    /// Whether the window is on the screen, in the Dock, and covered.
    #[cfg(feature = "smoke")]
    pub fn seen(view: &View) -> Option<[bool; 3]> {
        let window = window(view)?;
        // SAFETY: the documented signatures, on the main thread.
        unsafe {
            let visible: bool = msg_send![&*window, isVisible];
            let minimised: bool = msg_send![&*window, isMiniaturized];
            let content: Retained<AnyObject> = msg_send![&*window, contentView];
            let views: Retained<AnyObject> = msg_send![&*content, subviews];
            let top: Option<Retained<AnyObject>> = msg_send![&*views, lastObject];
            let covered =
                top.is_some_and(|top| msg_send![&*top, isKindOfClass: class!(NSVisualEffectView)]);
            Some([visible, minimised, covered])
        }
    }

    pub fn copy_secret(text: &str) -> bool {
        // SAFETY: returns the shared pasteboard.
        let board: Retained<AnyObject> =
            unsafe { msg_send![class!(NSPasteboard), generalPasteboard] };
        put(&board, text)
    }

    /// The mark comes in one write with the text.
    fn put(board: &AnyObject, text: &str) -> bool {
        let text = NSString::from_str(text);
        let plain = NSString::from_str("public.utf8-plain-text");
        let concealed = NSString::from_str("org.nspasteboard.ConcealedType");
        // SAFETY: the documented signatures, with objects that outlive them.
        unsafe {
            let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
            let empty: Retained<AnyObject> = msg_send![class!(NSData), data];
            let marked: bool = msg_send![&*item, setData: &*empty, forType: &*concealed];
            let filled: bool = msg_send![&*item, setString: &*text, forType: &*plain];
            if !(marked && filled) {
                return false;
            }
            let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
            let _: isize = msg_send![board, clearContents];
            msg_send![board, writeObjects: &*items]
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_secret_is_marked_for_clipboard_managers() {
            // Not the clipboard of the person at the computer.
            // SAFETY: the documented signatures.
            unsafe {
                let board: Retained<AnyObject> =
                    msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
                assert!(put(&board, "p\u{e4}ss"));
                let read = |kind: &str| {
                    let kind = NSString::from_str(kind);
                    let text: Option<Retained<NSString>> =
                        msg_send![&*board, stringForType: &*kind];
                    text.map(|text| text.to_string())
                };
                assert_eq!(read("public.utf8-plain-text").as_deref(), Some("p\u{e4}ss"));
                assert_eq!(read("org.nspasteboard.ConcealedType").as_deref(), Some(""));
                let _: () = msg_send![&*board, releaseGlobally];
            }
        }

        #[test]
        fn about_names_the_license_and_links_to_the_source() {
            let text = credits();
            // SAFETY: the documented signatures; the last letter is asked.
            unsafe {
                let plain: Retained<NSString> = msg_send![&*text, string];
                let plain = plain.to_string();
                assert!(plain.contains("version 3, without any warranty"));
                assert!(plain.ends_with("\nSource code"));
                let name = NSString::from_str("NSLink");
                let link = |at: usize| -> Option<Retained<NSString>> {
                    msg_send![&*text, attribute: &*name, atIndex: at,
                        effectiveRange: ptr::null_mut::<NSRange>()]
                };
                let source = link(plain.len() - 1).map(|link| link.to_string());
                assert_eq!(source.as_deref(), Some("https://github.com/w512/Kivarion"));
                assert!(link(0).is_none());
            }
        }

        #[test]
        fn sleep_is_heard_until_nobody_listens() {
            let (tell, mut events) = futures::channel::mpsc::unbounded();
            let watch = watch(Tell(tell));
            let center = watch.centers[0].clone();
            let sleep = || {
                let name = NSString::from_str("NSWorkspaceWillSleepNotification");
                // SAFETY: a documented call; this center is of this process.
                let _: () = unsafe {
                    msg_send![&*center, postNotificationName: &*name,
                        object: ptr::null::<AnyObject>()]
                };
            };
            sleep();
            assert!(events.try_recv().is_ok());
            drop(watch);
            sleep();
            assert!(events.try_recv().is_err());
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::Tell;
    use arboard::SetExtLinux as _;
    use std::{
        collections::HashMap,
        sync::Mutex,
        thread,
        time::{Duration, Instant},
    };
    use zbus::{
        MatchRule, Result,
        blocking::{Connection, MessageIterator, Proxy},
        message::Type,
        zvariant::{OwnedFd, OwnedObjectPath, OwnedValue},
    };

    const LOGIN: &str = "org.freedesktop.login1";
    const SESSION: &str = "org.freedesktop.login1.Session";

    const FIRST: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 500 });
    const LONGEST: Duration = Duration::from_secs(60);

    pub struct Watch;

    /// The threads end with the process, or once nobody listens.
    pub fn watch(tell: Tell) -> Watch {
        let other = tell.clone();
        thread::spawn(move || keep(|| logind(&tell)));
        thread::spawn(move || keep(|| screen_saver(&other)));
        Watch
    }

    /// Listens again after a lost connection: without it the database would
    /// stay open while the computer sleeps, and nobody would know. `listen`
    /// returns without an error only once nobody wants to hear more.
    fn keep(mut listen: impl FnMut() -> Result<()>) {
        let mut pause = FIRST;
        loop {
            let begun = Instant::now();
            if listen().is_ok() {
                return;
            }
            // Without a bus at all it asks less and less often.
            pause = if begun.elapsed() > LONGEST {
                FIRST
            } else {
                (pause * 2).min(LONGEST)
            };
            thread::sleep(pause);
        }
    }

    fn lost() -> zbus::Error {
        zbus::Error::Failure("The connection ended".into())
    }

    fn logind(tell: &Tell) -> Result<()> {
        let bus = Connection::system()?;
        let manager = Proxy::new(
            &bus,
            LOGIN,
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )?;
        let session: Option<OwnedObjectPath> = manager
            .call("GetSession", &("auto",))
            .or_else(|_| manager.call("GetSessionByPID", &(std::process::id(),)))
            .ok();
        // Sleep waits for a moment while this is held.
        let hold = || -> Option<OwnedFd> {
            let what = ("sleep", crate::NAME, "Locking the database", "delay");
            manager.call("Inhibit", &what).ok()
        };
        let mut held = hold();
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(LOGIN)?
            .build();
        for message in MessageIterator::for_match_rule(rule, &bus, None)? {
            let message = message?;
            let header = message.header();
            let ours = header.path().map(|p| p.as_str()) == session.as_ref().map(|p| p.as_str());
            let heard = match header.member().map(|m| m.as_str()) {
                Some("PrepareForSleep") => {
                    if message.body().deserialize::<bool>()? {
                        let heard = tell.and_wait(Duration::from_secs(4));
                        held = None;
                        heard
                    } else {
                        if held.is_none() {
                            held = hold();
                        }
                        true
                    }
                }
                Some("Lock") if ours => tell.now(),
                Some("PropertiesChanged") if ours => {
                    let body = message.body();
                    let (of, new, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
                        body.deserialize()?;
                    let locked = new.get("LockedHint").map(bool::try_from);
                    of != SESSION || !matches!(locked, Some(Ok(true))) || tell.now()
                }
                _ => true,
            };
            if !heard {
                return Ok(());
            }
        }
        Err(lost())
    }

    /// Desktops that do not tell logind: each has a name of its own for it.
    fn screen_saver(tell: &Tell) -> Result<()> {
        let bus = Connection::session()?;
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .member("ActiveChanged")?
            .build();
        for message in MessageIterator::for_match_rule(rule, &bus, None)? {
            let message = message?;
            let header = message.header();
            let saver = header.interface().map(|i| i.as_str());
            if saver.is_some_and(|i| i.ends_with(".ScreenSaver"))
                && message.body().deserialize::<bool>().unwrap_or(false)
                && !tell.now()
            {
                return Ok(());
            }
        }
        Err(lost())
    }

    pub use super::plain::{Cover, View, cover, hide, minimize, redraw, view};

    static BOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

    /// GPUI gives away plain text only, so another connection does it, with
    /// the mark of KDE that other clipboard managers know as well. On Wayland
    /// that takes a protocol which some desktops (GNOME) do not have.
    fn marks() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_none_or(|name| name.is_empty())
            || wl_clipboard_rs::utils::is_primary_selection_supported().is_ok()
    }

    pub fn copy_secret(text: &str) -> bool {
        let Ok(mut board) = BOARD.lock() else {
            return false;
        };
        if board.is_none() && marks() {
            *board = arboard::Clipboard::new().ok();
        }
        board
            .as_mut()
            .is_some_and(|board| board.set().exclude_from_history().text(text).is_ok())
    }

    /// Works for a window without the focus too.
    pub fn clear_secret(ours: impl Fn(&str) -> bool) -> bool {
        let Ok(mut board) = BOARD.lock() else {
            return false;
        };
        let Some(board) = board.as_mut() else {
            return false;
        };
        if board.get_text().is_ok_and(|text| ours(&text)) {
            _ = board.clear();
        }
        true
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_lost_connection_is_made_again() {
            let mut times = 0;
            super::keep(|| {
                times += 1;
                if times < 4 {
                    Err(super::lost())
                } else {
                    Ok(())
                }
            });
            assert_eq!(times, 4);
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::Tell;
    use std::{cell::RefCell, ffi::c_void, mem, ptr, thread, time::Duration};
    use windows_sys::{
        Win32::{
            Foundation::{GlobalFree, HWND, LPARAM, LRESULT, WPARAM},
            System::{
                DataExchange::{
                    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
                    SetClipboardData,
                },
                LibraryLoader::GetModuleHandleW,
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
                RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
            },
            UI::{
                Input::KeyboardAndMouse::GetActiveWindow,
                WindowsAndMessaging::{
                    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG,
                    PBT_APMSUSPEND, RegisterClassW, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE,
                    WNDCLASSW, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK,
                },
            },
        },
        w,
    };

    /// `CF_UNICODETEXT`.
    const TEXT: u32 = 13;

    thread_local! {
        static TELL: RefCell<Option<Tell>> = const { RefCell::new(None) };
    }

    pub struct Watch;

    /// A window that is never shown gets the messages, on a thread that ends
    /// with the process.
    pub fn watch(tell: Tell) -> Watch {
        thread::spawn(move || {
            TELL.set(Some(tell));
            // SAFETY: the documented calls, all from this one thread.
            unsafe {
                let name = w!("KivarionSystemObserver");
                let class = WNDCLASSW {
                    lpfnWndProc: Some(message),
                    hInstance: GetModuleHandleW(ptr::null()),
                    lpszClassName: name,
                    ..mem::zeroed()
                };
                RegisterClassW(&class);
                let (none, no_menu) = (ptr::null_mut(), ptr::null_mut());
                let window = CreateWindowExW(
                    0,
                    name,
                    name,
                    0,
                    0,
                    0,
                    0,
                    0,
                    none,
                    no_menu,
                    class.hInstance,
                    ptr::null(),
                );
                if window.is_null() {
                    return;
                }
                WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
                let mut next: MSG = mem::zeroed();
                while GetMessageW(&mut next, ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&next);
                }
            }
        });
        Watch
    }

    unsafe extern "system" fn message(
        window: HWND,
        kind: u32,
        what: WPARAM,
        more: LPARAM,
    ) -> LRESULT {
        let tell = || TELL.with_borrow(Clone::clone);
        match (kind, what as u32) {
            // The system waits about two seconds for the answer.
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => {
                tell().map(|tell| tell.and_wait(Duration::from_millis(1500)));
                1
            }
            (
                WM_WTSSESSION_CHANGE,
                WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT,
            ) => {
                tell().map(|tell| tell.now());
                0
            }
            // SAFETY: what came is passed on as it is.
            _ => unsafe { DefWindowProcW(window, kind, what, more) },
        }
    }

    pub use super::plain::{Cover, View, cover, hide, minimize, redraw, view};

    pub fn copy_secret(text: &str) -> bool {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        // SAFETY: the clipboard is closed on every way out once it is open.
        unsafe {
            // Another program may hold it for a moment.
            let opened = (0..20).any(|n| {
                if n > 0 {
                    thread::sleep(Duration::from_millis(10));
                }
                OpenClipboard(GetActiveWindow()) != 0
            });
            if !opened {
                return false;
            }
            let done = EmptyClipboard() != 0
                && [
                    w!("ExcludeClipboardContentFromMonitorProcessing"),
                    w!("CanIncludeInClipboardHistory"),
                    w!("CanUploadToCloudClipboard"),
                ]
                .into_iter()
                .all(|name| give(RegisterClipboardFormatW(name), &[0u16, 0]))
                && give(TEXT, &text);
            CloseClipboard();
            done
        }
    }

    /// The memory belongs to the system once it is taken.
    unsafe fn give(format: u32, data: &[u16]) -> bool {
        // SAFETY: the block has the size of the data and is freed if refused.
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, mem::size_of_val(data));
            if block.is_null() {
                return false;
            }
            let to: *mut c_void = GlobalLock(block);
            if to.is_null() {
                GlobalFree(block);
                return false;
            }
            ptr::copy_nonoverlapping(data.as_ptr(), to.cast(), data.len());
            GlobalUnlock(block);
            let taken = !SetClipboardData(format, block).is_null();
            if !taken {
                GlobalFree(block);
            }
            taken
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod platform {
    pub struct Watch;

    pub fn watch(_: super::Tell) -> Watch {
        Watch
    }

    pub use super::plain::{Cover, View, cover, hide, minimize, redraw, view};

    pub fn copy_secret(_: &str) -> bool {
        false
    }
}
