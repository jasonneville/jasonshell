//! Movable-panel geometry: the pure, Win32-free math. `std` only, so `tests/panel_geometry_math.rs` includes it by
//! path (same pattern as `island_panel/placement.rs`).
//!
//! Units: every `f64` here is a logical px length; x values are relative to the top-bar monitor's left edge, y values
//! to its top edge (physical px only where a name says so). A panel is always clamped (never rejected) so it keeps
//! `EDGE_MARGIN` logical px inside the work area on every side it can reach.

/// Margin kept between a panel and the work-area edges (logical px).
pub const EDGE_MARGIN: f64 = 8.0;
/// A panel whose centre is less than this far from its dock centre counts as docked (logical px).
pub const DOCK_TOLERANCE: f64 = 1.0;
/// A restored centre that moved by more than this (logical px) was adjusted to fit.
pub const ADJUSTED_TOLERANCE: f64 = 1.0;
/// The centred search panel's top sits at this fraction of the monitor height (its eye line).
pub const SEARCH_EYE_LINE: f64 = 0.25;

/// The size range of one panel (logical px).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeLimits {
    pub min_width: u32,
    pub min_height: u32,
    pub max_width: u32,
    pub max_height: u32,
}

/// A non-finite or non-positive scale becomes 1.
pub fn sanitize_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// The widest a panel can be inside the work area: `max(1, work width - 2 margins)`.
pub fn effective_width(work_left: f64, work_right: f64) -> f64 {
    ((work_right - work_left) - 2.0 * EDGE_MARGIN).max(1.0)
}

/// The tallest a panel can be below `top`: `max(1, work bottom - top - margin)`.
pub fn effective_height(top: f64, work_bottom: f64) -> f64 {
    (work_bottom - top - EDGE_MARGIN).max(1.0)
}

/// The width ceiling: the panel maximum, or the work area when that is smaller.
pub fn max_width(limits: SizeLimits, work_left: f64, work_right: f64) -> f64 {
    f64::from(limits.max_width).min(effective_width(work_left, work_right))
}

/// The height ceiling: the panel maximum, or the room below `top` when that is smaller.
pub fn max_height(limits: SizeLimits, top: f64, work_bottom: f64) -> f64 {
    f64::from(limits.max_height).min(effective_height(top, work_bottom))
}

/// Clamps a requested width into `[min(minW, effW), min(maxW, effW)]`. A work area too small for the minimum wins.
pub fn clamp_width(requested: f64, limits: SizeLimits, work_left: f64, work_right: f64) -> f64 {
    let low = f64::from(limits.min_width).min(effective_width(work_left, work_right));
    let high = max_width(limits, work_left, work_right).max(low);
    clamp(requested, low, high)
}

/// Clamps a requested height into `[min(minH, effH), min(maxH, effH)]`.
pub fn clamp_height(requested: f64, limits: SizeLimits, top: f64, work_bottom: f64) -> f64 {
    let low = f64::from(limits.min_height).min(effective_height(top, work_bottom));
    let high = max_height(limits, top, work_bottom).max(low);
    clamp(requested, low, high)
}

/// Clamps a centre so a panel of `width` keeps `EDGE_MARGIN` inside both work-area edges. A panel as wide as the
/// work area allows is pinned to the middle (the bounds meet); a degenerate work area also yields the middle.
pub fn clamp_center(requested: f64, width: f64, work_left: f64, work_right: f64) -> f64 {
    let low = work_left + EDGE_MARGIN + width / 2.0;
    let high = work_right - EDGE_MARGIN - width / 2.0;
    if low > high {
        return (work_left + work_right) / 2.0;
    }
    clamp(requested, low, high)
}

/// Centre of the bar item the panel docks under: `(bar left - monitor left) / scale + left + width / 2`. An item of
/// width 0 (a native caller with no anchor) parks the dock at the work-area right edge.
pub fn anchor_center(
    bar_left_px: f64,
    monitor_left_px: f64,
    scale: f64,
    item_left: f64,
    item_width: f64,
    work_right: f64,
) -> f64 {
    if item_width == 0.0 {
        return work_right;
    }
    (bar_left_px - monitor_left_px) / sanitize_scale(scale) + item_left + item_width / 2.0
}

/// The dock centre: the anchor centre clamped for a panel of `width`.
pub fn dock_center(anchor_center: f64, width: f64, work_left: f64, work_right: f64) -> f64 {
    clamp_center(anchor_center, width, work_left, work_right)
}

/// Whether `center_x` is within the dock tolerance of `dock_center`.
pub fn is_docked(center_x: f64, dock_center: f64) -> bool {
    (center_x - dock_center).abs() < DOCK_TOLERANCE
}

/// Whether a restored centre was moved (by clamping) more than the tolerance.
pub fn is_adjusted(stored_center_x: f64, placed_center_x: f64) -> bool {
    (stored_center_x - placed_center_x).abs() > ADJUSTED_TOLERANCE
}

/// The centred search panel's top: `monitor_top + 25% of monitor_height` (any one unit, both in it).
pub fn search_top(monitor_top: f64, monitor_height: f64) -> f64 {
    monitor_top + SEARCH_EYE_LINE * monitor_height
}

/// Physical left edge: `monitor_left_px + round((center - width / 2) * scale)`, saturating into `i32`.
pub fn physical_left(monitor_left_px: i64, center_x: f64, width: f64, scale: f64) -> i32 {
    let offset = ((center_x - width / 2.0) * sanitize_scale(scale)).round() as i64;
    to_i32(monitor_left_px.saturating_add(offset))
}

/// A logical length in physical px (`round(length * scale)`, at least 1).
pub fn physical_len(length: f64, scale: f64) -> u32 {
    let px = (length * sanitize_scale(scale)).round();
    // `as` saturates: NaN becomes 0 and is then raised to 1.
    (px as u32).max(1)
}

/// `i64` into `i32`, saturating.
pub fn to_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// `value` into `[low, high]`; a non-finite value lands on `low`. Callers guarantee `low <= high`.
fn clamp(value: f64, low: f64, high: f64) -> f64 {
    if !value.is_finite() {
        return low;
    }
    value.max(low).min(high)
}
