#![cfg(target_os = "windows")]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use windows::core::{Error as WindowsError, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    ShowWindow, SW_HIDE, SW_SHOW,
};

const TASKBAR_VISIBILITY_RETRY_ATTEMPTS: usize = 20;
const TASKBAR_VISIBILITY_RETRY_DELAY: Duration = Duration::from_millis(50);
const TASKBAR_RECONCILE_WATCHDOG: Duration = Duration::from_millis(1500);

static RECONCILE_WAKE: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();

pub fn request_taskbar_reconcile() {
    let (generation, wake) = RECONCILE_WAKE.get_or_init(|| (Mutex::new(0), Condvar::new()));
    if let Ok(mut generation) = generation.lock() {
        *generation = generation.wrapping_add(1);
        wake.notify_all();
    }
}

pub fn wait_for_taskbar_reconcile(last_generation: u64) -> u64 {
    let (generation, wake) = RECONCILE_WAKE.get_or_init(|| (Mutex::new(0), Condvar::new()));
    let Ok(generation) = generation.lock() else {
        return last_generation;
    };
    let Ok((generation, _)) =
        wake.wait_timeout_while(generation, TASKBAR_RECONCILE_WATCHDOG, |generation| {
            *generation == last_generation
        })
    else {
        return last_generation;
    };
    *generation
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerTaskbarClass {
    Primary,
    Secondary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarEdge {
    Left,
    Top,
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplorerTaskbarIdentity {
    pub hwnd: isize,
    pub process_id: u32,
    pub class_name: ExplorerTaskbarClass,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplorerTaskbarSnapshot {
    pub identity: ExplorerTaskbarIdentity,
    pub monitor_rect: RECT,
    pub taskbar_rect: RECT,
    pub edge: TaskbarEdge,
    pub originally_visible: bool,
    pub hidden_by_jasonshell: bool,
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub struct ExplorerTaskbarModel {
    pub tracked: Vec<ExplorerTaskbarSnapshot>,
    pub hidden: Vec<ExplorerTaskbarSnapshot>,
    pub recreation_failures: u64,
    pub hide_failures: u64,
    pub last_error: Option<String>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerTaskbarFakeOp {
    Hide(isize),
    Restore(isize),
}

impl ExplorerTaskbarSnapshot {
    pub fn baseline_work_area(self, primary_monitor_rect: RECT) -> Option<RECT> {
        if self.edge != TaskbarEdge::Bottom || self.monitor_rect != primary_monitor_rect {
            return None;
        }
        Some(RECT {
            left: primary_monitor_rect.left,
            top: primary_monitor_rect.top,
            right: primary_monitor_rect.right,
            bottom: self.taskbar_rect.top,
        })
    }
}

/// Marker file written (in the per-user state dir) before JasonShell hides the
/// Explorer taskbar and removed after it is shown again. A marker that is still
/// present at startup means a previous run hid the taskbar and died.
pub(crate) const HIDDEN_MARKER_FILE_NAME: &str = "taskbar-hidden-by-jasonshell.marker";

/// A leftover marker means the taskbar is hidden by us, not by the user.
pub(crate) fn effective_originally_visible(observed_visible: bool, marker_present: bool) -> bool {
    observed_visible || marker_present
}

pub(crate) fn write_hidden_marker(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // First line stays `hidden` (legacy readers only test presence); the v2
    // lines tell the out-of-process watchdog who owns it and what to restore.
    std::fs::write(
        dir.join(HIDDEN_MARKER_FILE_NAME),
        crate::shell_lifecycle::marker::render_current(),
    )
}

pub(crate) fn hidden_marker_present(dir: &Path) -> bool {
    dir.join(HIDDEN_MARKER_FILE_NAME).is_file()
}

pub(crate) fn clear_hidden_marker(dir: &Path) -> io::Result<()> {
    match std::fs::remove_file(dir.join(HIDDEN_MARKER_FILE_NAME)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Stable per-user state dir that does not need a Tauri `AppHandle`
/// (`%LOCALAPPDATA%\JasonShell\state`).
#[cfg(not(test))]
pub(crate) fn hidden_marker_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    base.is_absolute()
        .then(|| base.join("JasonShell").join("state"))
}

/// Tests never touch the user's real marker.
#[cfg(test)]
pub(crate) fn hidden_marker_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("jasonshell-test-state-{}", std::process::id())))
}

fn startup_marker_present() -> bool {
    hidden_marker_dir().is_some_and(|dir| hidden_marker_present(&dir))
}

fn persist_hidden_marker() {
    if let Some(dir) = hidden_marker_dir() {
        // Serialized with the watchdog's check-and-delete so a restore decided
        // for a dead shell can never delete the marker a new shell just wrote.
        let _lock = crate::shell_lifecycle::win::marker_lock(Duration::from_millis(500));
        if let Err(error) = write_hidden_marker(&dir) {
            tracing::error!(
                "Failed to persist taskbar hidden marker: {}",
                crate::observability::one_line(&error)
            );
        }
    }
}

/// Writes the crash marker, then hides the taskbar window.
pub(crate) fn hide_taskbar_with_marker(
    snapshot: ExplorerTaskbarSnapshot,
) -> Result<bool, WindowsError> {
    persist_hidden_marker();
    set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)
}

/// Monitor rectangle the legacy taskbar guard filters live taskbars by. A
/// resolution or primary-monitor change updates it; a by-value copy taken at
/// guard start would go stale and the guard would never re-hide a recreated
/// taskbar.
static GUARD_MONITOR: Mutex<Option<RECT>> = Mutex::new(None);

pub(crate) fn set_guard_monitor_rect(rect: RECT) {
    if let Ok(mut current) = GUARD_MONITOR.lock() {
        *current = Some(rect);
    }
}

pub(crate) fn guard_monitor_rect() -> Option<RECT> {
    GUARD_MONITOR.lock().ok().and_then(|current| *current)
}

/// Moves owned snapshots onto the current monitor geometry. An owned taskbar
/// that is still alive (same hwnd/pid/class) takes its live rectangle and edge;
/// one that was recreated on a changed monitor keeps its identity but is
/// re-homed from the old monitor rectangle to the new one so reconcile can
/// still recognize its replacement. Returns whether anything changed.
pub(crate) fn rebase_owned_snapshots(
    owned: &mut [ExplorerTaskbarSnapshot],
    old_monitor: RECT,
    new_monitor: RECT,
    live: &[ExplorerTaskbarSnapshot],
) -> bool {
    let mut changed = false;
    for entry in owned.iter_mut() {
        let alive = live
            .iter()
            .find(|candidate| candidate.identity == entry.identity);
        let rebased = match alive {
            Some(candidate) => ExplorerTaskbarSnapshot {
                monitor_rect: candidate.monitor_rect,
                taskbar_rect: candidate.taskbar_rect,
                edge: candidate.edge,
                ..*entry
            },
            None if entry.monitor_rect == old_monitor => ExplorerTaskbarSnapshot {
                monitor_rect: new_monitor,
                ..*entry
            },
            None => *entry,
        };
        if rebased != *entry {
            *entry = rebased;
            changed = true;
        }
    }
    changed
}

/// Rewrites the marker with the latest baseline/owner data, but only while a
/// marker exists (this shell currently owns a hidden taskbar).
pub(crate) fn refresh_hidden_marker() {
    if startup_marker_present() {
        persist_hidden_marker();
    }
}

/// Read-only visibility of a snapshotted taskbar window.
pub(crate) fn snapshot_is_visible(snapshot: &ExplorerTaskbarSnapshot) -> bool {
    unsafe { IsWindowVisible(HWND(snapshot.identity.hwnd as *mut _)) }.as_bool()
}

unsafe extern "system" fn show_tray_window(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    if current_taskbar_class(hwnd).is_some() {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    BOOL(1)
}

/// Panic/crash safety net: shows every Explorer taskbar again when a hidden
/// marker says this process (or a previous one) hid it. Takes no locks, so it
/// is safe to call from a panic hook while other locks may be poisoned/held.
pub(crate) fn emergency_restore_taskbar() {
    let Some(dir) = hidden_marker_dir() else {
        return;
    };
    if !hidden_marker_present(&dir) {
        return;
    }
    // The marker stays: the work area and AppBars are not restored here, so the
    // next start must still treat the taskbar as hidden by JasonShell.
    unsafe {
        let _ = EnumWindows(Some(show_tray_window), LPARAM(0));
    }
}

/// Live taskbars the legacy suppression rule targets (see
/// `is_legacy_suppression_target`): the primary-class taskbar wherever it lives
/// plus anything on the primary monitor.
pub fn primary_taskbar_snapshots(
    primary_monitor_rect: RECT,
) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
    Ok(select_legacy_suppression_targets(
        all_taskbar_snapshots()?,
        primary_monitor_rect,
    ))
}

pub fn all_taskbar_snapshots() -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
    let mut snapshots = Vec::new();
    unsafe {
        EnumWindows(
            Some(enum_taskbars),
            LPARAM((&mut snapshots as *mut Vec<_>) as isize),
        )?;
    }
    Ok(snapshots)
}

/// Monitor rectangles that still carry Explorer's own secondary taskbar (`Shell_SecondaryTrayWnd`, present while
/// Windows' "Show taskbar on all displays" is on). Read-only: JasonShell never hides these; the opt-in secondary
/// strips simply skip such monitors.
pub fn secondary_taskbar_monitor_rects() -> Vec<RECT> {
    all_taskbar_snapshots()
        .map(|snapshots| {
            snapshots
                .into_iter()
                .filter(|snapshot| snapshot.identity.class_name == ExplorerTaskbarClass::Secondary)
                .map(|snapshot| snapshot.monitor_rect)
                .collect()
        })
        .unwrap_or_default()
}

pub fn revalidate_snapshot_identity(snapshot: &ExplorerTaskbarSnapshot) -> bool {
    if !validate_identity(snapshot) {
        return false;
    }
    let hwnd = HWND(snapshot.identity.hwnd as *mut _);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return false;
    }
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != snapshot.identity.process_id {
        return false;
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return false;
    }
    if current_taskbar_class(hwnd) != Some(snapshot.identity.class_name) {
        return false;
    }
    if current_taskbar_monitor_rect(hwnd) != Some(snapshot.monitor_rect) {
        return false;
    }
    let current_edge = classify_taskbar_edge(snapshot.monitor_rect, rect);
    current_edge == snapshot.edge
}

pub fn classify_taskbar_edge(monitor_rect: RECT, taskbar_rect: RECT) -> TaskbarEdge {
    let horizontal_span =
        taskbar_rect.left <= monitor_rect.left + 1 && taskbar_rect.right >= monitor_rect.right - 1;
    let vertical_span =
        taskbar_rect.top <= monitor_rect.top + 1 && taskbar_rect.bottom >= monitor_rect.bottom - 1;
    if horizontal_span {
        if taskbar_rect.top <= monitor_rect.top + 1 {
            TaskbarEdge::Top
        } else {
            TaskbarEdge::Bottom
        }
    } else if vertical_span {
        if taskbar_rect.left <= monitor_rect.left + 1 {
            TaskbarEdge::Left
        } else {
            TaskbarEdge::Right
        }
    } else if taskbar_rect.top <= monitor_rect.top + 1 {
        TaskbarEdge::Top
    } else if taskbar_rect.bottom >= monitor_rect.bottom - 1 {
        TaskbarEdge::Bottom
    } else if taskbar_rect.left <= monitor_rect.left + 1 {
        TaskbarEdge::Left
    } else {
        TaskbarEdge::Right
    }
}

/// Legacy (non-v2) suppression hides every live Explorer taskbar that is either
/// the primary-class `Shell_TrayWnd` (wherever Explorer put it: it owns the
/// Start/Win-key reveal) or any taskbar on the shell's primary monitor.
/// Secondary-class taskbars on other monitors are never touched.
pub(crate) fn is_legacy_suppression_target(
    snapshot: &ExplorerTaskbarSnapshot,
    primary_monitor_rect: RECT,
) -> bool {
    snapshot.identity.class_name == ExplorerTaskbarClass::Primary
        || snapshot.monitor_rect == primary_monitor_rect
}

/// Pure selector over a full enumeration for the legacy suppression rule.
pub(crate) fn select_legacy_suppression_targets(
    all: Vec<ExplorerTaskbarSnapshot>,
    primary_monitor_rect: RECT,
) -> Vec<ExplorerTaskbarSnapshot> {
    all.into_iter()
        .filter(|snapshot| is_legacy_suppression_target(snapshot, primary_monitor_rect))
        .collect()
}

/// Startup legacy hide. Returns every target (hidden or not) so the guard keeps
/// enforcing: `hidden_by_jasonshell` reflects whether the hide succeeded, and a
/// prehidden target is returned untouched (never hidden, never restored).
pub fn hide_primary_taskbars_if_needed(
    primary_monitor_rect: RECT,
) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
    let marker_present = startup_marker_present();
    let mut owned = Vec::new();
    for mut snapshot in primary_taskbar_snapshots(primary_monitor_rect)? {
        snapshot.originally_visible =
            effective_originally_visible(snapshot.originally_visible, marker_present);
        if !snapshot.originally_visible {
            owned.push(snapshot);
            continue;
        }
        // Same locked writer as every other hide path (serialized with the watchdog).
        persist_hidden_marker();
        let hidden_by_jasonshell =
            set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)?;
        if !hidden_by_jasonshell {
            tracing::warn!("Explorer taskbar remained visible after hide retries; startup will continue with guard enforcement");
        }
        owned.push(ExplorerTaskbarSnapshot {
            hidden_by_jasonshell,
            ..snapshot
        });
    }
    Ok(owned)
}

pub fn hide_taskbars_if_needed(
    snapshots: Vec<ExplorerTaskbarSnapshot>,
) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
    let marker_present = startup_marker_present();
    let snapshots = snapshots
        .into_iter()
        .map(|snapshot| ExplorerTaskbarSnapshot {
            originally_visible: effective_originally_visible(
                snapshot.originally_visible,
                marker_present,
            ),
            ..snapshot
        })
        .collect::<Vec<_>>();
    let mut hide = |snapshot: ExplorerTaskbarSnapshot| -> Result<bool, WindowsError> {
        persist_hidden_marker();
        set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)
    };
    Ok(hide_taskbars_core(snapshots, &mut hide)?.0)
}

pub fn enforce_taskbar_hidden(snapshot: ExplorerTaskbarSnapshot) -> Result<bool, WindowsError> {
    persist_hidden_marker();
    set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)
}

pub fn reconcile_owned_taskbars(
    owned: &mut Vec<ExplorerTaskbarSnapshot>,
) -> Result<(), WindowsError> {
    let current = all_taskbar_snapshots()?;
    let mut hide = |snapshot: ExplorerTaskbarSnapshot| -> Result<bool, WindowsError> {
        persist_hidden_marker();
        set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)
    };
    let (next, recreated, failures) =
        reconcile_owned_taskbars_core(owned.clone(), current.clone(), &mut hide)?;
    *owned = next;
    let recreations = recreated;
    let hide_failures = failures;
    let hidden = owned
        .iter()
        .filter(|snapshot| snapshot.hidden_by_jasonshell && revalidate_snapshot_identity(snapshot))
        .count() as u64;
    crate::task_windows::note_explorer_taskbar_reconcile(
        current.len() as u64,
        hidden,
        recreations,
        hide_failures,
        (hide_failures > 0).then_some("Explorer taskbar hide verification failed"),
    );
    Ok(())
}

pub fn reconcile_primary_taskbar_ownership(
    owned: &mut Vec<ExplorerTaskbarSnapshot>,
    primary_monitor_rect: RECT,
) -> Result<(), WindowsError> {
    let current = primary_taskbar_snapshots(primary_monitor_rect)?;
    let mut hide = |snapshot: ExplorerTaskbarSnapshot| -> Result<bool, WindowsError> {
        persist_hidden_marker();
        set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), false)
    };
    let (next, _, _) = reconcile_primary_taskbar_ownership_core(
        owned.clone(),
        current,
        primary_monitor_rect,
        &mut hide,
    )?;
    *owned = next;
    Ok(())
}

pub(crate) fn reconcile_primary_taskbar_ownership_core(
    mut owned: Vec<ExplorerTaskbarSnapshot>,
    current: Vec<ExplorerTaskbarSnapshot>,
    primary_monitor_rect: RECT,
    hide_taskbar: &mut impl FnMut(ExplorerTaskbarSnapshot) -> Result<bool, WindowsError>,
) -> Result<(Vec<ExplorerTaskbarSnapshot>, u64, u64), WindowsError> {
    let mut hide_failures = 0_u64;
    let mut recreations = 0_u64;
    let live_hwnds: Vec<isize> = current.iter().map(|s| s.identity.hwnd).collect();
    let mut seen_hwnds: Vec<isize> = Vec::new();
    for snapshot in current {
        if !is_legacy_suppression_target(&snapshot, primary_monitor_rect) {
            continue;
        }
        // A repeated hwnd is handled once per pass.
        if seen_hwnds.contains(&snapshot.identity.hwnd) {
            continue;
        }
        seen_hwnds.push(snapshot.identity.hwnd);
        if let Some(existing_index) = owned
            .iter()
            .position(|existing| existing.identity.hwnd == snapshot.identity.hwnd)
        {
            let existing = owned[existing_index];
            if existing.identity == snapshot.identity {
                if should_retry_owned_taskbar_hide(&existing) && snapshot.originally_visible {
                    if hide_taskbar(snapshot)? {
                        owned[existing_index] = ExplorerTaskbarSnapshot {
                            hidden_by_jasonshell: true,
                            ..snapshot
                        };
                        recreations = recreations.saturating_add(1);
                    } else {
                        hide_failures = hide_failures.saturating_add(1);
                    }
                } else {
                    // No hide needed: follow the live window if it moved monitor/edge.
                    owned[existing_index] = ExplorerTaskbarSnapshot {
                        monitor_rect: snapshot.monitor_rect,
                        taskbar_rect: snapshot.taskbar_rect,
                        edge: snapshot.edge,
                        ..existing
                    };
                }
            } else if should_retry_owned_taskbar_hide(&existing)
                && snapshot.originally_visible
                && existing.identity.class_name == snapshot.identity.class_name
                && existing.monitor_rect == snapshot.monitor_rect
                && existing.edge == snapshot.edge
            {
                if hide_taskbar(snapshot)? {
                    owned[existing_index] = ExplorerTaskbarSnapshot {
                        hidden_by_jasonshell: true,
                        ..snapshot
                    };
                    recreations = recreations.saturating_add(1);
                } else {
                    hide_failures = hide_failures.saturating_add(1);
                }
            }
            continue;
        }
        // Prehidden targets are never hidden or owned.
        if !snapshot.originally_visible {
            continue;
        }
        // A target not owned by hwnd is either the recreation of an owned entry
        // (same class/monitor/edge: replace in place) or a fresh target (push).
        // A failed hide pushes nothing, so `owned` cannot grow on every pass.
        let replace_index = owned.iter().position(|existing| {
            should_retry_owned_taskbar_hide(existing)
                && existing.identity.class_name == snapshot.identity.class_name
                && existing.monitor_rect == snapshot.monitor_rect
                && existing.edge == snapshot.edge
        });
        if hide_taskbar(snapshot)? {
            let hidden = ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: true,
                ..snapshot
            };
            match replace_index {
                Some(index) => owned[index] = hidden,
                None => owned.push(hidden),
            }
            // Only the primary-class taskbar migrates across monitors on an Explorer
            // restart, so only a Primary owned entry whose hwnd is gone is dead and
            // dropped (it would otherwise block the crash marker). `current` is
            // pre-filtered to targets: a live hidden Secondary that stopped being a
            // target is absent from it but must stay owned so it is restored.
            if hidden.identity.class_name == ExplorerTaskbarClass::Primary {
                owned.retain(|entry| {
                    entry.identity.hwnd == hidden.identity.hwnd
                        || entry.identity.class_name != ExplorerTaskbarClass::Primary
                        || live_hwnds.contains(&entry.identity.hwnd)
                });
            }
            recreations = recreations.saturating_add(1);
        } else {
            hide_failures = hide_failures.saturating_add(1);
        }
    }
    Ok((owned, recreations, hide_failures))
}

pub(crate) fn reconcile_owned_taskbars_core(
    mut owned: Vec<ExplorerTaskbarSnapshot>,
    current: Vec<ExplorerTaskbarSnapshot>,
    hide_taskbar: &mut impl FnMut(ExplorerTaskbarSnapshot) -> Result<bool, WindowsError>,
) -> Result<(Vec<ExplorerTaskbarSnapshot>, u64, u64), WindowsError> {
    let mut hide_failures = 0_u64;
    let mut recreations = 0_u64;
    for snapshot in current {
        if let Some(existing_index) = owned
            .iter()
            .position(|existing| existing.identity.hwnd == snapshot.identity.hwnd)
        {
            let existing = owned[existing_index];
            if existing.identity == snapshot.identity {
                if should_retry_owned_taskbar_hide(&existing) && snapshot.originally_visible {
                    if hide_taskbar(snapshot)? {
                        owned[existing_index] = ExplorerTaskbarSnapshot {
                            hidden_by_jasonshell: true,
                            ..snapshot
                        };
                        recreations = recreations.saturating_add(1);
                    } else {
                        hide_failures = hide_failures.saturating_add(1);
                    }
                }
            } else if should_retry_owned_taskbar_hide(&existing)
                && snapshot.originally_visible
                && existing.identity.class_name == snapshot.identity.class_name
                && existing.monitor_rect == snapshot.monitor_rect
                && existing.edge == snapshot.edge
            {
                if hide_taskbar(snapshot)? {
                    owned[existing_index] = ExplorerTaskbarSnapshot {
                        hidden_by_jasonshell: true,
                        ..snapshot
                    };
                    recreations = recreations.saturating_add(1);
                } else {
                    hide_failures = hide_failures.saturating_add(1);
                }
            }
            continue;
        }
        let replaces_owned = owned.iter().any(|existing| {
            should_retry_owned_taskbar_hide(existing)
                && existing.identity.class_name == snapshot.identity.class_name
                && existing.monitor_rect == snapshot.monitor_rect
                && existing.edge == snapshot.edge
        });
        if !replaces_owned || !snapshot.originally_visible {
            continue;
        }
        if hide_taskbar(snapshot)? {
            if let Some(existing_index) = owned.iter().position(|existing| {
                should_retry_owned_taskbar_hide(existing)
                    && existing.identity.class_name == snapshot.identity.class_name
                    && existing.monitor_rect == snapshot.monitor_rect
                    && existing.edge == snapshot.edge
            }) {
                owned[existing_index] = ExplorerTaskbarSnapshot {
                    hidden_by_jasonshell: true,
                    ..snapshot
                };
            } else {
                owned.push(ExplorerTaskbarSnapshot {
                    hidden_by_jasonshell: true,
                    ..snapshot
                });
            }
            recreations = recreations.saturating_add(1);
        } else {
            hide_failures = hide_failures.saturating_add(1);
        }
    }
    Ok((owned, recreations, hide_failures))
}

fn should_retry_owned_taskbar_hide(snapshot: &ExplorerTaskbarSnapshot) -> bool {
    snapshot.originally_visible
}

fn hide_taskbars_core(
    snapshots: Vec<ExplorerTaskbarSnapshot>,
    hide_taskbar: &mut impl FnMut(ExplorerTaskbarSnapshot) -> Result<bool, WindowsError>,
) -> Result<(Vec<ExplorerTaskbarSnapshot>, u64), WindowsError> {
    let mut hidden = Vec::new();
    let mut hide_failures = 0_u64;
    for snapshot in snapshots {
        if !snapshot.originally_visible {
            continue;
        }
        if hide_taskbar(snapshot)? {
            hidden.push(ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: true,
                ..snapshot
            });
        } else {
            hide_failures = hide_failures.saturating_add(1);
        }
    }
    Ok((hidden, hide_failures))
}

pub fn restore_taskbar(snapshot: ExplorerTaskbarSnapshot) -> Result<bool, WindowsError> {
    if !snapshot.hidden_by_jasonshell || !snapshot.originally_visible {
        return Ok(true);
    }
    let hwnd = HWND(snapshot.identity.hwnd as *mut _);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return Ok(true); // window is gone: nothing to restore
    }
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid != snapshot.identity.process_id
        || current_taskbar_class(hwnd) != Some(snapshot.identity.class_name)
    {
        return Ok(true); // hwnd was reused by something else
    }
    if !revalidate_snapshot_identity(&snapshot) {
        return Ok(false);
    }
    set_taskbar_visibility(HWND(snapshot.identity.hwnd as *mut _), true)
}

/// The marker may only go once EVERY owned taskbar was shown again; the first
/// success of several must not clear it. An empty list (nothing was hidden)
/// clears it; any failed restore keeps it.
pub(crate) fn should_clear_hidden_marker(restore_results: &[bool]) -> bool {
    restore_results.iter().all(|restored| *restored)
}

/// Call once after all snapshots were restored; clears the marker iff all succeeded.
pub(crate) fn finish_taskbar_restore(restore_results: &[bool]) {
    if !should_clear_hidden_marker(restore_results) {
        return;
    }
    if let Some(dir) = hidden_marker_dir() {
        if let Err(error) = clear_hidden_marker(&dir) {
            tracing::error!(
                "Failed to clear taskbar hidden marker: {}",
                crate::observability::one_line(&error)
            );
        }
    }
}

#[cfg(test)]
pub fn reconcile_taskbars(
    model: &ExplorerTaskbarModel,
    current: Vec<ExplorerTaskbarSnapshot>,
) -> (ExplorerTaskbarModel, Vec<ExplorerTaskbarFakeOp>) {
    let mut next = model.clone();
    next.tracked = current.clone();
    let mut ops = Vec::new();
    for snapshot in current {
        let hidden = next
            .hidden
            .iter()
            .any(|hidden| hidden.identity.hwnd == snapshot.identity.hwnd);
        if snapshot.originally_visible && !hidden {
            ops.push(ExplorerTaskbarFakeOp::Hide(snapshot.identity.hwnd));
        }
    }
    (next, ops)
}

#[cfg(test)]
pub fn safe_restore_plan(
    snapshots: &[ExplorerTaskbarSnapshot],
    mut is_live: impl FnMut(&ExplorerTaskbarSnapshot) -> bool,
) -> (Vec<ExplorerTaskbarSnapshot>, Vec<ExplorerTaskbarFakeOp>) {
    let mut restored = Vec::new();
    let mut ops = Vec::new();
    for snapshot in snapshots.iter().copied() {
        if snapshot.originally_visible && snapshot.hidden_by_jasonshell && is_live(&snapshot) {
            ops.push(ExplorerTaskbarFakeOp::Restore(snapshot.identity.hwnd));
            restored.push(snapshot);
        }
    }
    (restored, ops)
}

fn set_taskbar_visibility(taskbar: HWND, visible: bool) -> Result<bool, WindowsError> {
    for attempt in 0..TASKBAR_VISIBILITY_RETRY_ATTEMPTS {
        unsafe {
            let _ = ShowWindow(taskbar, if visible { SW_SHOW } else { SW_HIDE });
        }
        if unsafe { IsWindowVisible(taskbar) }.as_bool() == visible {
            return Ok(true);
        }
        if attempt + 1 < TASKBAR_VISIBILITY_RETRY_ATTEMPTS {
            thread::sleep(TASKBAR_VISIBILITY_RETRY_DELAY);
        }
    }
    if visible {
        Ok(false)
    } else {
        Ok(!unsafe { IsWindowVisible(taskbar) }.as_bool())
    }
}

unsafe extern "system" fn enum_taskbars(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let snapshots = &mut *(lparam.0 as *mut Vec<ExplorerTaskbarSnapshot>);
    let mut class_buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut class_buf) as usize;
    let class_name = match &class_buf[..len] {
        name if name
            == "Shell_TrayWnd"
                .encode_utf16()
                .collect::<Vec<_>>()
                .as_slice() =>
        {
            Some(ExplorerTaskbarClass::Primary)
        }
        name if name
            == "Shell_SecondaryTrayWnd"
                .encode_utf16()
                .collect::<Vec<_>>()
                .as_slice() =>
        {
            Some(ExplorerTaskbarClass::Secondary)
        }
        _ => None,
    };
    let Some(class_name) = class_name else {
        return BOOL(1);
    };
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
        return BOOL(1);
    }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return BOOL(1);
    }
    let edge = classify_taskbar_edge(mi.rcMonitor, rect);
    snapshots.push(ExplorerTaskbarSnapshot {
        identity: ExplorerTaskbarIdentity {
            hwnd: hwnd.0 as isize,
            process_id: pid,
            class_name,
        },
        monitor_rect: mi.rcMonitor,
        taskbar_rect: rect,
        edge,
        originally_visible: IsWindowVisible(hwnd).as_bool(),
        hidden_by_jasonshell: false,
    });
    BOOL(1)
}

fn validate_identity(snapshot: &ExplorerTaskbarSnapshot) -> bool {
    if snapshot.identity.hwnd == 0 || snapshot.identity.process_id == 0 {
        return false;
    }
    if snapshot.taskbar_rect.right <= snapshot.taskbar_rect.left
        || snapshot.taskbar_rect.bottom <= snapshot.taskbar_rect.top
    {
        return false;
    }
    true
}

fn current_taskbar_class(hwnd: HWND) -> Option<ExplorerTaskbarClass> {
    let mut class_buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
    match &class_buf[..len] {
        name if name
            == "Shell_TrayWnd"
                .encode_utf16()
                .collect::<Vec<_>>()
                .as_slice() =>
        {
            Some(ExplorerTaskbarClass::Primary)
        }
        name if name
            == "Shell_SecondaryTrayWnd"
                .encode_utf16()
                .collect::<Vec<_>>()
                .as_slice() =>
        {
            Some(ExplorerTaskbarClass::Secondary)
        }
        _ => None,
    }
}

fn current_taskbar_monitor_rect(hwnd: HWND) -> Option<RECT> {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        return None;
    }
    Some(mi.rcMonitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_work_area_uses_original_taskbar_height() {
        let primary = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let snapshot = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 1,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: primary,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        assert_eq!(snapshot.baseline_work_area(primary).unwrap().bottom, 1032);
    }

    #[test]
    fn validate_identity_rejects_stale_handles() {
        assert!(!validate_identity(&ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 0,
                process_id: 0,
                class_name: ExplorerTaskbarClass::Primary
            },
            monitor_rect: RECT::default(),
            taskbar_rect: RECT::default(),
            edge: TaskbarEdge::Bottom,
            originally_visible: false,
            hidden_by_jasonshell: false
        }));
    }

    #[test]
    fn reconcile_taskbars_returns_fake_hide_ops_for_visible_snapshots() {
        let primary = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 11,
                process_id: 22,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: RECT::default(),
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 1,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let (next, ops) = reconcile_taskbars(&ExplorerTaskbarModel::default(), vec![primary]);
        assert_eq!(next.tracked.len(), 1);
        assert_eq!(ops, vec![ExplorerTaskbarFakeOp::Hide(11)]);
    }

    #[test]
    fn safe_restore_taskbars_only_keeps_hidden_visible_matches() {
        let snapshot = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 7,
                process_id: 8,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: RECT::default(),
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 1,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let (restored, ops) = safe_restore_plan(&[snapshot], |_| true);
        assert_eq!(restored.len(), ops.len());
    }

    #[test]
    fn classify_taskbar_edge_handles_all_edges_with_nonzero_origin() {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        assert_eq!(
            classify_taskbar_edge(
                monitor,
                RECT {
                    left: 100,
                    top: 200,
                    right: 2100,
                    bottom: 250
                }
            ),
            TaskbarEdge::Top
        );
        assert_eq!(
            classify_taskbar_edge(
                monitor,
                RECT {
                    left: 100,
                    top: 1350,
                    right: 2100,
                    bottom: 1400
                }
            ),
            TaskbarEdge::Bottom
        );
        assert_eq!(
            classify_taskbar_edge(
                monitor,
                RECT {
                    left: 100,
                    top: 200,
                    right: 160,
                    bottom: 1400
                }
            ),
            TaskbarEdge::Left
        );
        assert_eq!(
            classify_taskbar_edge(
                monitor,
                RECT {
                    left: 2040,
                    top: 200,
                    right: 2100,
                    bottom: 1400
                }
            ),
            TaskbarEdge::Right
        );
    }

    #[test]
    fn hide_taskbars_if_needed_excludes_originally_hidden_snapshots() {
        let visible = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 1,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: RECT::default(),
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 1,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let hidden = ExplorerTaskbarSnapshot {
            originally_visible: false,
            hidden_by_jasonshell: false,
            ..visible
        };
        let plan = snapshots_to_hide_for_test(&[visible, hidden]).unwrap();
        assert_eq!(
            plan,
            vec![ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: true,
                ..visible
            }]
        );
    }

    #[test]
    fn restore_safety_only_allows_exact_live_hidden_owned_snapshots() {
        let live = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 9,
                process_id: 10,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: RECT::default(),
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 10,
                bottom: 1,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let stale = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 9,
                process_id: 11,
                class_name: ExplorerTaskbarClass::Primary,
            },
            ..live
        };
        let not_owned = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 99,
                process_id: 10,
                class_name: ExplorerTaskbarClass::Primary,
            },
            ..live
        };
        let originally_hidden = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 100,
                process_id: 10,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: live.monitor_rect,
            taskbar_rect: live.taskbar_rect,
            edge: live.edge,
            originally_visible: false,
            hidden_by_jasonshell: true,
        };
        let (restored, _) =
            safe_restore_plan(&[live, stale, not_owned, originally_hidden], |snapshot| {
                snapshot.identity == live.identity
            });
        assert_eq!(restored, vec![live]);
    }

    #[test]
    fn reconcile_owned_taskbars_skips_prehidden_replacement_and_keeps_exact_ownership() {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        let stale = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 41,
                process_id: 1,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let nonmatching = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 77,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: false,
            hidden_by_jasonshell: false,
        };
        let (next, ops) = reconcile_owned_taskbars_for_test(vec![stale], vec![nonmatching], true);
        assert_eq!(ops, vec![]);
        assert_eq!(next, vec![stale]);
    }

    #[test]
    fn reconcile_owned_taskbars_retries_initial_hide_failure_for_originally_visible_owned_taskbars()
    {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        let owned = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 1,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let replacement = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            ..owned
        };
        let (next, ops) = reconcile_owned_taskbars_for_test(vec![owned], vec![replacement], true);

        assert_eq!(ops, vec![ExplorerTaskbarFakeOp::Hide(42)]);
        assert_eq!(next[0].identity.process_id, 2);
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn reconcile_owned_taskbars_updates_same_identity_retry_after_successful_hide() {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        let owned = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 1,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let replacement = ExplorerTaskbarSnapshot {
            identity: owned.identity,
            ..owned
        };
        let (next, ops) = reconcile_owned_taskbars_for_test(vec![owned], vec![replacement], true);

        assert_eq!(ops, vec![ExplorerTaskbarFakeOp::Hide(42)]);
        assert_eq!(next[0].identity.process_id, 1);
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn reconcile_owned_taskbars_replaces_same_hwnd_with_new_pid_identity() {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        let owned = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 1,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let replacement = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            ..owned
        };
        let (next, ops) = reconcile_owned_taskbars_for_test(vec![owned], vec![replacement], true);
        assert_eq!(ops, vec![ExplorerTaskbarFakeOp::Hide(42)]);
        assert_eq!(next[0].identity.process_id, 2);
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn reconcile_owned_taskbars_replaces_stale_owned_snapshot_for_new_hwnd() {
        let monitor = RECT {
            left: 100,
            top: 200,
            right: 2100,
            bottom: 1400,
        };
        let owned = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 42,
                process_id: 1,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 100,
                top: 1350,
                right: 2100,
                bottom: 1400,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: true,
        };
        let replacement = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 43,
                process_id: 2,
                class_name: ExplorerTaskbarClass::Primary,
            },
            ..owned
        };
        let (next, ops) = reconcile_owned_taskbars_for_test(vec![owned], vec![replacement], true);
        assert_eq!(ops, vec![ExplorerTaskbarFakeOp::Hide(43)]);
        assert_eq!(next[0].identity.hwnd, 43);
        assert_eq!(next[0].identity.process_id, 2);
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn primary_ownership_reconcile_hides_late_visible_primary_and_records_ownership() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let visible = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 61,
                process_id: 21,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        };
        let mut hides = Vec::new();
        let (next, _, _) = reconcile_primary_taskbar_ownership_core(
            Vec::new(),
            vec![visible],
            monitor,
            &mut |snapshot| {
                hides.push(snapshot.identity.hwnd);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(hides, vec![61]);
        assert_eq!(
            next,
            vec![ExplorerTaskbarSnapshot {
                hidden_by_jasonshell: true,
                ..visible
            }]
        );
    }

    #[test]
    fn primary_ownership_reconcile_ignores_prehidden_primary_class_taskbars() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let other_monitor = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let hidden_primary = ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd: 62,
                process_id: 22,
                class_name: ExplorerTaskbarClass::Primary,
            },
            monitor_rect: monitor,
            taskbar_rect: RECT {
                left: 0,
                top: 1032,
                right: 1920,
                bottom: 1080,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: false,
            hidden_by_jasonshell: false,
        };
        let other = ExplorerTaskbarSnapshot {
            monitor_rect: other_monitor,
            ..hidden_primary
        };
        let mut hides = Vec::new();
        let (next, _, _) = reconcile_primary_taskbar_ownership_core(
            Vec::new(),
            vec![hidden_primary, other],
            monitor,
            &mut |snapshot| {
                hides.push(snapshot.identity.hwnd);
                Ok(true)
            },
        )
        .unwrap();
        assert!(hides.is_empty());
        assert!(next.is_empty());
    }

    // Live layout observed on a two-display machine: Explorer's `Shell_TrayWnd` (Primary
    // class) lives on DISPLAY2 while its `Shell_SecondaryTrayWnd` sits on the primary monitor.
    const SUPPRESS_PRIMARY_MONITOR: RECT = RECT {
        left: 0,
        top: 0,
        right: 2048,
        bottom: 1152,
    };
    const SUPPRESS_DISPLAY2: RECT = RECT {
        left: 2048,
        top: 0,
        right: 3328,
        bottom: 720,
    };
    const SUPPRESS_DISPLAY3: RECT = RECT {
        left: 3328,
        top: 0,
        right: 4608,
        bottom: 720,
    };

    fn suppression_taskbar(
        hwnd: isize,
        class_name: ExplorerTaskbarClass,
        monitor_rect: RECT,
    ) -> ExplorerTaskbarSnapshot {
        ExplorerTaskbarSnapshot {
            identity: ExplorerTaskbarIdentity {
                hwnd,
                process_id: 500,
                class_name,
            },
            monitor_rect,
            taskbar_rect: RECT {
                left: monitor_rect.left,
                top: monitor_rect.bottom - 40,
                right: monitor_rect.right,
                bottom: monitor_rect.bottom,
            },
            edge: TaskbarEdge::Bottom,
            originally_visible: true,
            hidden_by_jasonshell: false,
        }
    }

    #[test]
    fn legacy_suppression_target_is_primary_class_anywhere_or_anything_on_primary_monitor() {
        use ExplorerTaskbarClass::{Primary, Secondary};
        let p = SUPPRESS_PRIMARY_MONITOR;
        assert!(
            is_legacy_suppression_target(&suppression_taskbar(1, Primary, SUPPRESS_DISPLAY2), p),
            "Shell_TrayWnd on a non-primary monitor owns Start/Win-key reveal"
        );
        assert!(
            is_legacy_suppression_target(&suppression_taskbar(2, Secondary, p), p),
            "secondary-class taskbar on the primary monitor is still a reveal surface"
        );
        assert!(is_legacy_suppression_target(
            &suppression_taskbar(3, Primary, p),
            p
        ));
        assert!(
            !is_legacy_suppression_target(&suppression_taskbar(4, Secondary, SUPPRESS_DISPLAY2), p),
            "secondary-class taskbars on other monitors are never hidden by JasonShell"
        );
    }

    #[test]
    fn legacy_reconcile_hides_offprimary_primary_class_and_onprimary_secondary_class_only() {
        use ExplorerTaskbarClass::{Primary, Secondary};
        let p = SUPPRESS_PRIMARY_MONITOR;
        let tray = suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2);
        let secondary_on_primary = suppression_taskbar(11, Secondary, p);
        let secondary_on_third = suppression_taskbar(12, Secondary, SUPPRESS_DISPLAY3);
        let mut hides = Vec::new();
        let (next, _, failures) = reconcile_primary_taskbar_ownership_core(
            Vec::new(),
            vec![tray, secondary_on_primary, secondary_on_third],
            p,
            &mut |snapshot| {
                hides.push(snapshot.identity.hwnd);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(
            hides,
            vec![10, 11],
            "third-monitor secondary stays untouched"
        );
        assert_eq!(failures, 0);
        assert_eq!(
            next,
            vec![
                ExplorerTaskbarSnapshot {
                    hidden_by_jasonshell: true,
                    ..tray
                },
                ExplorerTaskbarSnapshot {
                    hidden_by_jasonshell: true,
                    ..secondary_on_primary
                },
            ]
        );
    }

    #[test]
    fn legacy_reconcile_rehides_recreated_offprimary_primary_class_and_onprimary_secondary() {
        use ExplorerTaskbarClass::{Primary, Secondary};
        let p = SUPPRESS_PRIMARY_MONITOR;
        let owned_tray = ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2)
        };
        let owned_secondary = ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(11, Secondary, p)
        };
        // Explorer restarted: new hwnds, same class/monitor/edge, visible again.
        let new_tray = suppression_taskbar(20, Primary, SUPPRESS_DISPLAY2);
        let new_secondary = suppression_taskbar(21, Secondary, p);
        let mut hides = Vec::new();
        let (next, recreations, failures) = reconcile_primary_taskbar_ownership_core(
            vec![owned_tray, owned_secondary],
            vec![new_tray, new_secondary],
            p,
            &mut |snapshot| {
                hides.push(snapshot.identity.hwnd);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(hides, vec![20, 21]);
        assert_eq!((recreations, failures), (2, 0));
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].identity.hwnd, 20);
        assert_eq!(next[1].identity.hwnd, 21);
        assert!(next.iter().all(|s| s.hidden_by_jasonshell));
    }

    #[test]
    fn legacy_reconcile_prunes_dead_owned_entry_when_restart_moves_primary_to_primary_monitor() {
        use ExplorerTaskbarClass::Primary;
        let p = SUPPRESS_PRIMARY_MONITOR;
        let dead = ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2)
        };
        let moved = ExplorerTaskbarSnapshot {
            edge: TaskbarEdge::Top,
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 2048,
                bottom: 40,
            },
            ..suppression_taskbar(30, Primary, p)
        };
        let (next, _, failures) =
            reconcile_primary_taskbar_ownership_core(vec![dead], vec![moved], p, &mut |_| Ok(true))
                .unwrap();
        assert_eq!(failures, 0);
        let hwnds: Vec<isize> = next.iter().map(|s| s.identity.hwnd).collect();
        assert_eq!(hwnds, vec![30], "dead hwnd 10 must be pruned/replaced");
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn legacy_reconcile_rebases_hidden_owned_entry_whose_live_window_moved() {
        use ExplorerTaskbarClass::Primary;
        let p = SUPPRESS_PRIMARY_MONITOR;
        let owned = ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2)
        };
        // Same window, still hidden (live visibility false), but now on the primary monitor top.
        let live = ExplorerTaskbarSnapshot {
            originally_visible: false,
            edge: TaskbarEdge::Top,
            taskbar_rect: RECT {
                left: 0,
                top: 0,
                right: 2048,
                bottom: 40,
            },
            ..suppression_taskbar(10, Primary, p)
        };
        let mut hides = Vec::new();
        let (next, _, _) =
            reconcile_primary_taskbar_ownership_core(vec![owned], vec![live], p, &mut |s| {
                hides.push(s.identity.hwnd);
                Ok(true)
            })
            .unwrap();
        assert!(hides.is_empty(), "already hidden: no hide call");
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].monitor_rect, live.monitor_rect);
        assert_eq!(next[0].taskbar_rect, live.taskbar_rect);
        assert_eq!(next[0].edge, live.edge);
        assert!(next[0].hidden_by_jasonshell && next[0].originally_visible);
    }

    #[test]
    fn legacy_reconcile_failed_hide_never_grows_owned_across_repeated_passes() {
        use ExplorerTaskbarClass::Primary;
        let p = SUPPRESS_PRIMARY_MONITOR;
        let target = suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2);
        let mut owned = Vec::new();
        for pass in 0..5 {
            let (next, _, failures) =
                reconcile_primary_taskbar_ownership_core(owned, vec![target], p, &mut |_| {
                    Ok(false)
                })
                .unwrap();
            assert_eq!(failures, 1, "pass {pass}");
            assert!(next.len() <= 1, "pass {pass}: owned grew to {}", next.len());
            owned = next;
        }
    }

    #[test]
    fn legacy_reconcile_hides_a_duplicated_hwnd_once() {
        use ExplorerTaskbarClass::Primary;
        let p = SUPPRESS_PRIMARY_MONITOR;
        let target = suppression_taskbar(10, Primary, SUPPRESS_DISPLAY2);
        let mut hides = Vec::new();
        let (next, _, _) = reconcile_primary_taskbar_ownership_core(
            Vec::new(),
            vec![target, target],
            p,
            &mut |s| {
                hides.push(s.identity.hwnd);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(hides, vec![10]);
        assert_eq!(next.len(), 1);
    }

    #[test]
    fn select_legacy_suppression_targets_uses_display2_primary_display3_layout() {
        use ExplorerTaskbarClass::{Primary, Secondary};
        let p = SUPPRESS_PRIMARY_MONITOR;
        let tray = suppression_taskbar(1, Primary, SUPPRESS_DISPLAY2);
        let sec_primary = suppression_taskbar(2, Secondary, p);
        let sec_d3 = suppression_taskbar(3, Secondary, SUPPRESS_DISPLAY3);
        let sec_d2 = suppression_taskbar(4, Secondary, SUPPRESS_DISPLAY2);
        let picked = select_legacy_suppression_targets(vec![tray, sec_primary, sec_d3, sec_d2], p);
        assert_eq!(picked, vec![tray, sec_primary]);
    }

    #[test]
    fn primary_ownership_reconcile_hides_visible_primary_class_on_other_monitor() {
        let monitor = SUPPRESS_PRIMARY_MONITOR;
        let other = suppression_taskbar(63, ExplorerTaskbarClass::Primary, SUPPRESS_DISPLAY2);
        let mut hides = Vec::new();
        let (next, _, _) =
            reconcile_primary_taskbar_ownership_core(Vec::new(), vec![other], monitor, &mut |s| {
                hides.push(s.identity.hwnd);
                Ok(true)
            })
            .unwrap();
        assert_eq!(hides, vec![63]);
        assert_eq!(next.len(), 1);
        assert!(next[0].hidden_by_jasonshell);
    }

    #[test]
    fn legacy_reconcile_keeps_live_hidden_secondary_that_stopped_being_a_target() {
        use ExplorerTaskbarClass::Secondary;
        let p = SUPPRESS_PRIMARY_MONITOR;
        // Alive and hidden by us, but after a primary-monitor change it is no longer a target,
        // so it is absent from `current`. It must stay owned so exit still restores it.
        let kept = ExplorerTaskbarSnapshot {
            hidden_by_jasonshell: true,
            ..suppression_taskbar(11, Secondary, SUPPRESS_DISPLAY2)
        };
        let fresh = suppression_taskbar(40, Secondary, p);
        let mut hides = Vec::new();
        let (next, _, failures) =
            reconcile_primary_taskbar_ownership_core(vec![kept], vec![fresh], p, &mut |s| {
                hides.push(s.identity.hwnd);
                Ok(true)
            })
            .unwrap();
        assert_eq!(failures, 0);
        assert_eq!(hides, vec![40]);
        let hwnds: Vec<isize> = next.iter().map(|s| s.identity.hwnd).collect();
        assert!(hwnds.contains(&40), "fresh target owned: {hwnds:?}");
        assert!(
            hwnds.contains(&11),
            "live hidden secondary must stay owned: {hwnds:?}"
        );
        assert!(next.iter().all(|s| s.hidden_by_jasonshell));
    }

    fn snapshots_to_hide_for_test(
        snapshots: &[ExplorerTaskbarSnapshot],
    ) -> Result<Vec<ExplorerTaskbarSnapshot>, WindowsError> {
        let mut hide_ok = |snapshot: ExplorerTaskbarSnapshot| -> Result<bool, WindowsError> {
            Ok(snapshot.originally_visible)
        };
        Ok(hide_taskbars_core(snapshots.to_vec(), &mut hide_ok)?.0)
    }

    fn reconcile_owned_taskbars_for_test(
        owned: Vec<ExplorerTaskbarSnapshot>,
        current: Vec<ExplorerTaskbarSnapshot>,
        hide_ok: bool,
    ) -> (Vec<ExplorerTaskbarSnapshot>, Vec<ExplorerTaskbarFakeOp>) {
        let mut ops = Vec::new();
        let mut hide = |snapshot: ExplorerTaskbarSnapshot| -> Result<bool, WindowsError> {
            if hide_ok {
                ops.push(ExplorerTaskbarFakeOp::Hide(snapshot.identity.hwnd));
            }
            Ok(hide_ok)
        };
        let (next, _, _) = reconcile_owned_taskbars_core(owned, current, &mut hide).unwrap();
        (next, ops)
    }
}

#[cfg(test)]
#[path = "explorer_tier0_tests.rs"]
mod tier0_tests;
