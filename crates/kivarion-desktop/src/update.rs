//! New versions. In the packaged app for macOS Sparkle looks for them, asks
//! and installs; it is in the bundle only and loaded at run time. An update
//! goes the same way as Quit, so it cannot pass the write queue.
use crate::desk::Desk;
use futures::{StreamExt as _, channel::mpsc::UnboundedReceiver};
use gpui::*;

pub const RELEASES: &str = "https://github.com/w512/Kivarion/releases";

#[cfg(target_os = "macos")]
pub use sparkle::Updater;

/// Other systems have a link to the releases.
#[cfg(not(target_os = "macos"))]
pub struct Updater;

#[cfg(not(target_os = "macos"))]
impl Updater {
    pub fn check(&self) {}
    pub fn automatic(&self) -> bool {
        false
    }
    pub fn set_automatic(&self, _: bool) {}
}

/// An update that waits for the database. Dropped without `go_on`, it is given
/// up and the app stays open.
pub struct Install(Option<Box<dyn FnOnce(bool)>>);

impl Install {
    #[cfg(any(target_os = "macos", test))]
    pub fn new(answer: impl FnOnce(bool) + 'static) -> Self {
        Self(Some(Box::new(answer)))
    }

    fn go_on(mut self) {
        if let Some(answer) = self.0.take() {
            answer(true);
        }
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        if let Some(answer) = self.0.take() {
            answer(false);
        }
    }
}

/// Whether there is an updater, for the menu.
pub fn packaged() -> bool {
    #[cfg(target_os = "macos")]
    return !cfg!(test) && sparkle::packaged();
    #[cfg(not(target_os = "macos"))]
    false
}

impl Desk {
    pub fn start_updates(&mut self, w: &Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if packaged() {
            let (tell, asked) = futures::channel::mpsc::unbounded();
            self.updater = Updater::start(tell);
            Self::heed_updates(asked, w, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (w, cx);
    }

    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    pub fn heed_updates(mut asked: UnboundedReceiver<Install>, w: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |desk, cx| {
            while let Some(install) = asked.next().await {
                if desk
                    .update_in(cx, |desk, w, cx| desk.quit_for_update(install, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn quit_for_update(&mut self, install: Install, w: &mut Window, cx: &mut Context<Self>) {
        let busy = self.covered || self.opening.is_some() || self.touching;
        if busy || self.prompt.is_some() || self.dialogs > 0 {
            self.error = Some(
                "The update was not installed. Close the open dialog, then check for updates \
                 again."
                    .into(),
            );
            return cx.notify();
        }
        self.leave("Update and Discard", w, cx, |desk, w, cx| {
            desk.lock(w, cx);
            install.go_on();
        });
    }

    pub fn check_updates(&mut self) {
        if let Some(updater) = &self.updater {
            updater.check();
        }
    }
}

#[cfg(target_os = "macos")]
mod sparkle {
    use super::Install;
    use block2::{Block, RcBlock};
    use futures::channel::mpsc::UnboundedSender;
    use objc2::{
        DefinedClass as _, MainThreadMarker, MainThreadOnly, class, define_class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, Bool, NSObject},
        sel,
    };
    use objc2_foundation::NSString;
    use std::{
        cell::{Cell, RefCell},
        ptr,
    };

    pub struct Ivars {
        tell: UnboundedSender<Install>,
        controller: RefCell<Option<Retained<AnyObject>>>,
        resume: RefCell<Option<RcBlock<dyn Fn()>>>,
        refused: Cell<bool>,
    }

    define_class!(
        // SAFETY: NSObject has no requirements for a subclass, and the class
        // has no Drop of its own.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "KivarionUpdater"]
        #[ivars = Ivars]
        pub struct Delegate;

        /// Methods of SPUUpdaterDelegate, then those this file sends itself.
        impl Delegate {
            #[unsafe(method(updaterShouldRelaunchApplication:))]
            fn relaunches(&self, _updater: *mut AnyObject) -> Bool {
                Bool::new(!self.ivars().refused.get())
            }

            #[unsafe(method(updater:shouldPostponeRelaunchForUpdate:untilInvokingBlock:))]
            fn postpone(
                &self,
                _updater: *mut AnyObject,
                _item: *mut AnyObject,
                resume: &Block<dyn Fn()>,
            ) -> Bool {
                self.ivars().resume.replace(Some(resume.copy()));
                let this = self.retain();
                let install = Install::new(move |go_on| {
                    this.later(if go_on { sel!(install) } else { sel!(refuse) });
                });
                // If nobody listens, the dropped question gives it up.
                _ = self.ivars().tell.unbounded_send(install);
                Bool::YES
            }

            #[unsafe(method(install))]
            fn install(&self) {
                self.finish(true);
            }

            #[unsafe(method(refuse))]
            fn refuse(&self) {
                self.finish(false);
            }

            #[unsafe(method(check))]
            fn check(&self) {
                if let Some(updater) = self.updater() {
                    // SAFETY: a documented method of SPUUpdater.
                    let _: () = unsafe { msg_send![&*updater, checkForUpdates] };
                }
            }
        }
    );

    impl Delegate {
        pub fn new(tell: UnboundedSender<Install>, main: MainThreadMarker) -> Retained<Self> {
            let delegate = Self::alloc(main).set_ivars(Ivars {
                tell,
                controller: RefCell::default(),
                resume: RefCell::default(),
                refused: Cell::new(false),
            });
            // SAFETY: the initializer of NSObject.
            unsafe { msg_send![super(delegate), init] }
        }

        fn retain(&self) -> Retained<Self> {
            // SAFETY: an object that is alive.
            unsafe { msg_send![self, self] }
        }

        /// Sparkle opens windows and ends the app at once. Neither may happen
        /// while the app is in the middle of its own work.
        fn later(&self, action: objc2::runtime::Sel) {
            let none = ptr::null::<AnyObject>();
            // SAFETY: a method above without arguments; the object is retained
            // until it has run.
            let _: () = unsafe {
                msg_send![self, performSelectorOnMainThread: action, withObject: none,
                    waitUntilDone: Bool::NO]
            };
        }

        fn finish(&self, go_on: bool) {
            let resume = self.ivars().resume.take();
            if let Some(resume) = resume {
                // Sparkle asks again whether to relaunch when it goes on.
                self.ivars().refused.set(!go_on);
                resume.call(());
                self.ivars().refused.set(false);
            }
        }

        fn updater(&self) -> Option<Retained<AnyObject>> {
            let controller = self.ivars().controller.borrow().clone()?;
            // SAFETY: a documented property of SPUStandardUpdaterController.
            unsafe { msg_send![&*controller, updater] }
        }
    }

    pub struct Updater(Retained<Delegate>);

    fn bundle() -> Retained<AnyObject> {
        // SAFETY: a documented constructor.
        unsafe { msg_send![class!(NSBundle), mainBundle] }
    }

    pub fn packaged() -> bool {
        // SAFETY: documented getters.
        unsafe {
            let bundle = bundle();
            let path: Retained<NSString> = msg_send![&*bundle, bundlePath];
            let key = NSString::from_str("SUFeedURL");
            let feed: Option<Retained<AnyObject>> =
                msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
            path.to_string().ends_with(".app") && feed.is_some()
        }
    }

    impl Updater {
        /// `None` if Sparkle is not there or does not start.
        pub fn start(tell: UnboundedSender<Install>) -> Option<Self> {
            let delegate = Delegate::new(tell, MainThreadMarker::new()?);
            // SAFETY: the documented signatures of NSBundle and Sparkle 2, on
            // the main thread. The controller does not retain its delegate:
            // the delegate keeps the controller, and `Updater` keeps both.
            unsafe {
                let folder: Option<Retained<NSString>> =
                    msg_send![&*bundle(), privateFrameworksPath];
                let path = NSString::from_str(&format!("{}/Sparkle.framework", folder?));
                let framework: Option<Retained<AnyObject>> =
                    msg_send![class!(NSBundle), bundleWithPath: &*path];
                let none = ptr::null_mut::<*mut AnyObject>();
                let loaded: bool = msg_send![&*framework?, loadAndReturnError: none];
                if !loaded {
                    eprintln!("Cannot load Sparkle");
                    return None;
                }
                let class = AnyClass::get(c"SPUStandardUpdaterController")?;
                let new: *mut AnyObject = msg_send![class, alloc];
                let controller: *mut AnyObject = msg_send![new, initWithStartingUpdater: Bool::NO,
                    updaterDelegate: &*delegate, userDriverDelegate: ptr::null::<AnyObject>()];
                delegate
                    .ivars()
                    .controller
                    .replace(Retained::from_raw(controller));
                let started: bool = msg_send![&*delegate.updater()?, startUpdater: none];
                if !started {
                    eprintln!("Cannot start Sparkle");
                    return None;
                }
            }
            Some(Self(delegate))
        }

        pub fn check(&self) {
            self.0.later(sel!(check));
        }

        pub fn automatic(&self) -> bool {
            // SAFETY: a documented property.
            self.0.updater().is_some_and(|updater| unsafe {
                msg_send![&*updater, automaticallyChecksForUpdates]
            })
        }

        pub fn set_automatic(&self, on: bool) {
            if let Some(updater) = self.0.updater() {
                // SAFETY: a documented property, kept by Sparkle itself.
                let _: () = unsafe {
                    msg_send![&*updater, setAutomaticallyChecksForUpdates: Bool::new(on)]
                };
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::rc::Rc;

        /// The part Sparkle calls, without Sparkle. Tests have no main thread
        /// loop, so the last step is called here.
        #[test]
        fn an_update_waits_and_relaunches_only_if_allowed() {
            // SAFETY: nothing here touches the interface.
            let main = unsafe { MainThreadMarker::new_unchecked() };
            let (tell, mut asked) = futures::channel::mpsc::unbounded();
            let delegate = Delegate::new(tell, main);
            for go_on in [false, true] {
                let seen = Rc::new(Cell::new(None));
                let (inner, note) = (delegate.clone(), seen.clone());
                let none = ptr::null_mut::<AnyObject>();
                let resume = RcBlock::new(move || {
                    // SAFETY: a method of the class above.
                    let relaunch: bool =
                        unsafe { msg_send![&*inner, updaterShouldRelaunchApplication: none] };
                    note.set(Some(relaunch));
                });
                // SAFETY: as Sparkle calls it.
                let waits: bool = unsafe {
                    msg_send![&*delegate, updater: none, shouldPostponeRelaunchForUpdate: none,
                        untilInvokingBlock: &*resume]
                };
                assert!(waits);
                std::mem::forget(asked.try_recv().unwrap());
                assert_eq!(seen.get(), None, "nothing goes on by itself");
                delegate.finish(go_on);
                assert_eq!(seen.get(), Some(go_on));
                seen.set(None);
                delegate.finish(true);
                assert_eq!(seen.get(), None, "only once");
            }
        }
    }
}
