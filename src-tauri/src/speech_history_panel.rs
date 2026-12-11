use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::panel_geometry::{self, Anchor};
use crate::shell_windows::{SPEECH_HISTORY_PANEL_LABEL, TOP_BAR_LABEL};

pub const SPEECH_HISTORY_PANEL_OPEN_EVENT: &str = "speech-history-panel:open";
pub const SPEECH_HISTORY_PANEL_CLOSED_EVENT: &str = "speech-history-panel:closed";

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowSpeechHistoryPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open.
#[tauri::command]
#[specta::specta]
pub async fn show_speech_history_panel(
    app_handle: AppHandle,
    request: ShowSpeechHistoryPanelRequest,
) -> Result<(), IpcError> {
    // The press that blurred this panel a moment ago is completing as a click: show nothing, settle the top bar.
    if crate::surface_hide::refuse_show(&app_handle, SPEECH_HISTORY_PANEL_LABEL) {
        let _ = emit_speech_history_panel_closed_to_top_bar(&app_handle);
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, SPEECH_HISTORY_PANEL_LABEL)
    else {
        return Ok(());
    };
    crate::flyouts::close_other_flyouts(&app_handle, SPEECH_HISTORY_PANEL_LABEL);
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowSpeechHistoryPanelRequest,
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
        .map_err(|error| format!("Failed to show the speech history panel: {error}"))?;
    crate::surface_hide::announce_shown(app_handle, SPEECH_HISTORY_PANEL_LABEL, was_visible);
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the speech history panel: {error}"))?;
    app_handle
        .emit_to(TOP_BAR_LABEL, SPEECH_HISTORY_PANEL_OPEN_EVENT, ())
        .map_err(|error| format!("Failed to publish speech history panel open event: {error}"))?;
    (app_handle
        .emit_to(
            SPEECH_HISTORY_PANEL_LABEL,
            SPEECH_HISTORY_PANEL_OPEN_EVENT,
            (),
        )
        .map_err(|error| format!("Failed to publish speech history panel open event: {error}")))
    .map_err(IpcError::from)?;
    panel_geometry::emit_placed(panel, &geometry)
}

#[tauri::command]
#[specta::specta]
pub fn hide_speech_history_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_speech_history_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once. The
/// closed events go out after the native hide either way.
pub(crate) fn hide_speech_history_panel_for(
    app_handle: &AppHandle,
    reason: Reason,
) -> Result<(), IpcError> {
    // The top bar hears `closed` at the request; the panel's own copy waits for the native hide.
    match request_hide(
        app_handle,
        SPEECH_HISTORY_PANEL_LABEL,
        reason,
        |app| {
            let _ = emit_speech_history_panel_closed_to_top_bar(app);
        },
        |app| {
            let _ = emit_speech_history_panel_closed_to_panel(app);
        },
    ) {
        Outcome::Failed(error) => {
            Err(format!("Failed to hide the speech history panel: {error}").into())
        }
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

fn emit_speech_history_panel_closed_to_top_bar(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(TOP_BAR_LABEL, SPEECH_HISTORY_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish speech history panel closed event: {error}"))
}

fn emit_speech_history_panel_closed_to_panel(app_handle: &AppHandle) -> Result<(), String> {
    app_handle
        .emit_to(
            SPEECH_HISTORY_PANEL_LABEL,
            SPEECH_HISTORY_PANEL_CLOSED_EVENT,
            (),
        )
        .map_err(|error| format!("Failed to publish speech history panel closed event: {error}"))
}
