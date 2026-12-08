//! Island pill panel placement: the pure, Win32-free geometry layer. RED until
//! `src-tauri/src/island_panel/placement.rs` exists.
//!
//! # Seam the production code must provide
//!
//! `src-tauri/src/island_panel/placement.rs` is `std` only (no `crate::`, no `windows`, no `tauri`), so this test
//! includes it by path (same pattern as `snipping_geometry.rs`). `island_panel.rs` declares `mod placement;` and
//! feeds it the top-bar window's OUTER physical rect, the monitor work area and the pill rect the renderer sent.
//! Required API (all `pub`):
//!
//! * `struct PxRect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }`
//!   (`Debug + Clone + Copy + PartialEq + Eq`), physical pixels, right/bottom exclusive.
//! * consts `PANEL_WIDTH_LOGICAL: f64 = 380.0`, `PANEL_HEIGHT_LOGICAL: f64 = 600.0`, `PANEL_MARGIN_LOGICAL: f64 = 8.0`.
//! * `fn panel_rect(top_bar: PxRect, work_area: PxRect, anchor_left_logical: f64, anchor_width_logical: f64,
//!   scale: f64) -> PxRect`
//!   - `top_bar`: outer physical rect of the top-bar window. `work_area`: physical work area of its monitor.
//!   - `anchor_left_logical`/`anchor_width_logical`: the pill rect in CSS px relative to the top-bar window's left
//!     edge (what the renderer sends as `anchorLeft`/`anchorWidth`).
//!   - `margin = round(8 * scale)`; `width = min(round(380 * scale), work_width - 2 * margin)` (at least 1);
//!     `height = min(round(600 * scale), work_height - 2 * margin)` (at least 1; the carousel + weather flyout is a
//!     fixed 380x600 logical window that only shrinks on a work area too short to hold it).
//!   - pill midpoint (physical) = `top_bar.left + round((anchor_left + anchor_width / 2) * scale)`;
//!     `left = clamp(midpoint - width / 2, work.left + margin, max(work.right - width - margin, work.left + margin))`.
//!   - `top = top_bar.bottom + margin`: ALWAYS at or below the bar's outer bottom (the hard product rule), never
//!     overlapping the bar. `right = left + width`, `bottom = top + height`.
//!   - Never panics for NaN/infinite anchors: the result still lies horizontally inside the work area.
use std::path::PathBuf;

#[path = "../src/island_panel/placement.rs"]
mod placement;

use placement::{
    panel_rect, panel_rect_sized, panel_size_in_range, PxRect, PANEL_HEIGHT_LOGICAL,
    PANEL_MARGIN_LOGICAL, PANEL_MAX_HEIGHT_LOGICAL, PANEL_MAX_WIDTH_LOGICAL,
    PANEL_MIN_HEIGHT_LOGICAL, PANEL_MIN_WIDTH_LOGICAL, PANEL_WIDTH_LOGICAL,
};

const SCALES: [f64; 3] = [1.0, 1.5, 2.0];

fn px(logical: f64, scale: f64) -> i32 {
    (logical * scale).round() as i32
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
    PxRect {
        left,
        top,
        right,
        bottom,
    }
}

/// A 1920x1080 logical monitor at `origin_x`, top bar 32 logical px tall at the top, work area = whole monitor.
fn monitor(origin_x: i32, scale: f64) -> (PxRect, PxRect) {
    let width = px(1920.0, scale);
    let height = px(1080.0, scale);
    let bar = rect(origin_x, 0, origin_x + width, px(32.0, scale));
    let work = rect(origin_x, 0, origin_x + width, height);
    (bar, work)
}

#[test]
fn constants_match_the_product_decision() {
    assert_eq!(PANEL_WIDTH_LOGICAL, 380.0);
    assert_eq!(PANEL_HEIGHT_LOGICAL, 600.0);
    assert_eq!(PANEL_MARGIN_LOGICAL, 8.0);
}

#[test]
fn the_panel_never_overlaps_the_top_bar_at_any_scale_or_anchor() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        for (anchor_left, anchor_width) in [
            (900.0, 120.0),
            (0.0, 0.0),
            (2.0, 60.0),
            (1850.0, 70.0),
            (-40.0, 10.0),
            (5000.0, 10.0),
        ] {
            let panel = panel_rect(bar, work, anchor_left, anchor_width, scale);
            assert!(
                panel.top >= bar.bottom,
                "scale {scale} anchor {anchor_left}: panel top {} overlaps bar bottom {}",
                panel.top,
                bar.bottom
            );
        }
    }
}

#[test]
fn the_panel_sits_exactly_one_margin_below_the_bar_and_has_the_decided_size() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        let panel = panel_rect(bar, work, 900.0, 120.0, scale);
        assert_eq!(
            panel.top,
            bar.bottom + px(PANEL_MARGIN_LOGICAL, scale),
            "scale {scale}"
        );
        assert_eq!(
            panel.right - panel.left,
            px(PANEL_WIDTH_LOGICAL, scale),
            "scale {scale} width"
        );
        assert_eq!(
            panel.bottom - panel.top,
            px(PANEL_HEIGHT_LOGICAL, scale),
            "scale {scale} height"
        );
    }
}

#[test]
fn a_taller_bar_pushes_the_panel_down_with_it() {
    for scale in SCALES {
        let width = px(1920.0, scale);
        let bar = rect(0, 0, width, px(48.0, scale));
        let work = rect(0, 0, width, px(1080.0, scale));
        let panel = panel_rect(bar, work, 900.0, 120.0, scale);
        assert_eq!(panel.top, bar.bottom + px(8.0, scale));
    }
}

#[test]
fn the_panel_is_centered_on_the_pill_midpoint() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        // Pill at logical 800..920: midpoint 860 logical.
        let panel = panel_rect(bar, work, 800.0, 120.0, scale);
        let panel_mid = f64::from(panel.left + panel.right) / 2.0;
        let pill_mid = 860.0 * scale;
        assert!(
            (panel_mid - pill_mid).abs() <= 1.0,
            "scale {scale}: panel centre {panel_mid} vs pill centre {pill_mid}"
        );
    }
}

#[test]
fn centering_follows_the_bar_origin_on_a_secondary_monitor_with_negative_coordinates() {
    for scale in SCALES {
        for origin in [-px(1920.0, scale), px(1920.0, scale)] {
            let (bar, work) = monitor(origin, scale);
            let panel = panel_rect(bar, work, 700.0, 100.0, scale);
            let panel_mid = f64::from(panel.left + panel.right) / 2.0;
            let pill_mid = f64::from(origin) + 750.0 * scale;
            assert!(
                (panel_mid - pill_mid).abs() <= 1.0,
                "scale {scale} origin {origin}: {panel_mid} vs {pill_mid}"
            );
            assert!(panel.left >= work.left && panel.right <= work.right);
        }
    }
}

#[test]
fn a_pill_near_the_left_edge_clamps_to_the_work_area_with_the_logical_margin() {
    for scale in SCALES {
        for origin in [0, -px(1920.0, scale)] {
            let (bar, work) = monitor(origin, scale);
            let panel = panel_rect(bar, work, 4.0, 60.0, scale);
            assert_eq!(
                panel.left,
                work.left + px(PANEL_MARGIN_LOGICAL, scale),
                "scale {scale} origin {origin}"
            );
            assert_eq!(panel.right - panel.left, px(PANEL_WIDTH_LOGICAL, scale));
        }
    }
}

#[test]
fn a_pill_near_the_right_edge_clamps_to_the_work_area_with_the_logical_margin() {
    for scale in SCALES {
        for origin in [0, px(1920.0, scale)] {
            let (bar, work) = monitor(origin, scale);
            let panel = panel_rect(bar, work, 1860.0, 56.0, scale);
            assert_eq!(
                panel.right,
                work.right - px(PANEL_MARGIN_LOGICAL, scale),
                "scale {scale} origin {origin}"
            );
            assert_eq!(panel.right - panel.left, px(PANEL_WIDTH_LOGICAL, scale));
        }
    }
}

#[test]
fn an_anchor_outside_the_monitor_still_lands_inside_the_work_area() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        for anchor_left in [-5000.0, 99_999.0] {
            let panel = panel_rect(bar, work, anchor_left, 50.0, scale);
            assert!(panel.left >= work.left && panel.right <= work.right);
            assert!(panel.top >= bar.bottom);
        }
    }
}

#[test]
fn a_work_area_narrower_than_the_panel_shrinks_it_and_pins_it_to_the_left_margin() {
    for scale in SCALES {
        let width = px(300.0, scale);
        let bar = rect(0, 0, width, px(32.0, scale));
        let work = rect(0, 0, width, px(600.0, scale));
        let margin = px(PANEL_MARGIN_LOGICAL, scale);
        for anchor_left in [0.0, 130.0, 290.0] {
            let panel = panel_rect(bar, work, anchor_left, 40.0, scale);
            assert_eq!(panel.left, work.left + margin, "scale {scale}");
            assert_eq!(panel.right, work.right - margin, "scale {scale}");
            assert!(panel.right - panel.left >= 1);
            assert!(panel.top >= bar.bottom);
        }
    }
}

#[test]
fn a_degenerate_work_area_never_panics_and_keeps_a_positive_width() {
    let bar = rect(0, 0, 10, 20);
    let work = rect(0, 0, 10, 100);
    let panel = panel_rect(bar, work, 0.0, 0.0, 1.0);
    assert!(panel.right - panel.left >= 1);
    assert!(panel.top >= bar.bottom);
}

#[test]
fn non_finite_anchors_do_not_panic_and_stay_inside_the_work_area() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        for (left, width) in [
            (f64::NAN, 10.0),
            (10.0, f64::NAN),
            (f64::INFINITY, 1.0),
            (f64::NEG_INFINITY, 1.0),
        ] {
            let panel = panel_rect(bar, work, left, width, scale);
            assert!(
                panel.left >= work.left && panel.right <= work.right,
                "{left} {width}"
            );
            assert!(panel.top >= bar.bottom);
        }
    }
}

#[test]
fn the_pure_module_is_std_only_so_it_stays_testable_without_win32() {
    let source = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/island_panel/placement.rs"),
    )
    .expect("placement.rs exists");
    assert!(!source.contains("crate::"), "no crate:: import");
    assert!(
        !source.contains("windows::") && !source.contains("tauri::"),
        "no windows/tauri import"
    );
}

#[test]
fn the_carousel_flyout_is_a_fixed_380_by_600_logical_window_on_a_normal_monitor() {
    assert_eq!(PANEL_WIDTH_LOGICAL, 380.0);
    assert_eq!(PANEL_HEIGHT_LOGICAL, 600.0);
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        let panel = panel_rect(bar, work, 900.0, 120.0, scale);
        assert_eq!(
            panel.right - panel.left,
            px(380.0, scale),
            "scale {scale} width"
        );
        assert_eq!(
            panel.bottom - panel.top,
            px(600.0, scale),
            "scale {scale} height"
        );
        assert!(
            panel.bottom <= work.bottom - px(PANEL_MARGIN_LOGICAL, scale),
            "scale {scale}: inside the work area"
        );
    }
}

#[test]
fn a_work_area_too_short_for_600_shrinks_the_panel_so_its_bottom_stays_inside_the_work_area() {
    for scale in SCALES {
        let margin = px(PANEL_MARGIN_LOGICAL, scale);
        let width = px(1920.0, scale);
        for work_logical in [500.0, 616.0, 617.0, 640.0, 700.0] {
            // The bar sits at the top of the work area, so the panel starts bar.bottom + margin down.
            let bar = rect(0, 0, width, px(40.0, scale));
            let work = rect(0, 0, width, px(work_logical, scale));
            let panel = panel_rect(bar, work, 900.0, 120.0, scale);
            let top = bar.bottom + margin;
            assert_eq!(panel.top, top, "scale {scale} work {work_logical}");
            let expected = px(600.0, scale).min(work.bottom - top - margin).max(1);
            assert_eq!(
                panel.bottom - panel.top,
                expected,
                "scale {scale} work height {work_logical}"
            );
            assert!(
                panel.bottom <= work.bottom - margin,
                "scale {scale} work {work_logical}: panel bottom {} must stay one margin above the work bottom {}",
                panel.bottom,
                work.bottom
            );
        }
    }
}

#[test]
fn a_work_area_with_room_gives_the_full_600_even_below_a_tall_bar() {
    for scale in SCALES {
        let margin = px(PANEL_MARGIN_LOGICAL, scale);
        let width = px(1920.0, scale);
        let bar = rect(0, 0, width, px(40.0, scale));
        // Exactly enough room: bar + margin + 600 + margin.
        let exact = rect(0, 0, width, bar.bottom + margin + px(600.0, scale) + margin);
        let panel = panel_rect(bar, exact, 900.0, 120.0, scale);
        assert_eq!(
            panel.bottom - panel.top,
            px(600.0, scale),
            "scale {scale} exact fit"
        );
        assert_eq!(panel.bottom, exact.bottom - margin);
        // One physical pixel less room shrinks it by exactly that pixel.
        let tight = rect(0, 0, width, exact.bottom - 1);
        let panel = panel_rect(bar, tight, 900.0, 120.0, scale);
        assert_eq!(
            panel.bottom - panel.top,
            px(600.0, scale) - 1,
            "scale {scale} one pixel short"
        );
        assert!(panel.bottom <= tight.bottom - margin);
        // A normal 1080p monitor keeps the fixed size.
        let (bar, work) = monitor(0, scale);
        let panel = panel_rect(bar, work, 900.0, 120.0, scale);
        assert_eq!(panel.bottom - panel.top, px(600.0, scale));
    }
}

#[test]
fn a_work_area_whose_top_is_below_zero_or_offset_still_keeps_the_bottom_inside() {
    let scale = 1.0;
    let margin = px(PANEL_MARGIN_LOGICAL, scale);
    // Secondary monitor above the primary: negative work coordinates, bar at the work top.
    let bar = rect(0, -1080, 1920, -1040);
    let work = rect(0, -1080, 1920, -1080 + 500);
    let panel = panel_rect(bar, work, 900.0, 120.0, scale);
    assert_eq!(panel.top, bar.bottom + margin);
    assert!(
        panel.bottom <= work.bottom - margin,
        "{panel:?} vs {work:?}"
    );
    assert!(panel.bottom - panel.top >= 1);
}

#[test]
fn a_tiny_work_area_height_keeps_a_positive_panel_height_and_never_panics() {
    let bar = rect(0, 0, 400, 20);
    for work_bottom in [0, 10, 16, 17, 40] {
        let work = rect(0, 0, 400, work_bottom);
        let panel = panel_rect(bar, work, 100.0, 40.0, 1.0);
        assert!(panel.bottom - panel.top >= 1, "work bottom {work_bottom}");
        assert!(panel.top >= bar.bottom);
    }
}

// ---- resizable panel: size range, sized rect ----------------------------------------------------------------

#[test]
fn the_resize_range_constants_are_the_decided_ones() {
    assert_eq!(PANEL_MIN_WIDTH_LOGICAL, 380.0);
    assert_eq!(PANEL_MAX_WIDTH_LOGICAL, 760.0);
    assert_eq!(PANEL_MIN_HEIGHT_LOGICAL, 600.0);
    assert_eq!(PANEL_MAX_HEIGHT_LOGICAL, 900.0);
    assert_eq!(
        PANEL_MIN_WIDTH_LOGICAL, PANEL_WIDTH_LOGICAL,
        "default is the minimum width"
    );
    assert_eq!(
        PANEL_MIN_HEIGHT_LOGICAL, PANEL_HEIGHT_LOGICAL,
        "default is the minimum height"
    );
}

#[test]
fn panel_size_in_range_accepts_exactly_380_to_760_by_600_to_900() {
    for (width, height, ok) in [
        (380, 600, true),
        (760, 900, true),
        (380, 900, true),
        (760, 600, true),
        (500, 700, true),
        (379, 600, false),
        (761, 600, false),
        (380, 599, false),
        (380, 901, false),
        (760, 901, false),
        (761, 900, false),
        (0, 0, false),
        (u32::MAX, u32::MAX, false),
        (380, 0, false),
        (0, 600, false),
    ] {
        assert_eq!(panel_size_in_range(width, height), ok, "{width}x{height}");
    }
}

#[test]
fn the_default_sized_call_is_byte_identical_to_panel_rect() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let (bar, work) = monitor(0, scale);
        for (left, width) in [(900.0, 120.0), (0.0, 0.0), (1850.0, 70.0), (-40.0, 10.0)] {
            assert_eq!(
                panel_rect_sized(
                    bar,
                    work,
                    left,
                    width,
                    scale,
                    PANEL_WIDTH_LOGICAL,
                    PANEL_HEIGHT_LOGICAL
                ),
                panel_rect(bar, work, left, width, scale),
                "scale {scale} anchor {left}"
            );
        }
    }
}

#[test]
fn every_size_corner_keeps_top_at_bar_bottom_plus_margin_at_every_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let (bar, work) = monitor(0, scale);
        for (w, h) in [
            (380.0, 600.0),
            (760.0, 900.0),
            (380.0, 900.0),
            (760.0, 600.0),
            (555.0, 733.0),
        ] {
            let panel = panel_rect_sized(bar, work, 900.0, 120.0, scale, w, h);
            assert_eq!(
                panel.top,
                bar.bottom + px(PANEL_MARGIN_LOGICAL, scale),
                "{w}x{h} @{scale}"
            );
            assert_eq!(
                panel.right - panel.left,
                px(w, scale),
                "{w}x{h} @{scale} width"
            );
            assert_eq!(
                panel.bottom - panel.top,
                px(h, scale),
                "{w}x{h} @{scale} height"
            );
        }
    }
}

#[test]
fn growth_is_symmetric_about_the_pill_centre() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let (bar, work) = monitor(0, scale);
        let pill_mid = 860.0 * scale;
        for w in [380.0, 400.0, 521.0, 640.0, 760.0] {
            let panel = panel_rect_sized(bar, work, 800.0, 120.0, scale, w, 700.0);
            let mid = f64::from(panel.left + panel.right) / 2.0;
            assert!(
                (mid - pill_mid).abs() <= 1.0,
                "w {w} @{scale}: {mid} vs {pill_mid}"
            );
        }
        // Growing keeps the same centre: left moves left by what right moves right (within rounding).
        let small = panel_rect_sized(bar, work, 800.0, 120.0, scale, 380.0, 600.0);
        let large = panel_rect_sized(bar, work, 800.0, 120.0, scale, 760.0, 600.0);
        let grew_left = small.left - large.left;
        let grew_right = large.right - small.right;
        assert!(
            (grew_left - grew_right).abs() <= 1,
            "@{scale}: {grew_left} vs {grew_right}"
        );
    }
}

#[test]
fn an_edge_pill_clamps_a_wide_panel_inside_the_work_area_margin() {
    for scale in [1.0, 1.5, 2.0] {
        let (bar, work) = monitor(0, scale);
        let margin = px(PANEL_MARGIN_LOGICAL, scale);
        let left_edge = panel_rect_sized(bar, work, 2.0, 60.0, scale, 760.0, 900.0);
        assert_eq!(left_edge.left, work.left + margin, "@{scale}");
        let right_edge = panel_rect_sized(bar, work, 1850.0, 70.0, scale, 760.0, 900.0);
        assert_eq!(right_edge.right, work.right - margin, "@{scale}");
        assert_eq!(right_edge.right - right_edge.left, px(760.0, scale));
    }
}

#[test]
fn a_narrow_work_area_shrinks_a_large_panel_width_to_fit_both_margins() {
    let scale = 1.0;
    let margin = px(PANEL_MARGIN_LOGICAL, scale);
    let bar = rect(0, 0, 500, 32);
    let work = rect(0, 0, 500, 1080);
    let panel = panel_rect_sized(bar, work, 200.0, 100.0, scale, 760.0, 900.0);
    assert_eq!(panel.left, margin);
    assert_eq!(panel.right, 500 - margin);
}

#[test]
fn a_short_work_area_shrinks_a_tall_panel_so_its_bottom_stays_one_margin_inside() {
    for scale in [1.0, 1.5, 2.0] {
        let margin = px(PANEL_MARGIN_LOGICAL, scale);
        let (bar, _) = monitor(0, scale);
        let work = rect(0, 0, px(1920.0, scale), px(700.0, scale));
        let panel = panel_rect_sized(bar, work, 900.0, 120.0, scale, 760.0, 900.0);
        assert_eq!(panel.top, bar.bottom + margin);
        assert_eq!(panel.bottom, work.bottom - margin, "@{scale}");
        assert!(panel.bottom - panel.top >= 1);
    }
}

#[test]
fn non_finite_anchors_and_scales_with_a_custom_size_never_panic_and_stay_inside() {
    let (bar, work) = monitor(0, 1.0);
    for anchor in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let panel = panel_rect_sized(bar, work, anchor, anchor, 1.0, 700.0, 800.0);
        assert!(
            panel.left >= work.left && panel.right <= work.right,
            "{anchor}: {panel:?}"
        );
        assert!(panel.top >= bar.bottom);
    }
    for scale in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        let panel = panel_rect_sized(bar, work, 900.0, 120.0, scale, 700.0, 800.0);
        assert!(panel.top >= bar.bottom && panel.right > panel.left && panel.bottom > panel.top);
    }
}
