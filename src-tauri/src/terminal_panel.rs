use crate::ipc::IpcError;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

use crate::shell_windows::{TERMINAL_PANEL_LABEL, TOP_BAR_LABEL};

pub const TERMINAL_PANEL_OPEN_EVENT: &str = "terminal-panel:open";
pub const TERMINAL_PANEL_CLOSED_EVENT: &str = "terminal-panel:closed";
const TERMINAL_PANEL_MARGIN_PHYSICAL: i32 = 0;
const TERMINAL_PANEL_EDGE_PADDING_PHYSICAL: i32 = 8;

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowTerminalPanelRequest {
    pub anchor_left: f64,
    pub anchor_width: f64,
}

/// Creates the panel on first use. Resolves once it is shown (`Ok`), or immediately when a
/// hide overtook the open. Terminal sessions are owned by Rust and outlive the window: a
/// window created later lists and reattaches them when it mounts.
#[tauri::command]
#[specta::specta]
pub async fn show_terminal_panel(
    app_handle: AppHandle,
    request: ShowTerminalPanelRequest,
) -> Result<(), IpcError> {
    // A hide that arrived after this show (IPC order) means it must not open anything.
    let Some(intent) = crate::lazy_windows::begin_intent(&app_handle, TERMINAL_PANEL_LABEL) else {
        return Ok(());
    };
    crate::lazy_windows::open_for(&app_handle, intent, move |panel| {
        place_and_show(panel, &request)
    })
    .await
    .map(|_| ())
}

/// UI thread, on the live window.
fn place_and_show(
    panel: &WebviewWindow,
    request: &ShowTerminalPanelRequest,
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
    // The live window carries any user resize across hide/reopen. Inner, because set_size sets it.
    let current_size = panel
        .inner_size()
        .map_err(|error| format!("Failed to read the terminal panel size: {error}"))?;
    let show_size = terminal_panel_show_size(current_size, top_size.width as i32);
    let panel_width = show_size.width as i32;
    let panel_x = anchored_terminal_panel_x(
        top_position.x,
        top_size.width as i32,
        request.anchor_left,
        request.anchor_width,
        panel_width,
        scale_factor,
    );
    let panel_y = top_position.y + top_size.height as i32 + TERMINAL_PANEL_MARGIN_PHYSICAL;

    panel
        .set_size(show_size)
        .map_err(|error| format!("Failed to size the terminal panel: {error}"))?;
    panel
        .set_position(PhysicalPosition::new(panel_x, panel_y))
        .map_err(|error| format!("Failed to position the terminal panel: {error}"))?;
    panel
        .show()
        .map_err(|error| format!("Failed to show the terminal panel: {error}"))?;
    panel
        .set_focus()
        .map_err(|error| format!("Failed to focus the terminal panel: {error}"))?;
    (app_handle
        .emit_to(TERMINAL_PANEL_LABEL, TERMINAL_PANEL_OPEN_EVENT, ())
        .map_err(|error| format!("Failed to publish terminal panel open event: {error}")))
    .map_err(IpcError::from)
}

#[tauri::command]
#[specta::specta]
pub fn hide_terminal_panel(app_handle: AppHandle) -> Result<(), IpcError> {
    crate::lazy_windows::hide_window(&app_handle, TERMINAL_PANEL_LABEL)
        .map_err(|error| format!("Failed to hide the terminal panel: {error}"))?;
    (app_handle
        .emit_to(TOP_BAR_LABEL, TERMINAL_PANEL_CLOSED_EVENT, ())
        .map_err(|error| format!("Failed to publish terminal panel closed event: {error}")))
    .map_err(IpcError::from)
}

/// Size to show the panel at: its current inner size, narrowed only to fit the top bar.
fn terminal_panel_show_size(
    current_inner: PhysicalSize<u32>,
    host_width: i32,
) -> PhysicalSize<u32> {
    let width = terminal_panel_width_inside_host(host_width, current_inner.width as i32);
    PhysicalSize::new(width as u32, current_inner.height.max(1))
}

fn terminal_panel_width_inside_host(host_width: i32, requested_panel_width: i32) -> i32 {
    let max_width = host_width - (TERMINAL_PANEL_EDGE_PADDING_PHYSICAL * 2);
    requested_panel_width.min(max_width).max(1)
}

fn anchored_terminal_panel_x(
    host_x: i32,
    host_width: i32,
    anchor_left: f64,
    anchor_width: f64,
    panel_width: i32,
    scale_factor: f64,
) -> i32 {
    let bounded_panel_width = terminal_panel_width_inside_host(host_width, panel_width);
    let anchor_right = host_x + ((anchor_left + anchor_width) * scale_factor).round() as i32;
    let min_x = host_x + TERMINAL_PANEL_EDGE_PADDING_PHYSICAL;
    let max_x = host_x + host_width - bounded_panel_width - TERMINAL_PANEL_EDGE_PADDING_PHYSICAL;
    (anchor_right - bounded_panel_width).clamp(min_x, max_x.max(min_x))
}

#[cfg(test)]
mod tests {
    use super::{
        anchored_terminal_panel_x, terminal_panel_show_size, terminal_panel_width_inside_host,
    };
    use tauri::PhysicalSize;

    fn size(width: u32, height: u32) -> PhysicalSize<u32> {
        PhysicalSize::new(width, height)
    }

    #[test]
    fn first_open_keeps_the_creation_size() {
        assert_eq!(
            terminal_panel_show_size(size(860, 520), 1_920),
            size(860, 520)
        );
        // 150% scale: the window already carries the scaled creation size.
        assert_eq!(
            terminal_panel_show_size(size(1_290, 780), 2_560),
            size(1_290, 780)
        );
    }

    #[test]
    fn reopen_keeps_a_user_widened_size() {
        assert_eq!(
            terminal_panel_show_size(size(1_400, 700), 1_920),
            size(1_400, 700)
        );
    }

    #[test]
    fn reopen_keeps_a_user_narrowed_size() {
        assert_eq!(
            terminal_panel_show_size(size(400, 300), 1_920),
            size(400, 300)
        );
    }

    #[test]
    fn show_size_clamps_width_only_past_the_host_edge_padding() {
        assert_eq!(
            terminal_panel_show_size(size(1_904, 700), 1_920),
            size(1_904, 700)
        );
        assert_eq!(
            terminal_panel_show_size(size(1_905, 700), 1_920),
            size(1_904, 700)
        );
        assert_eq!(
            terminal_panel_show_size(size(1_400, 700), 360),
            size(344, 700)
        );
    }

    #[test]
    fn show_size_never_returns_a_zero_dimension() {
        assert_eq!(terminal_panel_show_size(size(0, 0), 1_920), size(1, 1));
        assert_eq!(terminal_panel_show_size(size(860, 520), 0), size(1, 520));
        assert_eq!(terminal_panel_show_size(size(860, 520), 16), size(1, 520));
    }

    #[test]
    fn repeated_reopen_does_not_drift() {
        for (start, host_width) in [
            (size(1_400, 700), 1_920),
            (size(400, 300), 1_920),
            (size(1_400, 700), 360),
        ] {
            let first = terminal_panel_show_size(start, host_width);
            let mut current = first;
            for _ in 0..10 {
                current = terminal_panel_show_size(current, host_width);
                assert_eq!(current, first);
            }
        }
    }

    #[test]
    fn anchors_a_user_widened_panel_by_its_kept_width() {
        let shown = terminal_panel_show_size(size(1_400, 700), 1_920);

        assert_eq!(
            anchored_terminal_panel_x(0, 1_920, 1_420.0, 28.0, shown.width as i32, 1.0),
            48
        );
    }

    #[test]
    fn anchors_terminal_panel_to_button_right_edge() {
        assert_eq!(
            anchored_terminal_panel_x(0, 1_920, 1_420.0, 28.0, 860, 1.0),
            588
        );
    }

    #[test]
    fn clamps_terminal_panel_inside_top_bar_edges() {
        assert_eq!(anchored_terminal_panel_x(0, 360, 4.0, 28.0, 860, 1.0), 8);
        assert_eq!(anchored_terminal_panel_x(0, 920, 910.0, 28.0, 860, 1.0), 52);
    }

    #[test]
    fn bounds_terminal_panel_width_to_host_edges() {
        assert_eq!(terminal_panel_width_inside_host(360, 860), 344);
        assert_eq!(terminal_panel_width_inside_host(1_920, 860), 860);
        assert_eq!(anchored_terminal_panel_x(0, 360, 910.0, 28.0, 860, 1.0), 8);
    }
}
