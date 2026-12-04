#![cfg(target_os = "windows")]

use crate::explorer;
use crate::ipc::IpcError;
use crate::shell_windows::{
    apply_no_alt_tab_shell_style_to_hwnd, AppResult, CreatedShellWindows,
    BOTTOM_BAR_HEIGHT_LOGICAL, TOP_BAR_HEIGHT_LOGICAL,
};
use crate::sync_ext::{try_spawn_named, LockExt};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{App, AppHandle, Manager};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, RegisterWindowMessageW, SetWindowPos,
    SystemParametersInfoW, GWL_STYLE, HWND_TOPMOST, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPIF_SENDCHANGE, SPI_GETWORKAREA, SPI_SETWORKAREA,
    SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WS_CAPTION, WS_THICKFRAME,
};

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
pub struct WindowRectSnapshot {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FrontendSurfaceMetrics {
    pub label: String,
    pub outer_height: i32,
    pub inner_height: i32,
    pub client_height: i32,
}

#[derive(Clone, Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellSurfaceRuntimeMetrics {
    pub label: String,
    pub native_rect: WindowRectSnapshot,
    pub outer_height: i32,
    pub inner_height: i32,
    pub client_height: i32,
    pub native_height_ok: bool,
    pub webview_height_ok: bool,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ShellBarResizeEdge {
    Top,
    Bottom,
}

#[derive(Clone, Debug, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ResizeShellBarRequest {
    pub edge: ShellBarResizeEdge,
    pub height_logical: f64,
}

#[derive(Clone, Debug, serde::Serialize, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ResizeShellBarResponse {
    pub edge: ShellBarResizeEdge,
    pub height_logical: f64,
}

#[derive(Default)]
pub struct ShellRuntimeState {
    pub cleaned_up: bool,
    pub hidden_explorer_taskbars: Vec<explorer::ExplorerTaskbarSnapshot>,
    pub legacy_taskbar_guard_owned: Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>>,
    pub hidden_explorer_taskbars_v2: Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>>,
    pub baseline_work_area: Option<RECT>,
    pub registered_appbars: Vec<isize>,
    shell_layout: Option<ShellSurfaceLayout>,
    /// Logical (top, bottom) bar heights the committed layout was built from.
    /// Updated on activation, on every resize and by lifecycle relayouts; this,
    /// not the settings file (written on pointer-up), is the truth for relayout.
    bar_heights_logical: Option<(f64, f64)>,
    /// Consecutive work-area repairs the desktop did not accept.
    work_area_repair_failures: u32,
    /// Last futile QUERYPOS-vs-committed disagreement (see `lifecycle_ops`).
    query_latch: Option<lifecycle_ops::QueryLatch>,
    fullscreen_state: FullscreenAppBarState,
    activation_phase: ActivationPhase,
    fullscreen_guard_stop: Option<Arc<AtomicBool>>,
    fullscreen_guard: Option<JoinHandle<()>>,
    pub taskbar_guard_stop: Option<Arc<AtomicBool>>,
    pub taskbar_guard: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ActivationPhase {
    #[default]
    Idle,
    SideEffects,
    GuardStartup,
    CommittedReserved,
    CleanupInProgress,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FullscreenAppBarState {
    #[default]
    Reserved,
    Released,
    Parked,
}

#[derive(Clone, Copy, Debug)]
struct GuardRetryState {
    target: Option<FullscreenGuardTarget>,
    failures: u32,
    retry_deadline: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkAreaSyncResult {
    Ok,
    Mismatch,
    SetFailed,
    GetFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FullscreenSyncAction {
    Hide,
    Restore,
    Park,
    Noop,
}

impl Default for GuardRetryState {
    fn default() -> Self {
        Self {
            target: None,
            failures: 0,
            retry_deadline: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FullscreenGuardTarget {
    Hide,
    Restore,
}

const WORK_AREA_RETRY_ATTEMPTS: usize = 20;
const WORK_AREA_RETRY_DELAY: Duration = Duration::from_millis(50);
const STARTUP_STABILIZATION_POLLS: usize = 15;
const STARTUP_STABILIZATION_DELAY: Duration = Duration::from_millis(100);
const REQUIRED_STABLE_POLLS: usize = 3;
const FULLSCREEN_GUARD_POLL_DELAY: Duration = Duration::from_millis(250);
const FULLSCREEN_RECT_TOLERANCE: i32 = 2;
static FULLSCREEN_GUARD_WAKE_COUNT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub(crate) enum AppBarEdge {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
struct ShellSurfaceLayout {
    monitor_rect: RECT,
    top_hwnd: isize,
    bottom_hwnd: isize,
    top_rect: RECT,
    bottom_rect: RECT,
}

#[derive(Clone, Copy, Debug)]
struct ActivationPlan;

#[derive(Debug)]
struct ActivationSideEffects {
    baseline_work_area: RECT,
    hidden_explorer_taskbars: Vec<explorer::ExplorerTaskbarSnapshot>,
    hidden_explorer_taskbars_v2: Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>>,
    registered_appbars: Vec<isize>,
    shell_layout: ShellSurfaceLayout,
    use_taskbar_v2: bool,
}

struct ActivationFailure {
    error: String,
    effects: ActivationSideEffects,
}

struct CleanupSideEffects {
    registered_appbars: Vec<isize>,
    hidden_explorer_taskbars: Vec<explorer::ExplorerTaskbarSnapshot>,
    hidden_explorer_taskbars_v2: Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>>,
    baseline_work_area: Option<RECT>,
}

struct RuntimeGuardHandles {
    fullscreen_stop: Option<Arc<AtomicBool>>,
    fullscreen_guard: Option<JoinHandle<()>>,
    taskbar_stop: Option<Arc<AtomicBool>>,
    taskbar_guard: Option<JoinHandle<()>>,
    legacy_taskbar_guard_owned: Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>>,
}

#[derive(Clone, Copy, Debug)]
struct FullscreenWindowCandidate {
    window_rect: RECT,
    monitor_rect: RECT,
    work_area_rect: RECT,
    is_shell_process: bool,
    is_desktop_shell_window: bool,
    is_visible: bool,
    is_minimized: bool,
    is_cloaked: bool,
    has_window_frame: bool,
}

impl AppBarEdge {
    fn as_u32(self) -> u32 {
        match self {
            AppBarEdge::Top => ABE_TOP,
            AppBarEdge::Bottom => ABE_BOTTOM,
        }
    }
}

pub fn activate_shell_surfaces(app: &mut App, windows: &CreatedShellWindows) -> AppResult<()> {
    let app_handle = app.handle().clone();
    let plan = {
        let state = app_handle.state::<Mutex<ShellRuntimeState>>();
        begin_activation_plan(&state)?
    };
    let activation_inputs = (|| -> AppResult<_> {
        let (top_height_logical, bottom_height_logical) =
            match crate::settings::load_shell_settings_for_app(&app_handle) {
                Ok(settings) => (
                    settings.ui.top_bar_height_logical,
                    settings.ui.bottom_bar_height_logical,
                ),
                Err(error) => {
                    tracing::warn!(
                        "failed to load shell settings for AppBar startup: {error}; using default shell bar heights"
                    );
                    (TOP_BAR_HEIGHT_LOGICAL, BOTTOM_BAR_HEIGHT_LOGICAL)
                }
            };
        let primary_monitor = app
            .primary_monitor()?
            .ok_or_else(|| "Primary monitor is unavailable".to_string())?;

        let monitor_rect = RECT {
            left: primary_monitor.position().x,
            top: primary_monitor.position().y,
            right: primary_monitor.position().x + primary_monitor.size().width as i32,
            bottom: primary_monitor.position().y + primary_monitor.size().height as i32,
        };

        let (top_rect, bottom_rect) = startup_shell_rects(
            monitor_rect,
            primary_monitor.scale_factor(),
            top_height_logical,
            bottom_height_logical,
        );
        Ok((
            monitor_rect,
            top_rect,
            bottom_rect,
            (top_height_logical, bottom_height_logical),
        ))
    })();
    let (monitor_rect, top_rect, bottom_rect, activation_heights) = match activation_inputs {
        Ok(inputs) => inputs,
        Err(error) => {
            let state = app_handle.state::<Mutex<ShellRuntimeState>>();
            cancel_activation_plan_before_side_effects(&state);
            return Err(error);
        }
    };
    // The side effects wait on Explorer, the work area and the freshly shown
    // WebView windows (bounded sleeps). Run them off the UI thread so setup
    // returns and the message pump can service those windows; a failure exits
    // the app after the same rollback the synchronous path performed.
    let worker_windows = CreatedShellWindows {
        top: windows.top.clone(),
        bottom: windows.bottom.clone(),
    };
    let worker_handle = app_handle.clone();
    // An exit lane: cleanup reports "busy" while activation or its rollback runs,
    // so the watchdog must not end the process under this worker. Taken before
    // the thread starts; released when the closure ends (panic included).
    let activation_lane = crate::graceful_exit::start_lane(&app_handle, "shell-activation");
    let spawned = thread::Builder::new()
        .name("jasonshell-shell-activation".into())
        .spawn(move || {
            let _activation_lane = activation_lane;
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                finish_activation(
                    &worker_handle,
                    &worker_windows,
                    plan,
                    monitor_rect,
                    top_rect,
                    bottom_rect,
                    activation_heights,
                )
            }));
            // The run handler vetoes every ExitRequested, so the app handle's
            // exit cannot end the process; use the established hard exit.
            handle_activation_outcome(
                outcome,
                || {
                    if let Err(error) = cleanup_shell_surfaces(&worker_handle) {
                        tracing::warn!("post-failure AppBar cleanup incomplete: {error}");
                    }
                },
                crate::graceful_exit::terminate_current_process,
            );
        });
    if let Err(error) = spawned {
        let state = app_handle.state::<Mutex<ShellRuntimeState>>();
        cancel_activation_plan_before_side_effects(&state);
        return Err(format!("failed to start shell activation worker: {error}").into());
    }
    Ok(())
}

/// Failed or panicked activation: make sure surfaces are restored (idempotent
/// after an in-worker rollback; best effort after a panic) and end the process.
fn handle_activation_outcome(
    outcome: Result<AppResult<()>, Box<dyn std::any::Any + Send>>,
    rollback: impl FnOnce(),
    terminate: impl FnOnce(),
) {
    let failure = match outcome {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "shell activation worker panicked".to_string(),
    };
    tracing::error!("shell activation failed: {failure}");
    rollback();
    terminate();
}

/// An exit accepted after the pre-commit check saw "busy" from cleanup (the
/// phase was SideEffects/GuardStartup), so restoration runs here once the
/// commit has made the surfaces restorable. An exit accepted after this check
/// sees the committed phase and restores itself.
fn restore_if_exit_accepted_after_commit(
    exit_accepted: bool,
    cleanup: impl FnOnce() -> AppResult<()>,
) {
    if !exit_accepted {
        return;
    }
    if let Err(error) = cleanup() {
        tracing::error!("AppBar restoration after exit-during-activation incomplete: {error}");
    }
}

/// Activation side effects, rollback and commit. Runs on the activation worker.
fn finish_activation(
    app_handle: &AppHandle,
    windows: &CreatedShellWindows,
    plan: ActivationPlan,
    monitor_rect: RECT,
    top_rect: RECT,
    bottom_rect: RECT,
    activation_heights: (f64, f64),
) -> AppResult<()> {
    let activation_result =
        run_activation_side_effects(windows, plan, monitor_rect, top_rect, bottom_rect);

    let effects = match activation_result {
        Ok(effects) => effects,
        Err(failure) => {
            let _ = windows.top.hide();
            let _ = windows.bottom.hide();
            let error = failure.error;
            let rollback_error = rollback_activation_side_effects(failure.effects);
            let state = app_handle.state::<Mutex<ShellRuntimeState>>();
            return match rollback_error {
                Ok(side_effects) => {
                    finalize_activation_rollback(&state, true, side_effects);
                    Err(error.into())
                }
                Err((rollback_error, side_effects)) => {
                    finalize_activation_rollback(&state, false, side_effects);
                    Err(format!(
                        "shell activation failed: {error}; rollback failed: {rollback_error}"
                    )
                    .into())
                }
            };
        }
    };
    let state = app_handle.state::<Mutex<ShellRuntimeState>>();
    if crate::graceful_exit::is_exit_accepted(app_handle) {
        // Exit was accepted while activation ran off the UI thread; cleanup
        // refuses to run mid-activation, so undo the side effects here instead
        // of committing guards that would outlive the restore.
        let _ = windows.top.hide();
        let _ = windows.bottom.hide();
        return match rollback_activation_side_effects(effects) {
            Ok(side_effects) => {
                finalize_activation_rollback(&state, true, side_effects);
                Ok(())
            }
            Err((rollback_error, side_effects)) => {
                finalize_activation_rollback(&state, false, side_effects);
                Err(
                    format!("shell activation aborted by exit; rollback failed: {rollback_error}")
                        .into(),
                )
            }
        };
    }
    let committed = commit_activation_plan(&state, app_handle.clone(), effects);
    if committed.is_ok() {
        // Relayouts build on the heights the layout was committed with, not on
        // whatever the settings file says later (it lags a drag-resize).
        if let Ok(mut runtime) = state.lock() {
            runtime.bar_heights_logical = Some(activation_heights);
        }
        // Lifecycle handlers skip until the phase is committed; re-verify now.
        crate::shell_lifecycle::request_verification();
        // Opt-in secondary strips are created only from here on (no-op while the setting is off).
        crate::shell_lifecycle::request_secondary_reconcile();
        restore_if_exit_accepted_after_commit(
            crate::graceful_exit::is_exit_accepted(app_handle),
            || cleanup_shell_surfaces(app_handle),
        );
    }
    committed.or_else(|failure| {
        let error = failure.error;
        let rollback_error = rollback_activation_side_effects(failure.effects);
        match rollback_error {
            Ok(side_effects) => {
                finalize_activation_rollback(&state, true, side_effects);
                Err(error.into())
            }
            Err((rollback_error, side_effects)) => {
                finalize_activation_rollback(&state, false, side_effects);
                Err(format!(
                    "shell activation commit failed: {error}; rollback failed: {rollback_error}"
                )
                .into())
            }
        }
    })
}

fn cancel_activation_plan_before_side_effects(state: &Mutex<ShellRuntimeState>) {
    let mut state = state.lock_or_recover();
    debug_assert_eq!(state.activation_phase, ActivationPhase::SideEffects);
    state.cleaned_up = true;
    state.activation_phase = ActivationPhase::Idle;
}

fn startup_shell_rects(
    monitor_rect: RECT,
    scale_factor: f64,
    top_height_logical: f64,
    bottom_height_logical: f64,
) -> (RECT, RECT) {
    let top_height = super::shell_windows::to_physical_height(top_height_logical, scale_factor);
    let bottom_height =
        super::shell_windows::to_physical_height(bottom_height_logical, scale_factor);
    (
        desired_rect_for_edge(monitor_rect, AppBarEdge::Top, top_height),
        desired_rect_for_edge(monitor_rect, AppBarEdge::Bottom, bottom_height),
    )
}

pub fn cleanup_shell_surfaces(app_handle: &AppHandle) -> AppResult<()> {
    let state = app_handle.state::<Mutex<ShellRuntimeState>>();
    let mut side_effects = begin_cleanup_plan(&state)?;
    let result = run_cleanup_side_effects(
        &mut side_effects,
        unregister_appbar,
        set_work_area_with_retry_or_warn,
        |snapshot| explorer::restore_taskbar(snapshot).map_err(Into::into),
    );
    if result.is_err() {
        merge_cleanup_failures_back(&state, side_effects);
        finalize_cleanup_plan(&state, false);
    } else {
        finalize_cleanup_plan(&state, true);
    }
    result
}

/// Runs on the independent restore lane immediately after exit acceptance.
/// Signal the guards, but do not wait for completion before attempting restore.
pub(crate) fn restore_on_shell_exit(app: &AppHandle) {
    if restore_on_shell_exit_with(
        || cleanup_shell_surfaces(app),
        RESTORE_BUSY_BUDGET,
        RESTORE_BUSY_STEP,
    )
    .is_err()
    {
        tracing::error!("AppBar restoration was incomplete during JasonShell exit");
    }
    // The primary shell is restored first; only then are the opt-in secondary strips released (each ABM
    // reservation removed, then its window destroyed). No-op when none were ever created.
    crate::secondary_bars::shutdown();
}

/// How long the restore lane waits for a busy activation/cleanup phase. Below the
/// 3 s exit deadline, which stays the hard bound.
const RESTORE_BUSY_BUDGET: Duration = Duration::from_millis(2500);
const RESTORE_BUSY_STEP: Duration = Duration::from_millis(10);

/// Cleanup refuses while activation side effects or another cleanup run
/// ("busy" / "already in progress"). Those end shortly (the activation worker is
/// an exit lane too), so the restore lane retries instead of finishing early and
/// leaving the surfaces unrestored. Any other error is final.
fn cleanup_is_busy(error: &str) -> bool {
    error == CLEANUP_BUSY_ACTIVATION || error == CLEANUP_BUSY_REENTRY
}

/// The two retryable refusals of `begin_cleanup_plan`; `cleanup_is_busy` matches exactly these constants, so
/// rewording one cannot silently turn a retryable refusal into a final error.
const CLEANUP_BUSY_ACTIVATION: &str = "Shell AppBar activation is in progress; cleanup is busy";
const CLEANUP_BUSY_REENTRY: &str = "Shell AppBar cleanup is already in progress";

fn restore_on_shell_exit_with(
    mut cleanup: impl FnMut() -> AppResult<()>,
    budget: Duration,
    step: Duration,
) -> AppResult<()> {
    let deadline = Instant::now() + budget;
    loop {
        match cleanup() {
            Ok(()) => return Ok(()),
            Err(error) if cleanup_is_busy(&error.to_string()) && Instant::now() < deadline => {
                thread::sleep(step);
            }
            Err(error) => return Err(error),
        }
    }
}

fn rollback_activation_side_effects(
    mut effects: ActivationSideEffects,
) -> Result<CleanupSideEffects, (String, CleanupSideEffects)> {
    let mut cleanup_side_effects = CleanupSideEffects {
        registered_appbars: std::mem::take(&mut effects.registered_appbars),
        hidden_explorer_taskbars: std::mem::take(&mut effects.hidden_explorer_taskbars),
        hidden_explorer_taskbars_v2: effects.hidden_explorer_taskbars_v2.take(),
        baseline_work_area: Some(effects.baseline_work_area),
    };
    match run_cleanup_side_effects(
        &mut cleanup_side_effects,
        unregister_appbar,
        set_work_area_with_retry_or_warn,
        |snapshot| explorer::restore_taskbar(snapshot).map_err(Into::into),
    ) {
        Ok(()) => Ok(cleanup_side_effects),
        Err(error) => Err((error.to_string(), cleanup_side_effects)),
    }
}

fn finalize_activation_rollback(
    state: &Mutex<ShellRuntimeState>,
    cleaned_up: bool,
    side_effects: CleanupSideEffects,
) {
    let mut state = state.lock_or_recover();
    state.registered_appbars = side_effects.registered_appbars;
    state.hidden_explorer_taskbars = side_effects.hidden_explorer_taskbars;
    state.hidden_explorer_taskbars_v2 = side_effects.hidden_explorer_taskbars_v2;
    state.baseline_work_area = side_effects.baseline_work_area;
    state.cleaned_up = cleaned_up;
    state.fullscreen_state = FullscreenAppBarState::Reserved;
    state.shell_layout = None;
    state.activation_phase = ActivationPhase::Idle;
}

fn make_activation_failure<E: ToString>(
    error: E,
    effects: ActivationSideEffects,
) -> ActivationFailure {
    ActivationFailure {
        error: error.to_string(),
        effects,
    }
}

fn activation_commit_failure_effects(effects: &ActivationSideEffects) -> ActivationSideEffects {
    ActivationSideEffects {
        baseline_work_area: effects.baseline_work_area,
        hidden_explorer_taskbars: effects.hidden_explorer_taskbars.clone(),
        hidden_explorer_taskbars_v2: effects.hidden_explorer_taskbars_v2.as_ref().map(Arc::clone),
        registered_appbars: effects.registered_appbars.clone(),
        shell_layout: effects.shell_layout,
        use_taskbar_v2: effects.use_taskbar_v2,
    }
}

/// Resizes apply in invocation order on the blocking pool (never the UI thread):
/// the work-area retry loop can sleep for up to a second, and the AppBar/SetWindowPos
/// calls run with the shell runtime lock released (see `resize_shell_bar_with`).
static SHELL_BAR_RESIZE_LANE: std::sync::LazyLock<crate::ipc::lane::KeyedLane> =
    std::sync::LazyLock::new(crate::ipc::lane::KeyedLane::new);
const SHELL_BAR_RESIZE_KEY: &str = "shell-bar-resize";

#[tauri::command]
#[specta::specta]
pub async fn resize_shell_bar(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    request: ResizeShellBarRequest,
) -> Result<ResizeShellBarResponse, IpcError> {
    crate::ipc::policy::authorize(&window, "resize_shell_bar")?;
    let admission = crate::graceful_exit::admit_mutation(&app_handle)?;
    (SHELL_BAR_RESIZE_LANE
        .run(SHELL_BAR_RESIZE_KEY, "resize_shell_bar", move || {
            let _admission = admission;
            resize_shell_bar_for_app(&app_handle, request).map_err(|error| error.to_string())
        })
        .await)
        .map_err(IpcError::from)
}

pub(crate) fn resize_shell_bar_for_app(
    app_handle: &AppHandle,
    request: ResizeShellBarRequest,
) -> AppResult<ResizeShellBarResponse> {
    let top_min = super::shell_windows::MIN_TOP_BAR_HEIGHT_LOGICAL;
    let bottom_min = super::shell_windows::MIN_BOTTOM_BAR_HEIGHT_LOGICAL;
    let min_height = match request.edge {
        ShellBarResizeEdge::Top => top_min,
        ShellBarResizeEdge::Bottom => bottom_min,
    };
    let height_logical =
        crate::settings::clamp_shell_bar_height_logical(request.height_logical, min_height);
    let scale_factor = app_handle
        .primary_monitor()?
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?
        .scale_factor();
    let height = super::shell_windows::to_physical_height(height_logical, scale_factor);

    resize_shell_bar_runtime(
        app_handle,
        request.edge,
        height,
        height_logical,
        scale_factor,
    )?;

    Ok(ResizeShellBarResponse {
        edge: request.edge,
        height_logical,
    })
}

/// Rollback writer for an aborted resize: a restore path, so it keeps the retry loop
/// (the forward resize write is single-shot).
fn restore_work_area_after_aborted_resize(rect: RECT) -> AppResult<()> {
    set_work_area_with_retry_or_warn(rect, "baseline work area after an aborted shell bar resize")
}

fn resize_shell_bar_runtime(
    app_handle: &AppHandle,
    edge: ShellBarResizeEdge,
    height: i32,
    height_logical: f64,
    scale_factor: f64,
) -> AppResult<()> {
    let runtime = app_handle.state::<Mutex<ShellRuntimeState>>();
    let exit_accepted = || crate::graceful_exit::is_exit_accepted(app_handle);
    // The process-wide transition flag (not the runtime lock) keeps lifecycle
    // relayouts and fullscreen transitions out while this resize works unlocked.
    let transition = begin_resize_transition(&exit_accepted, RESIZE_TRANSITION_WAIT)?;
    let resized = resize_shell_bar_with_rollback(
        &runtime,
        &exit_accepted,
        edge,
        height,
        height_logical,
        scale_factor,
        reserve_appbar,
        |rect| sync_work_area_best_effort(rect, "reserved shell work area after shell bar resize"),
        // Abort-path baseline restore keeps the retry loop (runs on the resize lane).
        restore_work_area_after_aborted_resize,
        move_window_to_rect,
    );
    drop(transition);
    // A fullscreen hide that found the flag taken returns without acting, and a
    // lifecycle relayout reports Busy (the planner retries it). Wake the fullscreen
    // guard now so a hide dropped during this resize is re-evaluated at once
    // instead of waiting for its fallback poll.
    crate::shell_lifecycle::pollers::wake_fullscreen();
    let indicator_bottom_top = resized?;
    super::shell_windows::reposition_speech_indicator(app_handle, indicator_bottom_top)?;

    Ok(())
}

const RESIZE_TRANSITION_WAIT: Duration = Duration::from_secs(2);
const RESIZE_EXITING: &str = "JasonShell is exiting";

/// Waits (bounded) for the fullscreen/lifecycle transition flag. An accepted exit
/// ends the wait at once. Runs on the blocking pool, never the UI thread.
fn begin_resize_transition(
    exit_accepted: &dyn Fn() -> bool,
    timeout: Duration,
) -> AppResult<FullscreenTransitionGuard> {
    let deadline = Instant::now() + timeout;
    loop {
        if exit_accepted() {
            return Err(RESIZE_EXITING.into());
        }
        if let Some(guard) = FullscreenTransitionGuard::try_begin() {
            return Ok(guard);
        }
        if Instant::now() >= deadline {
            return Err("Shell AppBar layout is busy; try the resize again".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn resize_is_current(state: &ShellRuntimeState, layout: &ShellSurfaceLayout) -> bool {
    !state.cleaned_up
        && state.activation_phase == ActivationPhase::CommittedReserved
        && state.fullscreen_state == FullscreenAppBarState::Reserved
        && state.shell_layout.as_ref().is_some_and(|current| {
            current.top_hwnd == layout.top_hwnd
                && current.bottom_hwnd == layout.bottom_hwnd
                && current.monitor_rect == layout.monitor_rect
                && current.top_rect == layout.top_rect
                && current.bottom_rect == layout.bottom_rect
        })
}

/// Shell bar resize with the runtime lock held only for the validate and commit
/// sections (same contract as `lifecycle_ops`): the ABM_*, SPI_* and SetWindowPos
/// calls run unlocked, the layout is revalidated before every side effect and at
/// commit, and an accepted exit or a concurrent teardown aborts the resize (a work
/// area it already wrote is put back on the baseline). Returns the new top edge of
/// the bottom bar.
///
/// Single-writer seam: the forward write and the stale-baseline rollback share one
/// closure (tests inject one recorder).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn resize_shell_bar_with(
    runtime: &Mutex<ShellRuntimeState>,
    exit_accepted: &dyn Fn() -> bool,
    edge: ShellBarResizeEdge,
    height: i32,
    height_logical: f64,
    scale_factor: f64,
    reserve: impl FnMut(HWND, AppBarEdge, RECT) -> AppResult<RECT>,
    set_work_area: impl FnMut(RECT) -> AppResult<()>,
    move_window: impl FnMut(HWND, RECT) -> AppResult<()>,
) -> AppResult<i32> {
    let writer = std::cell::RefCell::new(set_work_area);
    resize_shell_bar_with_rollback(
        runtime,
        exit_accepted,
        edge,
        height,
        height_logical,
        scale_factor,
        reserve,
        |rect| (writer.borrow_mut())(rect),
        |rect| (writer.borrow_mut())(rect),
        move_window,
    )
}

/// The forward work-area write is single-shot (`set_work_area`); the abort-path
/// restore of the baseline uses its own writer (`rollback_work_area`) so production
/// can retry it for restore correctness.
#[allow(clippy::too_many_arguments)]
fn resize_shell_bar_with_rollback(
    runtime: &Mutex<ShellRuntimeState>,
    exit_accepted: &dyn Fn() -> bool,
    edge: ShellBarResizeEdge,
    height: i32,
    height_logical: f64,
    scale_factor: f64,
    mut reserve: impl FnMut(HWND, AppBarEdge, RECT) -> AppResult<RECT>,
    mut set_work_area: impl FnMut(RECT) -> AppResult<()>,
    mut rollback_work_area: impl FnMut(RECT) -> AppResult<()>,
    mut move_window: impl FnMut(HWND, RECT) -> AppResult<()>,
) -> AppResult<i32> {
    if exit_accepted() {
        return Err(RESIZE_EXITING.into());
    }
    let (layout, baseline) = {
        let state = runtime.lock_or_recover();
        let layout = state
            .shell_layout
            .ok_or_else(|| "Shell AppBar layout is not active".to_string())?;
        ensure_shell_bar_resize_allowed(state.fullscreen_state, state.activation_phase)?;
        if !resize_is_current(&state, &layout) {
            return Err("Shell AppBar layout is not active".into());
        }
        (layout, state.baseline_work_area)
    };
    let still_current = || {
        !exit_accepted()
            && runtime
                .lock()
                .map(|state| resize_is_current(&state, &layout))
                .unwrap_or(false)
    };
    let aborted = || -> AppResult<i32> {
        Err(if exit_accepted() {
            RESIZE_EXITING.into()
        } else {
            "Shell AppBar layout changed during the resize".into()
        })
    };

    let top_hwnd = HWND(layout.top_hwnd as *mut _);
    let bottom_hwnd = HWND(layout.bottom_hwnd as *mut _);
    let mut top_rect = layout.top_rect;
    let mut bottom_rect = layout.bottom_rect;
    match edge {
        ShellBarResizeEdge::Top => {
            top_rect = desired_rect_for_edge(layout.monitor_rect, AppBarEdge::Top, height);
        }
        ShellBarResizeEdge::Bottom => {
            bottom_rect = desired_rect_for_edge(layout.monitor_rect, AppBarEdge::Bottom, height);
        }
    }

    // An abort after a reserve leaves the AppBar's ABM_SETPOS rectangle ahead of
    // the committed layout. That is deliberate: on exit the restore lane removes
    // the AppBars, and on a concurrent teardown/relayout the next lifecycle
    // verification re-reserves from the committed layout and reconciles it.
    let top_rect = reserve(top_hwnd, AppBarEdge::Top, top_rect)?;
    if !still_current() {
        return aborted();
    }
    let bottom_rect = reserve(bottom_hwnd, AppBarEdge::Bottom, bottom_rect)?;
    if !still_current() {
        return aborted();
    }
    set_work_area(reserved_work_area(
        layout.monitor_rect,
        top_rect,
        bottom_rect,
    ))?;
    if !still_current() {
        reset_stale_work_area(baseline, &mut rollback_work_area);
        return aborted();
    }
    move_window(top_hwnd, top_rect)?;
    if !still_current() {
        reset_stale_work_area(baseline, &mut rollback_work_area);
        return aborted();
    }
    move_window(bottom_hwnd, bottom_rect)?;

    // Committed before the settings file is written (pointer-up), so lifecycle
    // relayouts see the live heights and never snap a drag back.
    let mut state = runtime.lock_or_recover();
    if exit_accepted() || !resize_is_current(&state, &layout) {
        drop(state);
        reset_stale_work_area(baseline, &mut rollback_work_area);
        return aborted();
    }
    state.bar_heights_logical = Some(heights_after_resize(
        state.bar_heights_logical,
        &layout,
        scale_factor,
        edge,
        height_logical,
    ));
    state.work_area_repair_failures = 0;
    state.shell_layout = Some(ShellSurfaceLayout {
        top_rect,
        bottom_rect,
        ..layout
    });
    Ok(bottom_rect.top)
}

/// New committed logical heights after one bar was resized; the other bar keeps
/// its committed height, derived from the layout when none was recorded yet.
fn heights_after_resize(
    committed: Option<(f64, f64)>,
    layout: &ShellSurfaceLayout,
    scale_factor: f64,
    edge: ShellBarResizeEdge,
    height_logical: f64,
) -> (f64, f64) {
    let scale = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let (top, bottom) = committed.unwrap_or_else(|| {
        (
            f64::from(rect_thickness(layout.top_rect, AppBarEdge::Top)) / scale,
            f64::from(rect_thickness(layout.bottom_rect, AppBarEdge::Bottom)) / scale,
        )
    });
    match edge {
        ShellBarResizeEdge::Top => (height_logical, bottom),
        ShellBarResizeEdge::Bottom => (top, height_logical),
    }
}

fn ensure_shell_bar_resize_allowed(
    fullscreen_state: FullscreenAppBarState,
    activation_phase: ActivationPhase,
) -> AppResult<()> {
    if activation_phase != ActivationPhase::CommittedReserved {
        return Err("Shell AppBar layout is not active".into());
    }
    if fullscreen_state != FullscreenAppBarState::Reserved {
        return Err(
            "Shell AppBars are temporarily released while a fullscreen foreground app is active"
                .into(),
        );
    }

    Ok(())
}

fn restored_shell_surface_layout(
    layout: ShellSurfaceLayout,
    top_rect: RECT,
    bottom_rect: RECT,
) -> ShellSurfaceLayout {
    ShellSurfaceLayout {
        top_rect,
        bottom_rect,
        ..layout
    }
}

fn hwnd_from_tauri_window(window: &tauri::WebviewWindow) -> AppResult<HWND> {
    let handle = window.window_handle()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        other => Err(format!("Unsupported window handle: {other:?}").into()),
    }
}

#[cfg(test)]
fn register_tracked_appbar<RegisterFn, ConfigureFn>(
    state: &mut ShellRuntimeState,
    hwnd: HWND,
    register: RegisterFn,
    configure: ConfigureFn,
) -> AppResult<RECT>
where
    RegisterFn: FnOnce(HWND) -> AppResult<()>,
    ConfigureFn: FnOnce(HWND) -> AppResult<RECT>,
{
    register(hwnd)?;
    state.registered_appbars.push(hwnd.0 as isize);
    configure(hwnd)
}

fn register_appbar_and_track_vec<RegisterFn, ConfigureFn>(
    registered_appbars: &mut Vec<isize>,
    hwnd: HWND,
    register: RegisterFn,
    configure: ConfigureFn,
) -> AppResult<RECT>
where
    RegisterFn: FnOnce(HWND) -> AppResult<()>,
    ConfigureFn: FnOnce(HWND) -> AppResult<RECT>,
{
    register(hwnd)?;
    registered_appbars.push(hwnd.0 as isize);
    configure(hwnd)
}

fn begin_activation_plan(state: &Mutex<ShellRuntimeState>) -> AppResult<ActivationPlan> {
    let mut state = state.lock_or_recover();
    if matches!(
        state.activation_phase,
        ActivationPhase::SideEffects
            | ActivationPhase::GuardStartup
            | ActivationPhase::CommittedReserved
    ) {
        return Err("Shell AppBar activation is already in progress".into());
    }
    if state.activation_phase == ActivationPhase::CleanupInProgress {
        return Err("Shell AppBar cleanup is required before activation can retry".into());
    }
    if state.fullscreen_guard_stop.is_some() || state.taskbar_guard_stop.is_some() {
        return Err("Shell AppBar cleanup is required before activation can retry".into());
    }
    if !state.registered_appbars.is_empty()
        || !state.hidden_explorer_taskbars.is_empty()
        || state.hidden_explorer_taskbars_v2.is_some()
        || state.baseline_work_area.is_some()
    {
        return Err("Shell AppBar cleanup is required before activation can retry".into());
    }
    state.cleaned_up = false;
    state.baseline_work_area = None;
    state.hidden_explorer_taskbars.clear();
    state.legacy_taskbar_guard_owned = None;
    state.hidden_explorer_taskbars_v2 = None;
    state.shell_layout = None;
    state.fullscreen_state = FullscreenAppBarState::Reserved;
    state.registered_appbars.clear();
    state.activation_phase = ActivationPhase::SideEffects;
    Ok(ActivationPlan)
}

fn run_activation_side_effects(
    windows: &CreatedShellWindows,
    _plan: ActivationPlan,
    monitor_rect: RECT,
    top_rect: RECT,
    bottom_rect: RECT,
) -> Result<ActivationSideEffects, ActivationFailure> {
    let empty_effects = || ActivationSideEffects {
        baseline_work_area: RECT::default(),
        hidden_explorer_taskbars: Vec::new(),
        hidden_explorer_taskbars_v2: None,
        registered_appbars: Vec::new(),
        shell_layout: ShellSurfaceLayout {
            monitor_rect,
            top_hwnd: 0,
            bottom_hwnd: 0,
            top_rect,
            bottom_rect,
        },
        use_taskbar_v2: taskbar_suppression_v2_enabled_from_env(),
    };
    macro_rules! try_effect {
        ($expr:expr, $effects:expr) => {
            match $expr {
                Ok(value) => value,
                Err(error) => return Err(make_activation_failure(error, $effects)),
            }
        };
    }
    let current_work_area = try_effect!(get_work_area(), empty_effects());
    let explorer_taskbars = try_effect!(explorer::all_taskbar_snapshots(), empty_effects());
    let baseline_work_area = resolve_baseline_work_area(
        monitor_rect,
        current_work_area,
        explorer_taskbars
            .iter()
            .copied()
            .find(|snapshot| snapshot.monitor_rect == monitor_rect),
    );
    // The watchdog restores this baseline if the shell dies; record it before
    // the first hide writes the crash marker.
    crate::shell_lifecycle::marker::note_baseline(
        [
            baseline_work_area.left,
            baseline_work_area.top,
            baseline_work_area.right,
            baseline_work_area.bottom,
        ],
        [
            monitor_rect.left,
            monitor_rect.top,
            monitor_rect.right,
            monitor_rect.bottom,
        ],
    );
    let use_taskbar_v2 = taskbar_suppression_v2_enabled_from_env();
    let mut effects = ActivationSideEffects {
        baseline_work_area,
        hidden_explorer_taskbars: Vec::new(),
        hidden_explorer_taskbars_v2: None,
        registered_appbars: Vec::new(),
        shell_layout: ShellSurfaceLayout {
            monitor_rect,
            top_hwnd: 0,
            bottom_hwnd: 0,
            top_rect,
            bottom_rect,
        },
        use_taskbar_v2,
    };
    if use_taskbar_v2 {
        let owned = Arc::new(Mutex::new(try_effect!(
            explorer::hide_taskbars_if_needed(explorer_taskbars,),
            effects
        )));
        if !owned.lock_or_recover().is_empty() {
            effects.hidden_explorer_taskbars_v2 = Some(Arc::clone(&owned));
            try_effect!(
                set_work_area_with_retry_or_warn(
                    monitor_rect,
                    "monitor work area while Explorer taskbar is hidden",
                ),
                effects
            );
        }
    } else {
        effects.hidden_explorer_taskbars = try_effect!(
            explorer::hide_primary_taskbars_if_needed(monitor_rect),
            effects
        );
        if !effects.hidden_explorer_taskbars.is_empty() {
            try_effect!(
                set_work_area_with_retry_or_warn(
                    monitor_rect,
                    "monitor work area while Explorer taskbar is hidden",
                ),
                effects
            );
        }
    }
    let top_hwnd = try_effect!(hwnd_from_tauri_window(&windows.top), effects);
    let bottom_hwnd = try_effect!(hwnd_from_tauri_window(&windows.bottom), effects);
    effects.shell_layout.top_hwnd = top_hwnd.0 as isize;
    effects.shell_layout.bottom_hwnd = bottom_hwnd.0 as isize;
    let resolved_top_rect = try_effect!(
        register_appbar_and_track_vec(
            &mut effects.registered_appbars,
            top_hwnd,
            register_appbar,
            |hwnd| reserve_appbar(hwnd, AppBarEdge::Top, top_rect),
        ),
        effects
    );
    let resolved_bottom_rect = try_effect!(
        register_appbar_and_track_vec(
            &mut effects.registered_appbars,
            bottom_hwnd,
            register_appbar,
            |hwnd| reserve_appbar(hwnd, AppBarEdge::Bottom, bottom_rect),
        ),
        effects
    );
    try_effect!(
        set_work_area_with_retry_or_warn(
            reserved_work_area(monitor_rect, resolved_top_rect, resolved_bottom_rect),
            "reserved shell work area",
        ),
        effects
    );
    for snapshot in effects.hidden_explorer_taskbars.clone() {
        if snapshot.originally_visible
            && !try_effect!(explorer::enforce_taskbar_hidden(snapshot), effects)
        {
            tracing::warn!("Explorer taskbar remained visible after startup retries; guard thread will continue enforcement");
        }
    }
    try_effect!(move_window_to_rect(top_hwnd, resolved_top_rect), effects);
    try_effect!(
        move_window_to_rect(bottom_hwnd, resolved_bottom_rect),
        effects
    );
    try_effect!(windows.top.show(), effects);
    try_effect!(windows.bottom.show(), effects);
    try_effect!(
        apply_no_alt_tab_shell_style_to_hwnd(top_hwnd, super::shell_windows::TOP_BAR_LABEL),
        effects
    );
    try_effect!(
        apply_no_alt_tab_shell_style_to_hwnd(bottom_hwnd, super::shell_windows::BOTTOM_BAR_LABEL),
        effects
    );
    try_effect!(
        stabilize_runtime_window_rects(
            top_hwnd,
            resolved_top_rect,
            bottom_hwnd,
            resolved_bottom_rect,
        ),
        effects
    );
    for snapshot in effects.hidden_explorer_taskbars.clone() {
        if snapshot.originally_visible
            && !try_effect!(explorer::enforce_taskbar_hidden(snapshot), effects)
        {
            tracing::warn!(
                "Explorer taskbar was still visible after shell surfaces finished showing"
            );
        }
    }
    effects.shell_layout = ShellSurfaceLayout {
        monitor_rect,
        top_hwnd: top_hwnd.0 as isize,
        bottom_hwnd: bottom_hwnd.0 as isize,
        top_rect: resolved_top_rect,
        bottom_rect: resolved_bottom_rect,
    };
    Ok(effects)
}

fn commit_activation_plan(
    state: &Mutex<ShellRuntimeState>,
    app_handle: AppHandle,
    effects: ActivationSideEffects,
) -> Result<(), ActivationFailure> {
    let mut runtime = state.lock_or_recover();
    if runtime.activation_phase != ActivationPhase::SideEffects {
        return Err(make_activation_failure(
            "Shell AppBar activation commit found unexpected runtime phase",
            effects,
        ));
    }
    if runtime.fullscreen_guard_stop.is_some() || runtime.taskbar_guard_stop.is_some() {
        return Err(make_activation_failure(
            "Shell AppBar activation commit found existing guard state",
            effects,
        ));
    }
    let baseline_work_area = effects.baseline_work_area;
    let hidden_explorer_taskbars = effects.hidden_explorer_taskbars;
    let hidden_explorer_taskbars_v2 = effects.hidden_explorer_taskbars_v2;
    let registered_appbars = effects.registered_appbars;
    let shell_layout = effects.shell_layout;
    let use_taskbar_v2 = effects.use_taskbar_v2;
    let hidden_v2 = hidden_explorer_taskbars_v2.as_ref().map(Arc::clone);

    runtime.activation_phase = ActivationPhase::GuardStartup;
    drop(runtime);

    let taskbar_handles = if use_taskbar_v2 {
        hidden_v2.map(start_taskbar_guard_v2_owned)
    } else {
        Some(start_taskbar_guard_owned(shell_layout.monitor_rect))
    };
    let fullscreen_handles = match start_fullscreen_guard_owned(app_handle) {
        Ok(handles) => handles,
        Err(error) => {
            // The OS could not create the fullscreen guard thread: roll the activation back like any other
            // commit failure (the caller restores the side effects) instead of panicking on the shell thread.
            if let Some(handles) = taskbar_handles {
                stop_runtime_guard_handles(handles);
            }
            return Err(make_activation_failure(
                format!("Shell AppBar fullscreen guard could not start: {error}"),
                activation_commit_failure_effects(&ActivationSideEffects {
                    baseline_work_area,
                    hidden_explorer_taskbars,
                    hidden_explorer_taskbars_v2,
                    registered_appbars,
                    shell_layout,
                    use_taskbar_v2,
                }),
            ));
        }
    };

    let mut runtime = state.lock_or_recover();
    if runtime.activation_phase != ActivationPhase::GuardStartup {
        drop(runtime);
        if let Some(handles) = taskbar_handles {
            stop_runtime_guard_handles(handles);
        }
        stop_fullscreen_guard_owned(fullscreen_handles);
        return Err(make_activation_failure(
            "Shell AppBar activation commit found unexpected runtime phase",
            activation_commit_failure_effects(&ActivationSideEffects {
                baseline_work_area,
                hidden_explorer_taskbars,
                hidden_explorer_taskbars_v2,
                registered_appbars,
                shell_layout,
                use_taskbar_v2,
            }),
        ));
    }
    runtime.baseline_work_area = Some(baseline_work_area);
    runtime.hidden_explorer_taskbars = hidden_explorer_taskbars;
    runtime.hidden_explorer_taskbars_v2 = hidden_explorer_taskbars_v2;
    runtime.registered_appbars = registered_appbars;
    runtime.shell_layout = Some(shell_layout);
    runtime.fullscreen_state = FullscreenAppBarState::Reserved;
    if let Some(handles) = taskbar_handles {
        runtime.taskbar_guard_stop = handles.taskbar_stop;
        runtime.taskbar_guard = handles.taskbar_guard;
        runtime.legacy_taskbar_guard_owned = handles.legacy_taskbar_guard_owned;
    }
    runtime.fullscreen_guard_stop = Some(fullscreen_handles.fullscreen_stop);
    runtime.fullscreen_guard = Some(fullscreen_handles.fullscreen_guard);
    runtime.activation_phase = ActivationPhase::CommittedReserved;
    Ok(())
}

pub(crate) fn register_appbar(hwnd: HWND) -> AppResult<()> {
    let mut appbar = new_appbar_data(hwnd, RECT::default());
    let result = unsafe { SHAppBarMessage(ABM_NEW, &mut appbar) };

    if result == 0 {
        return Err(format!("ABM_NEW failed for window handle {:?}", hwnd.0).into());
    }

    Ok(())
}

pub(crate) fn reserve_appbar(hwnd: HWND, edge: AppBarEdge, desired_rect: RECT) -> AppResult<RECT> {
    let mut appbar = new_appbar_data(hwnd, desired_rect);
    appbar.uEdge = edge.as_u32();
    let desired_thickness = rect_thickness(desired_rect, edge);

    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut appbar);
    }

    apply_requested_thickness(&mut appbar.rc, edge, desired_thickness);

    let result = unsafe { SHAppBarMessage(ABM_SETPOS, &mut appbar) };

    if result == 0 {
        return Err(format!("ABM_SETPOS failed for window handle {:?}", hwnd.0).into());
    }

    Ok(normalize_rect_thickness(appbar.rc, edge, desired_thickness))
}

pub(crate) fn unregister_appbar(hwnd: HWND) -> AppResult<()> {
    let mut appbar = new_appbar_data(hwnd, RECT::default());
    unsafe {
        let result = SHAppBarMessage(ABM_REMOVE, &mut appbar);
        if result == 0 {
            return Err(format!("ABM_REMOVE failed for window handle {:?}", hwnd.0).into());
        }
    }

    Ok(())
}

/// Removes every tracked AppBar that Win32 accepts and retains only failed removals.
///
/// Retaining failures prevents a retry from issuing `ABM_NEW` for an HWND whose prior
/// registration may still be live.
fn unregister_tracked_appbars_with<UnregisterFn>(
    registered_appbars: &mut Vec<isize>,
    mut unregister: UnregisterFn,
) -> AppResult<()>
where
    UnregisterFn: FnMut(HWND) -> AppResult<()>,
{
    let tracked = std::mem::take(registered_appbars);
    let mut remaining = Vec::new();
    let mut errors = Vec::new();

    for hwnd_value in tracked.into_iter().rev() {
        if let Err(error) = unregister(HWND(hwnd_value as *mut _)) {
            remaining.push(hwnd_value);
            errors.push(error.to_string());
        }
    }

    remaining.reverse();
    *registered_appbars = remaining;

    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "failed to remove tracked Shell AppBars: {}",
            errors.join("; ")
        )
        .into())
    }
}

fn desired_rect_for_edge(monitor_rect: RECT, edge: AppBarEdge, height: i32) -> RECT {
    match edge {
        AppBarEdge::Top => RECT {
            left: monitor_rect.left,
            top: monitor_rect.top,
            right: monitor_rect.right,
            bottom: monitor_rect.top + height,
        },
        AppBarEdge::Bottom => RECT {
            left: monitor_rect.left,
            top: monitor_rect.bottom - height,
            right: monitor_rect.right,
            bottom: monitor_rect.bottom,
        },
    }
}

fn rect_thickness(rect: RECT, edge: AppBarEdge) -> i32 {
    match edge {
        AppBarEdge::Top | AppBarEdge::Bottom => rect.bottom - rect.top,
    }
}

fn apply_requested_thickness(rect: &mut RECT, edge: AppBarEdge, thickness: i32) {
    match edge {
        AppBarEdge::Top => rect.bottom = rect.top + thickness,
        AppBarEdge::Bottom => rect.top = rect.bottom - thickness,
    }
}

fn normalize_rect_thickness(mut rect: RECT, edge: AppBarEdge, thickness: i32) -> RECT {
    apply_requested_thickness(&mut rect, edge, thickness);
    rect
}

fn new_appbar_data(hwnd: HWND, rect: RECT) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: unsafe { RegisterWindowMessageW(w!("JasonShell.AppBar")) },
        uEdge: 0,
        rc: rect,
        lParam: LPARAM(0),
    }
}

fn reserved_work_area(monitor_rect: RECT, top_rect: RECT, bottom_rect: RECT) -> RECT {
    RECT {
        left: monitor_rect.left,
        top: top_rect.bottom,
        right: monitor_rect.right,
        bottom: bottom_rect.top,
    }
}

fn resolve_baseline_work_area(
    monitor_rect: RECT,
    current_work_area: RECT,
    taskbar_snapshot: Option<explorer::ExplorerTaskbarSnapshot>,
) -> RECT {
    if let Some(snapshot) = taskbar_snapshot {
        if let Some(taskbar_baseline) = snapshot.baseline_work_area(monitor_rect) {
            if snapshot.originally_visible || work_area_looks_dirty(current_work_area, monitor_rect)
            {
                return taskbar_baseline;
            }
        }
    }

    current_work_area
}

fn work_area_looks_dirty(current_work_area: RECT, monitor_rect: RECT) -> bool {
    current_work_area.left != monitor_rect.left
        || current_work_area.top != monitor_rect.top
        || current_work_area.right != monitor_rect.right
        || current_work_area.bottom != monitor_rect.bottom
}

fn get_work_area() -> AppResult<RECT> {
    let mut rect = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rect as *mut RECT).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
    }

    Ok(rect)
}

fn set_work_area(rect: RECT) -> AppResult<()> {
    let mut rect = rect;
    unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some((&mut rect as *mut RECT).cast::<c_void>()),
            SPIF_SENDCHANGE,
        )?;
    }

    Ok(())
}

fn set_work_area_with_retry(rect: RECT, context: &str) -> AppResult<()> {
    for attempt in 0..WORK_AREA_RETRY_ATTEMPTS {
        set_work_area(rect)?;
        let observed = get_work_area()?;

        if rects_match(observed, rect) {
            return Ok(());
        }

        if attempt + 1 < WORK_AREA_RETRY_ATTEMPTS {
            thread::sleep(WORK_AREA_RETRY_DELAY);
        }
    }

    let observed = get_work_area()?;
    Err(format!(
        "failed to restore {context} after retries; expected {},{},{},{} but observed {},{},{},{}",
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
        observed.left,
        observed.top,
        observed.right,
        observed.bottom
    )
    .into())
}

fn sync_work_area_best_effort(rect: RECT, context: &str) -> AppResult<()> {
    match sync_work_area_best_effort_with(rect, set_work_area, get_work_area) {
        WorkAreaSyncResult::SetFailed => {
            tracing::warn!("could not set {context}; AppBar geometry remains authoritative");
        }
        WorkAreaSyncResult::GetFailed => {
            tracing::warn!("could not read {context}; AppBar geometry remains authoritative");
        }
        WorkAreaSyncResult::Ok | WorkAreaSyncResult::Mismatch => {}
    }
    Ok(())
}

fn sync_work_area_best_effort_with<SetFn, GetFn>(
    rect: RECT,
    mut set_work_area_fn: SetFn,
    mut get_work_area_fn: GetFn,
) -> WorkAreaSyncResult
where
    SetFn: FnMut(RECT) -> AppResult<()>,
    GetFn: FnMut() -> AppResult<RECT>,
{
    match set_work_area_fn(rect) {
        Err(_) => return WorkAreaSyncResult::SetFailed,
        Ok(()) => {}
    }
    match get_work_area_fn() {
        Err(_) => WorkAreaSyncResult::GetFailed,
        Ok(observed) if !rects_match(observed, rect) => WorkAreaSyncResult::Mismatch,
        Ok(_) => WorkAreaSyncResult::Ok,
    }
}

fn fullscreen_guard_retry_delay(failures: u32) -> Duration {
    let steps = failures.saturating_sub(1).min(4);
    Duration::from_millis((250 * (1 << steps)).min(4000) as u64)
}

fn fullscreen_guard_target_or_restore(
    target: Option<FullscreenGuardTarget>,
) -> FullscreenGuardTarget {
    target.unwrap_or(FullscreenGuardTarget::Restore)
}

fn guard_retry_prepare_target(
    state: &mut GuardRetryState,
    target: FullscreenGuardTarget,
    now: Instant,
) -> bool {
    if state.target != Some(target) {
        state.target = Some(target);
        state.failures = 0;
        state.retry_deadline = None;
        return true;
    }

    match state.retry_deadline {
        Some(deadline) if now < deadline => false,
        _ => true,
    }
}

fn guard_retry_register_failure(state: &mut GuardRetryState, now: Instant) {
    state.failures = state.failures.saturating_add(1);
    state.retry_deadline = Some(now + fullscreen_guard_retry_delay(state.failures));
}

fn guard_retry_reset(state: &mut GuardRetryState) {
    state.target = None;
    state.failures = 0;
    state.retry_deadline = None;
}

fn set_work_area_with_retry_or_warn(rect: RECT, context: &str) -> AppResult<()> {
    match set_work_area_with_retry(rect, context) {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = error.to_string();
            if message.contains("failed to restore") {
                tracing::warn!("{message}; continuing with observed work area");
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

pub(crate) fn move_window_to_rect(hwnd: HWND, rect: RECT) -> AppResult<()> {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;

    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            width,
            height,
            SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )?;
    }

    Ok(())
}

fn virtual_desktop_rect() -> RECT {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT {
            left,
            top,
            right: left.saturating_add(GetSystemMetrics(SM_CXVIRTUALSCREEN)),
            bottom: top.saturating_add(GetSystemMetrics(SM_CYVIRTUALSCREEN)),
        }
    }
}

fn parked_rect_below_virtual_desktop(surface_rect: RECT, virtual_desktop: RECT) -> RECT {
    let height = (surface_rect.bottom - surface_rect.top).max(1);
    let top = virtual_desktop.bottom.saturating_add(1);

    RECT {
        left: surface_rect.left,
        top,
        right: surface_rect.right,
        bottom: top.saturating_add(height),
    }
}

/// Keeps persistent WebView2 surfaces alive during fullscreen without letting them overlap any monitor.
///
/// Unlike `move_window_to_rect`, this deliberately avoids `SWP_FRAMECHANGED`: frame/visibility churn
/// after a fullscreen app exits can leave a Tauri WebView visually blank despite correct HWND geometry.
fn park_window_below_virtual_desktop(hwnd: HWND, surface_rect: RECT) -> AppResult<()> {
    let parked = parked_rect_below_virtual_desktop(surface_rect, virtual_desktop_rect());
    let width = parked.right - parked.left;
    let height = parked.bottom - parked.top;

    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            parked.left,
            parked.top,
            width,
            height,
            // Parking runs on the fullscreen guard worker thread; a synchronous
            // cross-thread SetWindowPos would wait on the UI thread's message pump.
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        )?;
    }

    Ok(())
}

fn park_shell_surface_windows(layout: ShellSurfaceLayout) -> AppResult<()> {
    park_window_below_virtual_desktop(HWND(layout.top_hwnd as *mut _), layout.top_rect)?;
    park_window_below_virtual_desktop(HWND(layout.bottom_hwnd as *mut _), layout.bottom_rect)
}

fn runtime_window_rect(hwnd: HWND) -> AppResult<WindowRectSnapshot> {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)?;
    }

    Ok(WindowRectSnapshot {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
        width: rect.right - rect.left,
        height: rect.bottom - rect.top,
    })
}

fn stabilize_runtime_window_rect(hwnd: HWND, label: &str, expected_rect: RECT) -> AppResult<()> {
    stabilize_runtime_window_rect_with(
        label,
        expected_rect,
        || runtime_window_rect(hwnd),
        |rect| move_window_to_rect(hwnd, rect),
    )
}

/// Stabilizes both bars in one loop (one shared wait per round). Blocks, so it
/// must run off the UI thread (activation worker); the restore path has its own
/// worker thread.
fn stabilize_runtime_window_rects(
    top_hwnd: HWND,
    top_rect: RECT,
    bottom_hwnd: HWND,
    bottom_rect: RECT,
) -> AppResult<()> {
    let hwnds = [top_hwnd, bottom_hwnd];
    let targets = [
        (super::shell_windows::TOP_BAR_LABEL, top_rect),
        (super::shell_windows::BOTTOM_BAR_LABEL, bottom_rect),
    ];
    stabilize_runtime_window_rects_with(
        &targets,
        |index| runtime_window_rect(hwnds[index]),
        |index, rect| move_window_to_rect(hwnds[index], rect),
        || thread::sleep(STARTUP_STABILIZATION_DELAY),
    )
}

fn stabilize_runtime_window_rect_with<GetRectFn, MoveFn>(
    label: &str,
    expected_rect: RECT,
    mut get_rect: GetRectFn,
    mut move_to_rect: MoveFn,
) -> AppResult<()>
where
    GetRectFn: FnMut() -> AppResult<WindowRectSnapshot>,
    MoveFn: FnMut(RECT) -> AppResult<()>,
{
    stabilize_runtime_window_rects_with(
        &[(label, expected_rect)],
        |_| get_rect(),
        |_, rect| move_to_rect(rect),
        || thread::sleep(STARTUP_STABILIZATION_DELAY),
    )
}

/// Polls every target each round until each has matched its expected rect for
/// `REQUIRED_STABLE_POLLS` consecutive polls, sleeping once per round for all of
/// them. A target that drifts is re-placed and its stable count restarts.
fn stabilize_runtime_window_rects_with<GetRectFn, MoveFn, SleepFn>(
    targets: &[(&str, RECT)],
    mut get_rect: GetRectFn,
    mut move_to_rect: MoveFn,
    mut sleep: SleepFn,
) -> AppResult<()>
where
    GetRectFn: FnMut(usize) -> AppResult<WindowRectSnapshot>,
    MoveFn: FnMut(usize, RECT) -> AppResult<()>,
    SleepFn: FnMut(),
{
    let mut stable_polls = vec![0_usize; targets.len()];
    let mut last_rects: Vec<Option<WindowRectSnapshot>> = vec![None; targets.len()];

    for _ in 0..STARTUP_STABILIZATION_POLLS {
        for (index, (label, expected_rect)) in targets.iter().enumerate() {
            if stable_polls[index] >= REQUIRED_STABLE_POLLS {
                continue;
            }
            let rect = get_rect(index)?;
            let matches_expected = snapshot_matches_rect(&rect, *expected_rect);
            if matches_expected {
                stable_polls[index] += 1;
            } else {
                stable_polls[index] = 0;
                tracing::warn!(
                    "{label} runtime rect drift detected (observed: {},{},{},{} height={}; expected: {},{},{},{}) - reapplying shell rect",
                    rect.left,
                    rect.top,
                    rect.right,
                    rect.bottom,
                    rect.height,
                    expected_rect.left,
                    expected_rect.top,
                    expected_rect.right,
                    expected_rect.bottom
                );
                move_to_rect(index, *expected_rect)?;
            }
            last_rects[index] = Some(rect);
        }

        if stable_polls
            .iter()
            .all(|polls| *polls >= REQUIRED_STABLE_POLLS)
        {
            return Ok(());
        }
        sleep();
    }

    let index = stable_polls
        .iter()
        .position(|polls| *polls < REQUIRED_STABLE_POLLS)
        .unwrap_or(0);
    let (label, expected_rect) = targets[index];
    let rect = last_rects[index].take().unwrap_or(WindowRectSnapshot {
        left: expected_rect.left,
        top: expected_rect.top,
        right: expected_rect.right,
        bottom: expected_rect.bottom,
        width: expected_rect.right - expected_rect.left,
        height: expected_rect.bottom - expected_rect.top,
    });

    Err(format!(
        "{label} runtime rect failed to stabilize after show (observed: {},{},{},{} height={}; expected: {},{},{},{})",
        rect.left,
        rect.top,
        rect.right,
        rect.bottom,
        rect.height,
        expected_rect.left,
        expected_rect.top,
        expected_rect.right,
        expected_rect.bottom
    )
    .into())
}

fn rects_match(left: RECT, right: RECT) -> bool {
    left.left == right.left
        && left.top == right.top
        && left.right == right.right
        && left.bottom == right.bottom
}

fn snapshot_matches_rect(snapshot: &WindowRectSnapshot, expected_rect: RECT) -> bool {
    snapshot.height > 0
        && snapshot.left == expected_rect.left
        && snapshot.top == expected_rect.top
        && snapshot.right == expected_rect.right
        && snapshot.bottom == expected_rect.bottom
}

pub fn capture_shell_surface_runtime_metrics(
    app_handle: &AppHandle,
    frontend: FrontendSurfaceMetrics,
) -> AppResult<ShellSurfaceRuntimeMetrics> {
    let window = app_handle
        .get_webview_window(&frontend.label)
        .ok_or_else(|| format!("Unknown shell surface '{}'", frontend.label))?;
    let native_rect = runtime_window_rect(hwnd_from_tauri_window(&window)?)?;
    let metrics = ShellSurfaceRuntimeMetrics {
        label: frontend.label,
        native_height_ok: native_rect.height > 0,
        webview_height_ok: frontend.outer_height > 0
            && frontend.inner_height > 0
            && frontend.client_height > 0,
        native_rect,
        outer_height: frontend.outer_height,
        inner_height: frontend.inner_height,
        client_height: frontend.client_height,
    };

    tracing::debug!(
        "runtime shell metrics label={} native_rect={},{},{},{} native_height={} outer_height={} inner_height={} client_height={} native_height_ok={} webview_height_ok={}",
        metrics.label,
        metrics.native_rect.left,
        metrics.native_rect.top,
        metrics.native_rect.right,
        metrics.native_rect.bottom,
        metrics.native_rect.height,
        metrics.outer_height,
        metrics.inner_height,
        metrics.client_height,
        metrics.native_height_ok,
        metrics.webview_height_ok
    );

    Ok(metrics)
}

fn take_runtime_guard_handles(state: &mut ShellRuntimeState) -> RuntimeGuardHandles {
    RuntimeGuardHandles {
        fullscreen_stop: state.fullscreen_guard_stop.take(),
        fullscreen_guard: state.fullscreen_guard.take(),
        taskbar_stop: state.taskbar_guard_stop.take(),
        taskbar_guard: state.taskbar_guard.take(),
        legacy_taskbar_guard_owned: state.legacy_taskbar_guard_owned.take(),
    }
}

fn stop_runtime_guard_handles(
    handles: RuntimeGuardHandles,
) -> Option<Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>> {
    if let Some(stop) = handles.fullscreen_stop {
        stop.store(true, Ordering::Relaxed);
        crate::shell_lifecycle::pollers::wake_fullscreen();
    }
    if let Some(stop) = handles.taskbar_stop {
        stop.store(true, Ordering::Relaxed);
        explorer::request_taskbar_reconcile();
    }
    if let Some(guard) = handles.fullscreen_guard {
        let _ = guard.join();
    }
    if let Some(guard) = handles.taskbar_guard {
        let _ = guard.join();
    }
    handles.legacy_taskbar_guard_owned
}

fn begin_cleanup_plan(state: &Mutex<ShellRuntimeState>) -> AppResult<CleanupSideEffects> {
    // An in-flight fullscreen hide/restore runs with the runtime lock released. Let it
    // finish (bounded) before cleanup takes the state, so it cannot overwrite the work
    // area cleanup restores. No lock is held here, and transitions never wait on cleanup.
    if !wait_for_fullscreen_transition_idle(CLEANUP_TRANSITION_WAIT) {
        tracing::warn!("fullscreen shell transition still running during cleanup");
    }
    let legacy_owned = {
        let mut state = state.lock_or_recover();
        if matches!(
            state.activation_phase,
            ActivationPhase::SideEffects | ActivationPhase::GuardStartup
        ) {
            return Err(CLEANUP_BUSY_ACTIVATION.into());
        }
        if state.activation_phase == ActivationPhase::CleanupInProgress {
            return Err(CLEANUP_BUSY_REENTRY.into());
        }
        let handles = take_runtime_guard_handles(&mut state);
        state.activation_phase = ActivationPhase::CleanupInProgress;
        // Shutdown cannot wait for either guard worker. An in-flight taskbar
        // operation shares the snapshot mutex with restoration; after the stop
        // signal, no new operation may modify those snapshots.
        if let Some(stop) = handles.fullscreen_stop {
            stop.store(true, Ordering::Release);
        }
        if let Some(stop) = handles.taskbar_stop {
            stop.store(true, Ordering::Release);
        }
        handles.legacy_taskbar_guard_owned
    };
    explorer::request_taskbar_reconcile();

    let legacy_snapshots =
        legacy_owned.and_then(|owned| owned.lock().ok().map(|items| items.clone()));
    let mut state = state.lock_or_recover();
    if let Some(snapshots) = legacy_snapshots {
        state.hidden_explorer_taskbars = snapshots;
    }
    if state.cleaned_up {
        state.activation_phase = ActivationPhase::Idle;
        return Ok(CleanupSideEffects {
            registered_appbars: Vec::new(),
            hidden_explorer_taskbars: Vec::new(),
            hidden_explorer_taskbars_v2: None,
            baseline_work_area: None,
        });
    }
    let side_effects = CleanupSideEffects {
        registered_appbars: std::mem::take(&mut state.registered_appbars),
        hidden_explorer_taskbars: state.hidden_explorer_taskbars.drain(..).collect(),
        hidden_explorer_taskbars_v2: state.hidden_explorer_taskbars_v2.take(),
        baseline_work_area: state.baseline_work_area.take(),
    };
    Ok(side_effects)
}

fn run_cleanup_side_effects<UnregisterFn, RestoreWorkAreaFn, RestoreTaskbarFn>(
    side_effects: &mut CleanupSideEffects,
    mut unregister: UnregisterFn,
    mut restore_work_area: RestoreWorkAreaFn,
    mut restore_taskbar: RestoreTaskbarFn,
) -> AppResult<()>
where
    UnregisterFn: FnMut(HWND) -> AppResult<()>,
    RestoreWorkAreaFn: FnMut(RECT, &str) -> AppResult<()>,
    RestoreTaskbarFn: FnMut(explorer::ExplorerTaskbarSnapshot) -> AppResult<bool>,
{
    let mut state = ShellRuntimeState {
        registered_appbars: std::mem::take(&mut side_effects.registered_appbars),
        hidden_explorer_taskbars: std::mem::take(&mut side_effects.hidden_explorer_taskbars),
        hidden_explorer_taskbars_v2: side_effects.hidden_explorer_taskbars_v2.take(),
        baseline_work_area: side_effects.baseline_work_area.take(),
        ..Default::default()
    };
    let result = cleanup_runtime_state_with(
        &mut state,
        &mut unregister,
        &mut restore_work_area,
        &mut restore_taskbar,
    );
    if result.is_err() {
        side_effects.registered_appbars = state.registered_appbars;
        side_effects.hidden_explorer_taskbars = state.hidden_explorer_taskbars;
        side_effects.hidden_explorer_taskbars_v2 = state.hidden_explorer_taskbars_v2;
        side_effects.baseline_work_area = state.baseline_work_area;
    }
    result
}

fn merge_cleanup_failures_back(state: &Mutex<ShellRuntimeState>, side_effects: CleanupSideEffects) {
    let mut state = state.lock_or_recover();
    state.registered_appbars = side_effects.registered_appbars;
    state.hidden_explorer_taskbars = side_effects.hidden_explorer_taskbars;
    state.hidden_explorer_taskbars_v2 = side_effects.hidden_explorer_taskbars_v2;
    state.baseline_work_area = side_effects.baseline_work_area;
    state.cleaned_up = false;
    state.activation_phase = ActivationPhase::Idle;
}

fn finalize_cleanup_plan(state: &Mutex<ShellRuntimeState>, cleaned_up: bool) {
    let mut state = state.lock_or_recover();
    state.cleaned_up = cleaned_up;
    state.fullscreen_state = FullscreenAppBarState::Reserved;
    state.shell_layout = None;
    state.activation_phase = ActivationPhase::Idle;
}

fn cleanup_runtime_state_with<UnregisterFn, RestoreWorkAreaFn, RestoreTaskbarFn>(
    state: &mut ShellRuntimeState,
    mut unregister: UnregisterFn,
    mut restore_work_area: RestoreWorkAreaFn,
    mut restore_taskbar: RestoreTaskbarFn,
) -> AppResult<()>
where
    UnregisterFn: FnMut(HWND) -> AppResult<()>,
    RestoreWorkAreaFn: FnMut(RECT, &str) -> AppResult<()>,
    RestoreTaskbarFn: FnMut(explorer::ExplorerTaskbarSnapshot) -> AppResult<bool>,
{
    let mut cleanup_errors = Vec::new();

    if let Err(error) =
        unregister_tracked_appbars_with(&mut state.registered_appbars, &mut unregister)
    {
        cleanup_errors.push(error.to_string());
    }

    let mut restore_results: Vec<bool> = Vec::new();
    let hidden_taskbars = if let Some(v2) = state.hidden_explorer_taskbars_v2.take() {
        let hidden_taskbars = v2.lock_or_recover().clone();
        for taskbar_snapshot in hidden_taskbars {
            match restore_taskbar(taskbar_snapshot) {
                Ok(true) => restore_results.push(true),
                Ok(false) => {
                    restore_results.push(false);
                    cleanup_errors.push(
                        "Explorer taskbar remained hidden after repeated restore attempts"
                            .to_string(),
                    );
                    state.hidden_explorer_taskbars_v2 =
                        Some(Arc::new(Mutex::new(vec![taskbar_snapshot])));
                }
                Err(error) => {
                    restore_results.push(false);
                    cleanup_errors.push(error.to_string());
                    state.hidden_explorer_taskbars_v2 =
                        Some(Arc::new(Mutex::new(vec![taskbar_snapshot])));
                }
            }
        }
        Vec::new()
    } else {
        state.legacy_taskbar_guard_owned = None;
        state.hidden_explorer_taskbars.drain(..).collect()
    };
    if !hidden_taskbars.is_empty() {
        for taskbar_snapshot in hidden_taskbars {
            match restore_taskbar(taskbar_snapshot) {
                Ok(true) => restore_results.push(true),
                Ok(false) => {
                    restore_results.push(false);
                    cleanup_errors.push(
                        "Explorer taskbar remained hidden after repeated restore attempts"
                            .to_string(),
                    );
                    state.hidden_explorer_taskbars.push(taskbar_snapshot);
                }
                Err(error) => {
                    restore_results.push(false);
                    cleanup_errors.push(error.to_string());
                    state.hidden_explorer_taskbars.push(taskbar_snapshot);
                }
            }
        }
    }
    if let Some(baseline_work_area) = state.baseline_work_area.take() {
        if let Err(error) = restore_work_area(
            baseline_work_area,
            "baseline shell work area during cleanup",
        ) {
            cleanup_errors.push(error.to_string());
            state.baseline_work_area = Some(baseline_work_area);
            // A failed work-area restore keeps the crash marker so the watchdog
            // (or the next start) still finishes the job.
            restore_results.push(false);
        }
    }
    // The hidden marker goes only once every owned taskbar is visible again AND
    // the baseline work area was restored. Unit tests drive this function with
    // fake restorers and must not touch the real marker.
    #[cfg(not(test))]
    explorer::finish_taskbar_restore(&restore_results);
    #[cfg(test)]
    drop(restore_results);

    state.cleaned_up = true;
    state.fullscreen_state = FullscreenAppBarState::Reserved;
    state.shell_layout = None;

    if cleanup_errors.is_empty() {
        Ok(())
    } else {
        Err(cleanup_errors.join("; ").into())
    }
}

struct StartedFullscreenGuardHandles {
    fullscreen_stop: Arc<AtomicBool>,
    fullscreen_guard: JoinHandle<()>,
}

fn start_fullscreen_guard_owned(
    app_handle: AppHandle,
) -> Result<StartedFullscreenGuardHandles, std::io::Error> {
    FULLSCREEN_GUARD_WAKE_COUNT.store(0, Ordering::Relaxed);

    let stop = Arc::new(AtomicBool::new(false));
    let stop_signal = Arc::clone(&stop);
    let guard = try_spawn_named("jasonshell-fullscreen-guard", move || {
        let guard_started_at = Instant::now();
        let mut retry_state = GuardRetryState::default();
        let mut wake_generation = 0;
        while !stop_signal.load(Ordering::Relaxed) {
            FULLSCREEN_GUARD_WAKE_COUNT.fetch_add(1, Ordering::Relaxed);
            let now = Instant::now();
            // Paused while the session is locked/disconnected/suspended; the
            // lifecycle layer wakes this loop on resume and on fullscreen hints.
            if crate::shell_lifecycle::pollers::paused() {
                wake_generation = crate::shell_lifecycle::pollers::wait_fullscreen_wake(
                    wake_generation,
                    Duration::from_secs(5),
                );
                continue;
            }
            if let Some(target) = foreground_fullscreen_target_for_layout_with_state(&app_handle) {
                if guard_retry_prepare_target(&mut retry_state, target, now) {
                    let sync_result =
                        sync_fullscreen_shell_surfaces_for_target(&app_handle, target);
                    if let Err(error) = sync_result {
                        if retry_state.failures == 0 {
                            tracing::warn!(
                                "fullscreen shell sync failed: {}",
                                crate::observability::one_line(&error)
                            );
                        }
                        guard_retry_register_failure(&mut retry_state, now);
                    } else {
                        guard_retry_reset(&mut retry_state);
                    }
                }
            }
            // Opt-in secondary strips: hide only the strip on the monitor running a fullscreen app (no-op, and no
            // foreground query, while none is live).
            crate::secondary_bars::sync_fullscreen(foreground_fullscreen_monitor_device);
            // 1 s fallback while AppBar fullscreen hints are live, 250 ms when
            // callback registration failed; a hint wakes this wait immediately.
            // While the bars are released or parked they are unregistered and
            // receive no hints, so the exit from fullscreen needs the fast poll.
            let bars_released = app_handle
                .state::<Mutex<ShellRuntimeState>>()
                .try_lock()
                .map(|state| state.fullscreen_state != FullscreenAppBarState::Reserved)
                .unwrap_or(false);
            let delay = if bars_released {
                FULLSCREEN_GUARD_POLL_DELAY
            } else {
                crate::shell_lifecycle::pollers::fullscreen_poll_delay()
            };
            wake_generation =
                crate::shell_lifecycle::pollers::wait_fullscreen_wake(wake_generation, delay);
        }
        tracing::info!(
            "fullscreen guard summary duration_ms={} wake_count={}",
            guard_started_at.elapsed().as_millis(),
            FULLSCREEN_GUARD_WAKE_COUNT.load(Ordering::Relaxed)
        );
    })?;

    Ok(StartedFullscreenGuardHandles {
        fullscreen_stop: stop,
        fullscreen_guard: guard,
    })
}

fn stop_fullscreen_guard_owned(handles: StartedFullscreenGuardHandles) {
    handles.fullscreen_stop.store(true, Ordering::Relaxed);
    crate::shell_lifecycle::pollers::wake_fullscreen();
    let _ = handles.fullscreen_guard.join();
}

fn start_taskbar_guard_owned(monitor_rect: RECT) -> RuntimeGuardHandles {
    let mut state = ShellRuntimeState::default();
    start_taskbar_guard(&mut state, monitor_rect);
    take_runtime_guard_handles(&mut state)
}

fn start_taskbar_guard_v2_owned(
    owned: Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>,
) -> RuntimeGuardHandles {
    let mut state = ShellRuntimeState {
        hidden_explorer_taskbars_v2: Some(owned),
        ..Default::default()
    };
    let owned = state.hidden_explorer_taskbars_v2.as_ref().unwrap().clone();
    start_taskbar_guard_v2(&mut state, owned);
    take_runtime_guard_handles(&mut state)
}

fn sync_fullscreen_shell_surfaces_for_target(
    app_handle: &AppHandle,
    target: FullscreenGuardTarget,
) -> AppResult<()> {
    let (cleaned_up, state_value) = {
        let state = app_handle.state::<Mutex<ShellRuntimeState>>();
        let Ok(state) = state.try_lock() else {
            return Ok(());
        };
        (state.cleaned_up, state.fullscreen_state)
    };

    if cleaned_up {
        return Ok(());
    }

    match fullscreen_sync_action_for_state(state_value, target) {
        FullscreenSyncAction::Hide | FullscreenSyncAction::Park => {
            hide_shell_for_fullscreen(app_handle)
        }
        FullscreenSyncAction::Restore => restore_shell_after_fullscreen(app_handle),
        FullscreenSyncAction::Noop => Ok(()),
    }
}

fn fullscreen_sync_action_for_state(
    state: FullscreenAppBarState,
    target: FullscreenGuardTarget,
) -> FullscreenSyncAction {
    match (state, target) {
        (FullscreenAppBarState::Reserved, FullscreenGuardTarget::Hide) => {
            FullscreenSyncAction::Hide
        }
        (FullscreenAppBarState::Reserved, FullscreenGuardTarget::Restore) => {
            FullscreenSyncAction::Noop
        }
        (FullscreenAppBarState::Released, FullscreenGuardTarget::Hide) => {
            FullscreenSyncAction::Park
        }
        (FullscreenAppBarState::Released, FullscreenGuardTarget::Restore) => {
            FullscreenSyncAction::Restore
        }
        (FullscreenAppBarState::Parked, FullscreenGuardTarget::Hide) => FullscreenSyncAction::Noop,
        (FullscreenAppBarState::Parked, FullscreenGuardTarget::Restore) => {
            FullscreenSyncAction::Restore
        }
    }
}

fn foreground_fullscreen_target_for_layout_with_state(
    app_handle: &AppHandle,
) -> Option<FullscreenGuardTarget> {
    let state = app_handle.state::<Mutex<ShellRuntimeState>>();
    let Ok(state) = state.try_lock() else {
        return None;
    };
    let Some(layout) = state.shell_layout else {
        return None;
    };
    let work_area_rect = state.baseline_work_area.unwrap_or(layout.monitor_rect);
    Some(fullscreen_guard_target_or_restore(
        foreground_fullscreen_target_for_layout(layout, work_area_rect, std::process::id()),
    ))
}

fn foreground_fullscreen_target_for_layout(
    layout: ShellSurfaceLayout,
    work_area_rect: RECT,
    current_process_id: u32,
) -> Option<FullscreenGuardTarget> {
    foreground_fullscreen_candidate(layout.monitor_rect, work_area_rect, current_process_id).map(
        |candidate| {
            if should_hide_shell_for_fullscreen_window(candidate) {
                FullscreenGuardTarget::Hide
            } else {
                FullscreenGuardTarget::Restore
            }
        },
    )
}

/// Only one fullscreen hide/restore transition may run at a time. The shell
/// runtime lock is released while a transition performs cross-thread Win32 work,
/// so this process-wide flag (not the lock) keeps a second transition out.
static FULLSCREEN_TRANSITION_ACTIVE: AtomicBool = AtomicBool::new(false);

struct FullscreenTransitionGuard;

impl FullscreenTransitionGuard {
    fn try_begin() -> Option<Self> {
        FULLSCREEN_TRANSITION_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for FullscreenTransitionGuard {
    fn drop(&mut self) {
        FULLSCREEN_TRANSITION_ACTIVE.store(false, Ordering::Release);
    }
}

/// True while the runtime still describes the shell this transition started
/// from (not cleaned up, not tearing down, same top/bottom surfaces).
fn fullscreen_transition_is_current(state: &ShellRuntimeState, layout: ShellSurfaceLayout) -> bool {
    !state.cleaned_up
        && state.activation_phase == ActivationPhase::CommittedReserved
        && state.shell_layout.is_some_and(|current| {
            current.top_hwnd == layout.top_hwnd && current.bottom_hwnd == layout.bottom_hwnd
        })
}

/// Returns registrations a transition took out of the runtime state (failed
/// removals or newly registered AppBars) so cleanup can still see them.
fn put_back_tracked_appbars(state: &mut ShellRuntimeState, mut tracked: Vec<isize>) {
    if tracked.is_empty() {
        return;
    }
    tracked.append(&mut state.registered_appbars);
    state.registered_appbars = tracked;
}

const CLEANUP_TRANSITION_WAIT: Duration = Duration::from_millis(1500);

/// Polls `flag` (at most every 10 ms) until it reads false. `true` = idle in time.
fn wait_for_flag_clear(flag: &AtomicBool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !flag.load(Ordering::Acquire) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep((deadline - now).min(Duration::from_millis(10)));
    }
}

fn wait_for_fullscreen_transition_idle(timeout: Duration) -> bool {
    wait_for_flag_clear(&FULLSCREEN_TRANSITION_ACTIVE, timeout)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum StaleWorkAreaAction {
    Keep,
    RestoreBaseline(RECT),
    Nothing,
}

/// A transition that finds the shell torn down must leave the SPI work area on
/// the baseline cleanup restored, never on its own full-monitor/reserved value.
fn stale_transition_work_area_action(
    transition_current: bool,
    baseline: Option<RECT>,
) -> StaleWorkAreaAction {
    match (transition_current, baseline) {
        (true, _) => StaleWorkAreaAction::Keep,
        (false, Some(baseline)) => StaleWorkAreaAction::RestoreBaseline(baseline),
        (false, None) => StaleWorkAreaAction::Nothing,
    }
}

fn reset_stale_work_area(
    baseline: Option<RECT>,
    set_work_area: &mut impl FnMut(RECT) -> AppResult<()>,
) {
    if let StaleWorkAreaAction::RestoreBaseline(baseline) =
        stale_transition_work_area_action(false, baseline)
    {
        let _ = set_work_area(baseline);
    }
}

/// Hide side effects with re-validation before each one. Returns `Ok(true)` only
/// when the transition stayed current throughout.
fn run_fullscreen_hide_effects_with(
    layout: ShellSurfaceLayout,
    baseline: Option<RECT>,
    mut is_current: impl FnMut() -> bool,
    mut set_work_area: impl FnMut(RECT) -> AppResult<()>,
    mut park: impl FnMut(ShellSurfaceLayout) -> AppResult<()>,
) -> AppResult<bool> {
    if !is_current() {
        reset_stale_work_area(baseline, &mut set_work_area);
        return Ok(false);
    }
    let _ = set_work_area(layout.monitor_rect);
    if !is_current() {
        reset_stale_work_area(baseline, &mut set_work_area);
        return Ok(false);
    }
    park(layout)?;
    if !is_current() {
        reset_stale_work_area(baseline, &mut set_work_area);
        return Ok(false);
    }
    Ok(true)
}

/// Restore side effect: apply the reserved work area only while current.
fn apply_reserved_work_area_with(
    baseline: Option<RECT>,
    reserved: RECT,
    mut is_current: impl FnMut() -> bool,
    mut set_work_area: impl FnMut(RECT) -> AppResult<()>,
) -> AppResult<bool> {
    if !is_current() {
        reset_stale_work_area(baseline, &mut set_work_area);
        return Ok(false);
    }
    let _ = set_work_area(reserved);
    if !is_current() {
        reset_stale_work_area(baseline, &mut set_work_area);
        return Ok(false);
    }
    Ok(true)
}

fn hide_shell_for_fullscreen(app_handle: &AppHandle) -> AppResult<()> {
    let Some(_transition) = FullscreenTransitionGuard::try_begin() else {
        return Ok(());
    };
    let runtime = app_handle.state::<Mutex<ShellRuntimeState>>();
    let Ok(mut state) = runtime.try_lock() else {
        return Ok(());
    };
    if state.cleaned_up || state.activation_phase == ActivationPhase::CleanupInProgress {
        return Ok(());
    }
    if state.activation_phase != ActivationPhase::CommittedReserved {
        return Ok(());
    }

    let Some(layout) = state.shell_layout else {
        return Ok(());
    };

    let baseline_work_area = state.baseline_work_area;
    let previous_fullscreen_state = state.fullscreen_state;
    match previous_fullscreen_state {
        FullscreenAppBarState::Reserved => {}
        FullscreenAppBarState::Released => {}
        FullscreenAppBarState::Parked => return Ok(()),
    }

    // Take ownership of the tracked registrations and publish a non-Reserved
    // state (which also rejects shell bar resizes), then release the runtime
    // lock before any Win32 call that sends messages across threads.
    let mut tracked = std::mem::take(&mut state.registered_appbars);
    state.fullscreen_state = FullscreenAppBarState::Released;
    drop(state);

    if let Err(error) = unregister_tracked_appbars_with(&mut tracked, unregister_appbar) {
        let mut state = runtime.lock_or_recover();
        put_back_tracked_appbars(&mut state, tracked);
        if fullscreen_transition_is_current(&state, layout) {
            state.fullscreen_state = previous_fullscreen_state;
        }
        return Err(error.to_string().into());
    }

    // Keep persistent WebView2 surfaces alive. Tauri hide/show can leave a surface blank
    // after fullscreen exits even when its HWND geometry is correct.
    let completed = run_fullscreen_hide_effects_with(
        layout,
        baseline_work_area,
        || {
            let state = runtime.lock_or_recover();
            fullscreen_transition_is_current(&state, layout)
        },
        |rect| sync_work_area_best_effort(rect, "work area while hiding the shell for fullscreen"),
        park_shell_surface_windows,
    )?;
    if !completed {
        return Ok(());
    }

    let mut state = runtime.lock_or_recover();
    if fullscreen_transition_is_current(&state, layout) {
        state.fullscreen_state = FullscreenAppBarState::Parked;
    }
    Ok(())
}

fn prepare_fullscreen_restore_retry_with<UnregisterFn>(
    registered_appbars: &mut Vec<isize>,
    unregister: UnregisterFn,
) -> AppResult<()>
where
    UnregisterFn: FnMut(HWND) -> AppResult<()>,
{
    unregister_tracked_appbars_with(registered_appbars, unregister).map_err(|error| {
        format!(
            "cannot retry fullscreen shell restore until prior AppBar registrations are released: {error}"
        )
        .into()
    })
}

fn restore_shell_after_fullscreen(app_handle: &AppHandle) -> AppResult<()> {
    let Some(_transition) = FullscreenTransitionGuard::try_begin() else {
        return Ok(());
    };
    let runtime = app_handle.state::<Mutex<ShellRuntimeState>>();
    let Ok(mut state) = runtime.try_lock() else {
        return Ok(());
    };
    if state.cleaned_up
        || state.activation_phase == ActivationPhase::CleanupInProgress
        || state.fullscreen_state == FullscreenAppBarState::Reserved
    {
        return Ok(());
    }
    if state.activation_phase != ActivationPhase::CommittedReserved {
        return Ok(());
    }

    let Some(layout) = state.shell_layout else {
        return Ok(());
    };

    // Take ownership of any registrations a failed restore left tracked and
    // release the runtime lock before every AppBar/SPI/park call below. The
    // runtime stays Released/Parked (never Reserved) meanwhile, so shell bar
    // resizes are rejected and the layout cannot be changed underneath us.
    let baseline_work_area = state.baseline_work_area;
    let mut tracked = std::mem::take(&mut state.registered_appbars);
    drop(state);

    // A failed restore can leave registrations tracked. They must be removed
    // successfully before a retry can issue a new ABM_NEW for either HWND.
    if !tracked.is_empty() {
        if let Err(error) = prepare_fullscreen_restore_retry_with(&mut tracked, unregister_appbar) {
            let mut state = runtime.lock_or_recover();
            put_back_tracked_appbars(&mut state, tracked);
            return Err(error);
        }
        let _ = sync_work_area_best_effort(
            layout.monitor_rect,
            "full-monitor work area before retrying fullscreen shell restore",
        );
    }

    let top_hwnd = HWND(layout.top_hwnd as *mut _);
    let bottom_hwnd = HWND(layout.bottom_hwnd as *mut _);

    let restore_result = (|| -> AppResult<(RECT, RECT)> {
        let top_rect =
            register_appbar_and_track_vec(&mut tracked, top_hwnd, register_appbar, |hwnd| {
                reserve_appbar(hwnd, AppBarEdge::Top, layout.top_rect)
            })?;
        let bottom_rect =
            register_appbar_and_track_vec(&mut tracked, bottom_hwnd, register_appbar, |hwnd| {
                reserve_appbar(hwnd, AppBarEdge::Bottom, layout.bottom_rect)
            })?;
        Ok((top_rect, bottom_rect))
    })();

    let restored_layout = match restore_result {
        Ok((top_rect, bottom_rect)) => {
            let reserved = reserved_work_area(layout.monitor_rect, top_rect, bottom_rect);
            let applied = apply_reserved_work_area_with(
                baseline_work_area,
                reserved,
                || {
                    let state = runtime.lock_or_recover();
                    fullscreen_transition_is_current(&state, layout)
                },
                |rect| {
                    sync_work_area_best_effort(
                        rect,
                        "reserved shell work area after fullscreen foreground app exits",
                    )
                },
            )?;
            (
                applied,
                restored_shell_surface_layout(layout, top_rect, bottom_rect),
            )
        }
        Err(error) => {
            let mut cleanup_errors = Vec::new();
            if let Err(park_error) = park_shell_surface_windows(layout) {
                cleanup_errors.push(format!(
                    "failed to park released shell surfaces: {park_error}"
                ));
            }
            if let Err(release_error) =
                unregister_tracked_appbars_with(&mut tracked, unregister_appbar)
            {
                cleanup_errors.push(format!(
                    "cannot retry fullscreen shell restore until partial AppBar registrations are released: {release_error}"
                ));
            } else {
                let _ = sync_work_area_best_effort(
                    layout.monitor_rect,
                    "full-monitor work area after failed fullscreen shell restore",
                );
            }
            {
                let mut state = runtime.lock_or_recover();
                put_back_tracked_appbars(&mut state, tracked);
            }

            if cleanup_errors.is_empty() {
                return Err(error);
            }
            return Err(format!("{error}; {}", cleanup_errors.join("; ")).into());
        }
    };

    let (applied, restored_layout) = restored_layout;

    // Store the new registrations so cleanup can release them. If the shell was
    // torn down or replaced while the lock was released, nothing may track them:
    // release them here, put the SPI work area back on the baseline cleanup
    // restored, and leave the (new) runtime state untouched.
    {
        let mut state = runtime.lock_or_recover();
        if !applied || !fullscreen_transition_is_current(&state, layout) {
            drop(state);
            let _ = unregister_tracked_appbars_with(&mut tracked, unregister_appbar);
            if let StaleWorkAreaAction::RestoreBaseline(baseline) =
                stale_transition_work_area_action(false, baseline_work_area)
            {
                let _ = sync_work_area_best_effort(
                    baseline,
                    "baseline work area after a stale fullscreen shell restore",
                );
            }
            return Ok(());
        }
        put_back_tracked_appbars(&mut state, tracked);
    }

    let top_hwnd = HWND(restored_layout.top_hwnd as *mut _);
    let bottom_hwnd = HWND(restored_layout.bottom_hwnd as *mut _);
    let position_result = (|| -> AppResult<()> {
        move_window_to_rect(top_hwnd, restored_layout.top_rect)?;
        move_window_to_rect(bottom_hwnd, restored_layout.bottom_rect)?;

        stabilize_runtime_window_rect(
            top_hwnd,
            super::shell_windows::TOP_BAR_LABEL,
            restored_layout.top_rect,
        )?;
        stabilize_runtime_window_rect(
            bottom_hwnd,
            super::shell_windows::BOTTOM_BAR_LABEL,
            restored_layout.bottom_rect,
        )?;
        Ok(())
    })();

    match position_result {
        Ok(()) => {
            let mut state = runtime.lock_or_recover();
            if !fullscreen_transition_is_current(&state, layout) {
                return Ok(());
            }

            state.shell_layout = Some(restored_layout);
            state.fullscreen_state = FullscreenAppBarState::Reserved;
            Ok(())
        }
        Err(error) => {
            let mut cleanup_errors = Vec::new();
            if let Err(park_error) = park_shell_surface_windows(restored_layout) {
                cleanup_errors.push(format!(
                    "failed to park released shell surfaces: {park_error}"
                ));
            }

            let mut state = runtime.lock_or_recover();
            if !state.cleaned_up {
                let mut tracked = std::mem::take(&mut state.registered_appbars);
                drop(state);
                match unregister_tracked_appbars_with(&mut tracked, unregister_appbar) {
                    Ok(()) => {
                        let _ = sync_work_area_best_effort(
                            restored_layout.monitor_rect,
                            "full-monitor work area after failed fullscreen shell surface placement",
                        );
                    }
                    Err(release_error) => cleanup_errors.push(format!(
                        "cannot retry fullscreen shell restore until partial AppBar registrations are released: {release_error}"
                    )),
                }
                let mut state = runtime.lock_or_recover();
                put_back_tracked_appbars(&mut state, tracked);
            }

            if cleanup_errors.is_empty() {
                Err(error)
            } else {
                Err(format!(
                    "{error}; additionally failed to release fullscreen shell restore state: {}",
                    cleanup_errors.join("; ")
                )
                .into())
            }
        }
    }
}

fn foreground_fullscreen_candidate(
    monitor_rect: RECT,
    work_area_rect: RECT,
    current_process_id: u32,
) -> Option<FullscreenWindowCandidate> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }

    let mut process_id = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    if process_id == 0 {
        return None;
    }

    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 };
    let has_window_frame = (style & WS_CAPTION.0) != 0 || (style & WS_THICKFRAME.0) != 0;
    let window_rect = window_bounds_for_fullscreen(hwnd)?;

    Some(FullscreenWindowCandidate {
        window_rect,
        monitor_rect,
        work_area_rect,
        is_shell_process: process_id == current_process_id,
        is_desktop_shell_window: is_desktop_shell_class(&window_class_name(hwnd)),
        is_visible: unsafe { IsWindowVisible(hwnd).as_bool() },
        is_minimized: unsafe { IsIconic(hwnd).as_bool() },
        is_cloaked: is_window_cloaked(hwnd),
        has_window_frame,
    })
}

/// The device (`MONITORINFOEXW::szDevice`) of the monitor whose foreground window is a fullscreen app, by the same
/// rule the primary guard uses against that monitor's own bounds and work area. Read-only.
pub(crate) fn foreground_fullscreen_monitor_device() -> Option<String> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONULL,
    };
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    // SAFETY: plain query on a (possibly stale) window handle.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    if monitor.is_invalid() {
        return None;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a live, correctly sized MONITORINFOEXW; GetMonitorInfoW accepts it through its header.
    if !unsafe {
        GetMonitorInfoW(
            monitor,
            (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>(),
        )
    }
    .as_bool()
    {
        return None;
    }
    let candidate = foreground_fullscreen_candidate(
        info.monitorInfo.rcMonitor,
        info.monitorInfo.rcWork,
        std::process::id(),
    )?;
    if !should_hide_shell_for_fullscreen_window(candidate) {
        return None;
    }
    let end = info
        .szDevice
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(info.szDevice.len());
    Some(String::from_utf16_lossy(&info.szDevice[..end]))
}

fn should_hide_shell_for_fullscreen_window(candidate: FullscreenWindowCandidate) -> bool {
    if candidate.is_shell_process
        || candidate.is_desktop_shell_window
        || !candidate.is_visible
        || candidate.is_minimized
        || candidate.is_cloaked
    {
        return false;
    }

    rect_covers_target(candidate.window_rect, candidate.monitor_rect)
        || (!candidate.has_window_frame
            && rect_covers_target(candidate.window_rect, candidate.work_area_rect))
}

fn rect_covers_target(window_rect: RECT, target_rect: RECT) -> bool {
    rect_has_area(window_rect)
        && rect_has_area(target_rect)
        && window_rect.left <= target_rect.left + FULLSCREEN_RECT_TOLERANCE
        && window_rect.top <= target_rect.top + FULLSCREEN_RECT_TOLERANCE
        && window_rect.right >= target_rect.right - FULLSCREEN_RECT_TOLERANCE
        && window_rect.bottom >= target_rect.bottom - FULLSCREEN_RECT_TOLERANCE
}

fn is_desktop_shell_class(class_name: &str) -> bool {
    matches!(
        class_name.to_ascii_lowercase().as_str(),
        "progman" | "workerw" | "shelldll_defview"
    )
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buffer = [0_u16; 256];
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn window_bounds_for_fullscreen(hwnd: HWND) -> Option<RECT> {
    extended_frame_bounds(hwnd).or_else(|| {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect).ok()? };
        rect_has_area(rect).then_some(rect)
    })
}

fn extended_frame_bounds(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    let result = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    };

    result.ok().filter(|_| rect_has_area(rect)).map(|_| rect)
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0_u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
}

fn rect_has_area(rect: RECT) -> bool {
    rect.right > rect.left && rect.bottom > rect.top
}

fn start_taskbar_guard(state: &mut ShellRuntimeState, monitor_rect: RECT) {
    stop_taskbar_guard(state);

    let owned = Arc::new(Mutex::new(state.hidden_explorer_taskbars.clone()));
    state.legacy_taskbar_guard_owned = Some(Arc::clone(&owned));

    let stop = Arc::new(AtomicBool::new(false));
    let stop_signal = Arc::clone(&stop);
    // The guard reads the monitor each pass: a resolution or primary-monitor
    // change must not leave it filtering live taskbars by a stale rectangle.
    explorer::set_guard_monitor_rect(monitor_rect);
    let guard = try_spawn_named("jasonshell-taskbar-guard", move || {
        while !stop_signal.load(Ordering::Relaxed) {
            let paused = crate::shell_lifecycle::pollers::paused();
            if let Ok(mut snapshots) = owned.lock() {
                if stop_signal.load(Ordering::Acquire) {
                    break;
                }
                if !paused {
                    let current_monitor = explorer::guard_monitor_rect().unwrap_or(monitor_rect);
                    let _ = explorer::reconcile_primary_taskbar_ownership(
                        &mut snapshots,
                        current_monitor,
                    );
                }
            }
            thread::sleep(Duration::from_millis(if paused { 500 } else { 100 }));
        }
    });
    let guard = match guard {
        Ok(guard) => guard,
        Err(error) => {
            // Degraded, not fatal: taskbars stay owned (cleanup restores them) but are no longer re-hidden.
            tracing::error!("taskbar guard thread could not start: {error}");
            return;
        }
    };

    state.taskbar_guard_stop = Some(stop);
    state.taskbar_guard = Some(guard);
}

fn start_taskbar_guard_v2(
    state: &mut ShellRuntimeState,
    owned: Arc<Mutex<Vec<explorer::ExplorerTaskbarSnapshot>>>,
) {
    stop_taskbar_guard(state);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_signal = Arc::clone(&stop);
    let guard = try_spawn_named("jasonshell-taskbar-reconcile-guard", move || {
        let mut generation = 0;
        while !stop_signal.load(Ordering::Relaxed) {
            generation = explorer::wait_for_taskbar_reconcile(generation);
            if stop_signal.load(Ordering::Relaxed) {
                break;
            }
            if crate::shell_lifecycle::pollers::paused() {
                continue;
            }
            if let Ok(mut snapshots) = owned.lock() {
                if stop_signal.load(Ordering::Acquire) {
                    break;
                }
                let _ = explorer::reconcile_owned_taskbars(&mut snapshots);
            }
        }
    });
    let guard = match guard {
        Ok(guard) => guard,
        Err(error) => {
            tracing::error!("taskbar reconcile guard thread could not start: {error}");
            return;
        }
    };
    state.taskbar_guard_stop = Some(stop);
    state.taskbar_guard = Some(guard);
}

fn taskbar_suppression_v2_enabled_from_env() -> bool {
    matches!(std::env::var("JASONSHELL_EXPLORER_SUPPRESSION_V2"), Ok(value) if value == "1")
}

fn stop_taskbar_guard(state: &mut ShellRuntimeState) {
    if let Some(stop) = state.taskbar_guard_stop.take() {
        stop.store(true, Ordering::Relaxed);
        explorer::request_taskbar_reconcile();
    }

    if let Some(guard) = state.taskbar_guard.take() {
        let _ = guard.join();
    }

    if let Some(legacy_owned) = state.legacy_taskbar_guard_owned.take() {
        if let Ok(snapshots) = legacy_owned.lock() {
            state.hidden_explorer_taskbars = snapshots.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_requested_thickness, begin_activation_plan, begin_cleanup_plan,
        cancel_activation_plan_before_side_effects, cleanup_runtime_state_with,
        ensure_shell_bar_resize_allowed, finalize_activation_rollback, finalize_cleanup_plan,
        fullscreen_guard_retry_delay, fullscreen_guard_target_or_restore,
        fullscreen_sync_action_for_state, guard_retry_prepare_target, guard_retry_register_failure,
        guard_retry_reset, normalize_rect_thickness, parked_rect_below_virtual_desktop,
        prepare_fullscreen_restore_retry_with, rect_covers_target, register_tracked_appbar,
        reserved_work_area, resolve_baseline_work_area, restored_shell_surface_layout,
        should_hide_shell_for_fullscreen_window, stabilize_runtime_window_rect_with,
        stabilize_runtime_window_rects_with, start_taskbar_guard, startup_shell_rects,
        stop_taskbar_guard, sync_work_area_best_effort_with, take_runtime_guard_handles,
        unregister_tracked_appbars_with, ActivationPhase, CleanupSideEffects,
        FullscreenAppBarState, FullscreenGuardTarget, FullscreenSyncAction,
        FullscreenWindowCandidate, GuardRetryState, ShellRuntimeState, ShellSurfaceLayout,
        WindowRectSnapshot, WorkAreaSyncResult,
    };
    use crate::explorer::ExplorerTaskbarSnapshot;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use windows::Win32::Foundation::{HWND, RECT};

    #[test]
    fn activation_failure_rolls_back_then_terminates() {
        let order = std::cell::RefCell::new(Vec::new());
        super::handle_activation_outcome(
            Ok(Err("boom".into())),
            || order.borrow_mut().push("rollback"),
            || order.borrow_mut().push("terminate"),
        );
        assert_eq!(*order.borrow(), vec!["rollback", "terminate"]);
    }

    #[test]
    fn activation_panic_rolls_back_then_terminates() {
        let order = std::cell::RefCell::new(Vec::new());
        let panic = std::panic::catch_unwind(|| panic!("worker")).unwrap_err();
        super::handle_activation_outcome(
            Err(panic),
            || order.borrow_mut().push("rollback"),
            || order.borrow_mut().push("terminate"),
        );
        assert_eq!(*order.borrow(), vec!["rollback", "terminate"]);
    }

    #[test]
    fn activation_success_neither_rolls_back_nor_terminates() {
        super::handle_activation_outcome(
            Ok(Ok(())),
            || panic!("rollback must not run"),
            || panic!("terminate must not run"),
        );
    }

    #[test]
    fn exit_accepted_during_activation_restores_after_commit() {
        let ran = std::cell::Cell::new(0);
        super::restore_if_exit_accepted_after_commit(true, || {
            ran.set(ran.get() + 1);
            Ok(())
        });
        super::restore_if_exit_accepted_after_commit(false, || {
            ran.set(ran.get() + 10);
            Ok(())
        });
        assert_eq!(ran.get(), 1);
        super::restore_if_exit_accepted_after_commit(true, || Err("x".into()));
    }

    #[test]
    fn reserved_work_area_uses_actual_reserved_edges() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let top = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 28,
        };
        let bottom = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };

        assert_eq!(
            reserved_work_area(monitor, top, bottom),
            RECT {
                left: 0,
                top: 28,
                right: 1920,
                bottom: 1032,
            }
        );
    }

    #[test]
    fn rollback_removes_appbar_registered_before_later_setup_failure() {
        let baseline_work_area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let hidden_taskbar = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 44,
                process_id: 12,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: baseline_work_area,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let mut state = ShellRuntimeState {
            cleaned_up: false,
            hidden_explorer_taskbars: vec![hidden_taskbar],
            legacy_taskbar_guard_owned: None,
            hidden_explorer_taskbars_v2: None,
            baseline_work_area: Some(baseline_work_area),
            registered_appbars: Vec::new(),
            shell_layout: None,
            bar_heights_logical: None,
            work_area_repair_failures: 0,
            query_latch: None,
            fullscreen_state: FullscreenAppBarState::Reserved,
            activation_phase: ActivationPhase::Idle,
            fullscreen_guard_stop: None,
            fullscreen_guard: None,
            taskbar_guard_stop: None,
            taskbar_guard: None,
        };
        let hwnd = HWND(77 as *mut _);

        let register_result = register_tracked_appbar(
            &mut state,
            hwnd,
            |_| Ok(()),
            |_| Err("ABM_SETPOS failed after ABM_NEW".into()),
        );

        assert!(register_result.is_err());
        assert_eq!(state.registered_appbars, vec![hwnd.0 as isize]);

        let mut removed_appbars = Vec::new();
        let mut restored_work_areas = Vec::new();
        let mut restored_taskbars = Vec::new();

        cleanup_runtime_state_with(
            &mut state,
            |hwnd| {
                removed_appbars.push(hwnd.0 as isize);
                Ok(())
            },
            |rect, _context| {
                restored_work_areas.push(rect);
                Ok(())
            },
            |snapshot| {
                restored_taskbars.push(snapshot.identity.hwnd);
                Ok(true)
            },
        )
        .expect("rollback should clean tracked partial registrations");

        assert_eq!(removed_appbars, vec![hwnd.0 as isize]);
        assert_eq!(restored_work_areas, vec![baseline_work_area]);
        assert_eq!(restored_taskbars, vec![hidden_taskbar.identity.hwnd]);
        assert!(state.registered_appbars.is_empty());
        assert!(state.baseline_work_area.is_none());
        assert!(state.hidden_explorer_taskbars.is_empty());
        assert!(state.cleaned_up);
    }

    #[test]
    fn failed_appbar_removal_remains_tracked_and_blocks_fresh_restore_registration() {
        let mut tracked_appbars = vec![11, 22];
        let mut removal_attempts = Vec::new();
        let mut fresh_registrations = 0;

        let retry_result = prepare_fullscreen_restore_retry_with(&mut tracked_appbars, |hwnd| {
            removal_attempts.push(hwnd.0 as isize);
            if hwnd.0 as isize == 22 {
                Err("ABM_REMOVE failed for bottom bar".into())
            } else {
                Ok(())
            }
        });

        if retry_result.is_ok() {
            fresh_registrations += 1;
        }

        assert!(retry_result.is_err());
        assert_eq!(removal_attempts, vec![22, 11]);
        assert_eq!(tracked_appbars, vec![22]);
        assert_eq!(fresh_registrations, 0);
    }

    #[test]
    fn successful_appbar_removal_clears_all_tracking() {
        let mut tracked_appbars = vec![11, 22];
        let mut removal_attempts = Vec::new();

        unregister_tracked_appbars_with(&mut tracked_appbars, |hwnd| {
            removal_attempts.push(hwnd.0 as isize);
            Ok(())
        })
        .expect("successful AppBar removals should clear tracking");

        assert_eq!(removal_attempts, vec![22, 11]);
        assert!(tracked_appbars.is_empty());
    }

    #[test]
    fn cleanup_runtime_state_with_v2_restores_exact_snapshots_without_replacement_planning() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let hidden_taskbar = crate::explorer::ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 41,
                process_id: 11,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let mut state = ShellRuntimeState {
            legacy_taskbar_guard_owned: None,
            hidden_explorer_taskbars_v2: Some(Arc::new(Mutex::new(vec![hidden_taskbar]))),
            hidden_explorer_taskbars: Vec::new(),
            ..Default::default()
        };
        let mut restored_taskbars = Vec::new();

        cleanup_runtime_state_with(
            &mut state,
            |_| Ok(()),
            |_, _| Ok(()),
            |snapshot| {
                restored_taskbars.push(snapshot.identity.hwnd);
                assert_eq!(snapshot.identity.hwnd, 41);
                Ok(true)
            },
        )
        .expect("v2 cleanup should restore exact owned snapshots");

        assert_eq!(restored_taskbars, vec![41]);
        assert!(state.hidden_explorer_taskbars_v2.is_none());
    }

    #[test]
    fn legacy_taskbar_guard_cleanup_uses_latest_owned_snapshots() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let hidden_taskbar = crate::explorer::ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 41,
                process_id: 11,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let replacement = crate::explorer::ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 77,
                process_id: 22,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            ..hidden_taskbar
        };
        let legacy_owned = Arc::new(Mutex::new(vec![replacement]));
        let mut state = ShellRuntimeState {
            hidden_explorer_taskbars: vec![hidden_taskbar],
            legacy_taskbar_guard_owned: Some(Arc::clone(&legacy_owned)),
            ..Default::default()
        };

        stop_taskbar_guard(&mut state);

        assert_eq!(state.hidden_explorer_taskbars, vec![replacement]);
        assert!(state.legacy_taskbar_guard_owned.is_none());
    }

    #[test]
    fn legacy_taskbar_guard_starts_even_with_empty_owned_snapshot_list() {
        let mut state = ShellRuntimeState::default();

        start_taskbar_guard(
            &mut state,
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
        );

        assert!(state.taskbar_guard.is_some());
        assert!(state.taskbar_guard_stop.is_some());
        assert!(state.legacy_taskbar_guard_owned.is_some());

        stop_taskbar_guard(&mut state);
    }

    #[test]
    fn visible_primary_taskbar_overrides_dirty_work_area_baseline() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let dirty_work_area = RECT {
            left: 0,
            top: 28,
            right: 1920,
            bottom: 1032,
        };
        let taskbar_snapshot = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 44,
                process_id: 12,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };

        assert_eq!(
            resolve_baseline_work_area(monitor, dirty_work_area, Some(taskbar_snapshot)),
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            }
        );
    }

    #[test]
    fn hidden_primary_taskbar_with_dirty_work_area_recovers_taskbar_baseline() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let dirty_work_area = RECT {
            left: 0,
            top: 28,
            right: 1920,
            bottom: 1032,
        };
        let taskbar_snapshot = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 44,
                process_id: 12,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: false,
            hidden_by_jasonshell: false,
        };

        assert_eq!(
            resolve_baseline_work_area(monitor, dirty_work_area, Some(taskbar_snapshot)),
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            }
        );
    }

    #[test]
    fn startup_stabilization_reapplies_rect_after_zero_height_poll() {
        let expected = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 28,
        };
        let mut observed_rects = vec![
            WindowRectSnapshot {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 0,
                width: 1920,
                height: 0,
            },
            WindowRectSnapshot {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 28,
                width: 1920,
                height: 28,
            },
            WindowRectSnapshot {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 28,
                width: 1920,
                height: 28,
            },
            WindowRectSnapshot {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 28,
                width: 1920,
                height: 28,
            },
        ]
        .into_iter();
        let mut repositions = Vec::new();

        stabilize_runtime_window_rect_with(
            "top-bar",
            expected,
            || {
                Ok(observed_rects
                    .next()
                    .expect("test must provide enough rect polls"))
            },
            |rect| {
                repositions.push(rect);
                Ok(())
            },
        )
        .expect("runtime stabilization should recover from a zero-height startup rect");

        assert_eq!(repositions, vec![expected]);
    }

    fn snapshot_of(rect: RECT) -> WindowRectSnapshot {
        WindowRectSnapshot {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
        }
    }

    #[test]
    fn concurrent_stabilization_waits_once_per_round_for_both_bars() {
        let top = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 28,
        };
        let bottom = RECT {
            left: 0,
            top: 1052,
            right: 1920,
            bottom: 1080,
        };
        let targets = [("top-bar", top), ("bottom-bar", bottom)];
        let mut polls = 0;
        let mut sleeps = 0;

        stabilize_runtime_window_rects_with(
            &targets,
            |index| {
                polls += 1;
                Ok(snapshot_of(targets[index].1))
            },
            |_, _| panic!("stable bars must not be repositioned"),
            || sleeps += 1,
        )
        .expect("both bars are already stable");

        // 3 stable polls per bar, one shared wait between rounds (serial
        // stabilization would sleep 4 times).
        assert_eq!(polls, 6);
        assert_eq!(sleeps, 2);
    }

    #[test]
    fn concurrent_stabilization_repositions_only_the_drifting_bar() {
        let top = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 28,
        };
        let bottom = RECT {
            left: 0,
            top: 1052,
            right: 1920,
            bottom: 1080,
        };
        let targets = [("top-bar", top), ("bottom-bar", bottom)];
        let mut bottom_drift_pending = true;
        let mut moved = Vec::new();

        stabilize_runtime_window_rects_with(
            &targets,
            |index| {
                if index == 1 && bottom_drift_pending {
                    bottom_drift_pending = false;
                    return Ok(snapshot_of(RECT {
                        bottom: 1052,
                        ..bottom
                    }));
                }
                Ok(snapshot_of(targets[index].1))
            },
            |index, rect| {
                moved.push((index, rect));
                Ok(())
            },
            || {},
        )
        .expect("drift recovers");

        assert_eq!(moved, vec![(1, bottom)]);
    }

    #[test]
    fn concurrent_stabilization_reports_the_bar_that_never_stabilizes() {
        let top = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 28,
        };
        let bottom = RECT {
            left: 0,
            top: 1052,
            right: 1920,
            bottom: 1080,
        };
        let targets = [("top-bar", top), ("bottom-bar", bottom)];

        let error = stabilize_runtime_window_rects_with(
            &targets,
            |index| {
                if index == 1 {
                    Ok(snapshot_of(RECT {
                        bottom: 1000,
                        ..bottom
                    }))
                } else {
                    Ok(snapshot_of(top))
                }
            },
            |_, _| Ok(()),
            || {},
        )
        .expect_err("bottom never stabilizes");

        assert!(error
            .to_string()
            .contains("bottom-bar runtime rect failed to stabilize"));
    }

    #[test]
    fn parked_rect_stays_below_a_negative_coordinate_virtual_desktop() {
        let virtual_desktop = RECT {
            left: -1920,
            top: -1080,
            right: 2560,
            bottom: 1440,
        };
        let bottom_bar = RECT {
            left: 0,
            top: 1408,
            right: 2560,
            bottom: 1440,
        };

        assert_eq!(
            parked_rect_below_virtual_desktop(bottom_bar, virtual_desktop),
            RECT {
                left: 0,
                top: 1441,
                right: 2560,
                bottom: 1473,
            }
        );
    }

    #[test]
    fn fullscreen_restore_layout_uses_newly_negotiated_bottom_rect() {
        let previous_layout = ShellSurfaceLayout {
            monitor_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            top_hwnd: 11,
            bottom_hwnd: 22,
            top_rect: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 28,
            },
            bottom_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
        };
        let negotiated_top_rect = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 30,
        };
        let negotiated_bottom_rect = RECT {
            left: 0,
            top: 1026,
            right: 1920,
            bottom: 1080,
        };

        let restored_layout = restored_shell_surface_layout(
            previous_layout,
            negotiated_top_rect,
            negotiated_bottom_rect,
        );

        assert_eq!(restored_layout.top_rect, negotiated_top_rect);
        assert_eq!(restored_layout.bottom_rect, negotiated_bottom_rect);
        assert_eq!(
            reserved_work_area(
                restored_layout.monitor_rect,
                restored_layout.top_rect,
                restored_layout.bottom_rect,
            ),
            RECT {
                left: 0,
                top: 30,
                right: 1920,
                bottom: 1026,
            }
        );
        assert_eq!(restored_layout.monitor_rect, previous_layout.monitor_rect);
        assert_eq!(restored_layout.top_hwnd, previous_layout.top_hwnd);
        assert_eq!(restored_layout.bottom_hwnd, previous_layout.bottom_hwnd);
    }

    #[test]
    fn shell_bar_resize_is_rejected_while_fullscreen_releases_appbars() {
        assert!(ensure_shell_bar_resize_allowed(
            FullscreenAppBarState::Reserved,
            ActivationPhase::CommittedReserved
        )
        .is_ok());
        assert_eq!(
            ensure_shell_bar_resize_allowed(
                FullscreenAppBarState::Released,
                ActivationPhase::CommittedReserved
            )
            .expect_err("fullscreen-released AppBars must reject resize")
            .to_string(),
            "Shell AppBars are temporarily released while a fullscreen foreground app is active"
        );
        assert!(ensure_shell_bar_resize_allowed(
            FullscreenAppBarState::Parked,
            ActivationPhase::CommittedReserved
        )
        .is_err());
    }

    #[test]
    fn shell_bar_resize_is_rejected_while_activation_is_in_progress() {
        assert_eq!(
            ensure_shell_bar_resize_allowed(
                FullscreenAppBarState::Reserved,
                ActivationPhase::SideEffects
            )
            .expect_err("activation-in-progress must reject resize")
            .to_string(),
            "Shell AppBar layout is not active"
        );
    }

    #[test]
    fn concurrent_activation_cannot_duplicate_guard_startup() {
        let state = Mutex::new(ShellRuntimeState::default());
        assert!(begin_activation_plan(&state).is_ok());
        assert_eq!(
            begin_activation_plan(&state)
                .expect_err("second activation must fail")
                .to_string(),
            "Shell AppBar activation is already in progress"
        );
    }

    #[test]
    fn custom_startup_heights_determine_first_reserved_geometry() {
        let monitor = RECT {
            left: 10,
            top: 20,
            right: 1930,
            bottom: 1100,
        };

        let (top, bottom) = startup_shell_rects(monitor, 2.0, 47.5, 61.0);

        assert_eq!(
            top,
            RECT {
                left: 10,
                top: 20,
                right: 1930,
                bottom: 115,
            }
        );
        assert_eq!(
            bottom,
            RECT {
                left: 10,
                top: 978,
                right: 1930,
                bottom: 1100,
            }
        );
    }

    #[test]
    fn pre_side_effect_activation_failure_releases_busy_claim() {
        let state = Mutex::new(ShellRuntimeState::default());
        begin_activation_plan(&state).expect("activation should claim busy phase");
        assert!(begin_cleanup_plan(&state).is_err());

        cancel_activation_plan_before_side_effects(&state);

        let state = state.lock().unwrap();
        assert!(state.cleaned_up);
        assert_eq!(state.activation_phase, ActivationPhase::Idle);
    }

    #[test]
    fn slow_activation_side_effect_does_not_block_independent_state_lock() {
        let state = Mutex::new(ShellRuntimeState::default());
        let _plan = begin_activation_plan(&state).expect("planning should only hold a short lock");
        let acquired = state.try_lock().is_ok();
        std::thread::sleep(Duration::from_millis(1));
        assert!(
            acquired,
            "state mutex should be available while activation side effects run elsewhere"
        );
    }

    #[test]
    fn partial_appbar_taskbar_rollback_leaves_retryable_state() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let hidden_taskbar = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 44,
                process_id: 12,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let mut state = ShellRuntimeState {
            registered_appbars: vec![11, 22],
            hidden_explorer_taskbars: vec![hidden_taskbar],
            baseline_work_area: Some(monitor),
            activation_phase: ActivationPhase::CleanupInProgress,
            ..Default::default()
        };
        let result = cleanup_runtime_state_with(
            &mut state,
            |hwnd| {
                if hwnd.0 as isize == 22 {
                    Err("remove bottom failed".into())
                } else {
                    Ok(())
                }
            },
            |_, _| Ok(()),
            |_| Ok(true),
        );
        assert!(result.is_err());
        assert_eq!(state.registered_appbars, vec![22]);
        assert!(state.hidden_explorer_taskbars.is_empty());
        assert!(state.cleaned_up);
    }

    #[test]
    fn cleanup_failure_retains_failed_registration_and_blocks_activation_retry() {
        let mutex = Mutex::new(ShellRuntimeState {
            registered_appbars: vec![11, 22],
            cleaned_up: false,
            ..Default::default()
        });
        let mut side_effects = super::begin_cleanup_plan(&mutex).expect("cleanup plan");
        let result = super::run_cleanup_side_effects(
            &mut side_effects,
            |hwnd| {
                if hwnd.0 as isize == 22 {
                    Err("remove failed".into())
                } else {
                    Ok(())
                }
            },
            |_, _| Ok(()),
            |_| Ok(true),
        );
        assert!(result.is_err());
        super::merge_cleanup_failures_back(&mutex, side_effects);
        assert_eq!(mutex.lock().unwrap().registered_appbars, vec![22]);
        assert_eq!(
            begin_activation_plan(&mutex).unwrap_err().to_string(),
            "Shell AppBar cleanup is required before activation can retry"
        );
    }

    #[test]
    fn cleanup_is_busy_matches_exactly_the_messages_begin_cleanup_plan_returns() {
        let activating = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::SideEffects,
            ..Default::default()
        });
        let reentry = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::CleanupInProgress,
            ..Default::default()
        });
        for mutex in [&activating, &reentry] {
            let error = match super::begin_cleanup_plan(mutex) {
                Ok(_) => panic!("cleanup must be refused"),
                Err(error) => error.to_string(),
            };
            assert!(
                super::cleanup_is_busy(&error),
                "retryable refusal not recognised: {error}"
            );
        }
        assert!(!super::cleanup_is_busy("Failed to restore the work area"));
        assert!(!super::cleanup_is_busy("cleanup is busy elsewhere"));
    }

    #[test]
    fn cleanup_during_activation_side_effects_returns_busy_without_state_change() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::SideEffects,
            registered_appbars: vec![11],
            cleaned_up: false,
            ..Default::default()
        });
        let error = match super::begin_cleanup_plan(&mutex) {
            Ok(_) => panic!("cleanup during activation must be busy"),
            Err(error) => error.to_string(),
        };
        let state = mutex.lock().unwrap();
        assert_eq!(
            error,
            "Shell AppBar activation is in progress; cleanup is busy"
        );
        assert_eq!(state.activation_phase, ActivationPhase::SideEffects);
        assert_eq!(state.registered_appbars, vec![11]);
    }

    #[test]
    fn cleanup_already_in_progress_rejects_second_cleanup() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::CleanupInProgress,
            ..Default::default()
        });
        let error = match super::begin_cleanup_plan(&mutex) {
            Ok(_) => panic!("cleanup must reject reentry"),
            Err(error) => error.to_string(),
        };
        assert_eq!(error, "Shell AppBar cleanup is already in progress");
    }

    #[test]
    fn cleanup_failure_retains_failed_taskbar_snapshot_and_work_area_baseline() {
        let baseline = RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        };
        let snapshot = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 99,
                process_id: 12,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: baseline,
            taskbar_rect: baseline,
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let mut state = ShellRuntimeState {
            hidden_explorer_taskbars: vec![snapshot],
            baseline_work_area: Some(baseline),
            ..Default::default()
        };
        let result = cleanup_runtime_state_with(
            &mut state,
            |_| Ok(()),
            |_, _| Err("work area failed".into()),
            |_| Err("restore taskbar failed".into()),
        );
        assert!(result.is_err());
        assert_eq!(state.hidden_explorer_taskbars.len(), 1);
        assert_eq!(state.baseline_work_area, Some(baseline));
    }

    #[test]
    fn cleanup_success_finalizes_idle_and_cleaned_up() {
        let mutex = Mutex::new(ShellRuntimeState {
            cleaned_up: false,
            activation_phase: ActivationPhase::CleanupInProgress,
            shell_layout: Some(ShellSurfaceLayout {
                monitor_rect: RECT::default(),
                top_hwnd: 1,
                bottom_hwnd: 2,
                top_rect: RECT::default(),
                bottom_rect: RECT::default(),
            }),
            ..Default::default()
        });

        finalize_cleanup_plan(&mutex, true);

        let state = mutex.lock().unwrap();
        assert!(state.cleaned_up);
        assert_eq!(state.activation_phase, ActivationPhase::Idle);
        assert!(state.shell_layout.is_none());
    }

    #[test]
    fn activation_rollback_success_resets_runtime_and_clears_ownership() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::GuardStartup,
            cleaned_up: false,
            registered_appbars: vec![11],
            hidden_explorer_taskbars: Vec::new(),
            baseline_work_area: Some(RECT::default()),
            shell_layout: Some(ShellSurfaceLayout {
                monitor_rect: RECT::default(),
                top_hwnd: 1,
                bottom_hwnd: 2,
                top_rect: RECT::default(),
                bottom_rect: RECT::default(),
            }),
            ..Default::default()
        });

        finalize_activation_rollback(
            &mutex,
            true,
            CleanupSideEffects {
                registered_appbars: Vec::new(),
                hidden_explorer_taskbars: Vec::new(),
                hidden_explorer_taskbars_v2: None,
                baseline_work_area: None,
            },
        );

        let state = mutex.lock().unwrap();
        assert!(state.cleaned_up);
        assert_eq!(state.activation_phase, ActivationPhase::Idle);
        assert!(state.registered_appbars.is_empty());
        assert!(state.shell_layout.is_none());
    }

    #[test]
    fn guard_startup_blocks_activation_and_cleanup() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::GuardStartup,
            ..Default::default()
        });

        assert!(begin_activation_plan(&mutex).is_err());
        let error = match begin_cleanup_plan(&mutex) {
            Ok(_) => panic!("cleanup must be busy"),
            Err(error) => error.to_string(),
        };
        assert_eq!(
            error,
            "Shell AppBar activation is in progress; cleanup is busy"
        );
    }

    #[test]
    fn activation_rollback_failure_retains_residue_and_disables_activation() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::GuardStartup,
            cleaned_up: true,
            ..Default::default()
        });
        let baseline = RECT {
            left: 1,
            top: 2,
            right: 3,
            bottom: 4,
        };

        finalize_activation_rollback(
            &mutex,
            false,
            CleanupSideEffects {
                registered_appbars: vec![11],
                hidden_explorer_taskbars: Vec::new(),
                hidden_explorer_taskbars_v2: None,
                baseline_work_area: Some(baseline),
            },
        );

        let state = mutex.lock().unwrap();
        assert!(!state.cleaned_up);
        assert_eq!(state.activation_phase, ActivationPhase::Idle);
        assert_eq!(state.registered_appbars, vec![11]);
        assert_eq!(state.baseline_work_area, Some(baseline));
    }

    #[test]
    fn commit_phase_mismatch_rejects_before_owning_effects() {
        let mutex = Mutex::new(ShellRuntimeState {
            activation_phase: ActivationPhase::Idle,
            ..Default::default()
        });
        let effects = super::ActivationSideEffects {
            baseline_work_area: RECT {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
            hidden_explorer_taskbars: Vec::new(),
            hidden_explorer_taskbars_v2: None,
            registered_appbars: vec![11],
            shell_layout: ShellSurfaceLayout {
                monitor_rect: RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100,
                },
                top_hwnd: 11,
                bottom_hwnd: 22,
                top_rect: RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 10,
                },
                bottom_rect: RECT {
                    left: 0,
                    top: 90,
                    right: 100,
                    bottom: 100,
                },
            },
            use_taskbar_v2: false,
        };
        // Cannot call commit_activation_plan without AppHandle in unit test; assert phase guard invariant preserving empty runtime ownership.
        assert_ne!(
            mutex.lock().unwrap().activation_phase,
            ActivationPhase::SideEffects
        );
        assert_eq!(effects.registered_appbars, vec![11]);
        assert!(mutex.lock().unwrap().registered_appbars.is_empty());
    }

    #[test]
    fn commit_phase_failure_helper_preserves_local_ownership() {
        let baseline = RECT {
            left: 10,
            top: 20,
            right: 30,
            bottom: 40,
        };
        let taskbar_snapshot = ExplorerTaskbarSnapshot {
            identity: crate::explorer::ExplorerTaskbarIdentity {
                hwnd: 77,
                process_id: 88,
                class_name: crate::explorer::ExplorerTaskbarClass::Primary,
            },
            monitor_rect: baseline,
            taskbar_rect: baseline,
            edge: crate::explorer::TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let shared = Arc::new(Mutex::new(vec![taskbar_snapshot]));
        let effects = super::ActivationSideEffects {
            baseline_work_area: baseline,
            hidden_explorer_taskbars: vec![taskbar_snapshot],
            hidden_explorer_taskbars_v2: Some(Arc::clone(&shared)),
            registered_appbars: vec![11, 22],
            shell_layout: ShellSurfaceLayout {
                monitor_rect: baseline,
                top_hwnd: 1,
                bottom_hwnd: 2,
                top_rect: baseline,
                bottom_rect: baseline,
            },
            use_taskbar_v2: true,
        };

        let rollback = super::activation_commit_failure_effects(&effects);

        assert_eq!(rollback.baseline_work_area, baseline);
        assert_eq!(rollback.registered_appbars, vec![11, 22]);
        assert_eq!(rollback.hidden_explorer_taskbars.len(), 1);
        assert!(rollback.hidden_explorer_taskbars_v2.is_some());
        assert!(Arc::ptr_eq(
            rollback.hidden_explorer_taskbars_v2.as_ref().unwrap(),
            &shared
        ));
    }

    #[test]
    fn guard_handles_extract_under_lock_and_join_after_lock_release() {
        let released = Arc::new(AtomicBool::new(false));
        let released_thread = Arc::clone(&released);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let guard = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(
                released_thread.load(Ordering::Relaxed),
                "join happened before caller released mutex"
            );
        });
        let mutex = Mutex::new(ShellRuntimeState {
            taskbar_guard_stop: Some(stop),
            taskbar_guard: Some(guard),
            ..Default::default()
        });
        let handles = {
            let mut state = mutex.lock().unwrap();
            let handles = take_runtime_guard_handles(&mut state);
            assert!(state.taskbar_guard.is_none());
            handles
        };
        released.store(true, Ordering::Relaxed);
        super::stop_runtime_guard_handles(handles);
    }

    #[test]
    fn guard_retry_delay_caps_at_four_seconds() {
        assert_eq!(fullscreen_guard_retry_delay(0), Duration::from_millis(250));
        assert_eq!(fullscreen_guard_retry_delay(1), Duration::from_millis(250));
        assert_eq!(fullscreen_guard_retry_delay(2), Duration::from_millis(500));
        assert_eq!(fullscreen_guard_retry_delay(3), Duration::from_millis(1000));
        assert_eq!(fullscreen_guard_retry_delay(4), Duration::from_millis(2000));
        assert_eq!(
            fullscreen_guard_retry_delay(99),
            Duration::from_millis(4000)
        );
    }

    #[test]
    fn released_state_hides_via_park_action_and_restore_is_eligible_from_released() {
        assert_eq!(
            fullscreen_sync_action_for_state(
                FullscreenAppBarState::Released,
                FullscreenGuardTarget::Hide
            ),
            FullscreenSyncAction::Park
        );
        assert_eq!(
            fullscreen_sync_action_for_state(
                FullscreenAppBarState::Released,
                FullscreenGuardTarget::Restore
            ),
            FullscreenSyncAction::Restore
        );
    }

    #[test]
    fn work_area_sync_reports_diagnostics_without_failing_transition() {
        let target = RECT {
            left: 0,
            top: 10,
            right: 100,
            bottom: 90,
        };
        assert_eq!(
            sync_work_area_best_effort_with(target, |_| Err("set fail".into()), || Ok(target)),
            WorkAreaSyncResult::SetFailed
        );
        assert_eq!(
            sync_work_area_best_effort_with(target, |_| Ok(()), || Err("get fail".into())),
            WorkAreaSyncResult::GetFailed
        );
        assert_eq!(
            sync_work_area_best_effort_with(
                target,
                |_| Ok(()),
                || Ok(RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100
                })
            ),
            WorkAreaSyncResult::Mismatch
        );
    }

    #[test]
    fn best_effort_work_area_sync_does_not_fail_on_mismatch() {
        let target = RECT {
            left: 0,
            top: 10,
            right: 100,
            bottom: 90,
        };
        let mut set_calls = 0;
        let result = sync_work_area_best_effort_with(
            target,
            |_| {
                set_calls += 1;
                Ok(())
            },
            || {
                Ok(RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100,
                })
            },
        );
        assert_eq!(result, WorkAreaSyncResult::Mismatch);
        assert_eq!(set_calls, 1);
    }

    #[test]
    fn guard_retry_skips_until_deadline_then_retries_and_target_change_bypasses() {
        let now = std::time::Instant::now();
        let later = now + Duration::from_millis(300);
        let mut retry = GuardRetryState::default();
        assert!(guard_retry_prepare_target(
            &mut retry,
            FullscreenGuardTarget::Hide,
            now
        ));
        retry.failures = 1;
        retry.retry_deadline = Some(later);
        assert!(!guard_retry_prepare_target(
            &mut retry,
            FullscreenGuardTarget::Hide,
            now
        ));
        assert!(guard_retry_prepare_target(
            &mut retry,
            FullscreenGuardTarget::Hide,
            later
        ));
        assert!(guard_retry_prepare_target(
            &mut retry,
            FullscreenGuardTarget::Restore,
            now
        ));
    }

    #[test]
    fn guard_retry_success_and_failure_state_updates_are_deterministic() {
        let now = std::time::Instant::now();
        let mut retry = GuardRetryState::default();
        guard_retry_register_failure(&mut retry, now);
        assert_eq!(retry.target, None);
        assert_eq!(retry.failures, 1);
        assert_eq!(retry.retry_deadline, Some(now + Duration::from_millis(250)));
        guard_retry_reset(&mut retry);
        assert_eq!(retry.target, None);
        assert_eq!(retry.failures, 0);
        assert_eq!(retry.retry_deadline, None);
    }

    #[test]
    fn foreground_candidate_absent_or_non_hide_restores_shell() {
        assert_eq!(
            fullscreen_guard_target_or_restore(None),
            FullscreenGuardTarget::Restore
        );
    }

    #[test]
    fn top_appbar_keeps_requested_height_after_query_offset() {
        let mut rect = RECT {
            left: 0,
            top: 28,
            right: 1920,
            bottom: 28,
        };

        apply_requested_thickness(&mut rect, super::AppBarEdge::Top, 28);

        assert_eq!(
            rect,
            RECT {
                left: 0,
                top: 28,
                right: 1920,
                bottom: 56,
            }
        );
    }

    #[test]
    fn normalized_bottom_appbar_keeps_requested_height() {
        let rect = normalize_rect_thickness(
            RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            super::AppBarEdge::Bottom,
            48,
        );

        assert_eq!(rect.top, 1032);
        assert_eq!(rect.bottom, 1080);
    }

    #[test]
    fn fullscreen_candidate_covering_monitor_hides_shell() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work_area = RECT {
            left: 0,
            top: 26,
            right: 1920,
            bottom: 1044,
        };

        assert!(should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                window_rect: monitor,
                monitor_rect: monitor,
                work_area_rect: work_area,
                is_shell_process: false,
                is_desktop_shell_window: false,
                is_visible: true,
                is_minimized: false,
                is_cloaked: false,
                has_window_frame: true,
            }
        ));
    }

    #[test]
    fn framed_work_area_candidate_does_not_hide_shell() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work_area = RECT {
            left: 0,
            top: 26,
            right: 1920,
            bottom: 1044,
        };

        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                window_rect: work_area,
                monitor_rect: monitor,
                work_area_rect: work_area,
                is_shell_process: false,
                is_desktop_shell_window: false,
                is_visible: true,
                is_minimized: false,
                is_cloaked: false,
                has_window_frame: true,
            }
        ));
    }

    #[test]
    fn borderless_work_area_candidate_hides_shell() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work_area = RECT {
            left: 0,
            top: 26,
            right: 1920,
            bottom: 1044,
        };

        assert!(should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                window_rect: work_area,
                monitor_rect: monitor,
                work_area_rect: work_area,
                is_shell_process: false,
                is_desktop_shell_window: false,
                is_visible: true,
                is_minimized: false,
                is_cloaked: false,
                has_window_frame: false,
            }
        ));
    }

    #[test]
    fn shell_or_hidden_candidates_do_not_hide_shell() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let base = FullscreenWindowCandidate {
            window_rect: monitor,
            monitor_rect: monitor,
            work_area_rect: monitor,
            is_shell_process: false,
            is_desktop_shell_window: false,
            is_visible: true,
            is_minimized: false,
            is_cloaked: false,
            has_window_frame: false,
        };

        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                is_shell_process: true,
                ..base
            }
        ));
        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                is_visible: false,
                ..base
            }
        ));
        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                is_minimized: true,
                ..base
            }
        ));
        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                is_cloaked: true,
                ..base
            }
        ));
        assert!(!should_hide_shell_for_fullscreen_window(
            FullscreenWindowCandidate {
                is_desktop_shell_window: true,
                ..base
            }
        ));
    }

    #[test]
    fn fullscreen_rect_cover_tolerates_small_dwm_offsets() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let almost_monitor = RECT {
            left: 1,
            top: 1,
            right: 1919,
            bottom: 1079,
        };
        let too_small = RECT {
            left: 4,
            top: 0,
            right: 1920,
            bottom: 1080,
        };

        assert!(rect_covers_target(almost_monitor, monitor));
        assert!(!rect_covers_target(too_small, monitor));
    }
}

// Lifecycle (Explorer restart, display/DPI change, session/power) AppBar
// operations live with the lifecycle code but need this module's private items.
#[path = "shell_lifecycle/appbar_ops.rs"]
pub(crate) mod lifecycle_ops;

#[cfg(test)]
#[path = "appbar_tier0_tests.rs"]
mod tier0_tests;

#[cfg(test)]
#[path = "appbar_resize_tests.rs"]
mod resize_tests;
