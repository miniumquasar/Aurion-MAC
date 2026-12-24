//! The operating system's key store: on macOS the login Keychain, holding small values that the
//! app's own files cannot vouch for. An item the app wrote is readable without a prompt only by
//! the app, so another program cannot quietly change it. Other systems have none here: reads find
//! nothing and writes report failure.

/// The value kept under `service` and `account`, or `None` when there is none or it cannot be read.
#[cfg(target_os = "macos")]
#[must_use]
pub fn read(service: &str, account: &str) -> Option<Vec<u8>> {
    security_framework::passwords::get_generic_password(service, account).ok()
}

/// Keeps `value` under `service` and `account`, replacing what was there. `false` when refused.
#[cfg(target_os = "macos")]
pub fn write(service: &str, account: &str, value: &[u8]) -> bool {
    security_framework::passwords::set_generic_password(service, account, value).is_ok()
}

/// Removes the item under `service` and `account`. `false` when there was none or it was refused.
#[cfg(target_os = "macos")]
pub fn remove(service: &str, account: &str) -> bool {
    security_framework::passwords::delete_generic_password(service, account).is_ok()
}

/// No key store on this system.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub fn read(_service: &str, _account: &str) -> Option<Vec<u8>> {
    None
}

/// No key store on this system.
#[cfg(not(target_os = "macos"))]
pub fn write(_service: &str, _account: &str, _value: &[u8]) -> bool {
    false
}

/// No key store on this system.
#[cfg(not(target_os = "macos"))]
pub fn remove(_service: &str, _account: &str) -> bool {
    false
}
