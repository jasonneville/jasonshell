//! Out-of-process watchdog (`jason-shell.exe --internal-shell-watchdog ...`).
//!
//! The shell starts one watchdog per shell process, after it holds the
//! single-instance mutex and before any shell mutation. The watchdog:
//! - owns no window, hooks nothing, holds no handle to the shell except a
//!   `SYNCHRONIZE` handle used to wait for it, and burns no CPU while waiting;
//! - is not placed in the shell's job (it asks to break away) and the shell
//!   never waits for it, so it cannot keep the shell alive;
//! - when the shell process ends, reads the crash marker. Only a marker that
//!   still names this shell as owner (or a legacy ownerless marker, or one whose
//!   owner is demonstrably dead) triggers a restore: Explorer taskbar visible
//!   again, baseline work area back, and the marker cleared only after both were
//!   verified;
//! - re-reads the marker and re-runs the decision before every attempt and right
//!   before the delete, deletes under a cross-process lock shared with the
//!   shell's marker writer, and backs off the moment a new shell instance holds
//!   the instance mutex;
//! - runs per-monitor DPI aware (V2), exactly like the shell that wrote the
//!   marker; if it cannot, the work area is reported unreadable and the marker is
//!   kept rather than comparing virtualized coordinates;
//! - never relaunches the shell.
//!
//! Parent identity is the pair (PID, process creation time) passed on the
//! command line and re-verified after `OpenProcess`; a recycled PID therefore
//! reads as "parent already gone", never as a new parent to wait on.
//!
//! A normal graceful exit clears the marker through the shell's own restore lane
//! before `TerminateProcess`, so the watchdog finds nothing to do. If that lane
//! did not finish inside the 3 s budget, the watchdog finishes the job.

use super::marker::{self, MarkerData};
use super::win::{pcwstr, wide, OwnedHandle};
use std::time::Duration;

pub const WATCHDOG_FLAG: &str = "--internal-shell-watchdog";
const PARENT_PID_FLAG: &str = "--parent-pid";
const PARENT_START_FLAG: &str = "--parent-start";

/// Time for Explorer to process the dead shell's AppBar removal before we look.
const SETTLE_DELAY: Duration = Duration::from_millis(500);
const RESTORE_ATTEMPTS: u32 = 10;
const RESTORE_RETRY_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchdogArgs {
    pub parent_pid: u32,
    pub parent_start: u64,
}

/// True when the argument list asks for the watchdog in any form. Anything that
/// asks for it but is not the exact shape must be rejected, never fall through
/// into normal shell startup.
pub fn is_watchdog_invocation(args: &[String]) -> bool {
    args.iter().any(|arg| arg == WATCHDOG_FLAG)
}

/// The exact argument vector the shell passes to the watchdog.
pub fn command_args(parent_pid: u32, parent_start: u64) -> Vec<String> {
    vec![
        WATCHDOG_FLAG.to_string(),
        PARENT_PID_FLAG.to_string(),
        parent_pid.to_string(),
        PARENT_START_FLAG.to_string(),
        parent_start.to_string(),
    ]
}

/// Strict, exact validation: five arguments in a fixed order, canonical decimal
/// numbers only (no sign, whitespace, leading zeros or `0x`), non-zero values.
pub fn parse_args(args: &[String]) -> Result<WatchdogArgs, String> {
    let [flag, pid_flag, pid, start_flag, start] = args else {
        return Err("watchdog requires exactly five arguments".to_string());
    };
    if flag != WATCHDOG_FLAG || pid_flag != PARENT_PID_FLAG || start_flag != PARENT_START_FLAG {
        return Err("watchdog arguments are not in the exact required form".to_string());
    }
    let parent_pid = parse_canonical_decimal::<u32>(pid)?;
    let parent_start = parse_canonical_decimal::<u64>(start)?;
    if parent_pid == 0 || parent_start == 0 {
        return Err("watchdog parent identity must be non-zero".to_string());
    }
    if parent_pid == std::process::id() {
        return Err("watchdog cannot watch itself".to_string());
    }
    Ok(WatchdogArgs {
        parent_pid,
        parent_start,
    })
}

fn parse_canonical_decimal<T: std::str::FromStr + ToString>(text: &str) -> Result<T, String> {
    let parsed: T = text
        .parse()
        .map_err(|_| "watchdog numeric argument is invalid".to_string())?;
    if parsed.to_string() != text {
        return Err("watchdog numeric argument is not canonical decimal".to_string());
    }
    Ok(parsed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRestoreReason {
    /// No marker: the shell either never hid the taskbar or restored it itself.
    NoMarker,
    /// The marker belongs to another live shell process (a relaunch re-hid it).
    OtherOwner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    DoNothing(NoRestoreReason),
    Restore,
}

/// Decision table for "the watched shell just ended". `owner_alive(pid, start)`
/// tells whether a marker owner other than the watched shell is still running:
/// a dead owner left a stale marker behind and must be cleaned up too.
pub fn decide(
    marker: Option<&MarkerData>,
    parent_pid: u32,
    parent_start: u64,
    owner_alive: impl FnOnce(u32, Option<u64>) -> bool,
) -> Decision {
    let Some(marker) = marker else {
        return Decision::DoNothing(NoRestoreReason::NoMarker);
    };
    let Some(owner_pid) = marker.owner_pid else {
        // Legacy marker: nothing says who owns it, and we only run for a shell
        // that just died, so the conservative answer is to restore.
        return Decision::Restore;
    };
    let is_watched_shell = owner_pid == parent_pid
        && marker
            .owner_start
            .map_or(true, |start| start == parent_start);
    if is_watched_shell {
        return Decision::Restore;
    }
    if owner_alive(owner_pid, marker.owner_start) {
        Decision::DoNothing(NoRestoreReason::OtherOwner)
    } else {
        Decision::Restore
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkAreaCheck {
    /// The marker carried no baseline (legacy marker).
    NotRecorded,
    /// The work area equals the baseline (already, or after we set it).
    Matches,
    /// The monitor layout changed since the marker was written; a stale rect
    /// must not be written, and there is nothing of ours left to restore.
    MonitorChanged,
    /// We tried and the observed work area still differs.
    Mismatch,
    Unreadable,
}

/// The marker may only go once the taskbar is verifiably visible and the work
/// area is either restored or provably not ours to restore.
pub fn can_clear_marker(taskbars_visible: bool, work_area: WorkAreaCheck) -> bool {
    taskbars_visible
        && matches!(
            work_area,
            WorkAreaCheck::NotRecorded | WorkAreaCheck::Matches | WorkAreaCheck::MonitorChanged
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorCheck {
    Same,
    Changed,
    /// Coordinates cannot be compared (not DPI aware, or unreadable).
    Unknowable,
}

/// Compares the monitor recorded in the marker (written by a per-monitor aware
/// process, in physical pixels) with the current one. An unaware process sees
/// virtualized coordinates at >100% scaling, so a difference would be meaningless;
/// it must not be read as "the monitor changed".
pub fn monitor_check(
    dpi_aware: bool,
    recorded: marker::Rect4,
    current: Option<marker::Rect4>,
) -> MonitorCheck {
    match (dpi_aware, current) {
        (false, _) | (_, None) => MonitorCheck::Unknowable,
        (true, Some(current)) if current == recorded => MonitorCheck::Same,
        (true, Some(_)) => MonitorCheck::Changed,
    }
}

/// Side effects of a restore, injectable so the orchestration is unit-tested.
pub trait RestoreOps {
    fn read_marker(&mut self) -> Option<MarkerData>;
    /// Is a marker owner other than the watched shell still running?
    fn owner_alive(&mut self, pid: u32, start: Option<u64>) -> bool;
    /// A new shell instance holds the single-instance mutex.
    fn new_instance_running(&mut self) -> bool;
    /// Shows every Explorer taskbar and verifies they are visible. `true` also
    /// when there is no taskbar window at all (Explorer not running).
    fn show_taskbars(&mut self) -> bool;
    fn restore_work_area(&mut self, marker: &MarkerData) -> WorkAreaCheck;
    /// Deletes the marker only if it still equals `expected`, serialized with
    /// the shell's marker writer. `Ok(false)` = it changed, nothing deleted.
    fn clear_marker_if_unchanged(&mut self, expected: &MarkerData) -> std::io::Result<bool>;
    fn pause(&mut self, duration: Duration);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// Restored, verified, marker deleted.
    Cleared,
    /// The marker is gone or belongs to someone else now: nothing (more) to do.
    NotOurs,
    /// A new shell instance is running and owns the desktop state.
    NewInstance,
    /// Could not verify within the attempt budget; the marker stays.
    Incomplete,
}

pub fn restore_with(
    ops: &mut impl RestoreOps,
    parent_pid: u32,
    parent_start: u64,
    attempts: u32,
    retry_delay: Duration,
) -> RestoreOutcome {
    for attempt in 0..attempts {
        // Every attempt starts from the marker as it is now: a new shell may
        // have taken ownership since the last one.
        let Some(marker) = ops.read_marker() else {
            return RestoreOutcome::NotOurs;
        };
        if matches!(
            decide(Some(&marker), parent_pid, parent_start, |pid, start| {
                ops.owner_alive(pid, start)
            }),
            Decision::DoNothing(_)
        ) {
            return RestoreOutcome::NotOurs;
        }
        if ops.new_instance_running() {
            return RestoreOutcome::NewInstance;
        }
        let taskbars_visible = ops.show_taskbars();
        let work_area = ops.restore_work_area(&marker);
        if can_clear_marker(taskbars_visible, work_area) {
            // Last look right before the delete: still ours, still unchanged.
            let latest = ops.read_marker();
            let still_ours = latest.as_ref().is_some_and(|latest| {
                matches!(
                    decide(Some(latest), parent_pid, parent_start, |pid, start| {
                        ops.owner_alive(pid, start)
                    }),
                    Decision::Restore
                )
            });
            if !still_ours {
                return RestoreOutcome::NotOurs;
            }
            if ops.new_instance_running() {
                return RestoreOutcome::NewInstance;
            }
            let expected = latest.unwrap_or(marker);
            return match ops.clear_marker_if_unchanged(&expected) {
                Ok(true) => RestoreOutcome::Cleared,
                Ok(false) => RestoreOutcome::NotOurs,
                Err(_) => RestoreOutcome::Incomplete,
            };
        }
        if attempt + 1 < attempts {
            ops.pause(retry_delay);
        }
    }
    RestoreOutcome::Incomplete
}

/// Compare-and-delete decision. A marker lock that could not be taken within
/// its timeout means the check is not atomic: report an error (the restore is
/// then `Incomplete` and the marker stays) instead of deleting blindly.
pub fn compare_and_delete(
    lock_held: bool,
    current: Option<MarkerData>,
    expected: &MarkerData,
    delete: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<bool> {
    if !lock_held {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "marker lock not acquired",
        ));
    }
    match current {
        Some(current) if current == *expected => delete().map(|()| true),
        Some(_) => Ok(false),
        None => Ok(true), // already gone
    }
}

pub fn read_marker_from(dir: &std::path::Path) -> Option<MarkerData> {
    let bytes = std::fs::read(dir.join(crate::explorer::HIDDEN_MARKER_FILE_NAME)).ok()?;
    Some(marker::parse(&bytes))
}

/// Switches this process to per-monitor-v2 DPI awareness, the mode of the shell
/// that records monitor rectangles in the marker. `true` when the process is
/// (now) per-monitor-v2 aware.
fn ensure_per_monitor_aware_v2() -> bool {
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    // SAFETY: plain process-wide awareness calls with a constant context.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok()
            || AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
    }
}

/// Entry point of the helper process. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcess, OpenProcess, SetPriorityClass, WaitForSingleObject,
        BELOW_NORMAL_PRIORITY_CLASS, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };

    let parsed = match parse_args(args) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    // First thing: monitor and work-area rectangles must be physical pixels.
    let dpi_aware = ensure_per_monitor_aware_v2();

    // One watchdog per shell process.
    let name = wide(&format!("Local\\JasonShell.Watchdog.{}", parsed.parent_pid));
    // SAFETY: the name buffer outlives the call.
    let mutex = unsafe { CreateMutexW(None, false, pcwstr(&name)) };
    let Ok(mutex) = mutex else {
        return 1;
    };
    let _mutex = OwnedHandle(mutex);
    // SAFETY: reads the calling thread's last error immediately after the call.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return 0;
    }
    // SAFETY: the pseudo-handle is valid for this process.
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };

    // SAFETY: plain OpenProcess; the handle is owned by the wrapper.
    let parent = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            parsed.parent_pid,
        )
    }
    .ok()
    .map(OwnedHandle);
    let parent_is_alive = parent.as_ref().is_some_and(|handle| {
        super::win::process_creation_time(handle.raw()) == Some(parsed.parent_start)
    });
    if let (true, Some(parent)) = (parent_is_alive, parent.as_ref()) {
        // INFINITE wait on the shell process: zero CPU until it ends.
        // SAFETY: the handle is a valid SYNCHRONIZE handle owned above.
        let _ = unsafe { WaitForSingleObject(parent.raw(), u32::MAX) };
    }
    // Parent already gone (never acquired / died before we started), or just
    // ended: either way the same decision applies.
    std::thread::sleep(SETTLE_DELAY);

    let Some(dir) = crate::explorer::hidden_marker_dir() else {
        return 0;
    };
    let mut ops = RealRestoreOps { dir, dpi_aware };
    match restore_with(
        &mut ops,
        parsed.parent_pid,
        parsed.parent_start,
        RESTORE_ATTEMPTS,
        RESTORE_RETRY_DELAY,
    ) {
        RestoreOutcome::Incomplete => 1,
        RestoreOutcome::Cleared | RestoreOutcome::NotOurs | RestoreOutcome::NewInstance => 0,
    }
}

struct RealRestoreOps {
    dir: std::path::PathBuf,
    dpi_aware: bool,
}

impl RestoreOps for RealRestoreOps {
    fn read_marker(&mut self) -> Option<MarkerData> {
        read_marker_from(&self.dir)
    }

    fn owner_alive(&mut self, pid: u32, start: Option<u64>) -> bool {
        super::win::process_is_alive(pid, start)
    }

    fn new_instance_running(&mut self) -> bool {
        use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
        use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};

        let Some(names) = super::single_instance::names_for_current() else {
            return false;
        };
        let name = wide(&names.mutex);
        // SAFETY: the name buffer outlives the call; the handle is owned below.
        match unsafe {
            OpenMutexW(
                SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
                false,
                pcwstr(&name),
            )
        } {
            Ok(handle) => {
                drop(OwnedHandle(handle));
                true
            }
            // Exists, but not openable by us (e.g. created by an elevated shell).
            Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
        }
    }

    fn show_taskbars(&mut self) -> bool {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_SHOW};

        let Ok(taskbars) = crate::explorer::all_taskbar_snapshots() else {
            return false;
        };
        for taskbar in &taskbars {
            let hwnd = HWND(taskbar.identity.hwnd as *mut _);
            // SAFETY: ShowWindow on a stale handle fails harmlessly.
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
            }
        }
        match crate::explorer::all_taskbar_snapshots() {
            Ok(after) => after.iter().all(|taskbar| {
                // SAFETY: read-only visibility query.
                unsafe { IsWindowVisible(HWND(taskbar.identity.hwnd as *mut _)) }.as_bool()
            }),
            Err(_) => false,
        }
    }

    fn restore_work_area(&mut self, marker: &MarkerData) -> WorkAreaCheck {
        let (Some(work_area), Some(monitor)) = (marker.work_area, marker.monitor) else {
            return WorkAreaCheck::NotRecorded;
        };
        match monitor_check(self.dpi_aware, monitor, primary_monitor_rect()) {
            MonitorCheck::Unknowable => return WorkAreaCheck::Unreadable,
            MonitorCheck::Changed => return WorkAreaCheck::MonitorChanged,
            MonitorCheck::Same => {}
        }
        match read_work_area() {
            Some(observed) if observed == work_area => return WorkAreaCheck::Matches,
            Some(_) => {}
            None => return WorkAreaCheck::Unreadable,
        }
        if !write_work_area(work_area) {
            return WorkAreaCheck::Mismatch;
        }
        match read_work_area() {
            Some(observed) if observed == work_area => WorkAreaCheck::Matches,
            Some(_) => WorkAreaCheck::Mismatch,
            None => WorkAreaCheck::Unreadable,
        }
    }

    fn clear_marker_if_unchanged(&mut self, expected: &MarkerData) -> std::io::Result<bool> {
        // Same lock the shell takes while writing the marker. Without it the
        // compare-and-delete is not atomic, so the attempt must not delete.
        let lock = super::win::marker_lock(Duration::from_secs(2));
        compare_and_delete(
            lock.is_some(),
            read_marker_from(&self.dir),
            expected,
            || crate::explorer::clear_hidden_marker(&self.dir),
        )
    }

    fn pause(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

fn primary_monitor_rect() -> Option<marker::Rect4> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    // SAFETY: MonitorFromPoint with DEFAULTTOPRIMARY always returns a monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live, correctly sized MONITORINFO.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then_some([
            info.rcMonitor.left,
            info.rcMonitor.top,
            info.rcMonitor.right,
            info.rcMonitor.bottom,
        ])
}

fn read_work_area() -> Option<marker::Rect4> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut rect = RECT::default();
    // SAFETY: SPI_GETWORKAREA writes one RECT through the pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rect as *mut RECT).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    Some([rect.left, rect.top, rect.right, rect.bottom])
}

fn write_work_area(rect: marker::Rect4) -> bool {
    use std::ffi::c_void;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPI_SETWORKAREA,
    };
    let mut rect = RECT {
        left: rect[0],
        top: rect[1],
        right: rect[2],
        bottom: rect[3],
    };
    // SAFETY: SPI_SETWORKAREA reads one RECT through the pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some((&mut rect as *mut RECT).cast::<c_void>()),
            SPIF_SENDCHANGE,
        )
    }
    .is_ok()
}

/// Starts the watchdog for the current process. Failure is logged by the
/// caller; the shell runs without a watchdog rather than refusing to start.
pub fn spawn_for_current_process() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    let start = super::win::current_process_creation_time().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::Other,
            "process creation time unavailable",
        )
    })?;
    let exe = std::env::current_exe()?;
    let args = command_args(std::process::id(), start);
    let spawn = |flags: u32| {
        Command::new(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    // Breakaway is refused when the enclosing job forbids it; the watchdog is
    // still useful there, so retry plainly.
    let child =
        spawn(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(CREATE_NO_WINDOW))?;
    // Never wait on it and never keep a handle: dropping `Child` neither kills
    // nor joins the process on Windows.
    drop(child);
    Ok(())
}

#[cfg(test)]
#[path = "watchdog_tests.rs"]
mod tests;
