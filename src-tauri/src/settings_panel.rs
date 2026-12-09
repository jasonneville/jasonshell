use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};

use crate::panel_geometry::{self, Anchor};
use crate::shell_windows::SETTINGS_PANEL_LABEL;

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
    let geometry = panel_geometry::place(
        panel,
        Anchor::BarItem {
            left: request.anchor_left,
            width: request.anchor_width,
        },
    )?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the settings panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, SETTINGS_PANEL_LABEL, was_visible);
    (panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the settings panel: {error}")))
    .map_err(IpcError::from)?;
    panel_geometry::emit_placed(panel, &geometry)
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
