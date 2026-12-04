//! AppBar operations driven by the lifecycle worker.
//!
//! This file is compiled as a child module of `appbar` (see the `#[path]`
//! declaration there). That gives it the private AppBar primitives and runtime
//! state without widening their visibility, while the logic lives with the rest
//! of the lifecycle code.
//!
//! Contract (same as the fullscreen transitions):
//! - `ShellRuntimeState` is locked only for short validate/commit sections and is
//!   never held across an ABM_*, SPI_*, SetWindowPos or Explorer call;
//! - every operation snapshots the layout first and revalidates before each side
//!   effect and at commit; a concurrent resize/cleanup makes the operation
//!   report `Busy` (retry) or tear down what it created;
//! - the process-wide fullscreen transition flag excludes concurrent fullscreen
//!   hide/restore, and cleanup waits for it;
//! - once exit is accepted nothing here mutates anything further.
//!
//! The logic is written against the [`Desktop`] and [`TaskbarEnv`] seams so the
//! real `apply`/`verify_only`/`apply_layout`/`rehide` code paths are unit-tested
//! against fake, including uncooperative, desktops.
//!
//! Idempotence is the feedback-loop guard: when the target geometry equals the
//! committed one and everything sits where it should, only reads happen and the
//! result is `Unchanged`, emitting no ABM or SPI notification of its own.

use super::*;
use crate::explorer::{ExplorerTaskbarClass, ExplorerTaskbarSnapshot, TaskbarEdge};
use crate::shell_lifecycle::marker::{self, Rect4};
use crate::shell_lifecycle::planner::ActionResult;
use crate::sync_ext::LockExt;
use windows::core::Error as WindowsError;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

/// Consecutive failed work-area repairs after which verification stops
/// rewriting (the desktop is not accepting our writes; do not fight it).
const MAX_FAILED_WORK_AREA_REPAIRS: u32 = 2;

/// Set when a plain relayout could not talk to Explorer's AppBar manager: the
/// next attempt re-registers instead of only re-reserving.
static FORCE_NEXT_REGISTRATION: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Nothing needed changing (idempotent no-op).
    Unchanged,
    /// The bars were re-reserved or moved.
    Changed,
    /// Only the system work area was repaired; no bar moved.
    Repaired,
    /// A concurrent operation or Explorer is not ready: retry later.
    Busy,
    /// The shell is not in a state where this applies (inactive, exiting).
    Skipped,
    Failed,
}

impl Outcome {
    pub(crate) fn into_result(self) -> ActionResult {
        match self {
            Outcome::Changed | Outcome::Repaired => ActionResult::Done,
            Outcome::Unchanged | Outcome::Skipped => ActionResult::Unchanged,
            Outcome::Busy | Outcome::Failed => ActionResult::Retry,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PrimaryGeometry {
    pub monitor_rect: RECT,
    pub dpi: u32,
}

/// Everything `apply` needs from the desktop. The production implementation
/// forwards to Win32/Explorer; tests script it.
pub(super) trait Desktop {
    fn primary_geometry(&mut self) -> AppResult<PrimaryGeometry>;
    /// Logical heights persisted in settings; only a fallback, never the truth.
    fn settings_heights(&mut self) -> (f64, f64);
    fn register(&mut self, hwnd: HWND, tolerate_stale: bool) -> AppResult<()>;
    fn unregister(&mut self, hwnd: HWND) -> AppResult<()>;
    /// `ABM_QUERYPOS` with the requested thickness applied (no side effects).
    fn query_pos(&mut self, hwnd: HWND, edge: AppBarEdge, desired: RECT) -> AppResult<RECT>;
    /// `ABM_QUERYPOS` + `ABM_SETPOS`.
    fn reserve(&mut self, hwnd: HWND, edge: AppBarEdge, desired: RECT) -> AppResult<RECT>;
    fn window_rect(&mut self, hwnd: HWND) -> AppResult<WindowRectSnapshot>;
    fn move_window(&mut self, hwnd: HWND, rect: RECT) -> AppResult<()>;
    fn park(&mut self, layout: ShellSurfaceLayout) -> AppResult<()>;
    fn work_area(&mut self) -> AppResult<RECT>;
    /// One `SPI_SETWORKAREA` write (no retry loop, no broadcast storm).
    fn set_work_area(&mut self, rect: RECT) -> AppResult<()>;
    fn live_taskbars(&mut self) -> Vec<ExplorerTaskbarSnapshot>;
    /// Moves owned Explorer taskbar snapshots and the guard's monitor rectangle
    /// from the old monitor geometry to the new one.
    fn rebase_owned_taskbars(&mut self, old: RECT, new: RECT);
    /// Called after a new layout was committed (speech indicator, diagnostics).
    fn layout_committed(&mut self, bottom_top: i32);
}

pub(super) struct Env<'a> {
    pub runtime: &'a Mutex<ShellRuntimeState>,
    pub exit_accepted: &'a dyn Fn() -> bool,
    pub now: &'a dyn Fn() -> Instant,
}

/// Remembers a persistent disagreement between `ABM_QUERYPOS` and what
/// `ABM_SETPOS` committed, so verification does not re-reserve forever against a
/// shell that answers the two differently.
#[derive(Clone, Copy, Debug)]
pub(super) struct QueryLatch {
    /// `(queried top/bottom, committed top/bottom)` of the last futile attempt.
    pair: ((RECT, RECT), (RECT, RECT)),
    cooldown_secs: u64,
    next_allowed: Instant,
}

const QUERY_COOLDOWN_START_SECS: u64 = 5;
const QUERY_COOLDOWN_MAX_SECS: u64 = 60;

/// Cooldown after a re-reservation triggered by a re-query mismatch: 5 s,
/// doubling per further mismatch, capped at 60 s.
pub(super) fn next_query_cooldown(previous: Option<u64>) -> u64 {
    previous.map_or(QUERY_COOLDOWN_START_SECS, |secs| {
        (secs * 2).min(QUERY_COOLDOWN_MAX_SECS)
    })
}

pub(crate) fn primary_geometry() -> AppResult<PrimaryGeometry> {
    // SAFETY: MonitorFromPoint with DEFAULTTOPRIMARY always returns a monitor.
    let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live, correctly sized MONITORINFO.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err("GetMonitorInfoW failed for the primary monitor".into());
    }
    let (mut dpi_x, mut dpi_y) = (96_u32, 96_u32);
    // SAFETY: out-pointers reference live stack values.
    let dpi = match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
    {
        Ok(()) if dpi_x > 0 => dpi_x,
        _ => 96,
    };
    Ok(PrimaryGeometry {
        monitor_rect: info.rcMonitor,
        dpi,
    })
}

/// Physical bar rectangles for a monitor at a DPI (thickness = logical × dpi/96).
pub(crate) fn target_rects(
    monitor: RECT,
    dpi: u32,
    top_logical: f64,
    bottom_logical: f64,
) -> (RECT, RECT) {
    startup_shell_rects(monitor, f64::from(dpi) / 96.0, top_logical, bottom_logical)
}

/// True when the committed layout already describes this target. Position
/// offsets from other AppBars are ignored; only monitor and thickness matter.
fn layout_matches_target(
    layout: &ShellSurfaceLayout,
    monitor: RECT,
    top: RECT,
    bottom: RECT,
) -> bool {
    layout.monitor_rect == monitor
        && rect_thickness(layout.top_rect, AppBarEdge::Top) == rect_thickness(top, AppBarEdge::Top)
        && rect_thickness(layout.bottom_rect, AppBarEdge::Bottom)
            == rect_thickness(bottom, AppBarEdge::Bottom)
}

/// True when the observed work area already protects at least our own top and
/// bottom space. A work area that is *more* restrictive (another AppBar, a
/// foreign taskbar) is never "repaired", so foreign reservations survive.
pub(crate) fn work_area_protects_bars(observed: RECT, expected: RECT) -> bool {
    observed.top >= expected.top && observed.bottom <= expected.bottom
}

/// Smallest correction that makes the observed work area protect the bars,
/// keeping the observed left/right and any more restrictive top/bottom.
pub(crate) fn corrected_work_area(observed: RECT, expected: RECT) -> Option<RECT> {
    if work_area_protects_bars(observed, expected) {
        return None;
    }
    Some(RECT {
        left: observed.left,
        top: observed.top.max(expected.top),
        right: observed.right,
        bottom: observed.bottom.min(expected.bottom),
    })
}

fn rect4(rect: RECT) -> Rect4 {
    [rect.left, rect.top, rect.right, rect.bottom]
}

/// Heights to build the target from: the runtime-committed logical heights
/// (set at activation and on every resize), falling back to settings only when
/// nothing was committed yet. Settings are written on pointer-up, so during a
/// drag they are stale and must never override the live layout.
pub(crate) fn resolve_heights(
    runtime: Option<(f64, f64)>,
    settings: impl FnOnce() -> (f64, f64),
) -> (f64, f64) {
    runtime.unwrap_or_else(settings)
}

/// The primary bottom bar's logical height once activation has committed (secondary strips match it):
/// `Ok(None)` before the commit or after cleanup, `Err(())` while another operation (a resize) holds the runtime
/// lock, so the caller can ask again shortly. The runtime lock is only tried, never waited on.
pub(crate) fn committed_bottom_logical(app: &AppHandle) -> Result<Option<f64>, ()> {
    let runtime = app.state::<Mutex<ShellRuntimeState>>();
    let state = runtime.try_lock().map_err(|_| ())?;
    if state.cleaned_up || state.activation_phase != ActivationPhase::CommittedReserved {
        return Ok(None);
    }
    Ok(Some(
        state
            .bar_heights_logical
            .map_or(BOTTOM_BAR_HEIGHT_LOGICAL, |(_, bottom)| bottom),
    ))
}

#[derive(Clone, Copy)]
struct Snapshot {
    layout: ShellSurfaceLayout,
    fullscreen: FullscreenAppBarState,
    baseline: Option<RECT>,
    heights: Option<(f64, f64)>,
    repair_failures: u32,
    query_latch: Option<QueryLatch>,
}

/// `Err(())` = the runtime lock is busy (a resize holds it): report `Busy`.
fn read_snapshot(runtime: &Mutex<ShellRuntimeState>) -> Result<Option<Snapshot>, ()> {
    let Ok(state) = runtime.try_lock() else {
        return Err(());
    };
    if state.cleaned_up || state.activation_phase != ActivationPhase::CommittedReserved {
        return Ok(None);
    }
    Ok(state.shell_layout.map(|layout| Snapshot {
        layout,
        fullscreen: state.fullscreen_state,
        baseline: state.baseline_work_area,
        heights: state.bar_heights_logical,
        repair_failures: state.work_area_repair_failures,
        query_latch: state.query_latch,
    }))
}

fn same_layout(left: &ShellSurfaceLayout, right: &ShellSurfaceLayout) -> bool {
    left.top_hwnd == right.top_hwnd
        && left.bottom_hwnd == right.bottom_hwnd
        && left.monitor_rect == right.monitor_rect
        && left.top_rect == right.top_rect
        && left.bottom_rect == right.bottom_rect
}

fn still_current(state: &ShellRuntimeState, snapshot: &Snapshot) -> bool {
    !state.cleaned_up
        && state.activation_phase == ActivationPhase::CommittedReserved
        && state.fullscreen_state == snapshot.fullscreen
        && state
            .shell_layout
            .as_ref()
            .is_some_and(|layout| same_layout(layout, &snapshot.layout))
}

/// Not exiting and the runtime still describes the shell we started from.
fn is_current(env: &Env, snapshot: &Snapshot) -> bool {
    if (env.exit_accepted)() {
        return false;
    }
    still_current(&env.runtime.lock_or_recover(), snapshot)
}

/// Shell torn down (cleanup ran / exit accepted), as opposed to merely changed
/// by a concurrent resize.
fn is_torn_down(env: &Env) -> bool {
    (env.exit_accepted)() || {
        let state = env.runtime.lock_or_recover();
        state.cleaned_up || state.activation_phase != ActivationPhase::CommittedReserved
    }
}

/// Re-reserves and re-places the bars for the current primary monitor and DPI.
/// With `force_register` (Explorer restarted) the AppBars are registered afresh:
/// stale tracking is dropped without `ABM_REMOVE` first.
pub(crate) fn apply(app: &AppHandle, force_register: bool) -> Outcome {
    let Some(_transition) = FullscreenTransitionGuard::try_begin() else {
        return Outcome::Busy;
    };
    let runtime = app.state::<Mutex<ShellRuntimeState>>();
    let exit = || crate::graceful_exit::is_exit_accepted(app);
    let env = Env {
        runtime: &runtime,
        exit_accepted: &exit,
        now: &Instant::now,
    };
    let mut desktop = AppDesktop { app };
    apply_with(&mut desktop, &env, force_register)
}

pub(super) fn apply_with(desktop: &mut impl Desktop, env: &Env, force_register: bool) -> Outcome {
    if (env.exit_accepted)() {
        return Outcome::Skipped;
    }
    let snapshot = match read_snapshot(env.runtime) {
        Err(()) => return Outcome::Busy,
        Ok(None) => return Outcome::Skipped,
        Ok(Some(snapshot)) => snapshot,
    };
    let geometry = match desktop.primary_geometry() {
        Ok(geometry) => geometry,
        Err(error) => {
            tracing::warn!(
                "lifecycle relayout: {}",
                crate::observability::one_line(&error)
            );
            return Outcome::Failed;
        }
    };
    let heights = resolve_heights(snapshot.heights, || desktop.settings_heights());
    let desired = target_rects(geometry.monitor_rect, geometry.dpi, heights.0, heights.1);
    let force_register = force_register || FORCE_NEXT_REGISTRATION.swap(false, Ordering::AcqRel);

    if snapshot.fullscreen != FullscreenAppBarState::Reserved {
        return apply_while_released(desktop, env, &snapshot, &geometry, desired, heights);
    }
    let stale = !layout_matches_target(
        &snapshot.layout,
        geometry.monitor_rect,
        desired.0,
        desired.1,
    );
    if !stale && !force_register {
        return verify_only(desktop, env, &snapshot, &geometry, desired, heights);
    }
    apply_layout(
        desktop,
        env,
        &snapshot,
        &geometry,
        desired,
        heights,
        force_register,
    )
}

/// While a fullscreen app has released the AppBars nothing is registered, so
/// only the stored geometry is refreshed for the later restore.
fn apply_while_released(
    desktop: &mut impl Desktop,
    env: &Env,
    snapshot: &Snapshot,
    geometry: &PrimaryGeometry,
    (desired_top, desired_bottom): (RECT, RECT),
    heights: (f64, f64),
) -> Outcome {
    if layout_matches_target(
        &snapshot.layout,
        geometry.monitor_rect,
        desired_top,
        desired_bottom,
    ) {
        return Outcome::Unchanged;
    }
    let new_layout = ShellSurfaceLayout {
        monitor_rect: geometry.monitor_rect,
        top_rect: desired_top,
        bottom_rect: desired_bottom,
        ..snapshot.layout
    };
    let monitor_changed = snapshot.layout.monitor_rect != geometry.monitor_rect;
    if monitor_changed {
        desktop.rebase_owned_taskbars(snapshot.layout.monitor_rect, geometry.monitor_rect);
    }
    let baseline = monitor_changed.then(|| {
        let live = desktop.live_taskbars();
        fresh_baseline(&live, geometry.monitor_rect, snapshot.baseline, true)
    });
    {
        let Ok(mut state) = env.runtime.try_lock() else {
            return Outcome::Busy;
        };
        if !still_current(&state, snapshot) {
            return Outcome::Busy;
        }
        state.shell_layout = Some(new_layout);
        state.bar_heights_logical = Some(heights);
        if let Some(baseline) = baseline {
            state.baseline_work_area = Some(baseline);
        }
    }
    if let Some(baseline) = baseline {
        note_baseline(baseline, geometry.monitor_rect);
    }
    if snapshot.fullscreen == FullscreenAppBarState::Parked {
        // The virtual desktop may have changed; keep the parked surfaces clear of it.
        let _ = desktop.park(new_layout);
    }
    Outcome::Changed
}

/// Geometry already matches. Re-queries the AppBar position (another AppBar may
/// have claimed space), moves a displaced bar back (tao applies its own
/// `WM_DPICHANGED` rectangle) and repairs our own top/bottom work area, but
/// writes nothing when everything is in place.
fn verify_only(
    desktop: &mut impl Desktop,
    env: &Env,
    snapshot: &Snapshot,
    geometry: &PrimaryGeometry,
    desired: (RECT, RECT),
    heights: (f64, f64),
) -> Outcome {
    let layout = snapshot.layout;
    let top_hwnd = HWND(layout.top_hwnd as *mut _);
    let bottom_hwnd = HWND(layout.bottom_hwnd as *mut _);

    // ABN_POSCHANGED contract: re-query. If the proposed position differs from
    // what we committed, another AppBar moved us and the reservation is stale.
    let queried = (
        desktop.query_pos(top_hwnd, AppBarEdge::Top, desired.0),
        desktop.query_pos(bottom_hwnd, AppBarEdge::Bottom, desired.1),
    );
    if let (Ok(top), Ok(bottom)) = &queried {
        let mismatch = *top != layout.top_rect || *bottom != layout.bottom_rect;
        if !mismatch {
            if snapshot.query_latch.is_some() {
                // The disagreement is gone: forget the latch and its cooldown.
                {
                    let mut state = env.runtime.lock_or_recover();
                    state.query_latch = None;
                }
            }
        } else {
            let pair = ((*top, *bottom), (layout.top_rect, layout.bottom_rect));
            let now = (env.now)();
            let skip = snapshot
                .query_latch
                .is_some_and(|latch| latch.pair == pair || now < latch.next_allowed);
            if !skip {
                let outcome =
                    apply_layout(desktop, env, snapshot, geometry, desired, heights, false);
                if matches!(outcome, Outcome::Changed | Outcome::Unchanged) {
                    // Remember the (queried, committed) disagreement. If the very
                    // same pair shows up again, re-reserving is futile (SETPOS
                    // and QUERYPOS disagree for this shell); a different pair is
                    // allowed again only after a growing cooldown (5 s -> 60 s).
                    let cooldown =
                        next_query_cooldown(snapshot.query_latch.map(|l| l.cooldown_secs));
                    {
                        let mut state = env.runtime.lock_or_recover();
                        state.query_latch = Some(QueryLatch {
                            pair,
                            cooldown_secs: cooldown,
                            next_allowed: now + Duration::from_secs(cooldown),
                        });
                    }
                }
                return outcome;
            }
            // Converged on a known disagreement: fall through to the cheap
            // window/work-area checks below.
        }
    }

    let (Ok(top_now), Ok(bottom_now)) = (
        desktop.window_rect(top_hwnd),
        desktop.window_rect(bottom_hwnd),
    ) else {
        return Outcome::Failed;
    };
    let windows_in_place = snapshot_matches_rect(&top_now, layout.top_rect)
        && snapshot_matches_rect(&bottom_now, layout.bottom_rect);
    let expected = reserved_work_area(layout.monitor_rect, layout.top_rect, layout.bottom_rect);
    let work_area_fix = if snapshot.repair_failures >= MAX_FAILED_WORK_AREA_REPAIRS {
        None // the desktop did not accept earlier repairs; stop rewriting
    } else {
        desktop
            .work_area()
            .ok()
            .and_then(|observed| corrected_work_area(observed, expected))
    };
    if windows_in_place && work_area_fix.is_none() {
        return Outcome::Unchanged;
    }
    let mut moved = false;
    if !windows_in_place {
        if !is_current(env, snapshot) {
            return Outcome::Busy;
        }
        if desktop.move_window(top_hwnd, layout.top_rect).is_err()
            || desktop
                .move_window(bottom_hwnd, layout.bottom_rect)
                .is_err()
        {
            return Outcome::Failed;
        }
        moved = true;
    }
    if let Some(corrected) = work_area_fix {
        if !is_current(env, snapshot) {
            return Outcome::Busy;
        }
        let _ = desktop.set_work_area(corrected);
        let stuck = desktop
            .work_area()
            .map(|observed| work_area_protects_bars(observed, expected))
            .unwrap_or(false);
        {
            let mut state = env.runtime.lock_or_recover();
            state.work_area_repair_failures = if stuck {
                0
            } else {
                state.work_area_repair_failures.saturating_add(1)
            };
        }
    }
    if moved {
        Outcome::Changed
    } else {
        Outcome::Repaired
    }
}

fn apply_layout(
    desktop: &mut impl Desktop,
    env: &Env,
    snapshot: &Snapshot,
    geometry: &PrimaryGeometry,
    (desired_top, desired_bottom): (RECT, RECT),
    heights: (f64, f64),
    force_register: bool,
) -> Outcome {
    let layout = snapshot.layout;
    let top_hwnd = HWND(layout.top_hwnd as *mut _);
    let bottom_hwnd = HWND(layout.bottom_hwnd as *mut _);
    let monitor_changed = layout.monitor_rect != geometry.monitor_rect;

    if monitor_changed {
        // Owned taskbar snapshots and the guard's monitor are in the old
        // coordinates; without this the guard cannot re-hide a recreated
        // taskbar and exit-time revalidation would fail.
        desktop.rebase_owned_taskbars(layout.monitor_rect, geometry.monitor_rect);
    }
    if force_register {
        // Registrations from before the restart are stale. Drop the tracking
        // (no ABM_REMOVE: the new Explorer does not know them) so cleanup never
        // issues removals for, or double-tracks, these windows.
        let Ok(mut state) = env.runtime.try_lock() else {
            return Outcome::Busy;
        };
        if (env.exit_accepted)() || !still_current(&state, snapshot) {
            return Outcome::Busy;
        }
        state.registered_appbars.clear();
    }

    let mut tracked: Vec<isize> = Vec::new();
    // Checked before every side effect. An overtaken attempt releases what it
    // registered and, after a teardown, leaves the work area on cleanup's baseline.
    macro_rules! abort_if_stale {
        () => {
            if !is_current(env, snapshot) {
                return abandon(desktop, env, snapshot, tracked);
            }
        };
    }

    abort_if_stale!();
    let top_rect = match reserve_one(
        desktop,
        &mut tracked,
        top_hwnd,
        AppBarEdge::Top,
        desired_top,
        force_register,
    ) {
        Ok(rect) => rect,
        Err(error) => return reservation_failed(env, tracked, force_register, &error.to_string()),
    };
    abort_if_stale!();
    let bottom_rect = match reserve_one(
        desktop,
        &mut tracked,
        bottom_hwnd,
        AppBarEdge::Bottom,
        desired_bottom,
        force_register,
    ) {
        Ok(rect) => rect,
        Err(error) => return reservation_failed(env, tracked, force_register, &error.to_string()),
    };
    abort_if_stale!();

    let reserved_area = reserved_work_area(geometry.monitor_rect, top_rect, bottom_rect);
    let _ = desktop.set_work_area(reserved_area);
    abort_if_stale!();

    let live = if monitor_changed || force_register {
        desktop.live_taskbars()
    } else {
        Vec::new()
    };
    let moved_top = desktop.move_window(top_hwnd, top_rect);
    abort_if_stale!();
    let placed = moved_top.and_then(|()| desktop.move_window(bottom_hwnd, bottom_rect));

    let baseline = (monitor_changed || force_register).then(|| {
        fresh_baseline(
            &live,
            geometry.monitor_rect,
            snapshot.baseline,
            monitor_changed,
        )
    });
    let layout_unchanged;
    let geometry_changed;
    {
        let mut state = env.runtime.lock_or_recover();
        if !still_current(&state, snapshot) || (env.exit_accepted)() {
            let torn_down = (env.exit_accepted)()
                || state.cleaned_up
                || state.activation_phase != ActivationPhase::CommittedReserved;
            if !torn_down {
                // A resize changed the layout underneath us; keep our
                // registrations tracked and let the retry converge.
                put_back_tracked_appbars(&mut state, tracked);
                return Outcome::Busy;
            }
            drop(state);
            return abandon(desktop, env, snapshot, tracked);
        }
        let committed = ShellSurfaceLayout {
            monitor_rect: geometry.monitor_rect,
            top_rect,
            bottom_rect,
            ..layout
        };
        layout_unchanged = same_layout(&committed, &layout);
        // A display/DPI/taskbar-restart re-arms re-query handling; otherwise the
        // latch (and its growing cooldown) carries over.
        geometry_changed = force_register
            || monitor_changed
            || rect_thickness(top_rect, AppBarEdge::Top)
                != rect_thickness(layout.top_rect, AppBarEdge::Top)
            || rect_thickness(bottom_rect, AppBarEdge::Bottom)
                != rect_thickness(layout.bottom_rect, AppBarEdge::Bottom);
        if geometry_changed {
            state.query_latch = None;
        }
        state.shell_layout = Some(committed);
        state.bar_heights_logical = Some(heights);
        state.work_area_repair_failures = 0;
        put_back_tracked_appbars(&mut state, tracked);
        if let Some(baseline) = baseline {
            state.baseline_work_area = Some(baseline);
        }
    }
    if let Some(baseline) = baseline {
        note_baseline(baseline, geometry.monitor_rect);
    }
    desktop.layout_committed(bottom_rect.top);
    match placed {
        // Re-reserving produced exactly the committed layout and nothing about
        // the geometry changed: that is a no-op for the planner's loop breaker.
        Ok(()) if layout_unchanged && !geometry_changed => Outcome::Unchanged,
        Ok(()) => Outcome::Changed,
        Err(error) => {
            tracing::warn!(
                "lifecycle relayout: moving the bars failed: {}",
                crate::observability::one_line(&error)
            );
            Outcome::Failed
        }
    }
}

fn reserve_one(
    desktop: &mut impl Desktop,
    tracked: &mut Vec<isize>,
    hwnd: HWND,
    edge: AppBarEdge,
    desired: RECT,
    force_register: bool,
) -> AppResult<RECT> {
    if force_register {
        desktop.register(hwnd, true)?;
        tracked.push(hwnd.0 as isize);
    }
    desktop.reserve(hwnd, edge, desired)
}

fn reservation_failed(
    env: &Env,
    tracked: Vec<isize>,
    force_register: bool,
    error: &str,
) -> Outcome {
    tracing::warn!(
        "lifecycle relayout: AppBar reservation failed: {}",
        crate::observability::one_line(error)
    );
    if force_register {
        // Whatever did register must stay tracked so cleanup removes it.
        {
            let mut state = env.runtime.lock_or_recover();
            put_back_tracked_appbars(&mut state, tracked);
        }
    } else {
        FORCE_NEXT_REGISTRATION.store(true, Ordering::Release);
    }
    Outcome::Failed
}

/// The attempt was overtaken. After a teardown, release what we registered and
/// leave the work area on cleanup's baseline; after a concurrent resize, keep
/// the registrations tracked and let the retry converge without touching the
/// work area (the resize owns it now).
fn abandon(
    desktop: &mut impl Desktop,
    env: &Env,
    snapshot: &Snapshot,
    mut tracked: Vec<isize>,
) -> Outcome {
    if is_torn_down(env) {
        let _ = unregister_tracked_appbars_with(&mut tracked, |hwnd| desktop.unregister(hwnd));
        reset_stale_work_area(snapshot.baseline, &mut |rect| desktop.set_work_area(rect));
        return Outcome::Skipped;
    }
    {
        let mut state = env.runtime.lock_or_recover();
        put_back_tracked_appbars(&mut state, tracked);
    }
    Outcome::Busy
}

/// Monitor minus an Explorer taskbar on any of its four edges.
pub(crate) fn baseline_for_taskbar(
    monitor: RECT,
    edge: TaskbarEdge,
    taskbar: RECT,
) -> Option<RECT> {
    if !rect_has_area(taskbar) {
        return None;
    }
    let baseline = match edge {
        TaskbarEdge::Bottom => RECT {
            bottom: taskbar.top,
            ..monitor
        },
        TaskbarEdge::Top => RECT {
            top: taskbar.bottom,
            ..monitor
        },
        TaskbarEdge::Left => RECT {
            left: taskbar.right,
            ..monitor
        },
        TaskbarEdge::Right => RECT {
            right: taskbar.left,
            ..monitor
        },
    };
    let inside = baseline.left >= monitor.left
        && baseline.top >= monitor.top
        && baseline.right <= monitor.right
        && baseline.bottom <= monitor.bottom;
    (rect_has_area(baseline) && inside).then_some(baseline)
}

/// Baseline work area for a (possibly new) monitor. Unknown taskbar geometry
/// keeps the previous baseline while the monitor is unchanged; on a new
/// monitor the whole monitor is the only safe answer.
pub(crate) fn fresh_baseline(
    live: &[ExplorerTaskbarSnapshot],
    monitor: RECT,
    previous: Option<RECT>,
    monitor_changed: bool,
) -> RECT {
    let from_taskbar = live
        .iter()
        .find(|snapshot| {
            snapshot.identity.class_name == ExplorerTaskbarClass::Primary
                && snapshot.monitor_rect == monitor
        })
        .and_then(|snapshot| baseline_for_taskbar(monitor, snapshot.edge, snapshot.taskbar_rect));
    match (from_taskbar, previous, monitor_changed) {
        (Some(baseline), _, _) => baseline,
        (None, Some(previous), false) => previous,
        (None, _, _) => monitor,
    }
}

pub(crate) fn note_baseline(baseline: RECT, monitor: RECT) {
    marker::note_baseline(rect4(baseline), rect4(monitor));
    explorer::refresh_hidden_marker();
}

// ----------------------------------------------------------- taskbar rehide

/// Explorer taskbar operations behind a seam.
pub(super) trait TaskbarEnv {
    fn live(&mut self) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError>;
    /// Writes the crash marker, then hides the window.
    fn hide(&mut self, snapshot: ExplorerTaskbarSnapshot) -> Result<bool, WindowsError>;
    fn is_visible(&mut self, snapshot: &ExplorerTaskbarSnapshot) -> bool;
}

/// Re-hides every taskbar this shell owns against the LIVE taskbars: rebases the
/// owned snapshots onto the current monitor, lets the guards' reconcile logic
/// replace recreated windows, then verifies on a fresh enumeration that no
/// owned class is still visible. `Busy` while Explorer has no taskbar yet or a
/// taskbar is still showing.
pub(super) fn rehide_with(
    env: &mut impl TaskbarEnv,
    owned: &mut Vec<ExplorerTaskbarSnapshot>,
    all_monitors: bool,
    old_monitor: RECT,
    new_monitor: RECT,
) -> Outcome {
    let live = match env.live() {
        Ok(live) => live,
        Err(_) => return Outcome::Failed,
    };
    if live.is_empty() {
        return Outcome::Busy; // Explorer has not created its taskbar yet
    }
    if owned.is_empty() {
        return Outcome::Unchanged; // we never hid a taskbar
    }
    let rebased = explorer::rebase_owned_snapshots(owned, old_monitor, new_monitor, &live);
    let mut hide = |snapshot: ExplorerTaskbarSnapshot| env.hide(snapshot);
    let reconciled = if all_monitors {
        explorer::reconcile_owned_taskbars_core(owned.clone(), live, &mut hide)
    } else {
        explorer::reconcile_primary_taskbar_ownership_core(
            owned.clone(),
            live.into_iter()
                .filter(|snapshot| snapshot.monitor_rect == new_monitor)
                .collect(),
            new_monitor,
            &mut hide,
        )
    };
    let (next, recreations, failures) = match reconciled {
        Ok(result) => result,
        Err(_) => return Outcome::Failed,
    };
    *owned = next;
    let after = match env.live() {
        Ok(after) => after,
        Err(_) => return Outcome::Failed,
    };
    let mut still_visible = false;
    for snapshot in &after {
        let eligible = all_monitors
            || (snapshot.identity.class_name == ExplorerTaskbarClass::Primary
                && snapshot.monitor_rect == new_monitor);
        // Only taskbars matching something we own (same class on the same
        // monitor, after the rebase) count: a visible taskbar on a monitor we
        // never hid (or that the user hides themselves) is not ours to fight.
        let owned_class = owned.iter().any(|entry| {
            entry.originally_visible
                && entry.identity.class_name == snapshot.identity.class_name
                && entry.monitor_rect == snapshot.monitor_rect
        });
        if eligible && owned_class && env.is_visible(snapshot) {
            still_visible = true;
        }
    }
    if still_visible || failures > 0 {
        return Outcome::Busy;
    }
    if recreations > 0 || rebased {
        Outcome::Changed
    } else {
        Outcome::Unchanged
    }
}

/// After an Explorer restart, a display change or `ABN_STATECHANGE`: make sure
/// every taskbar this shell owns is hidden again.
pub(crate) fn rehide_taskbars(app: &AppHandle) -> Outcome {
    if crate::graceful_exit::is_exit_accepted(app) {
        return Outcome::Skipped;
    }
    let runtime = app.state::<Mutex<ShellRuntimeState>>();
    let (v2, legacy, old_monitor) = {
        let Ok(state) = runtime.try_lock() else {
            return Outcome::Busy;
        };
        if state.cleaned_up || state.activation_phase != ActivationPhase::CommittedReserved {
            return Outcome::Skipped;
        }
        (
            state.hidden_explorer_taskbars_v2.clone(),
            state.legacy_taskbar_guard_owned.clone(),
            state.shell_layout.map(|layout| layout.monitor_rect),
        )
    };
    let Some(old_monitor) = old_monitor else {
        return Outcome::Skipped;
    };
    let new_monitor = primary_geometry().map_or(old_monitor, |geometry| geometry.monitor_rect);
    let (owned, all_monitors) = match (&v2, &legacy) {
        (Some(owned), _) => (Arc::clone(owned), true),
        (None, Some(owned)) => (Arc::clone(owned), false),
        (None, None) => return Outcome::Unchanged, // we never hid a taskbar
    };
    // The legacy guard filters live taskbars by monitor; keep it current.
    explorer::set_guard_monitor_rect(new_monitor);
    let outcome = {
        let mut snapshots = owned.lock_or_recover();
        rehide_with(
            &mut RealTaskbarEnv,
            &mut snapshots,
            all_monitors,
            old_monitor,
            new_monitor,
        )
    };
    explorer::request_taskbar_reconcile();
    outcome
}

struct RealTaskbarEnv;

impl TaskbarEnv for RealTaskbarEnv {
    fn live(&mut self) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
        explorer::all_taskbar_snapshots()
    }

    fn hide(&mut self, snapshot: ExplorerTaskbarSnapshot) -> Result<bool, WindowsError> {
        explorer::hide_taskbar_with_marker(snapshot)
    }

    fn is_visible(&mut self, snapshot: &ExplorerTaskbarSnapshot) -> bool {
        explorer::snapshot_is_visible(snapshot)
    }
}

// ------------------------------------------------------------ real desktop

struct AppDesktop<'a> {
    app: &'a AppHandle,
}

impl Desktop for AppDesktop<'_> {
    fn primary_geometry(&mut self) -> AppResult<PrimaryGeometry> {
        primary_geometry()
    }

    fn settings_heights(&mut self) -> (f64, f64) {
        match crate::settings::load_shell_settings_for_app(self.app) {
            Ok(settings) => (
                settings.ui.top_bar_height_logical,
                settings.ui.bottom_bar_height_logical,
            ),
            Err(_) => (TOP_BAR_HEIGHT_LOGICAL, BOTTOM_BAR_HEIGHT_LOGICAL),
        }
    }

    fn register(&mut self, hwnd: HWND, tolerate_stale: bool) -> AppResult<()> {
        match register_appbar(hwnd) {
            Ok(()) => Ok(()),
            Err(_) if tolerate_stale => {
                // Explorer did not restart after all and still knows this bar:
                // drop that registration so ABM_NEW can succeed.
                let _ = unregister_appbar(hwnd);
                register_appbar(hwnd)
            }
            Err(error) => Err(error),
        }
    }

    fn unregister(&mut self, hwnd: HWND) -> AppResult<()> {
        unregister_appbar(hwnd)
    }

    fn query_pos(&mut self, hwnd: HWND, edge: AppBarEdge, desired: RECT) -> AppResult<RECT> {
        let mut data = new_appbar_data(hwnd, desired);
        data.uEdge = edge.as_u32();
        let thickness = rect_thickness(desired, edge);
        // SAFETY: `data` is a live, correctly initialized APPBARDATA.
        unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
        }
        Ok(normalize_rect_thickness(data.rc, edge, thickness))
    }

    fn reserve(&mut self, hwnd: HWND, edge: AppBarEdge, desired: RECT) -> AppResult<RECT> {
        reserve_appbar(hwnd, edge, desired)
    }

    fn window_rect(&mut self, hwnd: HWND) -> AppResult<WindowRectSnapshot> {
        runtime_window_rect(hwnd)
    }

    fn move_window(&mut self, hwnd: HWND, rect: RECT) -> AppResult<()> {
        move_window_to_rect(hwnd, rect)
    }

    fn park(&mut self, layout: ShellSurfaceLayout) -> AppResult<()> {
        park_shell_surface_windows(layout)
    }

    fn work_area(&mut self) -> AppResult<RECT> {
        get_work_area()
    }

    fn set_work_area(&mut self, rect: RECT) -> AppResult<()> {
        set_work_area(rect)
    }

    fn live_taskbars(&mut self) -> Vec<ExplorerTaskbarSnapshot> {
        explorer::all_taskbar_snapshots().unwrap_or_default()
    }

    fn rebase_owned_taskbars(&mut self, old: RECT, new: RECT) {
        explorer::set_guard_monitor_rect(new);
        let live = explorer::all_taskbar_snapshots().unwrap_or_default();
        let runtime = self.app.state::<Mutex<ShellRuntimeState>>();
        let arcs = {
            let state = runtime.lock_or_recover();
            (
                state.hidden_explorer_taskbars_v2.clone(),
                state.legacy_taskbar_guard_owned.clone(),
            )
        };
        for owned in [arcs.0, arcs.1].into_iter().flatten() {
            {
                let mut snapshots = owned.lock_or_recover();
                explorer::rebase_owned_snapshots(&mut snapshots, old, new, &live);
            }
        }
    }

    fn layout_committed(&mut self, bottom_top: i32) {
        let _ = crate::shell_windows::reposition_speech_indicator(self.app, bottom_top);
    }
}

/// `ABM_ACTIVATE` / `ABM_WINDOWPOSCHANGED` forwarding (Explorer keeps z-order
/// and its own bookkeeping right). Fire-and-forget; the result is not an error.
pub(crate) fn forward_appbar_message(hwnd: isize, message: u32, lparam: isize) {
    let mut data = new_appbar_data(HWND(hwnd as *mut _), RECT::default());
    data.lParam = LPARAM(lparam);
    // SAFETY: `data` is a live, correctly initialized APPBARDATA.
    unsafe {
        SHAppBarMessage(message, &mut data);
    }
}

#[cfg(test)]
#[path = "appbar_ops_tests.rs"]
mod tests;
