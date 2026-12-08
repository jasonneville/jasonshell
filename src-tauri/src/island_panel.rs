//! Island pill panel: the native window the top bar's island pill opens (now playing and CPU/RAM).
//!
//! A lazy, stateless, opaque flyout that follows the `notification_center` precedent: ordered show, toggle-close,
//! closing motion through `surface_hide`, focus-loss auto-hide. It opens BELOW the top bar, never over it: the
//! geometry is the pure `placement::panel_rect`, fed the top bar's OUTER physical rect and its monitor work area.
//! The panel shows media text only through the `media` feed topic; nothing here logs or persists it.

pub(crate) mod placement;

use crate::ipc::IpcError;
use crate::shell_windows::{ISLAND_PANEL_LABEL, TOP_BAR_LABEL};
use crate::surface_hide::{request_hide, Outcome, Reason};
use crate::sync_ext::LockExt;
use crate::weather::WeatherTab;
use placement::PxRect;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const ISLAND_PANEL_OPEN_EVENT: &str = crate::contracts::events::ISLAND_PANEL_OPEN;
pub const ISLAND_PANEL_CLOSED_EVENT: &str = crate::contracts::events::ISLAND_PANEL_CLOSED;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowIslandPanelRequest {
    /// The pill's left edge, CSS px relative to the top bar window.
    pub anchor_left: f64,
    pub anchor_width: f64,
    /// A second click on the pill closes an open panel instead of reopening it.
    pub toggle: bool,
    /// The tab to open on (the pill's current page); absent keeps the panel's own rule.
    pub tab: Option<WeatherTab>,
}

/// Payload of the `island-panel:open` event.
#[derive(Clone, Copy, Debug, Serialize)]
struct IslandPanelOpen {
    tab: Option<WeatherTab>,
}

/// Opens (or, with `toggle`, closes) the panel under the pill.
#[tauri::command]
#[specta::specta]
pub async fn show_island_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ShowIslandPanelRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "show_island_panel")?;
    let open = app_handle
        .get_webview_window(ISLAND_PANEL_LABEL)
        .is_some_and(|panel| panel.is_visible().unwrap_or(false));
    if request.toggle && open {
        return hide_island_panel_for(&app_handle, Reason::ToggleOff);
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, ISLAND_PANEL_LABEL) else {
        return Ok(());
    };
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// The pill anchor of the last show (CSS px relative to the top bar): a resize re-centres on it.
static LAST_ANCHOR: Mutex<Option<(f64, f64)>> = Mutex::new(None);

/// The top bar's OUTER physical rect, its monitor work area and scale: everything `placement` needs besides the anchor.
struct BarGeometry {
    top_rect: PxRect,
    work_area: PxRect,
    scale: f64,
}

/// UI thread.
fn bar_geometry(app_handle: &AppHandle) -> Result<BarGeometry, IpcError> {
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;
    let scale = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let top_position = top_bar
        .outer_position()
        .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
    let top_size = top_bar
        .outer_size()
        .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
    let monitor = top_bar
        .current_monitor()
        .map_err(|error| format!("Failed to read the top bar monitor: {error}"))?
        .ok_or_else(|| "The top bar monitor is unavailable".to_string())?;
    let work = monitor.work_area();
    let work_area = PxRect {
        left: work.position.x,
        top: work.position.y,
        right: work.position.x.saturating_add_unsigned(work.size.width),
        bottom: work.position.y.saturating_add_unsigned(work.size.height),
    };
    let top_rect = PxRect {
        left: top_position.x,
        top: top_position.y,
        right: top_position.x.saturating_add_unsigned(top_size.width),
        bottom: top_position.y.saturating_add_unsigned(top_size.height),
    };
    Ok(BarGeometry {
        top_rect,
        work_area,
        scale,
    })
}

/// UI thread, on the live window.
fn place_and_show(panel: &WebviewWindow, request: &ShowIslandPanelRequest) -> Result<(), IpcError> {
    let app_handle = panel.app_handle();
    let geometry = bar_geometry(app_handle)?;
    *LAST_ANCHOR.lock_or_recover() = Some((request.anchor_left, request.anchor_width));
    // The remembered size comes from the cached snapshot (never the disk, this is the UI thread).
    let (width, height) = crate::ui_state::store_for_app(app_handle)
        .ok()
        .and_then(|store| store.cached_snapshot())
        .and_then(|snapshot| crate::ui_state::saved_island_panel_size(&snapshot))
        .unwrap_or((
            placement::PANEL_WIDTH_LOGICAL as u32,
            placement::PANEL_HEIGHT_LOGICAL as u32,
        ));
    let rect = placement::panel_rect_sized(
        geometry.top_rect,
        geometry.work_area,
        request.anchor_left,
        request.anchor_width,
        geometry.scale,
        f64::from(width),
        f64::from(height),
    );
    // Order matters across monitors of different DPI: move first so any DPI rescale happens before the size is set,
    // then size in physical pixels, then move once more in case the resize shifted the origin. The final position
    // keeps `top = bar bottom + margin`.
    let position = PhysicalPosition::new(rect.left, rect.top);
    panel
        .set_position(position)
        .map_err(|error| format!("Failed to position the island panel: {error}"))?;
    panel
        .set_size(PhysicalSize::new(
            u32::try_from(rect.right.saturating_sub(rect.left)).unwrap_or(1),
            u32::try_from(rect.bottom.saturating_sub(rect.top)).unwrap_or(1),
        ))
        .map_err(|error| format!("Failed to size the island panel: {error}"))?;
    if panel.outer_position().ok() != Some(position) {
        panel
            .set_position(position)
            .map_err(|error| format!("Failed to position the island panel: {error}"))?;
    }
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the island panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, ISLAND_PANEL_LABEL, was_visible);
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the island panel: {error}"))?;
    let payload = IslandPanelOpen { tab: request.tab };
    crate::ipc::emit::to_label(panel, panel.label(), ISLAND_PANEL_OPEN_EVENT, payload).map_err(
        |error| {
            IpcError::unavailable(format!(
                "Failed to publish island panel open event: {error}"
            ))
        },
    )
}

/// A logical size the renderer's resize grip asks for.
#[derive(Clone, Copy, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ResizeIslandPanelRequest {
    pub width: u32,
    pub height: u32,
    /// The drag or key burst ended: also remember this size for the next open.
    pub commit: bool,
}

/// Resizes the open panel to `width` x `height` logical px, keeping it centred on the pill and one margin below the
/// bar. A size outside the range is rejected, never clamped. A panel that is not showing has nothing to resize; a
/// `commit` still saves the (valid) size so a flush that lands just after the close is not lost.
#[tauri::command]
#[specta::specta]
pub fn resize_island_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ResizeIslandPanelRequest,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "resize_island_panel")?;
    if !placement::panel_size_in_range(request.width, request.height) {
        return Err(IpcError::invalid(
            "Island panel size is outside the supported range",
        ));
    }
    let applied = apply_to_visible_panel(&app_handle, request);
    // The save does not depend on the geometry step: a valid size is remembered even if placing it failed.
    if request.commit {
        commit_panel_size(&app_handle, request.width, request.height)?;
    }
    applied
}

/// UI thread: re-centres the showing panel on its pill at the requested size; a panel that is not showing is a no-op.
fn apply_to_visible_panel(
    app_handle: &AppHandle,
    request: ResizeIslandPanelRequest,
) -> Result<(), IpcError> {
    let Some(panel) = app_handle
        .get_webview_window(ISLAND_PANEL_LABEL)
        .filter(|panel| panel.is_visible().unwrap_or(false))
    else {
        return Ok(());
    };
    let Some((anchor_left, anchor_width)) = *LAST_ANCHOR.lock_or_recover() else {
        return Ok(());
    };
    let geometry = bar_geometry(app_handle)?;
    let rect = placement::panel_rect_sized(
        geometry.top_rect,
        geometry.work_area,
        anchor_left,
        anchor_width,
        geometry.scale,
        f64::from(request.width),
        f64::from(request.height),
    );
    apply_rect(&panel, rect)
}

/// Moves and sizes the window in one step (a single `SetWindowPos` on Windows, so a drag never shows a
/// half-applied frame); nothing happens when the rect is already the window's.
#[cfg(windows)]
fn apply_rect(panel: &WebviewWindow, rect: PxRect) -> Result<(), IpcError> {
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let (width, height) = rect_size(rect);
    if is_applied(panel, rect) {
        return Ok(());
    }
    let hwnd = panel
        .hwnd()
        .map_err(|error| format!("Failed to read the island panel handle: {error}"))?;
    // SAFETY: the HWND belongs to the live island panel window; the call only moves and sizes it.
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
    .map_err(|error| format!("Failed to resize the island panel: {error}").into())
}

#[cfg(not(windows))]
fn apply_rect(panel: &WebviewWindow, rect: PxRect) -> Result<(), IpcError> {
    if is_applied(panel, rect) {
        return Ok(());
    }
    let (width, height) = rect_size(rect);
    panel
        .set_position(PhysicalPosition::new(rect.left, rect.top))
        .map_err(|error| format!("Failed to position the island panel: {error}"))?;
    panel
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size the island panel: {error}"))?;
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

/// The panel cannot save UI state itself (no grant), so Rust saves the final size: off the UI thread, admitted like
/// any mutation, compare-and-swap retried by the store helper. A failed save only means the next open uses the
/// previous remembered size.
fn commit_panel_size(app_handle: &AppHandle, width: u32, height: u32) -> Result<(), IpcError> {
    let admission = crate::graceful_exit::admit_mutation(app_handle)?;
    let app = app_handle.clone();
    // Latest wins: the size is queued before the task is spawned, and every task saves whatever is newest.
    queue_size(&PENDING_SIZE, width, height);
    tauri::async_runtime::spawn_blocking(move || {
        let _admission = admission;
        save_latest(&PENDING_SIZE, &SAVE_LOCK, |width, height| {
            let _ = crate::ui_state::commit_island_panel_size(&app, width, height);
        });
    });
    Ok(())
}

/// The newest committed size that is not saved yet.
static PENDING_SIZE: Mutex<Option<(u32, u32)>> = Mutex::new(None);
/// Serialises the saves, so an older task can never finish after (and overwrite) a newer one.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Records `width` x `height` as the size to save, replacing any older unsaved one.
fn queue_size(pending: &Mutex<Option<(u32, u32)>>, width: u32, height: u32) {
    *pending.lock_or_recover() = Some((width, height));
}

/// Saves the newest queued size under the save lock; with nothing queued (a newer task already saved it) it is a no-op.
fn save_latest(
    pending: &Mutex<Option<(u32, u32)>>,
    save_lock: &Mutex<()>,
    save: impl Fn(u32, u32),
) {
    let _serialised = save_lock.lock_or_recover();
    let latest = pending.lock_or_recover().take();
    if let Some((width, height)) = latest {
        save(width, height);
    }
}

#[cfg(test)]
#[path = "island_panel_tests.rs"]
mod island_panel_tests;

/// A panel that was never created is already hidden: still tells the top bar it is closed.
#[tauri::command]
#[specta::specta]
pub async fn hide_island_panel(
    window: WebviewWindow,
    app_handle: AppHandle,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "hide_island_panel")?;
    // Window hiding waits on the UI thread, so it runs on the blocking pool, never on the IPC runtime thread.
    crate::ipc::blocking::run_blocking_ipc("hide_island_panel", move || {
        hide_island_panel_for(&app_handle, Reason::CloseButton)
    })
    .await
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The closed events go
/// out after the native hide either way.
pub(crate) fn hide_island_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    match request_hide(
        app_handle,
        ISLAND_PANEL_LABEL,
        reason,
        |app| {
            let _ = app.emit_to(TOP_BAR_LABEL, ISLAND_PANEL_CLOSED_EVENT, ());
        },
        |app| {
            let _ = app.emit_to(ISLAND_PANEL_LABEL, ISLAND_PANEL_CLOSED_EVENT, ());
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the island panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}
