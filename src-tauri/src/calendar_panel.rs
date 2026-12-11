use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

use crate::shell_windows::{CALENDAR_PANEL_LABEL, CALENDAR_PANEL_WIDTH_LOGICAL, TOP_BAR_LABEL};

pub const CALENDAR_PANEL_OPEN_EVENT: &str = "calendar-panel:open";
pub const CALENDAR_PANEL_CLOSED_EVENT: &str = "calendar-panel:closed";
const CALENDAR_PANEL_MARGIN_PHYSICAL: i32 = 0;
const CALENDAR_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowCalendarPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open.
#[tauri::command]
#[specta::specta]
pub async fn show_calendar_panel(
    app_handle: AppHandle,
    request: ShowCalendarPanelRequest,
) -> Result<(), IpcError> {
    // The press that blurred this panel a moment ago is completing as a click: show nothing, settle the top bar.
    if crate::surface_hide::refuse_show(&app_handle, CALENDAR_PANEL_LABEL) {
        let _ = emit_calendar_panel_closed_to_top_bar(&app_handle);
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, CALENDAR_PANEL_LABEL) else {
        return Ok(());
    };
    crate::flyouts::close_other_flyouts(&app_handle, CALENDAR_PANEL_LABEL);
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowCalendarPanelRequest,
) -> Result<(), IpcError> {
    let app_handle = panel.app_handle();
    let top_bar = app_handle
        .get_webview_window(TOP_BAR_LABEL)
        .ok_or_else(|| "Top bar window is unavailable".to_string())?;

    let scale_factor = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let top_position = top_bar
        .outer_position()
        .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
    let top_size = top_bar
        .outer_size()
        .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
    let panel_width = (CALENDAR_PANEL_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_x = anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + CALENDAR_PANEL_MARGIN_PHYSICAL;

    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the calendar panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the calendar panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, CALENDAR_PANEL_LABEL, was_visible);
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the calendar panel: {error}"))?;
    // The calendar surface has no open listener: showing the window is the whole contract.
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn hide_calendar_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_calendar_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The
/// closed events go out after the native hide either way.
pub(crate) fn hide_calendar_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    // The top bar hears `closed` at the request; the panel's own copy waits for the native hide.
    match request_hide(
        app_handle,
        CALENDAR_PANEL_LABEL,
        reason,
        |app| {
            let _ = emit_calendar_panel_closed_to_top_bar(app);
        },
        |app| {
            let _ = emit_calendar_panel_closed_to_panel(app);
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the calendar panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

fn emit_calendar_panel_closed_to_top_bar(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(TOP_BAR_LABEL, CALENDAR_PANEL_CLOSED_EVENT, ())
        .map_err(|error| {
            format!("Failed to publish calendar panel closed event to top bar: {error}")
        })
}

fn emit_calendar_panel_closed_to_panel(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(CALENDAR_PANEL_LABEL, CALENDAR_PANEL_CLOSED_EVENT, ())
        .map_err(|error| {
            format!("Failed to publish calendar panel closed event to calendar panel: {error}")
        })
}

pub(crate) fn anchored_panel_x(
    host_x: i32,
    host_width: i32,
    anchor_left: f64,
    anchor_width: f64,
    panel_width: i32,
    scale_factor: f64,
) -> i32 {
    let anchor_right = host_x + ((anchor_left + anchor_width) * scale_factor).round() as i32;
    let min_x = host_x + CALENDAR_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - panel_width - CALENDAR_PANEL_EDGE_PADDING_PHYSICAL;
    (anchor_right - panel_width).clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod tests {
    use super::anchored_panel_x;

    #[test]
    fn anchors_calendar_panel_to_time_button_right_edge() {
        assert_eq!(anchored_panel_x(0, 1_920, 1_560.0, 90.0, 360, 1.0), 1_290);
    }

    #[test]
    fn clamps_calendar_panel_inside_top_bar_edges() {
        assert_eq!(anchored_panel_x(0, 300, 4.0, 90.0, 360, 1.0), 8);
        assert_eq!(anchored_panel_x(0, 800, 790.0, 90.0, 360, 1.0), 432);
    }
}
