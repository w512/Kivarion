//! Master passwords kept for Touch ID on macOS. Other systems keep none.
//!
//! The bundle identifier is that of Kivarion 1.8, the service of the items is
//! not ("Kivarion" there), so neither a search nor a deletion reaches the
//! passwords of the old client.
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Refusal {
    /// The person closed the question.
    Cancelled,
    /// No Touch ID here, no finger enrolled, or too many attempts.
    Unavailable,
    /// Nothing is kept, or it is lost because the fingerprints changed.
    Missing,
    Failed(i32),
}

/// Every call that stores or gives a password asks for a finger, and blocks
/// until there is an answer.
pub trait Keeper: Send + Sync {
    fn available(&self) -> bool;
    fn save(&self, secret: &str, account: &str) -> Result<(), Refusal>;
    fn load(&self, account: &str) -> Result<Zeroizing<String>, Refusal>;
    fn delete(&self, account: &str);
    /// Also those of databases that were moved or renamed.
    fn delete_all(&self) -> bool;
}

struct Nobody;

impl Keeper for Nobody {
    fn available(&self) -> bool {
        false
    }
    fn save(&self, _: &str, _: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
    fn load(&self, _: &str) -> Result<Zeroizing<String>, Refusal> {
        Err(Refusal::Unavailable)
    }
    fn delete(&self, _: &str) {}
    fn delete_all(&self) -> bool {
        true
    }
}

pub fn keeper() -> Arc<dyn Keeper> {
    #[cfg(target_os = "macos")]
    if !cfg!(any(test, feature = "smoke")) {
        return Arc::new(keychain::Keychain::new());
    }
    Arc::new(Nobody)
}

#[cfg(target_os = "macos")]
pub use keychain::{self_test, storage};

/// A build signed with a provisioning profile keeps passwords in the data
/// protection keychain under `biometryCurrentSet`: the Secure Enclave asks for
/// the finger, and a change of the enrolled ones makes them useless. Without
/// that entitlement (development builds) it is the login keychain, and this
/// code asks before every read and write.
#[cfg(target_os = "macos")]
mod keychain {
    use super::{Keeper, Refusal};
    use block2::RcBlock;
    use objc2::{
        class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool},
    };
    use objc2_foundation::NSString;
    use std::{ptr, sync::mpsc};
    use zeroize::Zeroizing;

    type Object = *const AnyObject;
    type Ask = dyn Fn(&str) -> Result<(), Refusal> + Send + Sync;

    const NOT_FOUND: i32 = -25300;
    const NO_ENTITLEMENT: i32 = -34018;
    const CANCELLED: i32 = -128;
    const AUTH_FAILED: i32 = -25293;
    const PARAMETER: i32 = -50;
    const DECODE: i32 = -26275;
    /// `kSecAccessControlBiometryCurrentSet`
    const CURRENT_FINGERS: usize = 1 << 3;
    /// `LAPolicyDeviceOwnerAuthenticationWithBiometrics`
    const WITH_FINGER: isize = 1;

    #[link(name = "LocalAuthentication", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        static kSecClass: Object;
        static kSecClassGenericPassword: Object;
        static kSecAttrService: Object;
        static kSecAttrAccount: Object;
        static kSecAttrAccessGroup: Object;
        static kSecAttrAccessControl: Object;
        static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: Object;
        static kSecUseDataProtectionKeychain: Object;
        static kSecUseAuthenticationContext: Object;
        static kSecUseKeychain: Object;
        static kSecMatchSearchList: Object;
        static kSecMatchLimit: Object;
        static kSecMatchLimitAll: Object;
        static kSecReturnData: Object;
        static kSecReturnAttributes: Object;
        static kSecValueData: Object;
        fn SecItemAdd(item: Object, result: *mut Object) -> i32;
        fn SecItemCopyMatching(query: Object, result: *mut Object) -> i32;
        fn SecItemDelete(query: Object) -> i32;
        fn SecAccessControlCreateWithFlags(
            allocator: Object,
            protection: Object,
            flags: usize,
            error: *mut Object,
        ) -> *mut AnyObject;
        fn SecTaskCreateFromSelf(allocator: Object) -> *mut AnyObject;
        fn SecTaskCopyValueForEntitlement(
            task: Object,
            name: Object,
            error: *mut Object,
        ) -> *mut AnyObject;
    }

    /// A keychain in a file of its own, for tests.
    struct Chain(Retained<AnyObject>);
    // SAFETY: keychain references may be used from any thread.
    unsafe impl Send for Chain {}
    // SAFETY: as above.
    unsafe impl Sync for Chain {}

    pub struct Keychain {
        service: String,
        /// `None` means the keychains of the user.
        chain: Option<Chain>,
        ask: Box<Ask>,
    }

    /// A dictionary of attributes. It retains what is put into it.
    struct Query(Retained<AnyObject>);

    impl Query {
        fn new() -> Self {
            // SAFETY: makes an empty NSMutableDictionary.
            Self(unsafe { msg_send![class!(NSMutableDictionary), dictionary] })
        }

        fn with(self, key: Object, value: Object) -> Self {
            // SAFETY: keys are constants of the system, values live objects.
            let _: () = unsafe { msg_send![&*self.0, setObject: value, forKey: key] };
            self
        }

        fn text(self, key: Object, value: &str) -> Self {
            let value = NSString::from_str(value);
            self.with(key, Retained::as_ptr(&value).cast())
        }

        fn yes(self, key: Object) -> Self {
            // SAFETY: a documented constructor.
            let yes: Retained<AnyObject> =
                unsafe { msg_send![class!(NSNumber), numberWithBool: Bool::YES] };
            self.with(key, &*yes)
        }

        fn data(self, value: &str) -> Self {
            // SAFETY: the bytes are copied before the call returns.
            unsafe {
                let data: Retained<AnyObject> = msg_send![class!(NSData),
                    dataWithBytes: value.as_ptr().cast::<std::ffi::c_void>(),
                    length: value.len()];
                self.with(kSecValueData, &*data)
            }
        }

        fn raw(&self) -> Object {
            &*self.0
        }

        fn add(&self) -> i32 {
            // SAFETY: a dictionary of documented attributes.
            unsafe { SecItemAdd(self.raw(), ptr::null_mut()) }
        }

        fn find(&self) -> (i32, Option<Retained<AnyObject>>) {
            let mut found: Object = ptr::null();
            // SAFETY: the result follows the create rule.
            unsafe {
                let status = SecItemCopyMatching(self.raw(), &mut found);
                (status, Retained::from_raw(found.cast_mut()))
            }
        }

        /// The login keychain removes one match per call.
        fn remove(&self) -> bool {
            for _ in 0..1000 {
                // SAFETY: a dictionary of documented attributes.
                match unsafe { SecItemDelete(self.raw()) } {
                    0 => {}
                    status => return status == NOT_FOUND,
                }
            }
            false
        }
    }

    fn context() -> Retained<AnyObject> {
        // SAFETY: a plain constructor.
        unsafe { msg_send![class!(LAContext), new] }
    }

    fn enrolled() -> bool {
        let none = ptr::null_mut::<*mut AnyObject>();
        // SAFETY: the documented signature; the error is optional.
        unsafe { msg_send![&*context(), canEvaluatePolicy: WITH_FINGER, error: none] }
    }

    fn refusal(code: isize) -> Refusal {
        match code {
            // The person, the system, the app itself; a wish for a password.
            -2 | -3 | -4 | -9 => Refusal::Cancelled,
            // No passcode, no sensor, no finger, locked out.
            -8..=-5 => Refusal::Unavailable,
            code => Refusal::Failed(code as i32),
        }
    }

    fn confirm(reason: &str) -> Result<(), Refusal> {
        let (tell, answer) = mpsc::channel();
        let context = context();
        let reply = RcBlock::new(move |done: Bool, error: *mut AnyObject| {
            let result = if done.as_bool() {
                Ok(())
            } else if error.is_null() {
                Err(Refusal::Failed(0))
            } else {
                // SAFETY: an NSError that lives during this call.
                Err(refusal(unsafe { msg_send![error, code] }))
            };
            _ = tell.send(result);
        });
        let reason = NSString::from_str(reason);
        // SAFETY: the documented signature. The context lives until the reply.
        unsafe {
            let _: () = msg_send![&*context, setLocalizedFallbackTitle: &*NSString::from_str("")];
            let _: () = msg_send![&*context, evaluatePolicy: WITH_FINGER,
                localizedReason: &*reason, reply: &*reply];
        }
        answer.recv().unwrap_or(Err(Refusal::Cancelled))
    }

    /// Asked of the process: looking for an absent item does not tell.
    fn entitled() -> bool {
        // SAFETY: both results follow the create rule.
        unsafe {
            let Some(task) = Retained::from_raw(SecTaskCreateFromSelf(ptr::null())) else {
                return false;
            };
            let name = NSString::from_str("keychain-access-groups");
            let name = Retained::as_ptr(&name).cast();
            let groups = SecTaskCopyValueForEntitlement(&*task, name, ptr::null_mut());
            Retained::from_raw(groups).is_some_and(|groups| {
                let count: usize = msg_send![&*groups, count];
                count > 0
            })
        }
    }

    fn fingers_only() -> Result<Retained<AnyObject>, Refusal> {
        // SAFETY: documented constants; the result follows the create rule.
        unsafe {
            let access = SecAccessControlCreateWithFlags(
                ptr::null(),
                kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                CURRENT_FINGERS,
                ptr::null_mut(),
            );
            Retained::from_raw(access).ok_or(Refusal::Failed(PARAMETER))
        }
    }

    impl Keychain {
        pub fn new() -> Self {
            Self {
                service: crate::APP_ID.into(),
                chain: None,
                ask: Box::new(confirm),
            }
        }

        fn items(&self, account: Option<&str>) -> Query {
            // SAFETY: constants of the system.
            unsafe {
                let query = Query::new()
                    .with(kSecClass, kSecClassGenericPassword)
                    .text(kSecAttrService, &self.service);
                match account {
                    Some(account) => query.text(kSecAttrAccount, account),
                    None => query,
                }
            }
        }

        fn protected(&self, account: Option<&str>) -> Query {
            // SAFETY: a constant of the system.
            self.items(account)
                .yes(unsafe { kSecUseDataProtectionKeychain })
        }

        /// The login keychain, or that of a test.
        fn plain(&self, account: Option<&str>) -> Query {
            let query = self.items(account);
            let Some(chain) = &self.chain else {
                return query;
            };
            // SAFETY: an array of one keychain, which it retains.
            unsafe {
                let list: Retained<AnyObject> =
                    msg_send![class!(NSArray), arrayWithObject: &*chain.0];
                query.with(kSecMatchSearchList, &*list)
            }
        }
    }

    fn secret(found: Option<Retained<AnyObject>>) -> Result<Zeroizing<String>, Refusal> {
        let data = found.ok_or(Refusal::Failed(DECODE))?;
        // SAFETY: the item is an NSData; its bytes are copied at once.
        let bytes = unsafe {
            let length: usize = msg_send![&*data, length];
            let start: *const std::ffi::c_void = msg_send![&*data, bytes];
            if length == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(start.cast::<u8>(), length)
            }
        };
        let text = std::str::from_utf8(bytes).map_err(|_| Refusal::Failed(DECODE))?;
        Ok(Zeroizing::new(text.to_owned()))
    }

    // SAFETY of the constants below: they are set when the framework loads.
    impl Keeper for Keychain {
        fn available(&self) -> bool {
            enrolled()
        }

        fn save(&self, secret: &str, account: &str) -> Result<(), Refusal> {
            (self.ask)("save the master password of this database for Touch ID")?;
            self.delete(account);
            if self.chain.is_none() {
                let access = fingers_only()?;
                let status = self
                    .protected(Some(account))
                    .with(unsafe { kSecAttrAccessControl }, &*access)
                    .data(secret)
                    .add();
                match status {
                    0 => return Ok(()),
                    NO_ENTITLEMENT => {}
                    status => return Err(Refusal::Failed(status)),
                }
            }
            let mut item = self.items(Some(account)).data(secret);
            if let Some(chain) = &self.chain {
                item = item.with(unsafe { kSecUseKeychain }, &*chain.0);
            }
            match item.add() {
                0 => Ok(()),
                status => Err(Refusal::Failed(status)),
            }
        }

        fn load(&self, account: &str) -> Result<Zeroizing<String>, Refusal> {
            if self.chain.is_none() {
                let context = context();
                let reason = NSString::from_str("unlock this database");
                // SAFETY: a documented setter.
                let _: () = unsafe { msg_send![&*context, setLocalizedReason: &*reason] };
                let query = self
                    .protected(Some(account))
                    .yes(unsafe { kSecReturnData })
                    .with(unsafe { kSecUseAuthenticationContext }, &*context);
                match query.find() {
                    (0, found) => return secret(found),
                    (NOT_FOUND | NO_ENTITLEMENT, _) => {}
                    (CANCELLED, _) => return Err(Refusal::Cancelled),
                    (AUTH_FAILED, _) => return Err(Refusal::Missing),
                    (status, _) => return Err(Refusal::Failed(status)),
                }
            }
            // Without the data: whether to ask at all.
            match self.plain(Some(account)).find().0 {
                0 => {}
                NOT_FOUND => return Err(Refusal::Missing),
                status => return Err(Refusal::Failed(status)),
            }
            (self.ask)("unlock this database")?;
            let query = self.plain(Some(account));
            match query.yes(unsafe { kSecReturnData }).find() {
                (0, found) => secret(found),
                (NOT_FOUND, _) => Err(Refusal::Missing),
                (CANCELLED, _) => Err(Refusal::Cancelled),
                (status, _) => Err(Refusal::Failed(status)),
            }
        }

        fn delete(&self, account: &str) {
            if self.chain.is_none() {
                self.protected(Some(account)).remove();
            }
            self.plain(Some(account)).remove();
        }

        fn delete_all(&self) -> bool {
            let safe = self.chain.is_some() || self.protected(None).remove() || !entitled();
            self.plain(None).remove() && safe
        }
    }

    /// Where this build keeps passwords.
    pub fn storage() -> &'static str {
        if entitled() {
            "Data protection keychain, unlocked by Touch ID"
        } else {
            "Login keychain, confirmed by Touch ID (development build)"
        }
    }

    /// For a signed build: writes, looks for and removes a throwaway item, and
    /// looks for items of Kivarion 1.8. Asks for no finger.
    pub fn self_test() -> String {
        if !entitled() {
            return "FAIL: no keychain group in the entitlements".into();
        }
        let ours = Keychain::new();
        let quiet = context();
        // SAFETY: a documented setter and constants of the system.
        unsafe {
            let _: () = msg_send![&*quiet, setInteractionNotAllowed: Bool::YES];
            let attributes = |query: Query| {
                query
                    .yes(kSecReturnAttributes)
                    .with(kSecUseAuthenticationContext, &*quiet)
            };
            let name = Some("kivarion-selftest");
            ours.protected(name).remove();
            let Ok(access) = fingers_only() else {
                return "FAIL: access control".into();
            };
            let item = ours.protected(name).with(kSecAttrAccessControl, &*access);
            let added = item.data("test").add();
            let locked = attributes(ours.protected(name)).find().0;
            ours.protected(name).remove();
            let left = attributes(ours.protected(name)).find().0;
            // An item without protection shows the group new ones go to.
            let plain = Some("kivarion-selftest-plain");
            ours.protected(plain).data("test").add();
            let group = attributes(ours.protected(plain)).find().1;
            let group: Option<Retained<NSString>> =
                group.and_then(|item| msg_send![&*item, objectForKey: kSecAttrAccessGroup]);
            ours.protected(plain).remove();
            let old = Keychain {
                service: "Kivarion".into(),
                ..Keychain::new()
            };
            let old = old.protected(None).with(kSecMatchLimit, kSecMatchLimitAll);
            let word = |status: i32, expected: i32, word: &str| {
                if status == expected {
                    word.into()
                } else {
                    format!("FAIL {status}")
                }
            };
            [
                format!("add: {}", word(added, 0, "ok")),
                format!(
                    "read without Touch ID: {}",
                    word(locked, AUTH_FAILED, "refused")
                ),
                format!(
                    "keychain group: {}",
                    group.map_or("?".into(), |g| g.to_string())
                ),
                format!("remove: {}", word(left, NOT_FOUND, "ok")),
                format!(
                    "items of Kivarion 1.8: {}",
                    word(attributes(old).find().0, NOT_FOUND, "none")
                ),
            ]
            .join("\n")
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        };

        unsafe extern "C" {
            fn SecKeychainCreate(
                path: *const std::ffi::c_char,
                length: u32,
                password: *const std::ffi::c_void,
                prompt: u8,
                access: Object,
                chain: *mut *mut AnyObject,
            ) -> i32;
            fn SecKeychainDelete(chain: Object) -> i32;
        }

        #[test]
        fn passwords_stay_in_their_own_service_behind_a_question() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("test.keychain-db");
            let path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            let mut chain = ptr::null_mut();
            // SAFETY: the documented signature; the result is ours.
            let chain = unsafe {
                let password = c"test".as_ptr().cast();
                let made =
                    SecKeychainCreate(path.as_ptr(), 4, password, 0, ptr::null(), &mut chain);
                assert_eq!(made, 0);
                Retained::from_raw(chain).unwrap()
            };
            let (asked, refuse) = (
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicBool::new(false)),
            );
            let (count, no) = (asked.clone(), refuse.clone());
            // Even a query that missed the test keychain would not reach the
            // items of an installed app.
            let keychain = |service: &str, ask: Box<Ask>| Keychain {
                service: format!("{}.tests{service}", crate::APP_ID),
                chain: Some(Chain(chain.clone())),
                ask,
            };
            let ours = keychain(
                "",
                Box::new(move |_| {
                    count.fetch_add(1, Relaxed);
                    let no = no.load(Relaxed);
                    if no { Err(Refusal::Cancelled) } else { Ok(()) }
                }),
            );
            let other = keychain(".old", Box::new(|_| Ok(())));
            other.save("old", "/a.kdbx").unwrap();
            assert_eq!(ours.load("/a.kdbx"), Err(Refusal::Missing));
            assert_eq!(asked.load(Relaxed), 0, "nothing to ask about");

            ours.save("123", "/a.kdbx").unwrap();
            ours.save("p\u{e4}ss", "/a.kdbx").unwrap();
            assert_eq!(ours.load("/a.kdbx").unwrap().as_str(), "p\u{e4}ss");
            assert_eq!(asked.load(Relaxed), 3);
            refuse.store(true, Relaxed);
            assert_eq!(ours.load("/a.kdbx"), Err(Refusal::Cancelled));
            assert_eq!(ours.save("new", "/b.kdbx"), Err(Refusal::Cancelled));
            refuse.store(false, Relaxed);
            assert_eq!(ours.load("/b.kdbx"), Err(Refusal::Missing));

            ours.save("b", "/b.kdbx").unwrap();
            ours.delete("/a.kdbx");
            assert_eq!(ours.load("/a.kdbx"), Err(Refusal::Missing));
            assert!(ours.load("/b.kdbx").is_ok());
            assert!(ours.delete_all());
            assert_eq!(ours.load("/b.kdbx"), Err(Refusal::Missing));
            assert_eq!(other.load("/a.kdbx").unwrap().as_str(), "old");
            // SAFETY: made above, and nothing uses it any more.
            unsafe { SecKeychainDelete(&*chain) };
        }
    }
}
