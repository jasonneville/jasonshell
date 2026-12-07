use crate::ipc::IpcError;
use serde::{Deserialize, Serialize};

pub use diagnostics::{TaskbarRuntimeDiagnostics, ToastListenerStatus};

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarWindow {
    pub hwnd: String,
    pub title: String,
    pub process_id: u32,
    pub process_name: String,
    /// Complete `icon` protocol URL; empty when the window has no icon.
    pub icon_url: String,
    pub is_active: bool,
    pub is_minimized: bool,
    pub activity_state: TaskbarWindowActivityState,
    pub notification_count: u32,
    pub attention_state: TaskbarWindowAttentionState,
    pub toast_count: u32,
    /// False only for a window listed from another virtual desktop (`taskbar.showAllDesktops` on).
    pub on_current_desktop: bool,
    /// 1-based virtual desktop of an other-desktop window (always set for those, since a window whose desktop is not
    /// in the current list is not listed); `None` for current-desktop windows.
    pub desktop_index: Option<u32>,
    /// Device name (`MONITORINFOEXW::szDevice`, e.g. `\\.\DISPLAY2`) of the monitor the window is on (a minimized
    /// window by its restore rectangle). Filled only while `ui.secondaryMonitorBars` is on; empty otherwise.
    pub monitor_key: String,
}

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarProcessWindow {
    pub hwnd: String,
    pub title: String,
    pub process_id: u32,
    pub is_active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarWindowActivityState {
    Idle,
    Busy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TaskbarWindowAttentionState {
    #[default]
    Idle,
    Requested,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskWindowAction {
    Focus,
    Maximize,
    Minimize,
    Close,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskWindowPreviewImage {
    /// Complete `icon` protocol URL (`/preview/<hash>`, short-lived, task-preview/gallery only).
    pub image_url: String,
    pub width: u32,
    pub height: u32,
}

/// The `taskbar-windows` feed payload. Ordering is the feed key's job, so there is no sequence here.
#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskbarWindowsSnapshot {
    pub windows: Vec<TaskbarWindow>,
}

#[cfg(target_os = "windows")]
mod actions;
pub(crate) use actions::TaskWindowIdentity;
#[cfg(target_os = "windows")]
mod attention;
#[cfg(target_os = "windows")]
mod diagnostics;
#[cfg(target_os = "windows")]
pub(crate) mod flash_fixture;
/// Std-only activation policy (ladder, outcome counters, restore pacing); unit-tested without Win32.
#[cfg(target_os = "windows")]
mod foreground_ladder;
#[cfg(target_os = "windows")]
mod helper;
#[cfg(target_os = "windows")]
mod icons;
#[cfg(target_os = "windows")]
mod native_hooks;
#[cfg(target_os = "windows")]
mod notifications;
#[cfg(target_os = "windows")]
mod previews;
/// Std-only scan-churn policy (emit-on-diff, debounce, WM_GETICON cache).
#[cfg(target_os = "windows")]
mod scan_policy;
#[cfg(all(target_os = "windows", test))]
mod tests;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
pub(crate) fn start_notification_tracking() {
    notifications::start_notification_tracking();
}

/// Focuses an open window of the app behind a toast's AppUserModelID; `Ok(false)` when it has none. Blocking.
#[cfg(target_os = "windows")]
pub(crate) fn focus_notification_app_window(app_id: &str) -> Result<bool, String> {
    notifications::focus_app_window(app_id)
}

#[cfg(target_os = "windows")]
pub(crate) fn start_taskbar_snapshot_pipeline(app: &tauri::AppHandle) {
    windows::refresh_taskbar_snapshot_now(Some(app)).ok();
    windows::ensure_taskbar_snapshot_worker_started(app.clone());
}

#[cfg(target_os = "windows")]
pub(crate) fn start_taskbar_hooks(app: tauri::AppHandle) -> Result<(), String> {
    let _ = app;
    if !native_hooks::explorer_suppression_v2_enabled_from_env()
        && !native_hooks::taskbar_native_hooks_enabled_from_env()
    {
        return Ok(());
    }
    native_hooks::start_native_hooks()
}

#[cfg(target_os = "windows")]
pub(crate) fn stop_taskbar_hooks() {
    native_hooks::stop_native_hooks();
}

#[cfg(windows)]
pub(crate) fn stop_and_drain_task_tracking() -> Result<crate::graceful_exit::DrainReceipt, String> {
    // Independent lanes are all attempted, even when another lane is overdue.
    let hooks = native_hooks::stop_and_drain_native_hooks();
    let snapshots = windows::stop_and_drain_snapshots();
    let notifications = notifications::stop_and_drain();
    hooks.and(snapshots).and(notifications)?;
    Ok(crate::graceful_exit::DrainReceipt { finished: true })
}

/// Records the `taskbar.showAllDesktops` setting for the scan. A change requests a scan so the list follows at once.
pub(crate) fn note_show_all_desktops(show_all: bool) {
    #[cfg(target_os = "windows")]
    {
        if windows::set_show_all_desktops(show_all) {
            windows::request_taskbar_snapshot_refresh();
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = show_all;
}

/// Records the `ui.secondaryMonitorBars` setting for the scan (monitor keys are resolved only while it is on). A
/// change requests a scan so the strips' lists follow at once.
pub(crate) fn note_monitor_keys(enabled: bool) {
    #[cfg(target_os = "windows")]
    {
        if windows::set_monitor_keys(enabled) {
            windows::request_taskbar_snapshot_refresh();
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = enabled;
}

#[tauri::command]
#[specta::specta]
pub fn request_taskbar_windows_refresh() {
    #[cfg(target_os = "windows")]
    {
        windows::request_taskbar_snapshot_refresh();
    }
}

#[tauri::command]
#[specta::specta]
pub fn get_taskbar_runtime_diagnostics() -> Result<TaskbarRuntimeDiagnostics, IpcError> {
    #[cfg(target_os = "windows")]
    {
        Ok(diagnostics::taskbar_runtime_diagnostics())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(TaskbarRuntimeDiagnostics::default())
    }
}

pub(crate) fn note_explorer_taskbar_reconcile(
    tracked: u64,
    hidden: u64,
    recreations: u64,
    hide_failures: u64,
    last_error: Option<&str>,
) {
    diagnostics::note_explorer_taskbar_reconcile(
        tracked,
        hidden,
        recreations,
        hide_failures,
        last_error,
    );
}

/// The `taskbar-windows` feed source: the newest scan (at most ~1.1 s old), or a fresh scan when none is.
pub(crate) fn taskbar_windows_snapshot() -> Result<TaskbarWindowsSnapshot, String> {
    #[cfg(target_os = "windows")]
    {
        windows::list_open_task_windows().map(|windows| TaskbarWindowsSnapshot { windows })
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(TaskbarWindowsSnapshot {
            windows: Vec::new(),
        })
    }
}

/// The `taskbar-windows` topic gained its first subscriber: the next scan must publish even if it equals
/// the last published one (that state predates this subscriber), and one is requested now.
pub(crate) fn feed_demand_started() {
    #[cfg(target_os = "windows")]
    {
        windows::reset_publish_baseline();
        windows::request_taskbar_snapshot_refresh();
    }
}

#[tauri::command]
#[specta::specta]
pub async fn list_taskbar_process_windows(
    window: tauri::WebviewWindow,
) -> Result<Vec<TaskbarProcessWindow>, IpcError> {
    crate::ipc::policy::authorize(&window, "list_taskbar_process_windows")?;
    (crate::ipc::blocking::run_blocking(
        "list_taskbar_process_windows",
        list_taskbar_process_windows_blocking,
    )
    .await)
        .map_err(IpcError::from)
}

fn list_taskbar_process_windows_blocking() -> Result<Vec<TaskbarProcessWindow>, String> {
    #[cfg(target_os = "windows")]
    {
        windows::list_taskbar_process_windows()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(Vec::new())
    }
}

/// Activations apply in order (see `ipc::lane`) and are latest-wins: a click that
/// is superseded by a newer one before its lane turn is dropped instead of
/// replaying stale focus changes (each can wait on a restoring window). The
/// cross-process `SetForegroundWindow`/`AttachThreadInput` dance runs on a pool
/// thread: foreground rights belong to the process (it just received the click),
/// and a thread without a message queue is the safe place to attach input queues.
static TASK_ACTIVATION_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
static TASK_ACTIVATION_LATEST: std::sync::LazyLock<crate::ipc::lane::Coalescer> =
    std::sync::LazyLock::new(crate::ipc::lane::Coalescer::new);
const TASK_ACTIVATION_KEY: &str = "activate";

#[tauri::command]
#[specta::specta]
pub async fn activate_task_window(
    window: tauri::WebviewWindow,
    hwnd: String,
    minimize_if_active: bool,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "activate_task_window")?;
    (activate_task_window_latest(hwnd, minimize_if_active).await).map_err(IpcError::from)
}

/// The single entry point for user-initiated focus changes (the task window
/// command and the task gallery's activate command both go through it).
pub(crate) async fn activate_task_window_latest(
    hwnd: String,
    minimize_if_active: bool,
) -> Result<(), String> {
    // Claimed at dispatch, before any await, so order follows invocation order.
    let claim = TASK_ACTIVATION_LATEST.claim(TASK_ACTIVATION_KEY);
    let result = TASK_ACTIVATION_LANE
        .run(TASK_ACTIVATION_KEY, "activate_task_window", move || {
            if !TASK_ACTIVATION_LATEST.is_latest(TASK_ACTIVATION_KEY, claim) {
                // Superseded by a newer activation: drop this one.
                return Ok(());
            }
            activate_task_window_blocking(hwnd, minimize_if_active)
        })
        .await;
    TASK_ACTIVATION_LATEST.finish(TASK_ACTIVATION_KEY, claim);
    result
}

pub fn activate_task_window_blocking(hwnd: String, minimize_if_active: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // The process-path lookup runs after the focus change so it never delays it.
        let lookup_hwnd = hwnd.clone();
        let app_path = foreground_ladder::activate_then_lookup(
            || actions::activate_task_window(hwnd, minimize_if_active),
            || task_window_process_path(&lookup_hwnd).ok(),
        )?;
        if let Some(app_path) = app_path {
            notifications::clear_notifications_for_process_path(&app_path);
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        let _ = minimize_if_active;
        Err("Taskbar window integration is only supported on Windows".to_string())
    }
}

/// Launches a NEW instance (no arguments) of the application that owns a task window. The renderer
/// never sees a process path: it is resolved here from the window handle.
#[tauri::command]
#[specta::specta]
pub async fn launch_task_window_instance(
    window: tauri::WebviewWindow,
    hwnd: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "launch_task_window_instance")?;
    (crate::ipc::blocking::run_blocking("launch_task_window_instance", move || {
        launch_task_window_instance_blocking(hwnd)
    })
    .await)
        .map_err(IpcError::from)
}

fn launch_task_window_instance_blocking(hwnd: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let target = resolve_instance_launch_target(
            &hwnd,
            |hwnd| {
                // The latest published snapshot (or a fresh scan when stale).
                windows::list_open_task_windows().is_ok_and(|listed| {
                    listed
                        .iter()
                        .any(|window| hwnd_strings_match(&window.hwnd, hwnd))
                })
            },
            task_window_process_path,
            reject_internal_shell_process_path,
        )?;
        // Same audited launcher as `launch_app_path` (protocol/extension checks, ShellExecute on an
        // STA worker). Sends no window message, so a hung target cannot block it; an elevated
        // target either starts through the shell's normal UAC flow or fails with an error.
        crate::shell_paths::launch_app_path_blocking(target)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err("Taskbar window integration is only supported on Windows".to_string())
    }
}

/// Handle equality by numeric value (so formatting differences cannot matter).
#[cfg(target_os = "windows")]
fn hwnd_strings_match(left: &str, right: &str) -> bool {
    matches!((left.parse::<isize>(), right.parse::<isize>()), (Ok(a), Ok(b)) if a == b)
}

/// Validates the handle (well-formed and currently a listed taskbar window) and resolves the
/// executable to launch; never our own executable.
#[cfg(target_os = "windows")]
fn resolve_instance_launch_target(
    hwnd: &str,
    is_listed: impl FnOnce(&str) -> bool,
    lookup: impl FnOnce(&str) -> Result<std::path::PathBuf, String>,
    is_internal: impl FnOnce(&std::path::Path) -> Result<bool, String>,
) -> Result<String, String> {
    parse_hwnd(hwnd)?;
    if !is_listed(hwnd) {
        return Err("Task window is not a listed taskbar window".to_string());
    }
    let path = lookup(hwnd)?;
    if is_internal(&path)? {
        return Err("Refusing to launch another JasonShell instance from the taskbar".to_string());
    }
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(all(target_os = "windows", test))]
mod launch_instance_tests {
    use super::{hwnd_strings_match, resolve_instance_launch_target, same_executable_path};
    use std::path::{Path, PathBuf};

    #[test]
    fn invalid_hwnd_is_rejected_before_any_lookup() {
        let got = resolve_instance_launch_target(
            "not-a-handle",
            |_| panic!("listing must not run"),
            |_| panic!("lookup must not run"),
            |_| Ok(false),
        );
        assert!(got.unwrap_err().contains("Invalid window handle"));
    }

    #[test]
    fn unlisted_window_is_rejected_before_path_resolution() {
        let got = resolve_instance_launch_target(
            "42",
            |_| false,
            |_| panic!("lookup must not run"),
            |_| Ok(false),
        );
        assert!(got.unwrap_err().contains("not a listed taskbar window"));
    }

    #[test]
    fn path_resolution_failure_is_propagated() {
        let got = resolve_instance_launch_target(
            "42",
            |_| true,
            |_| Err("Process image path unavailable".to_string()),
            |_| Ok(false),
        );
        assert_eq!(got, Err("Process image path unavailable".to_string()));
    }

    #[test]
    fn own_executable_is_refused() {
        let got = resolve_instance_launch_target(
            "42",
            |_| true,
            |_| Ok(PathBuf::from("C:\\app\\jasonshell.exe")),
            |_| Ok(true),
        );
        assert!(got.unwrap_err().contains("Refusing"));
    }

    #[test]
    fn resolved_path_is_returned() {
        let got = resolve_instance_launch_target(
            "42",
            |_| true,
            |_| Ok(PathBuf::from("C:\\apps\\notepad.exe")),
            |_| Ok(false),
        );
        assert_eq!(got, Ok("C:\\apps\\notepad.exe".to_string()));
    }

    #[test]
    fn hwnd_match_is_numeric() {
        assert!(hwnd_strings_match("42", "042"));
        assert!(!hwnd_strings_match("42", "43"));
        assert!(!hwnd_strings_match("x", "x"));
    }

    #[test]
    fn executable_path_compare_ignores_case_verbatim_prefix_and_slashes() {
        assert!(same_executable_path(
            Path::new("C:\\Apps\\Jason.EXE"),
            Path::new("\\\\?\\c:\\apps\\jason.exe")
        ));
        assert!(same_executable_path(
            Path::new("C:/apps/jason.exe"),
            Path::new("c:\\APPS\\jason.exe")
        ));
        assert!(!same_executable_path(
            Path::new("C:\\apps\\jason.exe"),
            Path::new("C:\\apps\\other.exe")
        ));
    }

    #[test]
    fn current_exe_matches_itself_through_a_differently_cased_path() {
        let exe = std::env::current_exe().unwrap();
        let shouty = PathBuf::from(exe.to_string_lossy().to_uppercase());
        assert!(same_executable_path(&exe, &shouty));
    }
}

#[tauri::command]
#[specta::specta]
pub async fn maximize_task_window(
    window: tauri::WebviewWindow,
    hwnd: String,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "maximize_task_window")?;
    (crate::ipc::blocking::run_blocking("maximize_task_window", move || {
        maximize_task_window_blocking(hwnd)
    })
    .await)
        .map_err(IpcError::from)
}

fn maximize_task_window_blocking(hwnd: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        actions::maximize_task_window(hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err("Taskbar window integration is only supported on Windows".to_string())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn close_task_window(window: tauri::WebviewWindow, hwnd: String) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "close_task_window")?;
    (crate::ipc::blocking::run_blocking("close_task_window", move || {
        close_task_window_blocking(hwnd)
    })
    .await)
        .map_err(IpcError::from)
}

pub fn close_task_window_blocking(hwnd: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        reject_internal_shell_hwnd(&hwnd)?;
        actions::perform_task_window_action(hwnd, TaskWindowAction::Close)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Err("Taskbar window integration is only supported on Windows".to_string())
    }
}

pub(crate) fn request_task_window_close(
    hwnd: String,
    expected_process_id: Option<u32>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let expected_process_id = expected_process_id
            .filter(|pid| *pid != 0)
            .ok_or_else(|| "A process id is required to request task window close".to_string())?;
        let identity = task_window_identity(&hwnd)?;
        if identity.process_id != expected_process_id {
            return Err(
                "Task window process identity does not match the close request".to_string(),
            );
        }
        request_close_task_window_with_identity(hwnd, identity)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, expected_process_id);
        Err("Taskbar window integration is only supported on Windows".to_string())
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn task_window_identity(hwnd: &str) -> Result<actions::TaskWindowIdentity, String> {
    actions::current_task_window_identity(parse_hwnd(hwnd)?)
}

#[cfg(target_os = "windows")]
pub(crate) fn close_task_window_with_identity(
    hwnd: String,
    identity: TaskWindowIdentity,
) -> Result<(), String> {
    reject_internal_shell_hwnd(&hwnd)?;
    actions::close_task_window_with_identity(hwnd, identity)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn task_window_identity(_hwnd: &str) -> Result<(), String> {
    Err("Taskbar window integration is only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
pub(crate) fn request_close_task_window_with_identity(
    hwnd: String,
    identity: TaskWindowIdentity,
) -> Result<(), String> {
    reject_internal_shell_hwnd(&hwnd)?;
    actions::request_close_task_window_with_identity(hwnd, identity)
}

#[cfg(target_os = "windows")]
pub(super) fn reject_internal_shell_hwnd(hwnd: &str) -> Result<(), String> {
    let target_path = task_window_process_path(hwnd)?;
    if reject_internal_shell_process_path(&target_path)? {
        return Err(
            "Refusing to close an internal JasonShell window from task preview".to_string(),
        );
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn reject_internal_shell_process_path(
    target_path: &std::path::Path,
) -> Result<bool, String> {
    let current_exe = std::env::current_exe()
        .map_err(|error| format!("Current JasonShell executable path is unavailable: {error}"))?;
    Ok(same_executable_path(target_path, &current_exe))
}

/// Path identity for the "is this our own exe" guard: canonicalized when possible (resolves
/// links and 8.3 names), `\\?\` verbatim prefix stripped, compared case-insensitively.
#[cfg(target_os = "windows")]
fn same_executable_path(left: &std::path::Path, right: &std::path::Path) -> bool {
    normalized_exe_path(left) == normalized_exe_path(right)
}

#[cfg(target_os = "windows")]
fn normalized_exe_path(path: &std::path::Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy().replace('/', "\\");
    let text = text
        .strip_prefix("\\\\?\\UNC\\")
        .map(|rest| format!("\\\\{rest}"))
        .or_else(|| text.strip_prefix("\\\\?\\").map(str::to_string))
        .unwrap_or(text);
    text.to_lowercase()
}

#[cfg(target_os = "windows")]
pub(crate) fn perform_task_window_action(
    hwnd: String,
    action: TaskWindowAction,
) -> Result<(), String> {
    actions::perform_task_window_action(hwnd, action)
}

#[cfg(target_os = "windows")]
pub(crate) fn handle_taskbar_flash_fixture_args() -> Result<bool, String> {
    flash_fixture::handle_taskbar_flash_fixture_args()
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn perform_task_window_action(
    hwnd: String,
    action: TaskWindowAction,
) -> Result<(), String> {
    let _ = (hwnd, action);
    Err("Taskbar window integration is only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
pub(crate) fn capture_task_window_preview(hwnd: String) -> Result<TaskWindowPreviewImage, String> {
    previews::capture_task_window_preview(hwnd)
}

#[cfg(target_os = "windows")]
pub(crate) fn validate_task_window_preview_source(
    hwnd: &str,
) -> Result<::windows::Win32::Foundation::HWND, String> {
    previews::validate_task_window_preview_source(hwnd)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn capture_task_window_preview(hwnd: String) -> Result<TaskWindowPreviewImage, String> {
    let _ = hwnd;
    Err("Taskbar window previews are only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
#[tracing::instrument(level = "debug", name = "icon_extract", skip_all)]
pub(crate) fn shell_file_icon_png(path: &std::path::Path) -> Result<Vec<u8>, String> {
    icons::file_icon_png(path)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn shell_file_icon_png(_path: &std::path::Path) -> Result<Vec<u8>, String> {
    Err("Shell file icons are only supported on Windows".to_string())
}

#[cfg(target_os = "windows")]
pub(super) fn parse_hwnd(hwnd: &str) -> Result<::windows::Win32::Foundation::HWND, String> {
    let hwnd_value = hwnd
        .parse::<isize>()
        .map_err(|error| format!("Invalid window handle '{hwnd}': {error}"))?;

    Ok(::windows::Win32::Foundation::HWND(hwnd_value as *mut _))
}

#[cfg(target_os = "windows")]
pub(crate) fn task_window_process_path(hwnd: &str) -> Result<std::path::PathBuf, String> {
    let hwnd = parse_hwnd(hwnd)?;
    windows::process_image_path_for_hwnd(hwnd)
}
