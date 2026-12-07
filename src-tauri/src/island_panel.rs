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
use crate::weather::WeatherTab;
use placement::PxRect;
use serde::{Deserialize, Serialize};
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

/// UI thread, on the live window.
fn place_and_show(panel: &WebviewWindow, request: &ShowIslandPanelRequest) -> Result<(), IpcError> {
    let app_handle = panel.app_handle();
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
    let rect = placement::panel_rect(
        top_rect,
        work_area,
        request.anchor_left,
        request.anchor_width,
        scale,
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

/// A panel that was never created is already hidden: still tells the top bar it is closed.
#[tauri::command]
#[specta::specta]
pub async fn hide_island_panel(window: WebviewWindow, app_handle: AppHandle) -> Result<(), IpcError> {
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
