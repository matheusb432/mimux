//! The user's account as the operating system records it.

use std::ffi::OsString;

/// The shell the user's account entry names, which a login starts; `None` when the entry is
/// missing or names none.
#[cfg(unix)]
#[must_use]
pub fn login_shell() -> Option<OsString> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

    // Account entries are short; a larger one reads as unknown.
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // `getuid` has no preconditions; `getpwuid_r` writes the entry and the strings it points to
    // only into the buffers passed with their lengths, and sets `found` to the entry or null.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut found,
        )
    };
    if status != 0 || found.is_null() {
        return None;
    }
    // A found entry is initialized, and its shell, unless null, points into `buffer`, which is
    // still alive.
    let shell = unsafe { (*found).pw_shell };
    if shell.is_null() {
        return None;
    }
    // `shell` is a non-null, NUL-terminated string in `buffer`.
    let shell = unsafe { std::ffi::CStr::from_ptr(shell) };
    let shell = OsStr::from_bytes(shell.to_bytes());
    (!shell.is_empty()).then(|| shell.to_owned())
}

/// Windows accounts name no login shell.
#[cfg(not(unix))]
#[must_use]
pub const fn login_shell() -> Option<OsString> {
    None
}
