//! Stands in for Kivarion in scripts/check-sparkle-macos.py, with the same
//! bridge and framework. Only this temporary app takes the local test update
//! without a click.
#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[path = "../src/sparkle.rs"]
mod sparkle;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(probe::run());
}

#[cfg(target_os = "macos")]
mod probe {
    use super::sparkle::{Delegate, load};
    use block2::Block;
    use objc2::{
        ClassType as _, MainThreadMarker, class, define_class, msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel},
        sel,
    };
    use objc2_foundation::NSString;
    use std::{
        ptr,
        time::{Duration, Instant},
    };

    type Object = *mut AnyObject;

    // Kivarion gets it through GPUI.
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    fn done(text: &str) -> ! {
        println!("{text}");
        std::process::exit(0)
    }

    define_class!(
        // SAFETY: NSObject has no requirements for a subclass, and the class
        // has no Drop of its own.
        #[unsafe(super(NSObject))]
        #[name = "KivarionProbeLook"]
        struct Look;

        /// The answers of a check without an installation.
        impl Look {
            #[unsafe(method(updater:didFindValidUpdate:))]
            fn found(&self, _updater: Object, item: &AnyObject) {
                // SAFETY: a documented property of SUAppcastItem.
                let version: Retained<NSString> = unsafe { msg_send![item, versionString] };
                done(&format!("available:{version}"));
            }

            #[unsafe(method(updaterDidNotFindUpdate:error:))]
            fn current(&self, _updater: Object, _error: Object) {
                done("current");
            }

            #[unsafe(method(updater:didAbortWithError:))]
            fn failed(&self, _updater: Object, error: &AnyObject) {
                // SAFETY: a documented property of NSError.
                let code: isize = unsafe { msg_send![error, code] };
                done(&format!("error:{code}"));
            }
        }
    );

    // SPUUserUpdateChoiceInstall
    const INSTALL: isize = 1;

    extern "C-unwind" fn accept_found(
        _: &AnyObject,
        _: Sel,
        _item: Object,
        _state: Object,
        reply: &Block<dyn Fn(isize)>,
    ) {
        reply.call((INSTALL,));
    }

    extern "C-unwind" fn accept_ready(_: &AnyObject, _: Sel, reply: &Block<dyn Fn(isize)>) {
        reply.call((INSTALL,));
    }

    extern "C-unwind" fn report(_: &AnyObject, _: Sel, error: &AnyObject, _done: Object) {
        // SAFETY: a documented property of NSError.
        let text: Retained<NSString> = unsafe { msg_send![error, description] };
        eprintln!("Install failed: {text}");
        std::process::exit(7);
    }

    /// The driver of Sparkle that says yes. Its parent is known only once the
    /// framework is loaded.
    fn driver() -> Option<&'static AnyClass> {
        let parent = AnyClass::get(c"SPUStandardUserDriver")?;
        let mut class = ClassBuilder::new(c"KivarionProbeDriver", parent)?;
        // SAFETY: the signatures of SPUUserDriver in Sparkle 2.
        unsafe {
            class.add_method(
                sel!(showUpdateFoundWithAppcastItem:state:reply:),
                accept_found as extern "C-unwind" fn(_, _, _, _, _),
            );
            class.add_method(
                sel!(showReadyToInstallAndRelaunch:),
                accept_ready as extern "C-unwind" fn(_, _, _),
            );
            class.add_method(
                sel!(showUpdaterError:acknowledgement:),
                report as extern "C-unwind" fn(_, _, _, _),
            );
        }
        Some(class.register())
    }

    fn turn() {
        // SAFETY: documented methods, on the main thread.
        unsafe {
            let soon: Retained<AnyObject> =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.05f64];
            let main: Retained<AnyObject> = msg_send![class!(NSRunLoop), mainRunLoop];
            let _: () = msg_send![&*main, runUntilDate: &*soon];
        }
    }

    pub fn run() -> i32 {
        let Some(main) = MainThreadMarker::new() else {
            return 1;
        };
        // SAFETY: the documented signatures of AppKit and Sparkle 2, on the
        // main thread; everything passed lives until the process ends.
        unsafe {
            let bundle: Retained<AnyObject> = msg_send![class!(NSBundle), mainBundle];
            let id: Option<Retained<NSString>> = msg_send![&*bundle, bundleIdentifier];
            let id = id.map(|id| id.to_string()).unwrap_or_default();
            if !id.starts_with("us.blokhin.kivarion.probe.") {
                return 1;
            }
            let key = NSString::from_str("ProbeInstalled");
            let new: Option<Retained<AnyObject>> =
                msg_send![&*bundle, objectForInfoDictionaryKey: &*key];
            if new.is_some() {
                let path: Retained<NSString> = msg_send![&*bundle, bundlePath];
                let marker = std::path::Path::new(&path.to_string()).with_file_name("restarted");
                return if std::fs::write(marker, "ok").is_ok() {
                    0
                } else {
                    8
                };
            }
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![&*app, finishLaunching];
            if !load() {
                return 2;
            }
            let install = std::env::var("KIVARION_TEST_INSTALL").ok();
            let (tell, mut asked) = futures::channel::mpsc::unbounded();
            let bridge = Delegate::new(tell, main);
            let look: Retained<Look> = msg_send![Look::class(), new];
            let delegate: *const AnyObject = if install.is_some() {
                Retained::as_ptr(&bridge).cast()
            } else {
                Retained::as_ptr(&look).cast()
            };
            let (Some(driver), Some(updater)) = (driver(), AnyClass::get(c"SPUUpdater")) else {
                return 3;
            };
            let none = ptr::null::<AnyObject>();
            let driver: Object = msg_send![driver, alloc];
            let driver: Object = msg_send![driver, initWithHostBundle: &*bundle, delegate: none];
            let updater: Object = msg_send![updater, alloc];
            let updater: Object = msg_send![updater, initWithHostBundle: &*bundle,
                applicationBundle: &*bundle, userDriver: driver, delegate: delegate];
            let error = ptr::null_mut::<Object>();
            let started: Bool = msg_send![updater, startUpdater: error];
            if !started.as_bool() {
                return 9;
            }
            let Some(install) = install else {
                let _: () = msg_send![updater, checkForUpdateInformation];
                let begun = Instant::now();
                while begun.elapsed() < Duration::from_secs(15) {
                    turn();
                }
                return 6;
            };
            let _: () = msg_send![updater, checkForUpdates];
            let begun = Instant::now();
            // An accepted update ends the process from inside the loop.
            while begun.elapsed() < Duration::from_secs(45) {
                turn();
                let Ok(question) = asked.try_recv() else {
                    continue;
                };
                if install == "yes" {
                    question.go_on();
                } else {
                    // A refused one leaves the app running.
                    drop(question);
                    let refused = Instant::now();
                    while refused.elapsed() < Duration::from_secs(3) {
                        turn();
                    }
                    done("refused");
                }
            }
            6
        }
    }
}
