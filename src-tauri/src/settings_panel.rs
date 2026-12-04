use crate::ipc::IpcError;
use crate::surface_hide::{request_hide, Outcome, Reason};
use serde::Deserialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow};

use crate::shell_windows::{
    SETTINGS_PANEL_HEIGHT_LOGICAL, SETTINGS_PANEL_LABEL, SETTINGS_PANEL_WIDTH_LOGICAL,
    TOP_BAR_LABEL,
};

const SETTINGS_PANEL_MARGIN_LOGICAL: f64 = 8.0;
const SETTINGS_PANEL_MIN_WIDTH_LOGICAL: f64 = 360.0;
const SETTINGS_PANEL_MIN_HEIGHT_LOGICAL: f64 = 400.0;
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

    let monitor = top_bar
        .current_monitor()
        .map_err(|error| format!("Failed to inspect current monitor: {error}"))?
        .or_else(|| app_handle.primary_monitor().ok().flatten())
        .ok_or_else(|| "Primary monitor is unavailable".to_string())?;
    let work_area = monitor.work_area();
    let scale_factor = top_bar
        .scale_factor()
        .map_err(|error| format!("Failed to read the top bar scale factor: {error}"))?;
    let top_position = top_bar
        .outer_position()
        .map_err(|error| format!("Failed to read the top bar position: {error}"))?;
    let top_size = top_bar
        .outer_size()
        .map_err(|error| format!("Failed to read the top bar size: {error}"))?;
    let work_left = work_area.position.x;
    let work_top = work_area.position.y;
    let (panel_x, panel_y, panel_width, panel_height) = settings_panel_rect(
        top_position.x,
        top_position.y,
        top_size.width as i32,
        top_size.height as i32,
        (
            work_left,
            work_top,
            work_left.saturating_add(work_area.size.width as i32),
            work_top.saturating_add(work_area.size.height as i32),
        ),
        request.anchor_left,
        request.anchor_width,
        scale_factor,
    );

    panel
        .set_size(PhysicalSize::new(panel_width, panel_height))
        .map_err(|error| format!("Failed to size the settings panel: {error}"))?;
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

/// Physical `(x, y, width, height)` of the settings panel: nominal size clamped to the monitor
/// work area (8 logical px margin per side, never below the minimum), y just below the top bar.
#[allow(clippy::too_many_arguments)]
fn settings_panel_rect(
    top_x: i32,
    top_y: i32,
    top_width: i32,
    top_height: i32,
    work_area: (i32, i32, i32, i32),
    anchor_left: f64,
    anchor_width: f64,
    scale_factor: f64,
) -> (i32, i32, u32, u32) {
    let (work_left, _work_top, work_right, work_bottom) = work_area;
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let bar_bottom = top_y + top_height;
    let work_width_logical = f64::from(work_right - work_left) / scale;
    let space_below_logical = f64::from(work_bottom - bar_bottom) / scale;
    let width_logical = SETTINGS_PANEL_WIDTH_LOGICAL
        .min(work_width_logical - SETTINGS_PANEL_MARGIN_LOGICAL * 2.0)
        .max(SETTINGS_PANEL_MIN_WIDTH_LOGICAL);
    let height_logical = SETTINGS_PANEL_HEIGHT_LOGICAL
        .min(space_below_logical - SETTINGS_PANEL_MARGIN_LOGICAL)
        .max(SETTINGS_PANEL_MIN_HEIGHT_LOGICAL);
    let width = (width_logical * scale).round() as i32;
    let height = (height_logical * scale).round() as i32;
    let x = anchored_panel_x(top_x, top_width, anchor_left, anchor_width, width, scale);
    let y = bar_bottom + SETTINGS_PANEL_MARGIN_PHYSICAL;
    (x, y, width as u32, height as u32)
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
    use super::{anchored_panel_x, settings_panel_rect};
    use crate::shell_windows::{SETTINGS_PANEL_HEIGHT_LOGICAL, SETTINGS_PANEL_WIDTH_LOGICAL};

    // Settings overhaul contract section 4. `settings_panel_rect(top_x, top_y, top_width, top_height,
    // work_area (left, top, right, bottom physical), anchor_left, anchor_width, scale) -> (x, y, width, height)`
    // in physical pixels. 8 logical px margin per side, minimum 360x400 logical, y just below the top bar.
    #[test]
    fn settings_panel_nominal_size_is_960_by_640_logical() {
        assert_eq!(SETTINGS_PANEL_WIDTH_LOGICAL, 960.0);
        assert_eq!(SETTINGS_PANEL_HEIGHT_LOGICAL, 640.0);
    }

    #[test]
    fn rect_is_nominal_and_anchored_on_a_roomy_display() {
        let rect = settings_panel_rect(0, 0, 1_920, 40, (0, 0, 1_920, 1_080), 12.0, 96.0, 1.0);
        assert_eq!(rect, (12, 40, 960, 640));
    }

    #[test]
    fn rect_scales_nominal_size_and_anchor_at_150_percent() {
        let rect = settings_panel_rect(0, 0, 2_880, 60, (0, 0, 2_880, 1_620), 12.0, 96.0, 1.5);
        assert_eq!(rect, (18, 60, 1_440, 960));
    }

    #[test]
    fn width_and_height_clamp_to_a_narrow_work_area_minus_margins() {
        // 800 wide: 800 - 2*8 = 784. 600 high: 600 - 40 (top bar) - 8 = 552.
        let rect = settings_panel_rect(0, 0, 800, 40, (0, 0, 800, 600), 12.0, 96.0, 1.0);
        assert_eq!(rect, (8, 40, 784, 552));
    }

    #[test]
    fn height_is_clamped_to_the_space_below_the_top_bar() {
        let rect = settings_panel_rect(0, 0, 1_920, 40, (0, 0, 1_920, 600), 12.0, 96.0, 1.0);
        assert_eq!(rect, (12, 40, 960, 552));
    }

    #[test]
    fn tiny_work_area_never_goes_below_360_by_400_logical() {
        let rect = settings_panel_rect(0, 0, 300, 40, (0, 0, 300, 300), 12.0, 96.0, 1.0);
        assert_eq!((rect.2, rect.3), (360, 400));
        let scaled = settings_panel_rect(0, 0, 450, 60, (0, 0, 450, 450), 12.0, 96.0, 1.5);
        assert_eq!((scaled.2, scaled.3), (540, 600));
    }

    #[test]
    fn narrow_display_at_150_percent_clamps_in_physical_pixels() {
        // 1200 physical = 800 logical: width 1200 - 2*12 = 1176; height 900 - 60 - 12 = 828.
        let rect = settings_panel_rect(0, 0, 1_200, 60, (0, 0, 1_200, 900), 12.0, 96.0, 1.5);
        assert_eq!(rect, (16, 60, 1_176, 828));
    }

    #[test]
    fn rect_follows_a_top_bar_on_a_monitor_with_negative_origin() {
        let rect =
            settings_panel_rect(-1_920, 0, 1_920, 40, (-1_920, 0, 0, 1_080), 12.0, 96.0, 1.0);
        assert_eq!(rect, (-1_908, 40, 960, 640));
    }

    #[test]
    fn y_sits_directly_below_an_offset_top_bar() {
        let rect = settings_panel_rect(0, 30, 1_920, 40, (0, 30, 1_920, 1_080), 12.0, 96.0, 1.0);
        assert_eq!(rect.1, 70);
        assert_eq!(rect.3, 640);
    }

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
