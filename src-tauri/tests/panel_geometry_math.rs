//! Movable-panel geometry math (pure, Win32-free): `src-tauri/src/panel_geometry/math.rs`, included by path exactly like
//! `network_card_placement.rs` includes `placement.rs` (the module is `std` only: no `crate::`, `tauri`, `windows`).
//!
//! All lengths are LOGICAL px and x is relative to the top-bar monitor's left edge unless a name ends in `_px`.
//! Vectors live in `tests/fixtures/panel-geometry-vectors.json` and are shared with `tests/panelGeometry.test.mjs`
//! (the TypeScript mirror), so the two implementations cannot drift: size clamps, centre margins on both edges,
//! scales 1 / 1.25 / 1.5, negative monitor origins, the search eye line, the process-manager 0/0 anchor and the
//! dock tolerance.
use serde_json::Value;
use std::{fs, path::PathBuf};

#[path = "../src/panel_geometry/math.rs"]
#[allow(dead_code)]
mod math;

use math::{
    anchor_center, clamp_center, clamp_height, clamp_width, dock_center, is_adjusted, is_docked,
    max_height, max_width, physical_left, physical_len, search_top, SizeLimits, DOCK_TOLERANCE,
    EDGE_MARGIN, SEARCH_EYE_LINE,
};

fn vectors() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/panel-geometry-vectors.json");
    serde_json::from_str(&fs::read_to_string(path).expect("vectors fixture exists"))
        .expect("vectors parse")
}

fn f(value: &Value, key: &str) -> f64 {
    value[key]
        .as_f64()
        .unwrap_or_else(|| panic!("{key} missing in {value}"))
}

fn limits(value: &Value) -> SizeLimits {
    let b = &value["bounds"];
    SizeLimits {
        min_width: f(b, "minWidth") as u32,
        min_height: f(b, "minHeight") as u32,
        max_width: f(b, "maxWidth") as u32,
        max_height: f(b, "maxHeight") as u32,
    }
}

fn cases(name: &str) -> Vec<Value> {
    let all = vectors();
    let list = all[name]
        .as_array()
        .unwrap_or_else(|| panic!("{name} missing"))
        .clone();
    assert!(!list.is_empty(), "{name} has cases");
    list
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-9, "{what}: got {got}, want {want}");
}

#[test]
fn constants_match_the_decided_values() {
    assert_eq!(EDGE_MARGIN, 8.0);
    assert_eq!(DOCK_TOLERANCE, 1.0);
    assert_eq!(SEARCH_EYE_LINE, 0.25);
    assert_eq!(vectors()["margin"].as_f64(), Some(EDGE_MARGIN));
}

#[test]
fn width_clamps_to_bounds_then_to_the_work_area_and_the_work_area_wins_below_min() {
    for case in cases("widthCases") {
        let (l, r) = (f(&case, "workLeft"), f(&case, "workRight"));
        let name = case["name"].to_string();
        close(
            clamp_width(f(&case, "requested"), limits(&case), l, r),
            f(&case, "expected"),
            &name,
        );
        close(
            max_width(limits(&case), l, r),
            f(&case, "maxWidth"),
            &format!("max_width {name}"),
        );
    }
}

#[test]
fn height_clamps_below_the_top_edge_and_keeps_the_bottom_margin() {
    for case in cases("heightCases") {
        let (top, bottom) = (f(&case, "top"), f(&case, "workBottom"));
        let name = case["name"].to_string();
        close(
            clamp_height(f(&case, "requested"), limits(&case), top, bottom),
            f(&case, "expected"),
            &name,
        );
        close(
            max_height(limits(&case), top, bottom),
            f(&case, "maxHeight"),
            &format!("max_height {name}"),
        );
    }
}

#[test]
fn extreme_size_requests_are_clamped_never_rejected() {
    let b = SizeLimits {
        min_width: 480,
        min_height: 240,
        max_width: 1600,
        max_height: 1000,
    };
    close(
        clamp_width(f64::from(u32::MAX), b, 0.0, 1920.0),
        1600.0,
        "huge width",
    );
    close(clamp_width(0.0, b, 0.0, 1920.0), 480.0, "zero width");
    close(
        clamp_height(f64::from(u32::MAX), b, 40.0, 1080.0),
        1000.0,
        "huge height",
    );
    close(clamp_height(0.0, b, 40.0, 1080.0), 240.0, "zero height");
}

#[test]
fn center_keeps_the_eight_px_margin_on_both_edges() {
    for case in cases("centerCases") {
        let got = clamp_center(
            f(&case, "requested"),
            f(&case, "width"),
            f(&case, "workLeft"),
            f(&case, "workRight"),
        );
        close(got, f(&case, "expected"), &case["name"].to_string());
    }
}

#[test]
fn center_math_never_panics_and_stays_inside_the_work_area_for_non_finite_input() {
    for requested in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let got = clamp_center(requested, 400.0, 0.0, 1920.0);
        assert!(
            got.is_finite() && (208.0..=1712.0).contains(&got),
            "{requested} -> {got}"
        );
    }
}

#[test]
fn anchor_center_is_bar_relative_in_logical_px_and_width_zero_parks_right() {
    for case in cases("anchorCases") {
        let got = anchor_center(
            f(&case, "barLeftPx"),
            f(&case, "monitorLeftPx"),
            f(&case, "scale"),
            f(&case, "itemLeft"),
            f(&case, "itemWidth"),
            f(&case, "workRight"),
        );
        close(got, f(&case, "expected"), &case["name"].to_string());
    }
}

#[test]
fn dock_center_is_the_clamped_anchor_and_docked_has_a_strict_one_px_tolerance() {
    for case in cases("dockCases") {
        let dock = dock_center(
            f(&case, "anchorCenter"),
            f(&case, "width"),
            f(&case, "workLeft"),
            f(&case, "workRight"),
        );
        close(dock, f(&case, "expectedDock"), &case["name"].to_string());
        assert_eq!(
            is_docked(f(&case, "centerX"), dock),
            case["docked"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn restore_marks_a_centre_adjusted_only_when_clamping_moved_it_by_more_than_one_px() {
    assert!(!is_adjusted(500.0, 500.0));
    assert!(!is_adjusted(500.0, 500.9));
    assert!(
        !is_adjusted(500.0, 501.0),
        "exactly 1 px is not adjusted (moved > 1)"
    );
    assert!(is_adjusted(500.0, 501.5));
    assert!(is_adjusted(-50.0, 208.0));
}

#[test]
fn physical_conversion_rounds_at_scales_1_1_25_1_5_with_negative_monitor_origins() {
    for case in cases("pxCases") {
        let scale = f(&case, "scale");
        let name = case["name"].to_string();
        let left = physical_left(
            f(&case, "monitorLeftPx") as i64,
            f(&case, "centerX"),
            f(&case, "width"),
            scale,
        );
        assert_eq!(
            i64::from(left),
            case["left"].as_i64().unwrap(),
            "left {name}"
        );
        assert_eq!(
            i64::from(physical_len(f(&case, "width"), scale)),
            case["widthPx"].as_i64().unwrap(),
            "width {name}"
        );
        assert_eq!(
            i64::from(physical_len(f(&case, "height"), scale)),
            case["heightPx"].as_i64().unwrap(),
            "height {name}"
        );
    }
}

#[test]
fn physical_conversion_saturates_instead_of_overflowing_and_never_returns_zero_size() {
    assert_eq!(physical_left(i64::MAX, 1.0e12, 400.0, 3.0), i32::MAX);
    assert_eq!(physical_left(i64::MIN, -1.0e12, 400.0, 3.0), i32::MIN);
    assert_eq!(physical_len(f64::MAX, 2.0), u32::MAX);
    assert_eq!(physical_len(0.0, 1.0), 1);
    assert_eq!(physical_len(f64::NAN, 1.0), 1);
}

#[test]
fn search_panel_y_is_locked_at_the_eye_line_a_quarter_down_the_monitor() {
    for case in cases("searchTop") {
        close(
            search_top(f(&case, "monitorTop"), f(&case, "monitorHeight")),
            f(&case, "expected"),
            &case["name"].to_string(),
        );
    }
}
