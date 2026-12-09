//! The context-menu overlay: one shared, lazy, click-targetable window the two bars open for their
//! pin, task and launcher menus.
//!
//! The window does not exist until the first menu: `show_context_menu_overlay` creates it through
//! the lazy registry and shows it once its renderer reported `surface_ready`, so the `open` event the
//! bar relays right after is never lost. It is stateless (the open request is replayed by the bar on
//! every show) and is destroyed after the idle teardown; an absent overlay is simply a hidden one.

use crate::ipc::IpcError;
use crate::shell_windows::{BOTTOM_BAR_LABEL, CONTEXT_MENU_OVERLAY_LABEL, TOP_BAR_LABEL};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

const CONTEXT_MENU_OVERLAY_WIDTH_LOGICAL: f64 = 360.0;
const CONTEXT_MENU_OVERLAY_HEIGHT_LOGICAL: f64 = 360.0;

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextMenuOverlayShowRequest {
    pub source: String,
    pub x: f64,
    #[allow(dead_code)]
    pub y: f64,
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextMenuOverlayHideRequest {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub restore_origin_focus: bool,
}

/// Creates the overlay on first use, then places and shows it next to the calling bar's click. A
/// hide that arrived after this show (IPC order) means it must not open anything.
#[tauri::command]
#[specta::specta]
pub async fn show_context_menu_overlay(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ContextMenuOverlayShowRequest,
) -> Result<(), IpcError> {
    // Claimed first, before anything that can fail: the ticket must be consumed by every body.
    let intent = crate::lazy_windows::begin_intent(&app_handle, CONTEXT_MENU_OVERLAY_LABEL);
    if request.source != window.label()
        || !matches!(window.label(), TOP_BAR_LABEL | BOTTOM_BAR_LABEL)
    {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command show_context_menu_overlay",
        ));
    }
    let Some(intent) = intent else {
        return Ok(());
    };
    crate::lazy_windows::open_for(&app_handle, intent, move |overlay| {
        place_and_show(overlay, &window, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live overlay window.
fn place_and_show<R: Runtime>(
    overlay: &WebviewWindow<R>,
    window: &WebviewWindow<R>,
    request: &ContextMenuOverlayShowRequest,
) -> Result<(), IpcError> {
    let scale_factor = window
        .scale_factor()
        .map_err(|error| format!("Failed to read context menu source scale factor: {error}"))?;
    let source_position = window
        .outer_position()
        .map_err(|error| format!("Failed to read context menu source position: {error}"))?;
    let source_size = window
        .outer_size()
        .map_err(|error| format!("Failed to read context menu source size: {error}"))?;
    let width = (CONTEXT_MENU_OVERLAY_WIDTH_LOGICAL * scale_factor).round() as u32;
    let height = (CONTEXT_MENU_OVERLAY_HEIGHT_LOGICAL * scale_factor).round() as u32;
    let monitor = window
        .current_monitor()
        .map_err(|error| format!("Failed to read context menu monitor: {error}"))?
        .ok_or_else(|| "Context menu monitor is unavailable".to_string())?;
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    let max_x = monitor_position.x + monitor_size.width.saturating_sub(width) as i32;
    let max_y = monitor_position.y + monitor_size.height.saturating_sub(height) as i32;
    let requested_x = source_position.x + (request.x * scale_factor).round() as i32;
    let source_anchor_y = source_position.y + (request.y * scale_factor).round() as i32;
    let requested_y = if window.label() == TOP_BAR_LABEL {
        source_anchor_y + source_size.height as i32 - (request.y * scale_factor).round() as i32
    } else {
        source_anchor_y - height as i32
    };
    let x = requested_x.clamp(monitor_position.x, max_x.max(monitor_position.x));
    let y = requested_y.clamp(monitor_position.y, max_y.max(monitor_position.y));

    overlay
        .set_size(PhysicalSize::new(width, height))
        .map_err(|error| format!("Failed to size context menu overlay: {error}"))?;
    overlay
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|error| format!("Failed to position context menu overlay: {error}"))?;
    overlay
        .show()
        .map_err(|error| format!("Failed to show context menu overlay: {error}"))?;
    overlay
        .set_focus()
        .map_err(|error| format!("Failed to focus context menu overlay: {error}"))?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn hide_context_menu_overlay(
    window: WebviewWindow,
    app_handle: AppHandle,
    request: ContextMenuOverlayHideRequest,
) -> Result<(), IpcError> {
    if window.label() != CONTEXT_MENU_OVERLAY_LABEL {
        return Err(IpcError::unauthorized(
            "Unauthorized caller for command hide_context_menu_overlay",
        ));
    }
    hide_overlay(&app_handle, request)
}

/// Retires the overlay's open intent and hides it if it exists; an absent overlay is already hidden
/// (it never creates one). The origin's focus is restored either way when asked.
fn hide_overlay<R: Runtime>(
    app_handle: &AppHandle<R>,
    request: ContextMenuOverlayHideRequest,
) -> Result<(), IpcError> {
    if let Some(overlay) = crate::lazy_windows::hide(app_handle, CONTEXT_MENU_OVERLAY_LABEL) {
        overlay
            .hide()
            .map_err(|error| format!("Failed to hide context menu overlay: {error}"))?;
    }

    if request.restore_origin_focus {
        let source = request
            .source
            .filter(|source| matches!(source.as_str(), TOP_BAR_LABEL | BOTTOM_BAR_LABEL))
            .ok_or_else(|| {
                "Invalid origin window for context menu focus restoration".to_string()
            })?;
        app_handle
            .get_webview_window(&source)
            .ok_or_else(|| "Context menu origin window is unavailable".to_string())?
            .set_focus()
            .map_err(|error| format!("Failed to restore context menu origin focus: {error}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    fn request(source: Option<&str>, restore: bool) -> ContextMenuOverlayHideRequest {
        ContextMenuOverlayHideRequest {
            source: source.map(str::to_owned),
            restore_origin_focus: restore,
        }
    }

    fn app() -> tauri::App<tauri::test::MockRuntime> {
        mock_builder()
            .build(mock_context(noop_assets()))
            .expect("mock app")
    }

    #[test]
    fn hiding_an_overlay_that_was_never_created_succeeds_without_creating_one() {
        let app = app();
        let handle = app.handle();
        assert!(hide_overlay(handle, request(None, false)).is_ok());
        assert!(handle
            .get_webview_window(CONTEXT_MENU_OVERLAY_LABEL)
            .is_none());
    }

    #[test]
    fn focus_restoration_still_validates_the_origin_when_the_overlay_is_absent() {
        let app = app();
        let handle = app.handle();
        assert!(
            hide_overlay(handle, request(None, true)).is_err(),
            "restoring focus without an origin is refused"
        );
        assert!(
            hide_overlay(handle, request(Some("settings-panel"), true)).is_err(),
            "only a bar may be the origin"
        );
        assert!(
            hide_overlay(handle, request(Some(TOP_BAR_LABEL), true)).is_err(),
            "a missing origin window is an error, not a panic"
        );
    }

    #[test]
    fn hiding_an_existing_overlay_hides_it_and_keeps_it_alive_for_the_idle_teardown() {
        let app = app();
        let handle = app.handle();
        tauri::WebviewWindowBuilder::new(
            handle,
            CONTEXT_MENU_OVERLAY_LABEL,
            tauri::WebviewUrl::App("index.html".into()),
        )
        .build()
        .expect("overlay");
        assert!(hide_overlay(handle, request(None, false)).is_ok());
        assert!(handle
            .get_webview_window(CONTEXT_MENU_OVERLAY_LABEL)
            .is_some());
    }
}
