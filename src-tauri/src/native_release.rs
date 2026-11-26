//! Bounded release of native registrations (hooks, hotkeys, windows, classes).
//!
//! A release that keeps failing must never wedge the worker that owns it: each handle gets
//! `RELEASE_ATTEMPTS` tries with a short pause between them, then the caller logs once and moves on so
//! shutdown always reaches its completion line. The core is pure; the Win32 adapters at the bottom turn an OS
//! result into a `ReleaseAttempt`.
use std::time::Duration;

/// Total tries per handle (the first try plus two retries).
pub(crate) const RELEASE_ATTEMPTS: u32 = 3;
/// Pause between two tries; never before the first and never after the last.
pub(crate) const RELEASE_PAUSE: Duration = Duration::from_millis(25);

/// What one release try reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseAttempt {
    Released,
    /// The OS says the handle/registration no longer exists: nothing left to release.
    AlreadyGone,
    Failed(u32),
}

/// The settled result of a bounded release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseOutcome {
    Released,
    AlreadyGone,
    GaveUp { attempts: u32, last_error: u32 },
}

/// Runs `attempt` at most `RELEASE_ATTEMPTS` times, calling `pause` only between tries.
pub(crate) fn release_bounded(
    mut attempt: impl FnMut() -> ReleaseAttempt,
    mut pause: impl FnMut(),
) -> ReleaseOutcome {
    let mut last_error = 0;
    for tried in 1..=RELEASE_ATTEMPTS {
        match attempt() {
            ReleaseAttempt::Released => return ReleaseOutcome::Released,
            ReleaseAttempt::AlreadyGone => return ReleaseOutcome::AlreadyGone,
            ReleaseAttempt::Failed(code) => last_error = code,
        }
        if tried < RELEASE_ATTEMPTS {
            pause();
        }
    }
    ReleaseOutcome::GaveUp {
        attempts: RELEASE_ATTEMPTS,
        last_error,
    }
}

/// The standard pause between tries.
pub(crate) fn pause_between_attempts() {
    std::thread::sleep(RELEASE_PAUSE);
}

/// Win32 error codes that mean the handle or registration is already gone.
pub(crate) fn classify_release_error(code: u32) -> ReleaseAttempt {
    match code {
        // ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_INVALID_WINDOW_HANDLE,
        // ERROR_CLASS_DOES_NOT_EXIST, ERROR_INVALID_HOOK_HANDLE, ERROR_HOTKEY_NOT_REGISTERED.
        6 | 87 | 1400 | 1411 | 1404 | 1419 => ReleaseAttempt::AlreadyGone,
        other => ReleaseAttempt::Failed(other),
    }
}

/// The Win32 error carried by an `HRESULT` (`0` stays `0`: the OS reported no error).
pub(crate) fn win32_code(hresult: i32) -> u32 {
    if hresult == 0 {
        0
    } else {
        (hresult as u32) & 0xFFFF
    }
}

/// Adapter for `Result`-returning release calls.
#[cfg(windows)]
pub(crate) fn attempt_from_result(result: windows::core::Result<()>) -> ReleaseAttempt {
    match result {
        Ok(()) => ReleaseAttempt::Released,
        Err(error) => classify_release_error(win32_code(error.code().0)),
    }
}

/// Adapter for `BOOL` release calls (for example `UnhookWinEvent`), which only report failure through the
/// thread's last error. The last error is cleared first so a stale value is never trusted: `0` stays `Failed(0)`.
#[cfg(windows)]
pub(crate) fn attempt_from_bool(release: impl FnOnce() -> bool) -> ReleaseAttempt {
    use windows::Win32::Foundation::{GetLastError, SetLastError, WIN32_ERROR};
    // SAFETY: only touches this thread's last-error slot.
    unsafe { SetLastError(WIN32_ERROR(0)) };
    if release() {
        return ReleaseAttempt::Released;
    }
    // SAFETY: only reads this thread's last-error slot.
    classify_release_error(unsafe { GetLastError() }.0)
}
