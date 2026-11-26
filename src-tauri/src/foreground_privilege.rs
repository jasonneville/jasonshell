//! Compares the foreground window's integrity level with ours.
//!
//! A low-level keyboard hook (and Escape observation) is blind while a higher-integrity window is in the
//! foreground (UIPI). `foreground_privilege()` tells the hotkey/Escape paths when that blindness is expected.
//! The comparison is pure; only the Win32 shell at the bottom opens a process.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForegroundPrivilege {
    /// The foreground is us, or not above our integrity: our hooks see its input.
    Same,
    /// The foreground runs at a higher integrity (or denies us a look): our hooks are blind to it.
    Higher,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetIntegrity {
    Own,
    Rid(u32),
    AccessDenied,
    NoForeground,
    Error,
}

/// `Higher` means the foreground is above us, the single fact the Escape/Search fallbacks act on. Standalone
/// snipping crates compile their own copy of this module, so the Escape policy is generic over this conversion
/// instead of naming one concrete enum.
impl From<ForegroundPrivilege> for bool {
    fn from(privilege: ForegroundPrivilege) -> bool {
        privilege == ForegroundPrivilege::Higher
    }
}

pub(crate) fn compare(own_rid: Option<u32>, target: TargetIntegrity) -> ForegroundPrivilege {
    match target {
        TargetIntegrity::Own => ForegroundPrivilege::Same,
        TargetIntegrity::AccessDenied => ForegroundPrivilege::Higher,
        TargetIntegrity::NoForeground | TargetIntegrity::Error => ForegroundPrivilege::Unknown,
        TargetIntegrity::Rid(target) => match own_rid {
            Some(own) if target > own => ForegroundPrivilege::Higher,
            Some(_) => ForegroundPrivilege::Same,
            None => ForegroundPrivilege::Unknown,
        },
    }
}

#[cfg(windows)]
pub(crate) fn foreground_privilege() -> ForegroundPrivilege {
    static OWN: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    let own = *OWN.get_or_init(|| {
        // SAFETY: pseudo-handle of this process, never closed.
        process_integrity(unsafe { windows::Win32::System::Threading::GetCurrentProcess() }).ok()
    });
    compare(own, foreground_target())
}

#[cfg(windows)]
const ACCESS_DENIED: u32 = 5;

#[cfg(windows)]
fn foreground_target() -> TargetIntegrity {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain query with no arguments.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return TargetIntegrity::NoForeground;
    }
    let mut pid = 0_u32;
    // SAFETY: `pid` is a valid out-pointer for the call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return TargetIntegrity::NoForeground;
    }
    if pid == std::process::id() {
        return TargetIntegrity::Own;
    }
    // SAFETY: query-limited handle, closed below.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(process) => process,
        Err(error) => {
            return if win32_error(error.code().0) == ACCESS_DENIED {
                TargetIntegrity::AccessDenied
            } else {
                TargetIntegrity::Error
            };
        }
    };
    let rid = process_integrity(process);
    // SAFETY: closes the handle opened above.
    let _ = unsafe { CloseHandle(process) };
    match rid {
        Ok(rid) => TargetIntegrity::Rid(rid),
        Err(ACCESS_DENIED) => TargetIntegrity::AccessDenied,
        Err(_) => TargetIntegrity::Error,
    }
}

/// The mandatory-integrity RID of a process token, or the Win32 error that stopped the query.
#[cfg(windows)]
fn process_integrity(process: windows::Win32::Foundation::HANDLE) -> Result<u32, u32> {
    use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
        TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::OpenProcessToken;
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out-pointer; the handle is closed below.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }
        .map_err(|error| win32_error(error.code().0))?;
    let mut needed = 0_u32;
    // SAFETY: size query with no buffer; the call is expected to fail with the required length.
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed) };
    let result = if needed == 0 {
        // SAFETY: reads this thread's last error.
        Err(unsafe { GetLastError() }.0)
    } else {
        // u64 storage keeps the TOKEN_MANDATORY_LABEL (which holds a pointer) correctly aligned.
        let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
        // SAFETY: `buffer` holds at least `needed` bytes and outlives the call.
        let queried = unsafe {
            GetTokenInformation(
                token,
                TokenIntegrityLevel,
                Some(buffer.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
        };
        match queried {
            // SAFETY: the buffer was filled with a TOKEN_MANDATORY_LABEL whose SID lives inside it.
            Ok(()) => unsafe {
                let label = &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL);
                let sid = label.Label.Sid;
                let count = *GetSidSubAuthorityCount(sid);
                if count == 0 {
                    Err(0)
                } else {
                    Ok(*GetSidSubAuthority(sid, u32::from(count) - 1))
                }
            },
            Err(error) => Err(win32_error(error.code().0)),
        }
    };
    // SAFETY: closes the token opened above.
    let _ = unsafe { CloseHandle(token) };
    result
}

/// The Win32 error carried by an `HRESULT` (self-contained: this file is also compiled inside `snipping`).
#[cfg(windows)]
fn win32_error(hresult: i32) -> u32 {
    if hresult == 0 {
        0
    } else {
        (hresult as u32) & 0xFFFF
    }
}
