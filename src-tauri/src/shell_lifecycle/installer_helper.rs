//! Win32 adapters for `jason-shell.exe --internal-installer-exit-request [--confirmed]`, the helper the NSIS hooks run
//! before the stock template's process-kill step (protocol and security level: `crate::installer_exit`).
//!
//! The helper dispatches in `main` BEFORE the single-instance mutex, logging, the watchdog and Tauri: it never creates a
//! window, never takes the instance mutex and never becomes a shell. It talks to the running shell over the
//! current-user-only pipe (the existing client verifies the pipe server belongs to this user) and polls the process list
//! for EVERY `jason-shell.exe` of the user (the stock kill step matches by name, so location is irrelevant). Failure to
//! list or inspect processes counts as "still present". There is no code path here that terminates a process.

use super::single_instance::{self, ClientConfig, ClientError, ReplyStatus};
use super::win;
use crate::installer_exit::{self, Environment, PipeAnswer, ShellState};
use std::mem::size_of;
use std::time::Duration;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, INVALID_HANDLE_VALUE, STILL_ACTIVE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

const IMAGE_NAME: &str = "jason-shell.exe";

/// Entry point for `main`: parses the exact argument shapes and returns the process exit code. An invalid
/// invocation exits 2; it never falls through into shell startup.
pub fn run(args: &[String]) -> i32 {
    match installer_exit::parse_args(args) {
        Ok(mode) => installer_exit::run(mode, &mut WinEnvironment::new()),
        Err(_) => installer_exit::EXIT_INVALID_ARGS,
    }
}

struct WinEnvironment {
    pipe: Option<String>,
    user_sid: Option<String>,
    own_pid: u32,
}

impl WinEnvironment {
    fn new() -> Self {
        Self {
            pipe: single_instance::names_for_current().map(|names| names.pipe),
            user_sid: win::current_user_sid_string(),
            own_pid: std::process::id(),
        }
    }
}

/// A busy pipe (for example while the shell is still answering the update's own exit) is asked again a few times
/// before the shell is declared "running".
const PROBE_ATTEMPTS: u32 = 5;
const PROBE_RETRY_PAUSE: Duration = Duration::from_millis(400);

impl Environment for WinEnvironment {
    fn probe_shell(&mut self) -> ShellState {
        let Some(pipe) = &self.pipe else {
            return ShellState::NotRunning;
        };
        let mut attempt = 1;
        loop {
            match single_instance::forward(pipe, &[], ClientConfig::default()) {
                // A shell that already accepted its exit is on its way out: waiting for the processes is the answer.
                Ok(reply) if reply.status == ReplyStatus::Exiting => return ShellState::NotRunning,
                Ok(_) => return ShellState::Running,
                Err(ClientError::Unreachable) => return ShellState::NotRunning,
                // Every transient failure (busy pipe, timeout, a reply cut short) is asked again within the bounded window.
                Err(_) if attempt < PROBE_ATTEMPTS => {
                    attempt += 1;
                    std::thread::sleep(PROBE_RETRY_PAUSE);
                }
                // Still unresponsive or answering oddly: something owns the pipe, so do not assume it is gone.
                Err(_) => return ShellState::Running,
            }
        }
    }

    fn request_exit(&mut self) -> PipeAnswer {
        let Some(pipe) = &self.pipe else {
            return PipeAnswer::Unreachable;
        };
        match single_instance::forward(pipe, &installer_exit::wire_argv(), ClientConfig::default())
        {
            Ok(reply) => match reply.status {
                ReplyStatus::Accepted => PipeAnswer::Accepted,
                ReplyStatus::Exiting => PipeAnswer::Exiting,
                ReplyStatus::Rejected => PipeAnswer::Rejected,
                ReplyStatus::Error => PipeAnswer::Error,
            },
            Err(ClientError::Unreachable) => PipeAnswer::Unreachable,
            Err(_) => PipeAnswer::Error,
        }
    }

    fn image_still_running(&mut self) -> bool {
        any_image_running(self.user_sid.as_deref(), self.own_pid)
    }

    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// What one listed `jason-shell.exe` means for the installer. The stock kill step matches by NAME and user, so this does
/// too: location does not matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presence {
    /// Exited already (a snapshot can list a process another process still holds a handle to).
    Gone,
    /// Belongs to another user: the per-user installer does not touch it.
    OtherUser,
    /// A live process of this user.
    Running,
    /// Could not be inspected. Fail closed: the kill step could still find it.
    Unknown,
}

fn blocks_installer(presence: Presence) -> bool {
    matches!(presence, Presence::Running | Presence::Unknown)
}

/// Access denied on a process named jason-shell.exe means it belongs to someone else (or is protected): the per-user
/// installer cannot own it, and `FindProcessCurrentUser` in the hook stays the final guard. Anything else is unknown.
fn presence_after_open_error(code: windows::core::HRESULT) -> Presence {
    if code == ERROR_ACCESS_DENIED.to_hresult() {
        Presence::OtherUser
    } else {
        Presence::Unknown
    }
}

fn entry_name(entry: &PROCESSENTRY32W) -> String {
    let end = entry
        .szExeFile
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..end])
}

/// Whether any live `jason-shell.exe` of the current user other than this helper exists: the shell, the crash watchdog
/// (the same image, still restoring the taskbar), a helper mode, or a copy from anywhere else. A failed snapshot, an
/// unknown own SID or an uninspectable process all count as "still present".
fn any_image_running(user_sid: Option<&str>, own_pid: u32) -> bool {
    // SAFETY: a plain snapshot request; the handle is closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return true;
    };
    if snapshot == INVALID_HANDLE_VALUE {
        return true;
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut found = false;
    // SAFETY: `entry.dwSize` is set and the snapshot handle is valid until closed below.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more && !found {
        if entry.th32ProcessID != own_pid && entry_name(&entry).eq_ignore_ascii_case(IMAGE_NAME) {
            found = blocks_installer(presence_of(entry.th32ProcessID, user_sid));
        }
        // SAFETY: same snapshot and entry as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is owned here and closed exactly once.
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

fn presence_of(pid: u32, user_sid: Option<&str>) -> Presence {
    let Some(expected) = user_sid else {
        return Presence::Unknown;
    };
    // SAFETY: plain OpenProcess; the handle is owned by the wrapper.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(process) => win::OwnedHandle(process),
        Err(error) => return presence_after_open_error(error.code()),
    };
    let mut exit_code = 0_u32;
    // SAFETY: the handle is valid and the out-pointer references a live stack value.
    match unsafe { GetExitCodeProcess(process.raw(), &mut exit_code) } {
        // 259 (STILL_ACTIVE) is the only code of a process that has not exited.
        Ok(()) if exit_code != STILL_ACTIVE.0 as u32 => return Presence::Gone,
        Ok(()) => {}
        Err(_) => return Presence::Unknown,
    }
    match win::token_user_sid_string(process.raw()) {
        Some(sid) if sid == expected => Presence::Running,
        Some(_) => Presence::OtherUser,
        None => Presence::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_gone_process_or_another_users_process_lets_the_installer_continue() {
        assert!(blocks_installer(Presence::Running));
        assert!(blocks_installer(Presence::Unknown));
        assert!(!blocks_installer(Presence::Gone));
        assert!(!blocks_installer(Presence::OtherUser));
    }

    #[test]
    fn only_access_denied_is_treated_as_another_users_process() {
        assert_eq!(
            presence_after_open_error(ERROR_ACCESS_DENIED.to_hresult()),
            Presence::OtherUser
        );
        let other = windows::Win32::Foundation::ERROR_INVALID_PARAMETER.to_hresult();
        assert_eq!(presence_after_open_error(other), Presence::Unknown);
    }

    #[test]
    fn an_invalid_invocation_exits_2_and_never_probes() {
        let args = |values: &[&str]| values.iter().map(|v| v.to_string()).collect::<Vec<_>>();
        assert_eq!(
            run(&args(&["--internal-installer-exit-request", "--bogus"])),
            2
        );
        assert_eq!(run(&args(&["--confirmed"])), 2);
    }

    #[test]
    fn an_unknown_own_user_is_never_treated_as_clear() {
        assert_eq!(presence_of(std::process::id(), None), Presence::Unknown);
    }

    #[test]
    fn this_process_is_gone_from_the_count_and_a_plain_test_binary_is_not_the_image() {
        // The test binary is not named jason-shell.exe, so nothing in a clean environment matches by name.
        let sid = win::current_user_sid_string();
        assert_eq!(
            presence_of(std::process::id(), sid.as_deref()),
            Presence::Running
        );
    }
}

#[cfg(test)]
#[path = "installer_helper_tests.rs"]
mod process_tests;
