//! The one place in the workspace that may contain `unsafe` code.
//!
//! Owner decision of 2026-11-18, a departure from the blueprint rule that
//! every AURION crate forbids `unsafe_code` (S03 "Stop if"): no dependency
//! offers a safe binding for the Windows `GetDriveTypeW` call that
//! `l0.vault_container.check_path` needs for a mapped network drive. The call
//! is wrapped here, once, behind a safe function. No other AURION crate may
//! contain `unsafe` code.
#![deny(unsafe_code)]

/// Whether the drive whose root directory is `root` is a remote (network)
/// drive. `root` ends with a backslash, as `GetDriveTypeW` requires, and
/// `DRIVE_REMOTE` marks a remote drive [01 §B.12 #99]. On a platform other
/// than Windows the answer is always `false`: the macOS test reads the
/// file-system type name instead.
#[cfg(windows)]
#[must_use]
pub fn is_remote_drive(root: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    #[allow(unsafe_code)]
    // SAFETY: `wide` is a NUL-terminated UTF-16 buffer that lives across the call.
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    kind == DRIVE_REMOTE
}

/// Not Windows: there are no drive letters, so never a remote drive by this
/// test.
#[cfg(not(windows))]
#[must_use]
pub fn is_remote_drive(_root: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::is_remote_drive;

    #[test]
    fn a_made_up_root_is_no_remote_drive() {
        assert!(!is_remote_drive("no-such-drive"));
    }
}
