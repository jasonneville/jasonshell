//! Small Win32 helpers shared by the lifecycle modules.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, FILETIME, HANDLE, HLOCAL, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, OpenProcess,
    OpenProcessToken, ReleaseMutex, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE,
};

/// NUL-terminated UTF-16 for `PCWSTR` arguments. Keep the `Vec` alive for the call.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pcwstr(buffer: &[u16]) -> PCWSTR {
    PCWSTR(buffer.as_ptr())
}

/// Owned kernel handle closed on drop.
pub struct OwnedHandle(pub HANDLE);

// SAFETY: a kernel handle value is a process-wide token usable from any thread.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the handle is owned by this wrapper and closed exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

pub fn filetime_to_u64(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Creation time (FILETIME ticks) of the process behind `handle`.
pub fn process_creation_time(handle: HANDLE) -> Option<u64> {
    let mut creation = FILETIME::default();
    let mut ignored = [FILETIME::default(); 3];
    // SAFETY: all out-pointers reference live stack values.
    unsafe {
        GetProcessTimes(
            handle,
            &mut creation,
            &mut ignored[0],
            &mut ignored[1],
            &mut ignored[2],
        )
    }
    .ok()?;
    Some(filetime_to_u64(creation))
}

pub fn current_process_creation_time() -> Option<u64> {
    // SAFETY: the pseudo-handle is valid for this process and needs no close.
    process_creation_time(unsafe { GetCurrentProcess() })
}

/// True while the process `pid` is running and, when a creation time is given,
/// is the same process (not a recycled PID).
pub fn process_is_alive(pid: u32, creation_time: Option<u64>) -> bool {
    // SAFETY: plain OpenProcess; the handle is owned by the wrapper.
    let Ok(handle) = (unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }) else {
        return false;
    };
    let handle = OwnedHandle(handle);
    if let Some(expected) = creation_time {
        if process_creation_time(handle.raw()) != Some(expected) {
            return false;
        }
    }
    // SAFETY: zero-timeout poll of a valid SYNCHRONIZE handle.
    let wait = unsafe { WaitForSingleObject(handle.raw(), 0) };
    wait == WAIT_TIMEOUT
}

pub fn current_session_id() -> u32 {
    let mut session = 0_u32;
    // SAFETY: the out-pointer references a live stack value.
    match unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } {
        Ok(()) => session,
        Err(_) => 0,
    }
}

/// The current user's SID in string form (`S-1-5-21-...`).
pub fn current_user_sid_string() -> Option<String> {
    // SAFETY: the pseudo-handle is valid for this process.
    token_user_sid_string(unsafe { GetCurrentProcess() })
}

/// The user SID (string form) of the process behind `process`.
pub fn token_user_sid_string(process: HANDLE) -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: the out-pointer references a live stack value.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let token = OwnedHandle(token);

    let mut needed = 0_u32;
    // SAFETY: a null buffer with zero length asks only for the required size.
    let _ = unsafe { GetTokenInformation(token.raw(), TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return None;
    }
    // 8-byte aligned storage for TOKEN_USER.
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `needed` bytes and suitably aligned.
    unsafe {
        GetTokenInformation(
            token.raw(),
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .ok()?;
    // SAFETY: the call above filled a TOKEN_USER at the start of the buffer.
    let user = unsafe { &*(buffer.as_ptr().cast::<TOKEN_USER>()) };
    let mut raw = windows::core::PWSTR::null();
    // SAFETY: the SID pointer was produced by GetTokenInformation into `buffer`.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut raw) }.ok()?;
    // SAFETY: ConvertSidToStringSidW returned a NUL-terminated LocalAlloc string.
    let text = unsafe { raw.to_string() }.ok();
    // SAFETY: the string was allocated with LocalAlloc and is freed exactly once.
    let _ = unsafe { LocalFree(Some(HLOCAL(raw.0.cast()))) };
    text
}

/// The user SID of the process that owns the server end of a named pipe.
pub fn pipe_server_user_sid(pipe: HANDLE) -> Option<String> {
    use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
    let mut pid = 0_u32;
    // SAFETY: the out-pointer references a live stack value.
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) }.ok()?;
    // SAFETY: plain OpenProcess; the handle is owned by the wrapper.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let process = OwnedHandle(process);
    token_user_sid_string(process.raw())
}

/// Full Win32 image path of the process behind `process` (needs `PROCESS_QUERY_LIMITED_INFORMATION`).
pub fn process_image_path(process: HANDLE) -> Option<PathBuf> {
    use windows::Win32::System::Threading::{QueryFullProcessImageNameW, PROCESS_NAME_WIN32};
    // 32 K UTF-16 units is the longest path Windows can hand back.
    let mut buffer = vec![0_u16; 32 * 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `buffer` is writable for `length` units and `length` is updated to the number written.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    Some(PathBuf::from(OsString::from_wide(
        buffer.get(..length as usize)?,
    )))
}

/// Same file, compared the way Windows does: separators and case do not matter, a `\\?\` prefix is ignored.
pub fn same_image_path(a: &Path, b: &Path) -> bool {
    let normalize = |path: &Path| {
        let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
        text.strip_prefix("\\\\?\\").unwrap_or(&text).to_string()
    };
    normalize(a) == normalize(b)
}

/// Whether the client end of a named pipe is a process running this very executable image. `None` when the client's
/// pid or image cannot be read; callers treat that as "not proven".
pub fn pipe_client_is_current_image(pipe: HANDLE) -> Option<bool> {
    use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;
    let mut pid = 0_u32;
    // SAFETY: the out-pointer references a live stack value.
    unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) }.ok()?;
    // SAFETY: plain OpenProcess; the handle is owned by the wrapper.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let process = OwnedHandle(process);
    let client = process_image_path(process.raw())?;
    let ours = std::env::current_exe().ok()?;
    Some(same_image_path(&client, &ours))
}

/// Short stable identifier of a SID string for object names (16 hex chars).
pub fn sid_hash(sid: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(sid.as_bytes());
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A held named mutex, released on drop (must drop on the acquiring thread).
pub struct NamedLockGuard(OwnedHandle);

impl Drop for NamedLockGuard {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex it is releasing.
        let _ = unsafe { ReleaseMutex(self.0.raw()) };
    }
}

pub fn named_lock(name: &str, timeout: Duration) -> Option<NamedLockGuard> {
    let name = wide(name);
    // SAFETY: the name buffer outlives the call.
    let handle = OwnedHandle(unsafe { CreateMutexW(None, false, pcwstr(&name)) }.ok()?);
    let millis = timeout.as_millis().min(0xFFFF_FFFE) as u32;
    // SAFETY: waiting on a valid mutex handle.
    let wait = unsafe { WaitForSingleObject(handle.raw(), millis) };
    (wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED).then_some(NamedLockGuard(handle))
}

/// Serializes writes and compare-and-delete of the crash marker between the
/// shell and the watchdog (they are separate processes).
pub fn marker_lock(timeout: Duration) -> Option<NamedLockGuard> {
    named_lock("Local\\JasonShell.MarkerLock", timeout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_is_nul_terminated() {
        assert_eq!(wide("ab"), vec![97, 98, 0]);
    }

    #[test]
    fn sid_hash_is_stable_short_hex() {
        let hash = sid_hash("S-1-5-21-1-2-3-1001");
        assert_eq!(hash.len(), 16);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(hash, sid_hash("S-1-5-21-1-2-3-1001"));
        assert_ne!(hash, sid_hash("S-1-5-21-1-2-3-1002"));
    }

    #[test]
    fn this_process_has_a_user_sid_and_creation_time() {
        let sid = current_user_sid_string().expect("sid");
        assert!(sid.starts_with("S-1-"));
        assert!(current_process_creation_time().expect("creation time") > 0);
    }

    #[test]
    fn process_liveness_checks_pid_and_creation_time() {
        let pid = std::process::id();
        let start = current_process_creation_time();
        assert!(process_is_alive(pid, start));
        assert!(process_is_alive(pid, None));
        assert!(
            !process_is_alive(pid, start.map(|value| value + 1)),
            "recycled PID"
        );
        assert!(!process_is_alive(u32::MAX - 3, None));
    }

    #[test]
    fn named_lock_excludes_a_second_holder_until_released() {
        let name = format!("Local\\JasonShell.Test.Lock.{}", std::process::id());
        let first = named_lock(&name, Duration::from_millis(200)).expect("first");
        let name_clone = name.clone();
        let contender = std::thread::spawn(move || {
            named_lock(&name_clone, Duration::from_millis(150)).is_some()
        });
        assert!(!contender.join().unwrap(), "held by another thread");
        drop(first);
        let name_clone = name.clone();
        let after = std::thread::spawn(move || {
            named_lock(&name_clone, Duration::from_millis(500)).is_some()
        });
        assert!(after.join().unwrap(), "free after release");
    }
}
