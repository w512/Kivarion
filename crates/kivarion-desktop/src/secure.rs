//! Secure keyboard entry: while a password is typed on macOS, other programs
//! cannot read the keys. Other systems have no such switch.

/// On at most once, and always off again, also when dropped.
#[derive(Default)]
pub struct SecureInput(bool);

impl SecureInput {
    pub fn set(&mut self, on: bool) {
        if self.0 == on {
            return;
        }
        self.0 = on;
        #[cfg(all(target_os = "macos", not(test)))]
        // SAFETY: both calls take nothing and are balanced by the flag above.
        unsafe {
            if on {
                EnableSecureEventInput();
            } else {
                DisableSecureEventInput();
            }
        }
    }

    #[cfg(test)]
    pub fn on(&self) -> bool {
        self.0
    }
}

impl Drop for SecureInput {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(all(target_os = "macos", not(test)))]
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
}
