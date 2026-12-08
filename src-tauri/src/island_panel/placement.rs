//! Island panel placement: the pure, Win32-free geometry layer. `std` only, so `tests/island_panel_placement.rs`
//! includes it by path.
//!
//! The panel is centred on the pill, clamped into the monitor work area, and always sits one margin BELOW the top
//! bar's outer bottom edge: it never overlaps the bar. A work area too short for the window shrinks its height so
//! the bottom stays one margin inside the work area.

/// A physical-pixel rectangle; `right` and `bottom` are exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub const PANEL_WIDTH_LOGICAL: f64 = 380.0;
pub const PANEL_HEIGHT_LOGICAL: f64 = 600.0;
pub const PANEL_MARGIN_LOGICAL: f64 = 8.0;
/// The resizable range (logical px): the defaults are the minimums.
pub const PANEL_MIN_WIDTH_LOGICAL: f64 = 380.0;
pub const PANEL_MAX_WIDTH_LOGICAL: f64 = 760.0;
pub const PANEL_MIN_HEIGHT_LOGICAL: f64 = 600.0;
pub const PANEL_MAX_HEIGHT_LOGICAL: f64 = 900.0;

/// Whether a requested logical size lies inside the resizable range (inclusive). Callers reject, never clamp.
pub fn panel_size_in_range(width: u32, height: u32) -> bool {
    (PANEL_MIN_WIDTH_LOGICAL as u32..=PANEL_MAX_WIDTH_LOGICAL as u32).contains(&width)
        && (PANEL_MIN_HEIGHT_LOGICAL as u32..=PANEL_MAX_HEIGHT_LOGICAL as u32).contains(&height)
}

fn to_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// Rounds a logical length to physical pixels. NaN becomes 0 and infinities saturate (`as` casts saturate).
fn px(logical: f64, scale: f64) -> i64 {
    (logical * scale).round() as i64
}

/// The panel rectangle for a pill at `anchor_left_logical`/`anchor_width_logical` (CSS px relative to the top bar's
/// left edge). `top_bar` is the bar's OUTER physical rect, `work_area` its monitor's physical work area.
pub fn panel_rect(
    top_bar: PxRect,
    work_area: PxRect,
    anchor_left_logical: f64,
    anchor_width_logical: f64,
    scale: f64,
) -> PxRect {
    panel_rect_sized(
        top_bar,
        work_area,
        anchor_left_logical,
        anchor_width_logical,
        scale,
        PANEL_WIDTH_LOGICAL,
        PANEL_HEIGHT_LOGICAL,
    )
}

/// [`panel_rect`] for a user-chosen logical size: same centring on the pill, clamping and shrink rules, so growth is
/// symmetric about the pill and the top stays one margin below the bar.
pub fn panel_rect_sized(
    top_bar: PxRect,
    work_area: PxRect,
    anchor_left_logical: f64,
    anchor_width_logical: f64,
    scale: f64,
    width_logical: f64,
    height_logical: f64,
) -> PxRect {
    anchored_rect(
        top_bar,
        work_area,
        anchor_left_logical,
        anchor_width_logical,
        scale,
        width_logical,
        height_logical,
        PANEL_MARGIN_LOGICAL,
    )
}

/// [`panel_rect`] with the size and margin as parameters (the network card window reuses the same rules).
/// `height = min(round(height_logical * scale), work.bottom - top - margin)` (at least 1) with
/// `top = top_bar.bottom + margin`, so the window never extends past the work area unless it is too short to hold
/// even one pixel.
#[allow(clippy::too_many_arguments)]
pub fn anchored_rect(
    top_bar: PxRect,
    work_area: PxRect,
    anchor_left_logical: f64,
    anchor_width_logical: f64,
    scale: f64,
    width_logical: f64,
    height_logical: f64,
    margin_logical: f64,
) -> PxRect {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let margin = px(margin_logical, scale);
    let work_left = i64::from(work_area.left);
    let work_right = i64::from(work_area.right);
    let work_width = work_right.saturating_sub(work_left);

    let width = px(width_logical, scale)
        .min(work_width.saturating_sub(margin.saturating_mul(2)))
        .max(1);

    let anchor_mid = px(anchor_left_logical + anchor_width_logical / 2.0, scale);
    let midpoint = i64::from(top_bar.left).saturating_add(anchor_mid);

    let min_left = work_left.saturating_add(margin);
    let max_left = work_right
        .saturating_sub(width)
        .saturating_sub(margin)
        .max(min_left);
    let left = midpoint
        .saturating_sub(width / 2)
        .max(min_left)
        .min(max_left);

    let top = i64::from(top_bar.bottom).saturating_add(margin);
    // A work area too short for the window shrinks it so the bottom stays one margin inside the work area (the
    // top sits below the bar, so the room is measured from `top`); a normal screen gets the full fixed size.
    let height = px(height_logical, scale)
        .min(
            i64::from(work_area.bottom)
                .saturating_sub(top)
                .saturating_sub(margin),
        )
        .max(1);

    PxRect {
        left: to_i32(left),
        top: to_i32(top),
        right: to_i32(left.saturating_add(width)),
        bottom: to_i32(top.saturating_add(height)),
    }
}
