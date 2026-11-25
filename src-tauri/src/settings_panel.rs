use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Manager, PhysicalPosition, Runtime, WebviewWindow};

use crate::shell_windows::{SETTINGS_PANEL_LABEL, SETTINGS_PANEL_WIDTH_LOGICAL, TOP_BAR_LABEL};

const SETTINGS_PANEL_MARGIN_PHYSICAL: i32 = 0;
const SETTINGS_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowSettingsPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
    #[serde(default)]
    pub toggle: bool,
}

/// Creates the panel on first use. A toggle closes it when it is open, or about to open
/// (registry visibility: a window that does not exist yet is not open). Resolves once the panel
/// is shown, or immediately when a hide overtook the open.
#[tauri::command]
#[specta::specta]
pub async fn show_settings_panel(
    app_handle: AppHandle,
    request: ShowSettingsPanelRequest,
) -> Result<(), IpcError> {
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, SETTINGS_PANEL_LABEL) else {
        return Ok(());
    };
    if request.toggle && crate::lazy_windows::is_open(&app_handle, SETTINGS_PANEL_LABEL) {
        return hide_settings_panel_for(&app_handle, Reason::ToggleOff);
    }
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowSettingsPanelRequest,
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
    let panel_width = (SETTINGS_PANEL_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_x = anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + SETTINGS_PANEL_MARGIN_PHYSICAL;

    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the settings panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the settings panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, SETTINGS_PANEL_LABEL, was_visible);
    (panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the settings panel: {error}")))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn hide_settings_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_settings_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The
/// hotkey capture lease is retired at the request, before any motion.
pub(crate) fn hide_settings_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    crate::windows_key_hook::retire_settings_capture();
    match request_hide(app_handle, SETTINGS_PANEL_LABEL, reason, |_| {}, |_| {}) {
        Outcome::Failed(error) => Err(format!("Failed to hide the settings panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

/// Attached when the panel is created (it is lazy, so there is no startup window to hook):
/// every way the panel can lose or end its session retires the hotkey capture lease.
pub(crate) fn install_capture_lifecycle<R: Runtime>(panel: &WebviewWindow<R>) {
    panel.on_window_event(|event| {
        if matches!(
            event,
            tauri::WindowEvent::Focused(false)
                | tauri::WindowEvent::Destroyed
                | tauri::WindowEvent::CloseRequested { .. }
        ) {
            crate::windows_key_hook::retire_settings_capture();
        }
    });
}

fn anchored_panel_x(
    host_x: i32,
    host_width: i32,
    anchor_left: f64,
    _anchor_width: f64,
    panel_width: i32,
    scale_factor: f64,
) -> i32 {
    let anchor_left = host_x + (anchor_left * scale_factor).round() as i32;
    let min_x = host_x + SETTINGS_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - panel_width - SETTINGS_PANEL_EDGE_PADDING_PHYSICAL;
    anchor_left.clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod tests {
    use super::anchored_panel_x;

    #[test]
    fn anchors_settings_panel_to_button_left_edge() {
        assert_eq!(anchored_panel_x(0, 1_920, 12.0, 96.0, 440, 1.0), 12);
    }

    #[test]
    fn clamps_settings_panel_inside_top_bar_edges() {
        assert_eq!(anchored_panel_x(0, 420, 4.0, 96.0, 440, 1.0), 8);
        assert_eq!(anchored_panel_x(0, 800, 760.0, 40.0, 440, 1.0), 352);
    }
}
