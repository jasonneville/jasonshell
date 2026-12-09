//! Movable top-bar panels: one place that sizes, positions and remembers them.
//!
//! Seven panels (terminal, commands, settings, process manager, speech history, island and the centered search
//! panel) open flush under the top bar, docked to their bar item, and the user can move them sideways and resize them
//! symmetrically. The renderer streams `set_panel_geometry` requests during a gesture (`commit: false`) and one final
//! `commit: true`; Rust clamps every request into the work area (never rejecting a size), applies it as a single
//! native move+resize and saves the result off the UI thread. `place` is the one show-time entry every panel uses and
//! `panel-geometry:placed` tells the panel what it got.
//!
//! The math is the pure, `std`-only `math` module (`tests/panel_geometry_math.rs` includes it by path); `bounds` is
//! the per-panel range table and `store` the `panelGeometry` UI-state section.

pub(crate) mod bounds;
pub(crate) mod math;
pub(crate) mod store;

use crate::contracts::events::PANEL_GEOMETRY_PLACED;
use crate::ipc::IpcError;
use crate::island_panel::placement::PxRect;
use crate::shell_windows::{SEARCH_PANEL_LABEL, TOP_BAR_LABEL};
use crate::sync_ext::LockExt;
use bounds::PanelBounds;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use store::StoredPanel;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

const COMMAND: &str = "set_panel_geometry";

/// Whether the search panel's last show was the centered one. Only a centered search panel is movable.
pub(crate) static SEARCH_CENTERED: AtomicBool = AtomicBool::new(false);

/// What the renderer asks for (logical px; `center_x` relative to the top-bar monitor's left edge).
#[derive(Clone, Copy, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetPanelGeometryRequest {
    pub center_x: f64,
    pub width: u32,
    pub height: u32,
    /// The gesture ended: also remember this geometry for the next open.
    pub commit: bool,
}

/// The geometry a panel has (after clamping), with the facts the renderer needs to draw its chrome.
#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PanelGeometry {
    pub center_x: f64,
    pub width: u32,
    pub height: u32,
    /// The centre of the bar item the panel docks under.
    pub anchor_center_x: f64,
    /// Where the panel sits when docked: the anchor centre clamped for the current width.
    pub dock_center_x: f64,
    pub work_left: f64,
    pub work_right: f64,
    /// The widest and tallest the panel can be right now (its maximum or the room the work area leaves).
    pub max_width: u32,
    pub max_height: u32,
    pub bounds: PanelBounds,
    pub anchor_label: String,
    pub docked: bool,
    /// A remembered centre had to move to fit the work area (only ever set by `place`).
    pub adjusted: bool,
}

/// What a panel docks to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Anchor {
    /// A top-bar item: left and width in CSS px relative to the top bar window. Width 0 parks at the work-area right.
    BarItem { left: f64, width: f64 },
    /// The middle of the work area, with the panel's top on the eye line (the centered search panel).
    WorkAreaCenter,
}

/// The anchor of each panel's last show: a live update re-docks against it.
static ANCHORS: LazyLock<Mutex<HashMap<&'static str, Anchor>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn remember_anchor(label: &'static str, anchor: Anchor) {
    ANCHORS.lock_or_recover().insert(label, anchor);
}

fn last_anchor(label: &str) -> Anchor {
    ANCHORS
        .lock_or_recover()
        .get(label)
        .copied()
        .unwrap_or(Anchor::WorkAreaCenter)
}

/// Everything the math needs from the screen: the top bar's OUTER physical rect, its monitor and that monitor's work
/// area (physical px) plus the bar's scale. Read on the UI thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub scale: f64,
    pub monitor_left: i64,
    pub monitor_top: i64,
    pub monitor_height: u32,
    pub bar_left: i64,
    pub bar_bottom: i64,
    pub work_left: i64,
    pub work_right: i64,
    pub work_bottom: i64,
}

impl Frame {
    /// UI thread.
    pub(crate) fn read(app_handle: &AppHandle) -> Result<Self, IpcError> {
        let top_bar = app_handle
            .get_webview_window(TOP_BAR_LABEL)
            .ok_or_else(|| "Top bar window is unavailable".to_string())?;
        let scale = top_bar
            .scale_factor()
            .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
        let position = top_bar
            .outer_position()
            .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
        let size = top_bar
            .outer_size()
            .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
        let monitor = top_bar
            .current_monitor()
            .map_err(|error| format!("Failed to read the top bar monitor: {error}"))?
            .or_else(|| app_handle.primary_monitor().ok().flatten())
            .ok_or_else(|| "The top bar monitor is unavailable".to_string())?;
        let work = monitor.work_area();
        Ok(Self {
            scale,
            monitor_left: i64::from(monitor.position().x),
            monitor_top: i64::from(monitor.position().y),
            monitor_height: monitor.size().height,
            bar_left: i64::from(position.x),
            bar_bottom: i64::from(position.y) + i64::from(size.height),
            work_left: i64::from(work.position.x),
            work_right: i64::from(work.position.x) + i64::from(work.size.width),
            work_bottom: i64::from(work.position.y) + i64::from(work.size.height),
        })
    }
}

/// A clamped geometry: the native rect to apply and what the renderer is told.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Resolved {
    pub rect: PxRect,
    pub geometry: PanelGeometry,
}

fn whole(length: f64) -> f64 {
    length.floor().max(1.0)
}

/// Clamps a request for `label` into the work area and docks it against `anchor`. `request_center` of `None` means
/// "docked". Pure: no window is touched. An unknown label is unauthorized (it has no bounds).
pub(crate) fn resolve(
    frame: &Frame,
    label: &str,
    anchor: Anchor,
    request_width: u32,
    request_height: u32,
    request_center: Option<f64>,
) -> Result<Resolved, IpcError> {
    let (Some(bounds), Some(anchor_label)) =
        (bounds::bounds_for(label), bounds::anchor_label_for(label))
    else {
        return Err(unauthorized());
    };
    let limits = bounds.limits();
    let scale = math::sanitize_scale(frame.scale);
    let across = |px: i64| (px - frame.monitor_left) as f64 / scale;
    let work_left = across(frame.work_left);
    let work_right = across(frame.work_right);
    let top_px = match anchor {
        Anchor::BarItem { .. } => frame.bar_bottom,
        Anchor::WorkAreaCenter => frame
            .monitor_top
            .saturating_add(math::search_top(0.0, f64::from(frame.monitor_height)).round() as i64),
    };
    let top = (top_px - frame.monitor_top) as f64 / scale;
    let work_bottom = (frame.work_bottom - frame.monitor_top) as f64 / scale;

    let width = whole(math::clamp_width(
        f64::from(request_width),
        limits,
        work_left,
        work_right,
    ));
    let height = whole(math::clamp_height(
        f64::from(request_height),
        limits,
        top,
        work_bottom,
    ));
    let anchor_center = match anchor {
        Anchor::BarItem { left, width } => math::anchor_center(
            frame.bar_left as f64,
            frame.monitor_left as f64,
            scale,
            left,
            width,
            work_right,
        ),
        Anchor::WorkAreaCenter => (work_left + work_right) / 2.0,
    };
    let dock_center = math::dock_center(anchor_center, width, work_left, work_right);
    let center = request_center.map_or(dock_center, |requested| {
        math::clamp_center(requested, width, work_left, work_right)
    });

    let left = math::physical_left(frame.monitor_left, center, width, scale);
    let width_px = i64::from(math::physical_len(width, scale));
    let height_px = i64::from(math::physical_len(height, scale));
    let top_px = math::to_i32(top_px);
    let rect = PxRect {
        left,
        top: top_px,
        right: math::to_i32(i64::from(left) + width_px),
        bottom: math::to_i32(i64::from(top_px) + height_px),
    };
    // `whole` keeps every value a positive integer below the panel maximum, so the casts cannot truncate.
    let ceiling = |value: f64| value.floor().max(1.0) as u32;
    let geometry = PanelGeometry {
        center_x: center,
        width: width as u32,
        height: height as u32,
        anchor_center_x: anchor_center,
        dock_center_x: dock_center,
        work_left,
        work_right,
        max_width: ceiling(math::max_width(limits, work_left, work_right)),
        max_height: ceiling(math::max_height(limits, top, work_bottom)),
        bounds,
        anchor_label: anchor_label.to_string(),
        docked: math::is_docked(center, dock_center),
        adjusted: false,
    };
    Ok(Resolved { rect, geometry })
}

fn unauthorized() -> IpcError {
    IpcError::unauthorized(format!("Unauthorized caller for command {COMMAND}"))
}

/// UI thread, on the live window: sizes and positions `panel` for a show, docked or at its remembered place. Returns
/// what it got; the caller shows the window and then calls [`emit_placed`].
pub(crate) fn place(panel: &WebviewWindow, anchor: Anchor) -> Result<PanelGeometry, IpcError> {
    let label = bounds::canonical_label(panel.label()).ok_or_else(unauthorized)?;
    let app_handle = panel.app_handle();
    let frame = Frame::read(app_handle)?;
    let stored = store::read(app_handle, label);
    let (width, height) = match (stored, bounds::bounds_for(label)) {
        (Some(stored), _) => (stored.width, stored.height),
        (None, Some(bounds)) => (bounds.default_width, bounds.default_height),
        (None, None) => return Err(unauthorized()),
    };
    let stored_center = stored.and_then(|stored| stored.center_x).map(|c| c as f64);
    remember_anchor(label, anchor);
    let mut resolved = resolve(&frame, label, anchor, width, height, stored_center)?;
    // Only the centre can move a remembered panel (sizes are clamped silently); the clamped values are not saved back.
    resolved.geometry.adjusted =
        stored_center.is_some_and(|stored| math::is_adjusted(stored, resolved.geometry.center_x));
    apply_for_show(panel, resolved.rect)?;
    Ok(resolved.geometry)
}

/// Tells the panel's own webview where it was placed. Call after `show()`.
pub(crate) fn emit_placed(panel: &WebviewWindow, geometry: &PanelGeometry) -> Result<(), IpcError> {
    crate::ipc::emit::to_label(
        panel,
        panel.label(),
        PANEL_GEOMETRY_PLACED,
        geometry.clone(),
    )
    .map_err(|error| {
        IpcError::unavailable(format!(
            "Failed to publish the panel geometry event: {error}"
        ))
    })
}

/// Order matters across monitors of different DPI: move first so any DPI rescale happens before the size is set, then
/// size in physical pixels, then move once more in case the resize shifted the origin.
fn apply_for_show(panel: &WebviewWindow, rect: PxRect) -> Result<(), IpcError> {
    let position = PhysicalPosition::new(rect.left, rect.top);
    panel
        .set_position(position)
        .map_err(|error| format!("Failed to position the panel: {error}"))?;
    let (width, height) = rect_size(rect);
    panel
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size the panel: {error}"))?;
    if panel.outer_position().ok() != Some(position) {
        panel
            .set_position(position)
            .map_err(|error| format!("Failed to position the panel: {error}"))?;
    }
    Ok(())
}

/// Moves and sizes the window in one step (a single `SetWindowPos` on Windows, so a drag never shows a half-applied
/// frame); nothing happens when the rect is already the window's.
#[cfg(windows)]
fn apply_rect(panel: &WebviewWindow, rect: PxRect) -> Result<(), IpcError> {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    if is_applied(panel, rect) {
        return Ok(());
    }
    let (width, height) = rect_size(rect);
    let hwnd = panel
        .hwnd()
        .map_err(|error| format!("Failed to read the panel handle: {error}"))?;
    // SAFETY: the HWND belongs to the live panel window; the call only moves and sizes it.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            rect.left,
            rect.top,
            i32::try_from(width).unwrap_or(i32::MAX),
            i32::try_from(height).unwrap_or(i32::MAX),
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .map_err(|error| format!("Failed to resize the panel: {error}").into())
}

#[cfg(not(windows))]
fn apply_rect(panel: &WebviewWindow, rect: PxRect) -> Result<(), IpcError> {
    if is_applied(panel, rect) {
        return Ok(());
    }
    let (width, height) = rect_size(rect);
    panel
        .set_position(PhysicalPosition::new(rect.left, rect.top))
        .map_err(|error| format!("Failed to position the panel: {error}"))?;
    panel
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size the panel: {error}"))?;
    Ok(())
}

fn rect_size(rect: PxRect) -> (u32, u32) {
    (
        u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(1),
        u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(1),
    )
}

fn is_applied(panel: &WebviewWindow, rect: PxRect) -> bool {
    panel.outer_position().ok() == Some(PhysicalPosition::new(rect.left, rect.top))
        && panel
            .outer_size()
            .ok()
            .map(|size| (size.width, size.height))
            == Some(rect_size(rect))
}

/// Moves and resizes the calling panel. The label is the window's own (never the payload) and must be one of the
/// movable panels; the search panel only while it is centered. Sizes and the centre are clamped, never rejected; a
/// non-finite centre is. A panel that is not showing has nothing to move, but a `commit` still saves, so a flush that
/// lands just after the close is not lost.
#[tauri::command]
#[specta::specta]
pub fn set_panel_geometry(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: SetPanelGeometryRequest,
) -> Result<PanelGeometry, IpcError> {
    crate::ipc::policy::authorize(&window, "set_panel_geometry")?;
    let label = bounds::canonical_label(window.label()).ok_or_else(unauthorized)?;
    if !request.center_x.is_finite() {
        return Err(IpcError::invalid("Panel center must be a finite number"));
    }
    if label == SEARCH_PANEL_LABEL && !SEARCH_CENTERED.load(Ordering::SeqCst) {
        return Err(IpcError::invalid(
            "The search panel can only be moved while it is centered",
        ));
    }
    let frame = Frame::read(&app_handle)?;
    let resolved = resolve(
        &frame,
        label,
        last_anchor(label),
        request.width,
        request.height,
        Some(request.center_x),
    )?;
    let applied = if window.is_visible().unwrap_or(false) {
        apply_rect(&window, resolved.rect)
    } else {
        Ok(())
    };
    // The save does not depend on the geometry step: a clamped geometry is remembered even if placing it failed.
    if request.commit {
        commit_geometry(&app_handle, label, &resolved.geometry)?;
    }
    applied?;
    Ok(resolved.geometry)
}

/// What a commit remembers: the clamped size (never below the panel minimum, which a tiny work area can undercut)
/// and the centre, omitted while docked.
fn record_of(label: &str, geometry: &PanelGeometry) -> StoredPanel {
    let bounds = bounds::bounds_for(label).unwrap_or(geometry.bounds);
    StoredPanel {
        width: geometry.width.clamp(bounds.min_width, bounds.max_width),
        height: geometry.height.clamp(bounds.min_height, bounds.max_height),
        center_x: (!geometry.docked).then(|| {
            (geometry.center_x.round() as i64).clamp(-store::CENTER_LIMIT, store::CENTER_LIMIT)
        }),
    }
}

/// The panel cannot save UI state itself (no grant), so Rust saves the final geometry: off the UI thread, admitted
/// like any mutation, compare-and-swap retried by the store helper. A failed save only means the next open uses the
/// previously remembered geometry.
fn commit_geometry(
    app_handle: &AppHandle,
    label: &'static str,
    geometry: &PanelGeometry,
) -> Result<(), IpcError> {
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    let app = app_handle.clone();
    // Latest wins per panel: the record is queued before the task is spawned, and every task saves whatever is newest.
    queue_record(&PENDING, label, record_of(label, geometry));
    tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        save_latest(&PENDING, &SAVE_LOCK, |label, record| {
            let _ = store::commit(&app, label, record);
        });
    });
    Ok(())
}

type Pending = Mutex<HashMap<&'static str, StoredPanel>>;

/// The newest committed geometry of each panel that is not saved yet.
static PENDING: LazyLock<Pending> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Serialises the saves, so an older task can never finish after (and overwrite) a newer one.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Records `record` as the geometry to save for `label`, replacing any older unsaved one.
fn queue_record(pending: &Pending, label: &'static str, record: StoredPanel) {
    pending.lock_or_recover().insert(label, record);
}

/// Saves every queued record under the save lock; with nothing queued (a newer task already saved it) it is a no-op.
fn save_latest(pending: &Pending, save_lock: &Mutex<()>, save: impl Fn(&'static str, StoredPanel)) {
    let _serialised = save_lock.lock_or_recover();
    let latest = std::mem::take(&mut *pending.lock_or_recover());
    for (label, record) in latest {
        save(label, record);
    }
}

#[cfg(test)]
#[path = "panel_geometry_tests.rs"]
mod panel_geometry_tests;
