use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};

use crate::shell_windows::{TOP_BAR_LABEL, TRAY_PANEL_LABEL, TRAY_PANEL_WIDTH_LOGICAL};

pub const TRAY_PANEL_OPEN_EVENT: &str = "tray-panel:open";
pub const TRAY_PANEL_CLOSED_EVENT: &str = "tray-panel:closed";
const TRAY_PANEL_MARGIN_PHYSICAL: i32 = 0;
const TRAY_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;
const TRAY_PANEL_FOCUS_LOSS_SUPPRESSION_TTL_MS: u64 = 1_000;
static SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowTrayPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
    /// Omitted or `true`: show and focus the panel (a pinned open). `false`: a hover preview that
    /// shows without taking focus from the window the user is working in.
    #[serde(default)]
    pub activate: Option<bool>,
}

fn activates(request: &ShowTrayPanelRequest) -> bool {
    request.activate.unwrap_or(true)
}

/// Shows the panel; a non-activating show leaves the foreground window and focus alone.
fn show_panel_window(panel: &WebviewWindow, activate: bool) -> Result<(), String> {
    if activate {
        return panel
            .show()
            .map_err(|error| format!("Failed to show the tray panel: {error}"));
    }
    #[cfg(target_os = "windows")]
    {
        let hwnd = panel
            .hwnd()
            .map_err(|error| format!("Failed to read the tray panel HWND: {error}"))?;
        // SAFETY: `hwnd` is the live tray panel window, used on the UI thread.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    panel
        .show()
        .map_err(|error| format!("Failed to show the tray panel: {error}"))
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open.
#[tauri::command]
#[specta::specta]
pub async fn show_tray_panel(
    app_handle: AppHandle,
    request: ShowTrayPanelRequest,
) -> Result<(), IpcError> {
    // The press that blurred this panel a moment ago is completing as a click: show nothing, settle the top bar.
    if crate::surface_hide::refuse_show(&app_handle, TRAY_PANEL_LABEL) {
        let _ = emit_closed_to(&app_handle, TOP_BAR_LABEL);
        return Ok(());
    }
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, TRAY_PANEL_LABEL) else {
        return Ok(());
    };
    // A hover preview is non-activating and leaves the other flyouts alone.
    if activates(&request) {
        crate::flyouts::close_other_flyouts(&app_handle, TRAY_PANEL_LABEL);
    }
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(panel: &WebviewWindow, request: &ShowTrayPanelRequest) -> Result<(), IpcError> {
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
    let panel_width = (TRAY_PANEL_WIDTH_LOGICAL * scale_factor).round() as i32;
    let panel_x = anchored_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + TRAY_PANEL_MARGIN_PHYSICAL;

    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the tray panel: {error}"))?;
    let was_visible = panel.is_visible().unwrap_or(false);
    let activate = activates(request);
    show_panel_window(panel, activate)?;
    crate::surface_hide::announce_shown(app_handle, TRAY_PANEL_LABEL, was_visible);
    if activate {
        panel
            .set_focus()
            .map_err(|error| format!("Failed to focus the tray panel: {error}"))?;
    }
    (app_handle
        .emit_to(TRAY_PANEL_LABEL, TRAY_PANEL_OPEN_EVENT, ())
        .map_err(|error| format!("Failed to publish tray panel open event: {error}")))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn hide_tray_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    hide_tray_panel_for(&app_handle, Reason::CloseButton)
}

/// Hides the panel for `reason`: a dismissal plays the exit first, anything else hides at once.
pub(crate) fn hide_tray_panel_for(app_handle: &AppHandle, reason: Reason) -> Result<(), IpcError> {
    clear_tray_panel_focus_loss_suppression();
    // The top bar hears `closed` at the request. The panel hears it only after the hide: it then
    // releases its `tray-icons` feed, so the icons do not vanish while it fades.
    match request_hide(
        app_handle,
        TRAY_PANEL_LABEL,
        reason,
        |app| {
            let _ = emit_closed_to(app, TOP_BAR_LABEL);
        },
        |app| {
            let _ = emit_closed_to(app, TRAY_PANEL_LABEL);
        },
    ) {
        Outcome::Failed(error) => Err(format!("Failed to hide the tray panel: {error}").into()),
        Outcome::Absent | Outcome::Done | Outcome::Closing => Ok(()),
    }
}

fn emit_closed_to(app_handle: &AppHandle, label: &str) -> Result<(), String> {
    app_handle
        .emit_to(label, TRAY_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish tray panel closed event to {label}: {error}"))
}

pub fn suppress_next_tray_panel_focus_loss() {
    let expires_at = current_time_millis().saturating_add(TRAY_PANEL_FOCUS_LOSS_SUPPRESSION_TTL_MS);
    SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS.store(expires_at, Ordering::SeqCst);
}

pub fn take_tray_panel_focus_loss_suppression() -> bool {
    let expires_at = SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS.swap(0, Ordering::SeqCst);
    expires_at != 0 && current_time_millis() <= expires_at
}

fn clear_tray_panel_focus_loss_suppression() {
    SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS.store(0, Ordering::SeqCst);
}

fn current_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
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
    let min_x = host_x + TRAY_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - panel_width - TRAY_PANEL_EDGE_PADDING_PHYSICAL;
    (anchor_right - panel_width).clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod tests {
    use super::{
        activates, anchored_panel_x, clear_tray_panel_focus_loss_suppression,
        suppress_next_tray_panel_focus_loss, take_tray_panel_focus_loss_suppression,
        ShowTrayPanelRequest, SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS,
    };
    use std::sync::atomic::Ordering;

    fn request(activate: Option<bool>) -> ShowTrayPanelRequest {
        ShowTrayPanelRequest {
            anchor_left: 0.0,
            anchor_width: 0.0,
            activate,
        }
    }

    #[test]
    fn show_request_activates_unless_explicitly_disabled() {
        assert!(activates(&request(None)));
        assert!(activates(&request(Some(true))));
        assert!(!activates(&request(Some(false))));
    }

    #[test]
    fn show_request_activate_is_optional_on_the_wire() {
        let plain: ShowTrayPanelRequest =
            serde_json::from_str(r#"{"anchorLeft":1.0,"anchorWidth":2.0}"#).expect("plain");
        assert_eq!(plain.activate, None);
        let hover: ShowTrayPanelRequest =
            serde_json::from_str(r#"{"anchorLeft":1.0,"anchorWidth":2.0,"activate":false}"#)
                .expect("hover");
        assert_eq!(hover.activate, Some(false));
    }

    #[test]
    fn anchors_tray_panel_to_button_right_edge() {
        assert_eq!(anchored_panel_x(0, 1_920, 1_620.0, 30.0, 252, 1.0), 1_398);
    }

    #[test]
    fn clamps_tray_panel_inside_top_bar_edges() {
        assert_eq!(anchored_panel_x(0, 240, 6.0, 24.0, 252, 1.0), 8);
        assert_eq!(anchored_panel_x(0, 780, 770.0, 23.4, 252, 1.0), 520);
    }

    #[test]
    fn tray_focus_loss_suppression_is_one_shot() {
        clear_tray_panel_focus_loss_suppression();
        assert!(!take_tray_panel_focus_loss_suppression());
        suppress_next_tray_panel_focus_loss();
        assert!(take_tray_panel_focus_loss_suppression());
        assert!(!take_tray_panel_focus_loss_suppression());
    }

    #[test]
    fn expired_tray_focus_loss_suppression_does_not_hide_future_focus_loss() {
        SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS.store(1, Ordering::SeqCst);
        assert!(!take_tray_panel_focus_loss_suppression());
        assert_eq!(
            SUPPRESS_TRAY_PANEL_FOCUS_LOSS_UNTIL_MS.load(Ordering::SeqCst),
            0
        );
    }
}
