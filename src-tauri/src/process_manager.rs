use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use crate::sync_ext::LockExt;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};
mod command_line;
#[cfg(target_os = "windows")]
mod native_runtime;
#[cfg(target_os = "windows")]
pub mod probe_executor;
pub mod system_info;
#[cfg(target_os = "windows")]
pub mod volume_probe;
#[cfg(target_os = "windows")]
pub(crate) mod windows_telemetry;
#[cfg(target_os = "windows")]
pub use native_runtime::SystemInfoRuntime;
use system_info::{ProcessManagerContext, ProcessManagerTab, SystemInfoSnapshot};

fn same_registered_instance(window: &WebviewWindow, label: &str) -> bool {
    let Some(registered) = window.app_handle().get_webview_window(label) else {
        return false;
    };
    #[cfg(target_os = "windows")]
    {
        window
            .hwnd()
            .ok()
            .zip(registered.hwnd().ok())
            .is_some_and(|(actual, expected)| actual == expected)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = registered;
        false
    }
}
fn authorize_process_manager(window: &WebviewWindow) -> Result<(), IpcError> {
    system_info::authorize_manager(window.label(), || {
        same_registered_instance(window, PROCESS_MANAGER_LABEL)
    })
    .map_err(IpcError::unauthorized)
}
#[cfg(target_os = "windows")]
pub fn suspend_system_info(app: &AppHandle) -> Result<(), String> {
    let runtime = app.state::<SystemInfoRuntime>();
    {
        let mut state = runtime.inner.lock_or_recover();
        state.suspend();
    }
    runtime.wake();
    Ok(())
}
/// Shell window events feed the scheduler (RS-05): it never asks the window
/// for focus on a timer. `false` also covers destruction.
#[cfg(target_os = "windows")]
pub fn note_focus(app: &AppHandle, focused: bool) {
    if let Some(runtime) = app.try_state::<SystemInfoRuntime>() {
        runtime.set_focused(focused);
    }
}
#[cfg(target_os = "windows")]
pub fn retire_system_info(app: &AppHandle) -> Result<ProcessManagerContext, String> {
    // Capture the retired epoch under the lifecycle lock. A newer opening may
    // commit before emission; never reread its context for this close event.
    let context = {
        let runtime = app.state::<SystemInfoRuntime>();
        let mut state = runtime.inner.lock_or_recover();
        state.invalidate();
        state.coordinator.hide().map_err(str::to_owned)?;
        state.coordinator.context()
    };
    app.state::<SystemInfoRuntime>().wake();
    #[derive(Clone, Serialize)]
    struct ClosedPayload {
        context: ProcessManagerContext,
    }
    if let Some(popup) = app.get_webview_window(PROCESS_MANAGER_LABEL) {
        let _ = crate::ipc::emit::to_label(
            &popup,
            popup.label(),
            PROCESS_MANAGER_CLOSED_EVENT,
            ClosedPayload {
                context: context.clone(),
            },
        );
    }
    Ok(context)
}
#[cfg(target_os = "windows")]
pub fn volume_helper(args: &[String]) -> i32 {
    volume_probe::helper(args)
}

#[tauri::command]
#[specta::specta]
pub fn get_process_manager_context(
    window: WebviewWindow,
) -> Result<ProcessManagerContext, IpcError> {
    authorize_process_manager(&window)?;
    let runtime = window.state::<SystemInfoRuntime>();
    let state = runtime.inner.lock_or_recover();
    Ok(state.coordinator.context())
}
#[tauri::command]
#[specta::specta]
pub fn set_process_manager_tab(
    window: WebviewWindow,
    open_generation: crate::ipc::wire::SafeU64,
    tab_revision: crate::ipc::wire::SafeU64,
    tab: ProcessManagerTab,
) -> Result<ProcessManagerContext, IpcError> {
    let (open_generation, tab_revision) = (open_generation.0, tab_revision.0);
    authorize_process_manager(&window)?;
    let _admission = crate::graceful_exit::admit_mutation(window.app_handle())?;
    // A dismissed manager may still be on screen for its exit motion: it must not take new work.
    if crate::lazy_windows::is_dismissed(window.app_handle(), PROCESS_MANAGER_LABEL) {
        return Err(IpcError::stale("inactive context"));
    }
    let visible = window.is_visible().unwrap_or(false);
    let focused = window.is_focused().unwrap_or(false);
    let runtime = window.state::<SystemInfoRuntime>();
    let context = {
        let mut state = runtime.inner.lock_or_recover();
        let context = state
            .coordinator
            .activate(open_generation, tab_revision, tab, visible, focused)
            .map_err(str::to_owned)?;
        state.invalidate();
        if tab == ProcessManagerTab::SystemInfo {
            state.warm(native_runtime::now())?;
        }
        context
    };
    runtime.start(window.app_handle());
    runtime.wake();
    Ok(context)
}
#[tauri::command]
#[specta::specta]
pub fn get_system_info_snapshot(
    window: WebviewWindow,
    open_generation: crate::ipc::wire::SafeU64,
    tab_revision: crate::ipc::wire::SafeU64,
    after_revision: Option<crate::ipc::wire::SafeU64>,
) -> Result<Option<SystemInfoSnapshot>, IpcError> {
    let (open_generation, tab_revision) = (open_generation.0, tab_revision.0);
    let after_revision = after_revision.map(|revision| revision.0);
    authorize_process_manager(&window)?;
    if crate::lazy_windows::is_dismissed(window.app_handle(), PROCESS_MANAGER_LABEL)
        || !window.is_visible().unwrap_or(false)
        || !window.is_focused().unwrap_or(false)
    {
        return Err(IpcError::stale("inactive context"));
    }
    let runtime = window.state::<SystemInfoRuntime>();
    let state = runtime.inner.lock_or_recover();
    let context = state.coordinator.context();
    if !context.visible
        || context.active_tab != ProcessManagerTab::SystemInfo
        || context.open_generation != open_generation
        || context.tab_revision != tab_revision
        || after_revision.is_some_and(|revision| system_info::safe_number(revision).is_none())
    {
        return Err(IpcError::stale("inactive or stale context"));
    }
    (state.read_snapshot(open_generation, tab_revision, after_revision, true, true))
        .map_err(IpcError::from)
}

use crate::shell_windows::{
    BOTTOM_BAR_LABEL, PROCESS_MANAGER_HEIGHT_LOGICAL, PROCESS_MANAGER_LABEL,
    PROCESS_MANAGER_WIDTH_LOGICAL, TOP_BAR_LABEL,
};

const PROCESS_MANAGER_MARGIN_PHYSICAL: i32 = 0;
const PROCESS_MANAGER_EDGE_PADDING_PHYSICAL: i32 = 8;
const PROCESS_MANAGER_OPEN_EVENT: &str = "process-manager:open";
pub const PROCESS_MANAGER_CLOSED_EVENT: &str = "process-manager:closed";

#[derive(Clone, Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: Option<u32>,
    pub parent_name: Option<String>,
    pub name: String,
    pub icon_url: Option<String>,
    pub executable_path: Option<String>,
    pub command_line: Option<String>,
    pub listening_ports: Vec<u16>,
    pub cpu_percent: Option<f64>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub memory_bytes: Option<u64>,
    pub memory_percent: Option<f64>,
    pub gpu_percent: Option<f64>,
    pub thread_count: Option<u32>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub start_time_ms: Option<u64>,
    pub creation_time_100ns: Option<String>,
    pub normalized_image_path: Option<String>,
    pub child_process_count: u32,
    pub descendant_process_count: u32,
    pub workspace_hint: Option<ProcessWorkspaceHint>,
    pub status: String,
    pub is_killable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessWorkspaceHint {
    pub kind: String,
    pub label: String,
    pub path: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(not(test), allow(dead_code))]
pub struct ProcessKillPlan {
    pub target_pid: u32,
    pub mode: String,
    pub affected_pids: Vec<u32>,
    pub descendant_pids: Vec<u32>,
    pub warnings: Vec<String>,
    pub requires_second_confirmation: bool,
    pub can_execute: bool,
    pub creation_time_100ns: Option<String>,
    pub normalized_image_path: Option<String>,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ProcessKillConfirmation {
    pub confirmed_target_pid: u32,
    pub mode: String,
    pub affected_pids: Vec<u32>,
    pub descendant_pids: Vec<u32>,
    #[specta(type = specta_typescript::Number)]
    pub acknowledged_warning_count: usize,
    pub requires_second_confirmation: bool,
    pub can_execute: bool,
    #[serde(default)]
    pub creation_time_100ns: Option<String>,
    #[serde(default)]
    pub normalized_image_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProcessIdentity {
    creation_time_100ns: String,
    normalized_image_path: String,
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowProcessManagerRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
    #[serde(default)]
    pub focus_pid: Option<u32>,
    #[serde(default)]
    pub toggle: bool,
}

#[derive(Clone, Debug)]
struct ProcessCpuSnapshot {
    observed_at: Instant,
    cpu_time_ticks: u64,
}

static PROCESS_CPU_SNAPSHOTS: OnceLock<Mutex<HashMap<u32, ProcessCpuSnapshot>>> = OnceLock::new();
// Never queue enumerations behind a slow previous request/open generation.
static PROCESS_ENUMERATION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
struct EnumerationPermit;
impl EnumerationPermit {
    fn acquire() -> Result<Self, String> {
        PROCESS_ENUMERATION
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .map(|_| Self)
            .map_err(|_| "process refresh busy".to_string())
    }
}
impl Drop for EnumerationPermit {
    fn drop(&mut self) {
        PROCESS_ENUMERATION.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Creates the process manager on first use. A toggle closes it when it is open or about to
/// open (registry visibility: a window that does not exist yet is not open).
#[tauri::command]
#[specta::specta]
pub async fn show_process_manager(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowProcessManagerRequest,
) -> Result<(), IpcError> {
    // The arrival ticket is claimed before anything can fail, so no outcome leaves it behind.
    let intent = crate::lazy_windows::begin_intent(&app_handle, PROCESS_MANAGER_LABEL);
    crate::ipc::policy::authorize(&window, "show_process_manager")?;
    let caller = window.label().to_string();
    if (caller != BOTTOM_BAR_LABEL && caller != TOP_BAR_LABEL)
        || !same_registered_instance(&window, &caller)
    {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for show_process_manager",
        ));
    }
    let below_top_bar = caller == TOP_BAR_LABEL;
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = intent else {
        return Ok(());
    };
    if request.toggle
        && request.focus_pid.is_none()
        && crate::lazy_windows::is_open(&app_handle, PROCESS_MANAGER_LABEL)
    {
        return (hide_process_manager_for(&app_handle, Reason::ToggleOff)).map_err(IpcError::from);
    }
    open_process_manager(app_handle, request, Some(intent), below_top_bar).await
}

/// Trusted native menu dispatcher; never registered as renderer IPC.
pub(crate) async fn show_process_manager_native(
    app_handle: AppHandle,
    request: ShowProcessManagerRequest,
) -> Result<(), IpcError> {
    open_process_manager(app_handle, request, None, false).await
}

async fn open_process_manager(
    app_handle: AppHandle,
    request: ShowProcessManagerRequest,
    intent: Option<crate::lazy_windows::Intent>,
    below_top_bar: bool,
) -> Result<(), IpcError> {
    if !request.anchor_left.is_finite()
        || !request.anchor_width.is_finite()
        || request.anchor_left.abs() > 1_000_000.0
        || !(0.0..=100_000.0).contains(&request.anchor_width)
        || request.focus_pid == Some(0)
    {
        return Err("invalid request".into());
    }
    let place = move |popup: &WebviewWindow| place_and_show(popup, &request, below_top_bar);
    match intent {
        Some(intent) => crate::lazy_windows::open_for(&app_handle, intent, place).await,
        None => crate::lazy_windows::open(&app_handle, PROCESS_MANAGER_LABEL, place).await,
    }
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    popup: &WebviewWindow,
    request: &ShowProcessManagerRequest,
    below_top_bar: bool,
) -> Result<(), IpcError> {
    let app_handle = popup.app_handle();
    let bar_label = if below_top_bar {
        TOP_BAR_LABEL
    } else {
        BOTTOM_BAR_LABEL
    };
    let bottom_bar = app_handle
        .get_webview_window(bar_label)
        .ok_or_else(|| format!("The {bar_label} window is unavailable"))?;
    let monitor = bottom_bar
        .current_monitor()
        .map_err(|error| format!("Failed to inspect bar monitor: {error}"))?
        .or_else(|| app_handle.primary_monitor().ok().flatten())
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let scale_factor = monitor.scale_factor();
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    let bottom_position = bottom_bar
        .outer_position()
        .map_err(|error| format!("Failed to read bottom-bar position: {error}"))?;
    let bottom_size = bottom_bar
        .outer_size()
        .map_err(|error| format!("Failed to read bottom-bar size: {error}"))?;

    let width = ((PROCESS_MANAGER_WIDTH_LOGICAL * scale_factor).round() as u32).min(
        monitor_size
            .width
            .saturating_sub((PROCESS_MANAGER_EDGE_PADDING_PHYSICAL * 2) as u32),
    );
    let height = ((PROCESS_MANAGER_HEIGHT_LOGICAL * scale_factor).round() as u32).min(
        monitor_size
            .height
            .saturating_sub((PROCESS_MANAGER_EDGE_PADDING_PHYSICAL * 2) as u32),
    );
    let anchor_right = bottom_position.x
        + ((request.anchor_left + request.anchor_width) * scale_factor).round() as i32;
    let min_x = monitor_position.x + PROCESS_MANAGER_EDGE_PADDING_PHYSICAL;
    let max_x = monitor_position.x + monitor_size.width as i32
        - width as i32
        - PROCESS_MANAGER_EDGE_PADDING_PHYSICAL;
    let x = (anchor_right - width as i32).clamp(min_x, max_x.max(min_x));
    let min_y = monitor_position.y + PROCESS_MANAGER_EDGE_PADDING_PHYSICAL;
    let y = if below_top_bar {
        // Opens beneath the top bar, kept inside the monitor.
        let max_y = monitor_position.y + monitor_size.height as i32
            - height as i32
            - PROCESS_MANAGER_EDGE_PADDING_PHYSICAL;
        (bottom_position.y + bottom_size.height as i32 + PROCESS_MANAGER_MARGIN_PHYSICAL)
            .min(max_y.max(min_y))
            .max(min_y)
    } else {
        (bottom_position.y - height as i32 - PROCESS_MANAGER_MARGIN_PHYSICAL)
            .max(min_y)
            .min(bottom_position.y + bottom_size.height as i32)
    };

    popup
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size the process manager: {error}"))?;
    popup
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|error| format!("Failed to position the process manager: {error}"))?;
    let was_visible = popup.is_visible().unwrap_or(false);
    popup
        .show()
        .map_err(|error| format!("Failed to show the process manager: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, PROCESS_MANAGER_LABEL, was_visible);
    popup.set_focus().map_err(|error| {
        let _ = retire_system_info(app_handle);
        // The open failed: nothing may linger, so no exit motion.
        let _ = crate::surface_hide::request_hide(
            app_handle,
            PROCESS_MANAGER_LABEL,
            crate::surface_hide::Reason::SynchronousContract,
            |_| {},
            |_| {},
        );
        format!("Failed to focus the process manager: {error}")
    })?;
    let context = {
        let runtime = app_handle.state::<SystemInfoRuntime>();
        let mut state = runtime.inner.lock_or_recover();
        state.invalidate();
        state
            .coordinator
            .open(request.focus_pid)
            .map_err(str::to_owned)?
    };
    #[derive(Clone, Serialize)]
    #[serde(rename_all = "camelCase")]
    struct OpenPayload {
        focus_pid: Option<u32>,
        context: ProcessManagerContext,
    }
    crate::ipc::emit::to_label(
        popup,
        popup.label(),
        PROCESS_MANAGER_OPEN_EVENT,
        OpenPayload {
            focus_pid: request.focus_pid,
            context,
        },
    )
    .map_err(|error| format!("Failed to publish process manager open event: {error}"))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn hide_process_manager(window: WebviewWindow, app_handle: AppHandle) -> Result<(), IpcError> {
    authorize_process_manager(&window)?;
    let reason = if window.label() == PROCESS_MANAGER_LABEL {
        Reason::CloseButton
    } else {
        Reason::ToggleOff
    };
    (hide_process_manager_for(&app_handle, reason)).map_err(IpcError::from)
}

/// Hides the manager for `reason`: telemetry work is retired at the request, a dismissal then plays its
/// exit before the native hide and anything else hides at once.
pub(crate) fn hide_process_manager_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), String> {
    retire_system_info(app_handle)?;
    // A manager that was never created is already hidden; this also cancels an open in flight.
    // Idempotent: the rows release again once the window is really gone.
    match request_hide(
        app_handle,
        PROCESS_MANAGER_LABEL,
        reason,
        |_| {},
        |app| {
            let _ = retire_system_info(app);
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the process manager: {error}")),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn list_processes(window: WebviewWindow) -> Result<Vec<ProcessInfo>, IpcError> {
    authorize_process_manager(&window)?;
    crate::ipc::policy::authorize(&window, "list_processes")?;
    let enumeration = EnumerationPermit::acquire()?;
    #[cfg(target_os = "windows")]
    {
        (tauri::async_runtime::spawn_blocking(move || {
            let _enumeration = enumeration;
            let processes = windows_impl::list_processes();
            if let Ok(rows) = &processes {
                crate::observability::record_payload(
                    crate::observability::stats::PayloadKind::ProcessList,
                    rows,
                );
            }
            processes
        })
        .await
        .map_err(|_| "process refresh failed".to_string())?)
        .map_err(IpcError::from)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _enumeration = enumeration;
        Ok(Vec::new())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn kill_process(
    window: WebviewWindow,
    pid: u32,
    confirmation: Option<ProcessKillConfirmation>,
) -> Result<(), IpcError> {
    authorize_process_manager(&window)?;
    crate::ipc::policy::authorize(&window, "kill_process")?;
    let enumeration = EnumerationPermit::acquire()?;
    #[cfg(target_os = "windows")]
    {
        return (tauri::async_runtime::spawn_blocking(move || {
            let _enumeration = enumeration;
            let processes = windows_impl::list_processes()?;
            let plan = validate_kill_guardrail_execution(
                &processes,
                pid,
                confirmation.as_ref(),
                std::process::id(),
            )?;
            windows_impl::kill_process(pid, &plan_identity(&plan)?)
        })
        .await
        .map_err(|_| "process operation failed".to_string())?)
        .map_err(IpcError::from);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _enumeration = enumeration;
        let _ = (pid, confirmation);
        Err("Process termination is only supported on Windows".to_string())
    }
}

fn is_pid_killable(pid: u32, current_pid: u32) -> bool {
    pid != 0 && pid != current_pid
}

/// Core Windows processes that are only protected by name when they run from
/// `System32` (or when their image path is unknown, which fails closed).
const CRITICAL_SYSTEM_PROCESS_NAMES: [&str; 7] = [
    "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso",
];

/// Backend kill refusal (SEC-07). `Some(reason)` means refuse; the reason
/// contains `protected process <pid>`. `system32_dir` is compared normalised.
fn critical_process_refusal(
    pid: u32,
    name: &str,
    image_path: Option<&str>,
    current_pid: u32,
    system32_dir: &str,
) -> Option<String> {
    let refusal = || Some(format!("Refusing to terminate protected process {pid}"));
    if pid == 0 || pid == 4 || pid == current_pid {
        return refusal();
    }
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    if !CRITICAL_SYSTEM_PROCESS_NAMES.contains(&stem) {
        return None;
    }
    let Some(path) = image_path else {
        return refusal();
    };
    let expected = format!(
        "{}\\{stem}.exe",
        normalize_path_for_match(system32_dir).trim_end_matches('\\')
    );
    (normalize_path_for_match(path) == expected)
        .then(refusal)
        .flatten()
}

/// `<SystemRoot>\System32` (never derived from environment variables).
fn system32_dir() -> String {
    static SYSTEM32: OnceLock<String> = OnceLock::new();
    SYSTEM32
        .get_or_init(|| {
            #[cfg(target_os = "windows")]
            {
                use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
                let mut buffer = vec![0_u16; 520];
                // SAFETY: buffer is a valid writable UTF-16 slice.
                let len = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
                if len > 0 && len < buffer.len() {
                    return String::from_utf16_lossy(&buffer[..len]);
                }
            }
            r"C:\Windows\System32".to_string()
        })
        .clone()
}

fn enrich_process_tree(processes: &mut [ProcessInfo]) {
    let by_pid = processes
        .iter()
        .map(|process| (process.pid, process.name.clone()))
        .collect::<HashMap<_, _>>();
    let children_by_parent = children_by_parent(processes);
    let mut stack = Vec::new();
    let mut visited = std::collections::HashSet::new();

    for process in processes {
        process.parent_name = process
            .parent_pid
            .and_then(|parent_pid| by_pid.get(&parent_pid).cloned());
        let children = children_by_parent.get(&process.pid);
        process.child_process_count = children.map_or(0, Vec::len) as u32;
        stack.clear();
        visited.clear();
        if let Some(children) = children {
            stack.extend(children.iter().copied());
        }
        while let Some(child_pid) = stack.pop() {
            if visited.insert(child_pid) {
                if let Some(children) = children_by_parent.get(&child_pid) {
                    stack.extend(children.iter().copied());
                }
            }
        }
        process.descendant_process_count = visited.len() as u32;
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn build_kill_guardrail_plan(
    processes: &[ProcessInfo],
    target_pid: u32,
    include_tree_requested: bool,
    current_pid: u32,
) -> Result<ProcessKillPlan, String> {
    let target = processes
        .iter()
        .find(|process| process.pid == target_pid)
        .ok_or_else(|| format!("Process {target_pid} is no longer visible"))?;
    if !is_pid_killable(target.pid, current_pid) || !target.is_killable {
        return Err(format!(
            "Refusing to terminate protected process {target_pid}"
        ));
    }
    if let Some(reason) = critical_process_refusal(
        target.pid,
        &target.name,
        target.normalized_image_path.as_deref(),
        current_pid,
        &system32_dir(),
    ) {
        return Err(reason);
    }

    let children_by_parent = children_by_parent(processes);
    let descendants = descendant_pids(target_pid, &children_by_parent);
    let mut warnings = Vec::new();

    if let Some(workspace_hint) = &target.workspace_hint {
        warnings.push(format!(
            "Target process is associated with workspace {}",
            workspace_hint.label
        ));
    }

    if descendants.iter().any(|descendant_pid| {
        processes
            .iter()
            .any(|process| process.pid == *descendant_pid && process.workspace_hint.is_some())
    }) {
        warnings
            .push("Process tree includes workspace-associated descendant process(es)".to_string());
    }

    if include_tree_requested {
        warnings.push(
            "Tree termination is plan-only; JasonShell will not kill descendant processes by default"
                .to_string(),
        );
        let mut affected_pids = vec![target_pid];
        affected_pids.extend(descendants.iter().copied());
        return Ok(ProcessKillPlan {
            target_pid,
            mode: "tree-plan".to_string(),
            affected_pids,
            descendant_pids: descendants,
            warnings,
            requires_second_confirmation: true,
            can_execute: false,
            creation_time_100ns: target.creation_time_100ns.clone(),
            normalized_image_path: target.normalized_image_path.clone(),
        });
    }

    if !descendants.is_empty() {
        warnings.push(format!(
            "Single-process kill leaves {} descendant process(es) running",
            descendants.len()
        ));
    }

    Ok(ProcessKillPlan {
        target_pid,
        mode: "single".to_string(),
        affected_pids: vec![target_pid],
        descendant_pids: descendants,
        warnings,
        requires_second_confirmation: true,
        can_execute: true,
        creation_time_100ns: target.creation_time_100ns.clone(),
        normalized_image_path: target.normalized_image_path.clone(),
    })
}

fn plan_identity(plan: &ProcessKillPlan) -> Result<ProcessIdentity, String> {
    let creation_time_100ns = plan
        .creation_time_100ns
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "Refusing to terminate process {}; identity-limited process kill is unsupported: missing creation time",
                plan.target_pid
            )
        })?;
    let normalized_image_path = plan
        .normalized_image_path
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            format!(
                "Refusing to terminate process {}; identity-limited process kill is unsupported: missing image path",
                plan.target_pid
            )
        })?;
    Ok(ProcessIdentity {
        creation_time_100ns: creation_time_100ns.to_string(),
        normalized_image_path: normalized_image_path.to_string(),
    })
}

fn execute_kill_after_identity_revalidation<F>(
    pid: u32,
    expected_identity: &ProcessIdentity,
    current_identity: Option<ProcessIdentity>,
    mut terminate: F,
) -> Result<(), String>
where
    F: FnMut() -> Result<(), String>,
{
    let current_identity = current_identity.ok_or_else(|| {
        format!(
            "Refusing to terminate process {pid}; identity-limited query failure before termination"
        )
    })?;
    if &current_identity != expected_identity {
        return Err(format!(
            "Refusing to terminate process {pid}; stale identity before termination"
        ));
    }
    terminate()
}

fn is_access_denied_status(status: u32) -> bool {
    status == 5 || status == 0x8007_0005
}

#[cfg_attr(not(test), allow(dead_code))]
fn validate_kill_guardrail_execution(
    processes: &[ProcessInfo],
    target_pid: u32,
    confirmation: Option<&ProcessKillConfirmation>,
    current_pid: u32,
) -> Result<ProcessKillPlan, String> {
    let confirmation = confirmation.ok_or_else(|| {
        format!("Refusing to terminate process {target_pid} without guardrail confirmation")
    })?;
    if confirmation.mode == "tree-plan" {
        let _ = build_kill_guardrail_plan(processes, target_pid, true, current_pid)?;
        return Err(
            "Refusing to execute tree termination; tree kill is plan-only in JasonShell"
                .to_string(),
        );
    }
    if confirmation.mode != "single" {
        return Err(format!(
            "Refusing to terminate process {target_pid} with unsupported kill mode {}",
            confirmation.mode
        ));
    }

    let plan = build_kill_guardrail_plan(processes, target_pid, false, current_pid)?;
    let expected_identity = plan_identity(&plan)?;
    if !plan.can_execute || !confirmation.can_execute {
        return Err(format!(
            "Refusing to execute guarded kill plan for {target_pid}"
        ));
    }
    if confirmation.confirmed_target_pid != plan.target_pid
        || confirmation.mode != plan.mode
        || confirmation.affected_pids != plan.affected_pids
        || confirmation.descendant_pids != plan.descendant_pids
        || confirmation.requires_second_confirmation != plan.requires_second_confirmation
        || confirmation.acknowledged_warning_count != plan.warnings.len()
    {
        return Err(format!(
            "Refusing to terminate process {target_pid}; guardrail confirmation is stale or incomplete"
        ));
    }
    if confirmation.creation_time_100ns.as_deref()
        != Some(expected_identity.creation_time_100ns.as_str())
        || confirmation.normalized_image_path.as_deref()
            != Some(expected_identity.normalized_image_path.as_str())
    {
        return Err(format!(
            "Refusing to terminate process {target_pid}; stale identity confirmation"
        ));
    }

    Ok(plan)
}

fn children_by_parent(processes: &[ProcessInfo]) -> HashMap<u32, Vec<u32>> {
    let visible_pids = processes
        .iter()
        .map(|process| process.pid)
        .collect::<std::collections::HashSet<_>>();
    let mut children = HashMap::<u32, Vec<u32>>::new();
    for process in processes {
        let Some(parent_pid) = process.parent_pid else {
            continue;
        };
        if visible_pids.contains(&parent_pid) {
            children.entry(parent_pid).or_default().push(process.pid);
        }
    }
    children
}

fn descendant_pids(pid: u32, children_by_parent: &HashMap<u32, Vec<u32>>) -> Vec<u32> {
    let mut descendants = Vec::new();
    let mut stack = children_by_parent.get(&pid).cloned().unwrap_or_default();
    let mut visited = std::collections::HashSet::new();

    while let Some(child_pid) = stack.pop() {
        if !visited.insert(child_pid) {
            continue;
        }
        descendants.push(child_pid);
        if let Some(children) = children_by_parent.get(&child_pid) {
            stack.extend(children.iter().copied());
        }
    }

    descendants.sort_unstable();
    descendants
}

fn workspace_hint_from_metadata(
    executable_path: Option<&str>,
    command_line: Option<&str>,
) -> Option<ProcessWorkspaceHint> {
    let values = [executable_path, command_line];
    if let Ok(current_dir) = std::env::current_dir() {
        let current_path = current_dir.to_string_lossy().to_string();
        let current_normalized = normalize_path_for_match(&current_path);
        if !current_normalized.is_empty()
            && values
                .iter()
                .flatten()
                .any(|value| normalize_path_for_match(value).contains(current_normalized.as_str()))
        {
            let label = current_dir
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("current workspace")
                .to_string();
            return Some(ProcessWorkspaceHint {
                kind: "path-associated".to_string(),
                label,
                path: Some(current_path),
                source: "current-process-directory".to_string(),
            });
        }
    }

    for value in values.iter().flatten() {
        if let Some((label, path)) = dev_workspace_from_text(value) {
            return Some(ProcessWorkspaceHint {
                kind: "path-associated".to_string(),
                label,
                path: Some(path),
                source: "process-path".to_string(),
            });
        }
    }

    let mentions_jasonshell = values
        .iter()
        .flatten()
        .any(|value| value.to_ascii_lowercase().contains("jasonshell"));
    mentions_jasonshell.then(|| ProcessWorkspaceHint {
        kind: "jasonshell-associated".to_string(),
        label: "JasonShell".to_string(),
        path: None,
        source: "process-metadata".to_string(),
    })
}

fn dev_workspace_from_text(value: &str) -> Option<(String, String)> {
    let normalized = normalize_path_for_match(value);
    let marker = "c:\\dev\\";
    let start = normalized.find(marker)?;
    let tail = &normalized[start + marker.len()..];
    let label = tail
        .split(|character: char| character == '\\' || character == '"' || character.is_whitespace())
        .find(|segment| !segment.is_empty())?;
    Some((label.to_string(), format!("C:\\dev\\{label}")))
}

fn normalize_path_for_match(value: &str) -> String {
    let slashed = value.replace('/', "\\");
    let without_verbatim = if slashed.len() >= 8 && slashed[..8].eq_ignore_ascii_case(r"\\?\UNC\") {
        format!(r"\\{}", &slashed[8..])
    } else if slashed.len() >= 4 && slashed[..4].eq_ignore_ascii_case(r"\\?\") {
        slashed[4..].to_string()
    } else {
        slashed
    };
    without_verbatim.to_ascii_lowercase()
}

fn cpu_percent_from_snapshots(
    previous: Option<&ProcessCpuSnapshot>,
    current: &ProcessCpuSnapshot,
    logical_processors: u32,
) -> Option<f64> {
    let previous = previous?;
    let elapsed = current.observed_at.duration_since(previous.observed_at);
    if elapsed.is_zero() || logical_processors == 0 {
        return None;
    }

    let cpu_delta = current
        .cpu_time_ticks
        .saturating_sub(previous.cpu_time_ticks) as f64;
    let wall_ticks = elapsed.as_secs_f64() * 10_000_000.0 * f64::from(logical_processors);
    if wall_ticks <= 0.0 {
        return None;
    }

    Some(((cpu_delta / wall_ticks) * 100.0).clamp(0.0, 100.0))
}

fn memory_percent_from_bytes(
    memory_bytes: Option<u64>,
    total_memory_bytes: Option<u64>,
) -> Option<f64> {
    let memory_bytes = memory_bytes?;
    let total_memory_bytes = total_memory_bytes?;
    if total_memory_bytes == 0 {
        return None;
    }

    Some(((memory_bytes as f64 / total_memory_bytes as f64) * 100.0).clamp(0.0, 100.0))
}

fn retain_process_snapshots(pids: impl Iterator<Item = u32>) {
    let snapshots = PROCESS_CPU_SNAPSHOTS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut snapshots) = snapshots.lock() else {
        return;
    };
    let pids = pids.collect::<std::collections::HashSet<_>>();
    snapshots.retain(|pid, _| pids.contains(pid));
}

fn record_cpu_snapshot(pid: u32, snapshot: ProcessCpuSnapshot) -> Option<f64> {
    let logical_processors = std::thread::available_parallelism()
        .map(|count| count.get() as u32)
        .unwrap_or(1);
    let snapshots = PROCESS_CPU_SNAPSHOTS.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut snapshots) = snapshots.lock() else {
        return None;
    };
    let cpu_percent =
        cpu_percent_from_snapshots(snapshots.get(&pid), &snapshot, logical_processors);
    snapshots.insert(pid, snapshot);
    cpu_percent
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::command_line::{self, CommandLineCache};
    use super::ProcessWorkspaceHint;
    use super::{
        critical_process_refusal, enrich_process_tree, execute_kill_after_identity_revalidation,
        is_access_denied_status, is_pid_killable, normalize_path_for_match, record_cpu_snapshot,
        retain_process_snapshots, workspace_hint_from_metadata, ProcessCpuSnapshot,
        ProcessIdentity, ProcessInfo,
    };
    use crate::icon_store::{IconRef, IconSource, IconStore};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::path::Path;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN,
        TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows::Win32::Networking::WinSock::AF_INET;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
        PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    };
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::{
        GetProcessTimes, IsProcessCritical, OpenProcess, QueryFullProcessImageNameW,
        TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    pub(super) fn list_processes() -> Result<Vec<ProcessInfo>, String> {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
            .map_err(|error| format!("Failed to snapshot processes: {error}"))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut processes = Vec::new();
        let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry).is_ok() };
        let listening_ports = listening_ports_by_pid();
        let gpu_percent = gpu_percent_by_pid();
        let observed_at = Instant::now();
        let total_memory_bytes = total_physical_memory_bytes();

        while has_entry {
            processes.push(process_info_from_entry(
                &entry,
                &listening_ports,
                &gpu_percent,
                observed_at,
                total_memory_bytes,
            ));
            has_entry = unsafe { Process32NextW(snapshot, &mut entry).is_ok() };
        }

        unsafe {
            let _ = CloseHandle(snapshot);
        }

        processes.sort_by(|left, right| {
            left.name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
                .then_with(|| left.pid.cmp(&right.pid))
        });
        enrich_process_tree(&mut processes);
        retain_process_snapshots(processes.iter().map(|process| process.pid));
        evict_dead_command_lines(&processes);
        Ok(processes)
    }

    pub(super) fn kill_process(
        pid: u32,
        expected_identity: &ProcessIdentity,
    ) -> Result<(), String> {
        let process_handle = unsafe {
            OpenProcess(
                PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        }
        .map_err(|error| {
            if is_access_denied_status(error.code().0 as u32) {
                format!("Access denied opening process {pid} for termination/query: {error}")
            } else {
                format!("Failed to open process {pid} for termination/query: {error}")
            }
        })?;
        if is_process_critical_handle(process_handle) {
            unsafe {
                let _ = CloseHandle(process_handle);
            }
            return Err(format!("Refusing to terminate protected process {pid}"));
        }
        let result = kill_process_on_open_handle(pid, process_handle, expected_identity);
        unsafe {
            let _ = CloseHandle(process_handle);
        }
        result
    }

    /// `IsProcessCritical` on an open handle; false when the query fails.
    fn is_process_critical_handle(process_handle: HANDLE) -> bool {
        let mut critical = windows::core::BOOL(0);
        // SAFETY: handle has PROCESS_QUERY_LIMITED_INFORMATION; out-param is local.
        unsafe { IsProcessCritical(process_handle, &mut critical) }.is_ok() && critical.as_bool()
    }

    /// True when the OS marks `pid` critical (terminating it would bugcheck).
    /// False when the process cannot be opened for query.
    #[cfg(test)]
    pub(super) fn is_process_critical(pid: u32) -> bool {
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return false;
        };
        let critical = is_process_critical_handle(handle);
        unsafe {
            let _ = CloseHandle(handle);
        }
        critical
    }

    fn kill_process_on_open_handle(
        pid: u32,
        process_handle: HANDLE,
        expected_identity: &ProcessIdentity,
    ) -> Result<(), String> {
        execute_kill_after_identity_revalidation(
            pid,
            expected_identity,
            process_identity_from_handle(process_handle),
            || {
                unsafe { TerminateProcess(process_handle, 1) }.map_err(|error| {
                    if is_access_denied_status(error.code().0 as u32) {
                        format!("Access denied terminating process {pid}: {error}")
                    } else {
                        format!("Failed to terminate process {pid}: {error}")
                    }
                })
            },
        )
    }

    fn process_identity_from_handle(process_handle: HANDLE) -> Option<ProcessIdentity> {
        Some(ProcessIdentity {
            creation_time_100ns: process_creation_time_100ns(process_handle)?,
            normalized_image_path: normalize_path_for_match(&process_image_path(process_handle)?),
        })
    }

    fn process_info_from_entry(
        entry: &PROCESSENTRY32W,
        listening_ports: &HashMap<u32, Vec<u16>>,
        gpu_percent: &HashMap<u32, f64>,
        observed_at: Instant,
        total_memory_bytes: Option<u64>,
    ) -> ProcessInfo {
        let pid = entry.th32ProcessID;
        // WIN-28: command lines come from ProcessCommandLineInformation, so the query-only right suffices.
        let process_handle =
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok();
        let process_name = wide_c_string(&entry.szExeFile)
            .trim_end_matches(".exe")
            .to_string();
        let cpu_percent = process_cpu_snapshot(process_handle, observed_at)
            .and_then(|snapshot| record_cpu_snapshot(pid, snapshot));
        let memory_bytes = process_handle.and_then(process_memory_bytes);
        let current_pid = std::process::id();
        let executable_path = process_handle.and_then(process_image_path);
        let normalized_image_path = executable_path.as_deref().map(normalize_path_for_match);
        let icon_url = process_icon_url(executable_path.as_deref());
        let creation_key = process_handle.and_then(process_creation_time_100ns);
        let (command_line, workspace_hint) = match process_handle {
            Some(handle) => cached_command_line_fields(
                handle,
                pid,
                creation_key.as_deref(),
                executable_path.as_deref(),
            ),
            None => (
                None,
                workspace_hint_from_metadata(executable_path.as_deref(), None),
            ),
        };
        let process_is_killable = is_pid_killable(pid, current_pid)
            && critical_process_refusal(
                pid,
                &process_name,
                normalized_image_path.as_deref(),
                current_pid,
                &super::system32_dir(),
            )
            .is_none()
            && !process_handle.is_some_and(is_process_critical_handle);
        let process = ProcessInfo {
            pid,
            parent_pid: non_zero_parent_pid(entry.th32ParentProcessID),
            parent_name: None,
            name: if process_name.trim().is_empty() {
                format!("Process {pid}")
            } else {
                process_name
            },
            icon_url,
            executable_path,
            command_line,
            listening_ports: listening_ports.get(&pid).cloned().unwrap_or_default(),
            cpu_percent,
            memory_bytes,
            memory_percent: super::memory_percent_from_bytes(memory_bytes, total_memory_bytes),
            gpu_percent: gpu_percent.get(&pid).copied(),
            thread_count: Some(entry.cntThreads),
            start_time_ms: process_handle.and_then(process_start_time_ms),
            creation_time_100ns: process_handle.and_then(process_creation_time_100ns),
            normalized_image_path,
            child_process_count: 0,
            descendant_process_count: 0,
            workspace_hint,
            status: "running".to_string(),
            is_killable: process_is_killable,
        };

        if let Some(process_handle) = process_handle {
            unsafe {
                let _ = CloseHandle(process_handle);
            }
        }

        process
    }

    fn non_zero_parent_pid(pid: u32) -> Option<u32> {
        (pid != 0).then_some(pid)
    }

    /// Icon URL for a process image through the shared icon store (process namespace).
    /// Repeated executables (30 `chrome.exe`) resolve to one stored icon and one URL.
    fn process_icon_url(executable_path: Option<&str>) -> Option<String> {
        process_icon_url_with_extractor(
            crate::icon_store::global(),
            executable_path,
            resolve_process_icon_png,
        )
    }

    fn process_icon_url_with_extractor<F>(
        store: &IconStore,
        executable_path: Option<&str>,
        extractor: F,
    ) -> Option<String>
    where
        F: FnOnce(&Path) -> Option<Vec<u8>>,
    {
        let executable_path = executable_path?.trim();
        if executable_path.is_empty() {
            return None;
        }
        store
            .resolve(IconSource::Process, executable_path, || {
                extractor(Path::new(executable_path))
            })
            .icon
            .as_ref()
            .map(IconRef::url_string)
    }

    fn resolve_process_icon_png(executable_path: &Path) -> Option<Vec<u8>> {
        crate::task_windows::shell_file_icon_png(executable_path).ok()
    }

    fn gpu_percent_by_pid() -> HashMap<u32, f64> {
        let mut query = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 || query.is_invalid() {
            return HashMap::new();
        }

        let result = collect_gpu_percent_by_pid(query);
        unsafe {
            let _ = PdhCloseQuery(query);
        }
        result
    }

    fn collect_gpu_percent_by_pid(query: PDH_HQUERY) -> HashMap<u32, f64> {
        let counter_path = wide_null(r"\GPU Engine(*)\Utilization Percentage");
        let mut counter = PDH_HCOUNTER::default();
        if unsafe { PdhAddEnglishCounterW(query, PCWSTR(counter_path.as_ptr()), 0, &mut counter) }
            != 0
        {
            return HashMap::new();
        }

        if unsafe { PdhCollectQueryData(query) } != 0 {
            return HashMap::new();
        }
        std::thread::sleep(Duration::from_millis(60));
        if unsafe { PdhCollectQueryData(query) } != 0 {
            return HashMap::new();
        }

        formatted_gpu_counter_array(counter)
    }

    fn formatted_gpu_counter_array(counter: PDH_HCOUNTER) -> HashMap<u32, f64> {
        let mut buffer_size = 0_u32;
        let mut item_count = 0_u32;
        let sizing = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                None,
            )
        };
        if sizing != PDH_MORE_DATA || buffer_size == 0 || item_count == 0 {
            return HashMap::new();
        }

        let mut buffer = vec![0_u8; buffer_size as usize];
        let result = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut buffer_size,
                &mut item_count,
                Some(buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            )
        };
        if result != 0 {
            return HashMap::new();
        }

        let items = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                item_count as usize,
            )
        };
        let mut by_pid = HashMap::<u32, f64>::new();
        for item in items {
            if item.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA {
                continue;
            }
            let instance_name = unsafe { wide_ptr_string(item.szName.0) };
            let Some(pid) = pid_from_gpu_engine_instance(&instance_name) else {
                continue;
            };
            let value = unsafe { item.FmtValue.Anonymous.doubleValue };
            if !value.is_finite() || value <= 0.0 {
                continue;
            }
            by_pid
                .entry(pid)
                .and_modify(|current| *current = (*current + value).clamp(0.0, 100.0))
                .or_insert(value.clamp(0.0, 100.0));
        }
        by_pid
    }

    fn pid_from_gpu_engine_instance(instance_name: &str) -> Option<u32> {
        let lower = instance_name.to_ascii_lowercase();
        let tail = lower.split("pid_").nth(1)?;
        let digits = tail
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect::<String>();
        (!digits.is_empty()).then(|| digits.parse::<u32>().ok())?
    }

    fn listening_ports_by_pid() -> HashMap<u32, Vec<u16>> {
        let mut size = 0_u32;
        unsafe {
            let _ = GetExtendedTcpTable(
                None,
                &mut size,
                false,
                AF_INET.0 as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            );
        }
        if size == 0 {
            return HashMap::new();
        }

        let mut buffer = vec![0_u8; size as usize];
        let result = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast::<c_void>()),
                &mut size,
                false,
                AF_INET.0 as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if result != 0 {
            return HashMap::new();
        }

        let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
        let row_count = unsafe { (*table).dwNumEntries as usize };
        let rows = unsafe {
            std::slice::from_raw_parts(
                (*table).table.as_ptr() as *const MIB_TCPROW_OWNER_PID,
                row_count,
            )
        };
        let mut ports_by_pid = HashMap::<u32, Vec<u16>>::new();
        for row in rows {
            if row.dwState != MIB_TCP_STATE_LISTEN.0 as u32 {
                continue;
            }
            let port = u16::from_be((row.dwLocalPort & 0xffff) as u16);
            if port == 0 {
                continue;
            }
            ports_by_pid.entry(row.dwOwningPid).or_default().push(port);
        }
        for ports in ports_by_pid.values_mut() {
            ports.sort_unstable();
            ports.dedup();
        }
        ports_by_pid
    }

    static COMMAND_LINE_CACHE: OnceLock<Mutex<CommandLineCache<CommandLineFields>>> =
        OnceLock::new();

    fn command_line_cache() -> &'static Mutex<CommandLineCache<CommandLineFields>> {
        COMMAND_LINE_CACHE.get_or_init(|| Mutex::new(CommandLineCache::default()))
    }

    /// Drops cached command lines of processes that are gone (call with the live enumeration).
    fn evict_dead_command_lines(processes: &[ProcessInfo]) {
        let live: std::collections::HashSet<(u32, &str)> = processes
            .iter()
            .filter_map(|p| Some((p.pid, p.creation_time_100ns.as_deref()?)))
            .collect();
        if let Ok(mut cache) = command_line_cache().lock() {
            cache.retain_live(|pid, creation| live.contains(&(pid, creation)));
        }
    }

    /// Fields derived from a process's command line. Only the masked line and the workspace hint are
    /// cached (SEC-10): the raw line stays transient inside `cached_command_line_fields`.
    #[derive(Clone)]
    struct CommandLineFields {
        command_line: String,
        workspace_hint: Option<ProcessWorkspaceHint>,
    }

    /// Cached by `(pid, creation_time)`: a live process's command line never changes. Returns the
    /// masked command line and the workspace hint derived from the raw line.
    fn cached_command_line_fields(
        process_handle: HANDLE,
        pid: u32,
        creation_time: Option<&str>,
        executable_path: Option<&str>,
    ) -> (Option<String>, Option<ProcessWorkspaceHint>) {
        if let Some(creation) = creation_time {
            if let Some(hit) = command_line_cache()
                .lock()
                .ok()
                .and_then(|cache| cache.get(pid, creation))
            {
                return (Some(hit.command_line), hit.workspace_hint);
            }
        }
        let raw_command_line = process_command_line(process_handle);
        // Workspace hints need the raw line; only the masked line leaves this builder.
        let workspace_hint =
            workspace_hint_from_metadata(executable_path, raw_command_line.as_deref());
        let command_line = raw_command_line
            .as_deref()
            .map(crate::diagnostics::mask_command_line);
        if let (Some(creation), Some(masked)) = (creation_time, command_line.as_ref()) {
            if let Ok(mut cache) = command_line_cache().lock() {
                cache.insert(
                    pid,
                    creation,
                    CommandLineFields {
                        command_line: masked.clone(),
                        workspace_hint: workspace_hint.clone(),
                    },
                );
            }
        }
        (command_line, workspace_hint)
    }

    /// `NtQueryInformationProcess(ProcessCommandLineInformation)`: needs only
    /// `PROCESS_QUERY_LIMITED_INFORMATION` (no `PROCESS_VM_READ`, no PEB walk). Size query first
    /// (`STATUS_INFO_LENGTH_MISMATCH`), then a bounded buffer.
    fn process_command_line(process_handle: HANDLE) -> Option<String> {
        const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
        const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005_u32 as i32;
        const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023_u32 as i32;
        let mut needed = 0_u32;
        let status = unsafe {
            NtQueryInformationProcess(
                process_handle,
                ProcessCommandLineInformation,
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if !matches!(
            status.0,
            STATUS_INFO_LENGTH_MISMATCH | STATUS_BUFFER_OVERFLOW | STATUS_BUFFER_TOO_SMALL
        ) || !command_line::reply_size_acceptable(needed as usize)
        {
            return None;
        }
        // u64 storage keeps the UNICODE_STRING header pointer-aligned.
        let mut storage = vec![0_u64; (needed as usize).div_ceil(size_of::<u64>())];
        let capacity = storage.len() * size_of::<u64>();
        let base = storage.as_mut_ptr().cast::<c_void>();
        let mut returned = 0_u32;
        let status = unsafe {
            NtQueryInformationProcess(
                process_handle,
                ProcessCommandLineInformation,
                base,
                capacity as u32,
                &mut returned,
            )
        };
        if status.0 < 0 {
            return None;
        }
        let used = (returned as usize).min(capacity);
        // SAFETY: `storage` owns `capacity` initialised bytes; `used <= capacity`.
        let bytes = unsafe { std::slice::from_raw_parts(base.cast::<u8>(), used) };
        command_line::parse_command_line_reply(bytes, base as usize)
    }

    fn process_cpu_snapshot(
        process_handle: Option<HANDLE>,
        observed_at: Instant,
    ) -> Option<ProcessCpuSnapshot> {
        let process_handle = process_handle?;
        let mut creation_time = FILETIME::default();
        let mut exit_time = FILETIME::default();
        let mut kernel_time = FILETIME::default();
        let mut user_time = FILETIME::default();
        unsafe {
            GetProcessTimes(
                process_handle,
                &mut creation_time,
                &mut exit_time,
                &mut kernel_time,
                &mut user_time,
            )
            .ok()?;
        }
        Some(ProcessCpuSnapshot {
            observed_at,
            cpu_time_ticks: filetime_ticks(kernel_time) + filetime_ticks(user_time),
        })
    }

    fn process_start_time_ms(process_handle: HANDLE) -> Option<u64> {
        let mut creation_time = FILETIME::default();
        let mut exit_time = FILETIME::default();
        let mut kernel_time = FILETIME::default();
        let mut user_time = FILETIME::default();
        unsafe {
            GetProcessTimes(
                process_handle,
                &mut creation_time,
                &mut exit_time,
                &mut kernel_time,
                &mut user_time,
            )
            .ok()?;
        }
        filetime_to_unix_ms(creation_time)
    }

    fn process_creation_time_100ns(process_handle: HANDLE) -> Option<String> {
        let mut creation_time = FILETIME::default();
        let mut exit_time = FILETIME::default();
        let mut kernel_time = FILETIME::default();
        let mut user_time = FILETIME::default();
        unsafe {
            GetProcessTimes(
                process_handle,
                &mut creation_time,
                &mut exit_time,
                &mut kernel_time,
                &mut user_time,
            )
            .ok()?;
        }
        Some(filetime_ticks(creation_time).to_string())
    }

    fn process_memory_bytes(process_handle: HANDLE) -> Option<u64> {
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { zeroed() };
        counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if !unsafe {
            K32GetProcessMemoryInfo(
                process_handle,
                &mut counters,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        }
        .as_bool()
        {
            return None;
        }
        Some(counters.WorkingSetSize as u64)
    }

    fn total_physical_memory_bytes() -> Option<u64> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe { GlobalMemoryStatusEx(&mut status).ok()? };
        (status.ullTotalPhys > 0).then_some(status.ullTotalPhys)
    }

    fn process_image_path(process_handle: HANDLE) -> Option<String> {
        let mut buffer = vec![0_u16; 1024];
        let mut size = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                process_handle,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
            .ok()?;
        }
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }

    fn wide_c_string(buffer: &[u16]) -> String {
        let length = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..length])
    }

    fn wide_null(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_ptr_string(value: *const u16) -> String {
        if value.is_null() {
            return String::new();
        }
        let mut length = 0_usize;
        while unsafe { *value.add(length) } != 0 {
            length += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(value, length) }.as_ref())
    }

    fn filetime_ticks(filetime: FILETIME) -> u64 {
        ((filetime.dwHighDateTime as u64) << 32) | filetime.dwLowDateTime as u64
    }

    fn filetime_to_unix_ms(filetime: FILETIME) -> Option<u64> {
        const UNIX_EPOCH_FILETIME_TICKS: u64 = 116_444_736_000_000_000;
        let ticks = filetime_ticks(filetime);
        ticks
            .checked_sub(UNIX_EPOCH_FILETIME_TICKS)
            .map(|unix_ticks| unix_ticks / 10_000)
    }

    #[cfg(test)]
    mod command_line_native_tests {
        use super::*;

        fn own_handle() -> HANDLE {
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, std::process::id()) }
                .expect("open own process")
        }

        #[test]
        fn real_nt_query_returns_own_command_line_with_exe_name() {
            let handle = own_handle();
            let line = process_command_line(handle).expect("class 60 command line");
            unsafe {
                let _ = CloseHandle(handle);
            }
            let exe = std::env::current_exe().unwrap();
            let name = exe.file_name().unwrap().to_string_lossy().to_lowercase();
            let stem = name.trim_end_matches(".exe");
            assert!(line.to_lowercase().contains(stem), "{line} lacks {stem}");
        }

        #[test]
        fn fields_are_cached_masked_and_stable() {
            let handle = own_handle();
            let creation = process_creation_time_100ns(handle).expect("creation time");
            let pid = std::process::id();
            let first = cached_command_line_fields(handle, pid, Some(&creation), None);
            let cached = command_line_cache()
                .lock()
                .unwrap()
                .get(pid, &creation)
                .expect("entry cached after first read");
            let second = cached_command_line_fields(handle, pid, Some(&creation), None);
            unsafe {
                let _ = CloseHandle(handle);
            }
            assert_eq!(first.0, second.0);
            assert_eq!(first.0.as_deref(), Some(cached.command_line.as_str()));
            // Cache holds exactly what leaves the builder (already masked).
            assert_eq!(
                first
                    .0
                    .as_deref()
                    .map(crate::diagnostics::mask_command_line),
                first.0
            );
        }
    }

    #[cfg(test)]
    mod icon_cache_tests {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Arc};
        use std::thread;

        #[test]
        fn process_icon_cache_hit_is_reused_without_extraction() {
            let store = IconStore::new(1024 * 1024);
            let calls = AtomicUsize::new(0);

            let first = process_icon_url_with_extractor(&store, Some("C:\\Tools\\app.exe"), |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Some(vec![0x89, b'P', 1])
            });
            let second =
                process_icon_url_with_extractor(&store, Some("C:\\Tools\\app.exe"), |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Some(vec![0x89, b'P', 2])
                });

            let first = first.expect("icon url");
            assert!(first.starts_with(crate::icon_store::ICON_ORIGIN));
            assert_eq!(second.as_deref(), Some(first.as_str()));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }

        #[test]
        fn many_processes_of_one_image_share_one_icon_url_and_one_extraction() {
            let store = IconStore::new(1024 * 1024);
            let calls = AtomicUsize::new(0);
            // Different executables with identical icon bytes dedupe to one blob and one URL.
            let urls: Vec<_> = (0..40)
                .map(|index| {
                    process_icon_url_with_extractor(
                        &store,
                        Some(&format!("C:\\Apps\\app{index}.exe")),
                        |_| {
                            calls.fetch_add(1, Ordering::SeqCst);
                            Some(vec![0x89, b'P', 9, 9])
                        },
                    )
                })
                .collect();
            assert!(urls.iter().all(|url| url == &urls[0]));
            assert_eq!(calls.load(Ordering::SeqCst), 40);
            assert_eq!(store.blob_count(), 1);
            // More distinct executables than the old 128-entry cache held: all still hit.
            let again = process_icon_url_with_extractor(&store, Some("C:\\Apps\\app0.exe"), |_| {
                panic!("working set must stay cached")
            });
            assert_eq!(again, urls[0]);
        }

        #[test]
        fn process_icon_cache_hit_is_available_while_miss_extracts() {
            let store = Arc::new(IconStore::new(1024 * 1024));
            let cached_url =
                process_icon_url_with_extractor(&store, Some("C:\\Tools\\cached.exe"), |_| {
                    Some(vec![0x89, b'P', 7])
                });
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let slow_store = Arc::clone(&store);

            let slow_miss = thread::spawn(move || {
                process_icon_url_with_extractor(&slow_store, Some("C:\\Tools\\slow.exe"), |_| {
                    started_tx.send(()).unwrap();
                    release_rx
                        .recv_timeout(Duration::from_secs(2))
                        .expect("test should release slow icon extraction");
                    Some(vec![0x89, b'P', 8])
                })
            });

            started_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("slow icon extraction should start");
            let started_at = Instant::now();
            let cached =
                process_icon_url_with_extractor(&store, Some("C:\\Tools\\cached.exe"), |_| {
                    panic!("cache hit must not invoke shell extraction")
                });

            assert_eq!(cached, cached_url);
            assert!(
                started_at.elapsed() < Duration::from_millis(200),
                "cache hit waited behind slow miss for {:?}",
                started_at.elapsed()
            );
            release_tx.send(()).unwrap();
            let slow_url = slow_miss.join().unwrap().expect("slow icon url");
            assert!(slow_url.starts_with(crate::icon_store::ICON_ORIGIN));
            assert_ne!(Some(slow_url), cached_url);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_kill_guardrail_plan, cpu_percent_from_snapshots, dev_workspace_from_text,
        enrich_process_tree, execute_kill_after_identity_revalidation, is_access_denied_status,
        is_pid_killable, memory_percent_from_bytes, normalize_path_for_match,
        validate_kill_guardrail_execution, workspace_hint_from_metadata, ProcessCpuSnapshot,
        ProcessIdentity, ProcessInfo, ProcessKillConfirmation, ProcessWorkspaceHint,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn refuses_to_kill_system_or_current_process() {
        assert!(!is_pid_killable(0, 42));
        assert!(!is_pid_killable(42, 42));
        assert!(is_pid_killable(43, 42));
    }

    #[test]
    fn computes_cpu_percent_from_elapsed_process_ticks() {
        let now = Instant::now();
        let previous = ProcessCpuSnapshot {
            observed_at: now,
            cpu_time_ticks: 1_000_000,
        };
        let current = ProcessCpuSnapshot {
            observed_at: now + Duration::from_secs(1),
            cpu_time_ticks: 6_000_000,
        };

        let percent = cpu_percent_from_snapshots(Some(&previous), &current, 4)
            .expect("cpu percentage should be computed");

        assert_eq!(percent, 12.5);
    }

    #[test]
    fn computes_memory_percent_from_total_memory() {
        let percent = memory_percent_from_bytes(Some(512), Some(2048))
            .expect("memory percentage should be computed");
        assert_eq!(percent, 25.0);
        assert_eq!(memory_percent_from_bytes(Some(512), Some(0)), None);
        assert_eq!(memory_percent_from_bytes(None, Some(2048)), None);
    }

    #[test]
    fn enriches_parent_and_descendant_process_context() {
        let mut processes = vec![
            process(100, None, "Terminal", true),
            process(110, Some(100), "pwsh", true),
            process(120, Some(110), "node", true),
            process(200, Some(999), "orphan", true),
        ];

        enrich_process_tree(&mut processes);

        assert_eq!(processes[0].child_process_count, 1);
        assert_eq!(processes[0].descendant_process_count, 2);
        assert_eq!(processes[1].parent_name.as_deref(), Some("Terminal"));
        assert_eq!(processes[1].descendant_process_count, 1);
        assert_eq!(processes[3].parent_name, None);
    }

    #[test]
    fn kill_guardrail_plan_keeps_tree_termination_non_executing() {
        let mut processes = vec![
            process(100, None, "Terminal", true),
            process(110, Some(100), "pwsh", true),
            process(120, Some(110), "node", true),
        ];
        enrich_process_tree(&mut processes);

        let single =
            build_kill_guardrail_plan(&processes, 100, false, 999).expect("single plan is valid");
        assert_eq!(single.mode, "single");
        assert_eq!(single.affected_pids, vec![100]);
        assert_eq!(single.descendant_pids, vec![110, 120]);
        assert!(single.can_execute);
        assert!(single.requires_second_confirmation);

        let tree =
            build_kill_guardrail_plan(&processes, 100, true, 999).expect("tree plan is valid");
        assert_eq!(tree.mode, "tree-plan");
        assert_eq!(tree.affected_pids, vec![100, 110, 120]);
        assert!(!tree.can_execute);
        assert!(tree
            .warnings
            .iter()
            .any(|warning| warning.contains("will not kill descendant processes by default")));
    }

    #[test]
    fn kill_guardrail_plan_refuses_protected_processes() {
        let processes = vec![process(100, None, "JasonShell", false)];

        let error = build_kill_guardrail_plan(&processes, 100, false, 999)
            .expect_err("protected process should be rejected");

        assert!(error.contains("protected process 100"));
    }

    #[test]
    fn kill_guardrail_execution_requires_explicit_confirmation() {
        let processes = vec![process(100, None, "node", true)];

        let error = validate_kill_guardrail_execution(&processes, 100, None, 999)
            .expect_err("direct kill without confirmation should be rejected");

        assert!(error.contains("without guardrail confirmation"));
    }

    #[test]
    fn kill_guardrail_execution_refuses_current_pid_even_with_confirmation() {
        let processes = vec![process(100, None, "JasonShell", true)];
        let confirmation = single_confirmation(100, &[], 0);

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 100)
            .expect_err("current process kill should be rejected");

        assert!(error.contains("protected process 100"));
    }

    #[test]
    fn kill_guardrail_execution_rejects_stale_descendant_confirmation() {
        let mut processes = vec![
            process(100, None, "Terminal", true),
            process(110, Some(100), "pwsh", true),
            process(120, Some(110), "node", true),
        ];
        enrich_process_tree(&mut processes);
        let confirmation = single_confirmation(100, &[], 1);

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("stale descendant plan should be rejected");

        assert!(error.contains("stale or incomplete"));
    }

    #[test]
    fn kill_guardrail_execution_rejects_tree_plan_execution() {
        let mut processes = vec![
            process(100, None, "Terminal", true),
            process(110, Some(100), "pwsh", true),
        ];
        enrich_process_tree(&mut processes);
        let mut confirmation = single_confirmation(100, &[110], 2);
        confirmation.mode = "tree-plan".to_string();
        confirmation.affected_pids = vec![100, 110];
        confirmation.can_execute = false;

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("tree kill should remain plan-only");

        assert!(error.contains("tree kill is plan-only"));
    }

    #[test]
    fn kill_guardrail_execution_accepts_fresh_single_confirmation() {
        let mut processes = vec![
            process(100, None, "Terminal", true),
            process(110, Some(100), "pwsh", true),
        ];
        enrich_process_tree(&mut processes);
        let confirmation = single_confirmation(100, &[110], 1);

        let plan = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect("fresh single-process confirmation should be executable");

        assert_eq!(plan.mode, "single");
        assert_eq!(plan.descendant_pids, vec![110]);
    }

    #[test]
    fn kill_guardrail_rejects_confirmation_with_stale_creation_time() {
        let mut processes = vec![process(100, None, "node", true)];
        processes[0].creation_time_100ns = Some("1337".to_string());
        processes[0].normalized_image_path = Some("c:\\tools\\node.exe".to_string());
        let mut confirmation = single_confirmation(100, &[], 0);
        confirmation.creation_time_100ns = Some("7331".to_string());
        confirmation.normalized_image_path = Some("c:\\tools\\node.exe".to_string());

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("stale creation time should fail closed");

        assert!(error.contains("stale identity"));
    }

    #[test]
    fn kill_guardrail_rejects_confirmation_with_stale_image_path() {
        let mut processes = vec![process(100, None, "node", true)];
        processes[0].creation_time_100ns = Some("1337".to_string());
        processes[0].normalized_image_path = Some("c:\\tools\\node.exe".to_string());
        let mut confirmation = single_confirmation(100, &[], 0);
        confirmation.creation_time_100ns = Some("1337".to_string());
        confirmation.normalized_image_path = Some("c:\\evil\\node.exe".to_string());

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("stale image path should fail closed");

        assert!(error.contains("stale identity"));
    }

    #[test]
    fn identity_limited_process_kill_fails_closed_without_explicit_policy() {
        let mut processes = vec![process(100, None, "node", true)];
        processes[0].creation_time_100ns = None;
        processes[0].normalized_image_path = None;
        let mut confirmation = single_confirmation(100, &[], 0);
        confirmation.creation_time_100ns = None;
        confirmation.normalized_image_path = None;

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("missing identity should fail closed");

        assert!(error.contains("identity-limited"));
    }

    #[test]
    fn fake_kill_revalidation_identity_mismatch_does_not_call_terminate() {
        let expected = ProcessIdentity {
            creation_time_100ns: "1337".to_string(),
            normalized_image_path: "c:\\tools\\node.exe".to_string(),
        };
        let changed = ProcessIdentity {
            creation_time_100ns: "7331".to_string(),
            normalized_image_path: "c:\\tools\\node.exe".to_string(),
        };
        let mut terminate_called = false;

        let error = execute_kill_after_identity_revalidation(100, &expected, Some(changed), || {
            terminate_called = true;
            Ok(())
        })
        .expect_err("changed identity should reject before terminate");

        assert!(error.contains("stale identity"));
        assert!(!terminate_called);
    }

    #[test]
    fn fake_kill_revalidation_query_failure_does_not_call_terminate() {
        let expected = ProcessIdentity {
            creation_time_100ns: "1337".to_string(),
            normalized_image_path: "c:\\tools\\node.exe".to_string(),
        };
        let mut terminate_calls = 0;

        let error = execute_kill_after_identity_revalidation(100, &expected, None, || {
            terminate_calls += 1;
            Ok(())
        })
        .expect_err("query failure should reject before terminate");

        assert!(error.contains("identity-limited query failure"));
        assert_eq!(terminate_calls, 0);
    }

    #[test]
    fn fake_kill_revalidation_match_calls_terminate_once() {
        let expected = ProcessIdentity {
            creation_time_100ns: "1337".to_string(),
            normalized_image_path: "c:\\tools\\node.exe".to_string(),
        };
        let mut terminate_calls = 0;

        execute_kill_after_identity_revalidation(100, &expected, Some(expected.clone()), || {
            terminate_calls += 1;
            Ok(())
        })
        .expect("matching identity should terminate");

        assert_eq!(terminate_calls, 1);
    }

    #[test]
    fn access_denied_status_matches_raw_and_hresult_only() {
        assert!(is_access_denied_status(5));
        assert!(is_access_denied_status(0x8007_0005));
        assert!(!is_access_denied_status(2));
        assert!(!is_access_denied_status(0x8007_0002));
    }

    #[test]
    fn path_match_normalization_strips_verbatim_prefixes_slashes_and_case() {
        assert_eq!(
            normalize_path_for_match(r"\\?\C:/Dev/JasonShell/bin.EXE"),
            r"c:\dev\jasonshell\bin.exe"
        );
        assert_eq!(
            normalize_path_for_match(r"\\?\UNC/Server/Share/Tool.EXE"),
            r"\\server\share\tool.exe"
        );
        assert_eq!(
            normalize_path_for_match(r"C:/Dev/JasonShell/bin.EXE"),
            r"c:\dev\jasonshell\bin.exe"
        );
    }

    #[test]
    fn kill_guardrail_execution_requires_workspace_warning_acknowledgement() {
        let mut processes = vec![process(100, None, "node", true)];
        processes[0].workspace_hint = Some(ProcessWorkspaceHint {
            kind: "path-associated".to_string(),
            label: "jasonshell".to_string(),
            path: Some("C:\\dev\\jasonshell".to_string()),
            source: "process-path".to_string(),
        });
        let confirmation = single_confirmation(100, &[], 0);

        let error = validate_kill_guardrail_execution(&processes, 100, Some(&confirmation), 999)
            .expect_err("workspace-associated process requires warning acknowledgement");

        assert!(error.contains("stale or incomplete"));
    }

    #[test]
    fn workspace_hints_use_current_or_dev_paths_without_workspace_crud() {
        let hint = workspace_hint_from_metadata(
            Some("C:\\tools\\node.exe"),
            Some("node C:\\dev\\jasonshell\\server.js"),
        )
        .expect("dev path should produce a hint");

        assert_eq!(hint.kind, "path-associated");
        assert_eq!(hint.label, "jasonshell");
        assert_eq!(hint.path.as_deref(), Some("C:\\dev\\jasonshell"));
        assert_eq!(
            dev_workspace_from_text("\"C:/dev/example-app/package.json\"")
                .unwrap()
                .0,
            "example-app"
        );
    }

    fn process(pid: u32, parent_pid: Option<u32>, name: &str, is_killable: bool) -> ProcessInfo {
        ProcessInfo {
            pid,
            parent_pid,
            parent_name: None,
            name: name.to_string(),
            icon_url: None,
            executable_path: None,
            command_line: None,
            listening_ports: Vec::new(),
            cpu_percent: None,
            memory_bytes: None,
            memory_percent: None,
            gpu_percent: None,
            thread_count: None,
            start_time_ms: None,
            creation_time_100ns: Some("1337".to_string()),
            normalized_image_path: Some("c:\\tools\\process.exe".to_string()),
            child_process_count: 0,
            descendant_process_count: 0,
            workspace_hint: None,
            status: "running".to_string(),
            is_killable,
        }
    }

    fn single_confirmation(
        target_pid: u32,
        descendant_pids: &[u32],
        acknowledged_warning_count: usize,
    ) -> ProcessKillConfirmation {
        ProcessKillConfirmation {
            confirmed_target_pid: target_pid,
            mode: "single".to_string(),
            affected_pids: vec![target_pid],
            descendant_pids: descendant_pids.to_vec(),
            acknowledged_warning_count,
            requires_second_confirmation: true,
            can_execute: true,
            creation_time_100ns: Some("1337".to_string()),
            normalized_image_path: Some("c:\\tools\\process.exe".to_string()),
        }
    }
}

#[cfg(test)]
mod security_seam_tests;
#[cfg(test)]
mod security_tests;
#[cfg(all(test, target_os = "windows"))]
mod speed_tests;
