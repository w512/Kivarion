//! Quick Look on macOS, for attachments this client cannot draw itself.
//!
//! It needs a real file, so the attachment leaves the process: into a private
//! folder (see `storage::preview`) that goes away with the preview. Quick Look
//! may keep caches of its own, which only the user account protects.
use futures::channel::oneshot;
use kivarion_core::storage;
use std::path::PathBuf;

/// Tests keep the file and draw no panel.
pub const AVAILABLE: bool = cfg!(any(target_os = "macos", test));

pub fn root() -> PathBuf {
    std::env::temp_dir().join(format!("{}-quicklook", crate::APP_ID))
}

/// At launch: what a crash left behind.
pub fn clear_stale() {
    if AVAILABLE && !cfg!(test) {
        _ = storage::preview::clear(&root());
    }
}

/// An open preview. Dropping it closes the panel and removes the file.
pub struct Preview {
    pub file: PathBuf,
    #[cfg(all(target_os = "macos", not(test)))]
    _panel: Option<panel::Panel>,
    /// Dropped with the preview, or used once the person closes the panel.
    #[cfg(not(all(target_os = "macos", not(test))))]
    _closed: oneshot::Sender<()>,
}

impl Preview {
    /// The receiver answers, with or without a value, once it is over.
    pub fn show(file: PathBuf) -> (Self, oneshot::Receiver<()>) {
        let (closed, over) = oneshot::channel();
        #[cfg(all(target_os = "macos", not(test)))]
        let preview = Self {
            _panel: panel::Panel::show(&file, closed),
            file,
        };
        #[cfg(not(all(target_os = "macos", not(test))))]
        let preview = Self {
            file,
            _closed: closed,
        };
        (preview, over)
    }

    #[cfg(feature = "smoke")]
    pub fn visible(&self) -> bool {
        #[cfg(all(target_os = "macos", not(test)))]
        return self._panel.as_ref().is_some_and(panel::Panel::visible);
        #[cfg(not(all(target_os = "macos", not(test))))]
        false
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        // Its panel still shows what it has read, and closes right after.
        _ = storage::preview::discard(&root(), &self.file);
    }
}

/// The app, not only its window, is in front: the panel is a window too.
pub fn in_front() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    return panel::in_front();
    #[cfg(not(all(target_os = "macos", not(test))))]
    true
}

#[cfg(all(target_os = "macos", not(test)))]
mod panel {
    use futures::channel::oneshot;
    use objc2::{
        DefinedClass as _, MainThreadMarker, MainThreadOnly, class, define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, NSObject},
    };
    use objc2_foundation::{NSString, NSURL};
    use std::{cell::Cell, path::Path, ptr};

    #[link(name = "Quartz", kind = "framework")]
    unsafe extern "C" {}

    struct Ivars {
        url: Retained<NSURL>,
        closed: Cell<Option<oneshot::Sender<()>>>,
    }

    define_class!(
        // SAFETY: NSObject has no requirements for a subclass, and the class
        // has no Drop of its own.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "KivarionPreviewSource"]
        #[ivars = Ivars]
        struct Source;

        /// The methods of QLPreviewPanelDataSource and NSWindowDelegate.
        impl Source {
            #[unsafe(method(numberOfPreviewItemsInPreviewPanel:))]
            fn count(&self, _panel: *mut AnyObject) -> isize {
                1
            }

            #[unsafe(method(previewPanel:previewItemAtIndex:))]
            fn item(&self, _panel: *mut AnyObject, _index: isize) -> *mut NSURL {
                // The source keeps the address alive while the panel has it.
                Retained::as_ptr(&self.ivars().url).cast_mut()
            }

            #[unsafe(method(windowWillClose:))]
            fn closing(&self, _notification: *mut AnyObject) {
                if let Some(closed) = self.ivars().closed.take() {
                    _ = closed.send(());
                }
            }
        }
    );

    pub struct Panel {
        panel: Retained<AnyObject>,
        source: Retained<Source>,
    }

    impl Panel {
        /// `None` when the system has no panel to give.
        pub fn show(file: &Path, closed: oneshot::Sender<()>) -> Option<Self> {
            let main = MainThreadMarker::new()?;
            let path = NSString::from_str(file.to_str()?);
            let source = Source::alloc(main).set_ivars(Ivars {
                url: NSURL::fileURLWithPath(&path),
                closed: Cell::new(Some(closed)),
            });
            // SAFETY: these are the documented signatures, called on the main
            // thread. The panel does not retain its source; `Panel` does and
            // takes it away from the panel before letting go.
            unsafe {
                let source: Retained<Source> = msg_send![super(source), init];
                let panel: Option<Retained<AnyObject>> =
                    msg_send![class!(QLPreviewPanel), sharedPreviewPanel];
                let panel = panel?;
                let _: () = msg_send![&*panel, setDataSource: &*source];
                let _: () = msg_send![&*panel, setDelegate: &*source];
                let _: () = msg_send![&*panel, reloadData];
                let _: () = msg_send![&*panel, makeKeyAndOrderFront: ptr::null::<AnyObject>()];
                Some(Self { panel, source })
            }
        }

        fn ours(&self) -> bool {
            // SAFETY: a getter of an object pointer, only compared.
            let source: *mut AnyObject = unsafe { msg_send![&*self.panel, dataSource] };
            ptr::eq(source.cast(), Retained::as_ptr(&self.source))
        }

        #[cfg(feature = "smoke")]
        pub fn visible(&self) -> bool {
            // SAFETY: plain getters.
            unsafe {
                let visible: bool = msg_send![&*self.panel, isVisible];
                let item: *mut AnyObject = msg_send![&*self.panel, currentPreviewItem];
                visible && !item.is_null() && self.ours()
            }
        }
    }

    impl Drop for Panel {
        fn drop(&mut self) {
            if self.ours() {
                // SAFETY: as in `show`; it lives on the main thread, because
                // `Source` cannot leave it.
                unsafe {
                    let none = ptr::null::<AnyObject>();
                    let _: () = msg_send![&*self.panel, orderOut: none];
                    let _: () = msg_send![&*self.panel, setDataSource: none];
                    let _: () = msg_send![&*self.panel, setDelegate: none];
                }
            }
        }
    }

    pub fn in_front() -> bool {
        // SAFETY: the shared application exists while the window does.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            msg_send![&*app, isActive]
        }
    }
}
