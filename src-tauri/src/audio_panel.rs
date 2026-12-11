use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

use crate::shell_windows::{AUDIO_PANEL_LABEL, AUDIO_PANEL_WIDTH_LOGICAL, TOP_BAR_LABEL};

pub const AUDIO_PANEL_OPEN_EVENT: &str = "audio-panel:open";
pub const AUDIO_PANEL_CLOSED_EVENT: &str = "audio-panel:closed";
const AUDIO_PANEL_MARGIN_PHYSICAL: i32 = 0;
const AUDIO_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowAudioPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open.
#[tauri::command]
#[specta::specta]
pub async fn show_audio_panel(
    app_handle: AppHandle,
    request: ShowAudioPanelRequest,
) -> Result<(), IpcError> {
    // The press that blurred this panel a moment ago is completing as a click: show nothing, settle the top bar.
    if crate::surface_hide::refuse_show(&app_handle, AUDIO_PANEL_LABEL) {
        let _ = emit_audio_panel_closed_to_top_bar(&app_handle);
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, AUDIO_PANEL_LABEL) else {
        return Ok(());
    };
    crate::flyouts::close_other_flyouts(&app_handle, AUDIO_PANEL_LABEL);
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(panel: &WebviewWindow, request: &ShowAudioPanelRequest) -> Result<(), IpcError> {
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
    let panel_width = (AUDIO_PANEL_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_x = anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + AUDIO_PANEL_MARGIN_PHYSICAL;

    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the audio panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    panel
        .show()
        .map_err(|error| format!("Failed to show the audio panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, AUDIO_PANEL_LABEL, was_visible);
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the audio panel: {error}"))?;
    crate::ipc::emit::to_label(panel, panel.label(), AUDIO_PANEL_OPEN_EVENT, ()).map_err(|error| {
        IpcError::unavailable(format!("Failed to publish audio panel open event: {error}"))
    })
}

/// A panel that was never created is already hidden: still tells the top bar it is closed.
#[tauri::command]
#[specta::specta]
pub fn hide_audio_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_audio_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The
/// closed events go out after the native hide either way.
pub(crate) fn hide_audio_panel_for(app_handle: &AppHandle, reason: Reason) -> Result<(), IpcError> {
    // The top bar hears `closed` at the request; the panel's own copy waits for the native hide.
    match request_hide(
        app_handle,
        AUDIO_PANEL_LABEL,
        reason,
        |app| {
            let _ = emit_audio_panel_closed_to_top_bar(app);
        },
        |app| {
            let _ = emit_audio_panel_closed_to_panel(app);
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the audio panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

fn emit_audio_panel_closed_to_top_bar(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(TOP_BAR_LABEL, AUDIO_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish audio panel closed event to top bar: {error}"))
}

fn emit_audio_panel_closed_to_panel(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(AUDIO_PANEL_LABEL, AUDIO_PANEL_CLOSED_EVENT, ())
        .map_err(|error| {
            format!("Failed to publish audio panel closed event to audio panel: {error}")
        })
}

fn anchored_panel_x(
    host_x: i32,
    host_width: i32,
    anchor_left: f64,
    anchor_width: f64,
    panel_width: i32,
    scale_factor: f64,
) -> i32 {
    let anchor_right = host_x + ((anchor_left + anchor_width) * scale_factor).round() as i32;
    let min_x = host_x + AUDIO_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - panel_width - AUDIO_PANEL_EDGE_PADDING_PHYSICAL;
    (anchor_right - panel_width).clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod tests {
    use super::anchored_panel_x;

    #[test]
    fn anchors_audio_panel_to_sound_button_right_edge() {
        assert_eq!(anchored_panel_x(0, 1_920, 1_480.0, 28.0, 320, 1.0), 1_188);
    }

    #[test]
    fn clamps_audio_panel_inside_top_bar_edges() {
        assert_eq!(anchored_panel_x(0, 300, 4.0, 28.0, 320, 1.0), 8);
        assert_eq!(anchored_panel_x(0, 800, 790.0, 28.0, 320, 1.0), 472);
    }
}
