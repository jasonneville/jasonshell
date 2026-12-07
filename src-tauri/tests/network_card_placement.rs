//! Network card window placement: the size-parameterised `anchored_rect` that `island_panel::placement::panel_rect`
//! now delegates to. RED until `anchored_rect` exists in `src-tauri/src/island_panel/placement.rs`.
//! `island_panel_placement.rs` must stay green unchanged (panel_rect keeps its signature and results).
//!
//! # Seam the production code must provide (pinned here)
//!
//! In `src-tauri/src/island_panel/placement.rs` (still `std` only):
//! ```text
//! pub fn anchored_rect(
//!     top_bar: PxRect, work_area: PxRect,
//!     anchor_left_logical: f64, anchor_width_logical: f64, scale: f64,
//!     width_logical: f64, height_logical: f64, margin_logical: f64,
//! ) -> PxRect
//! ```
//! Same rules as `panel_rect` with the three sizes as parameters: `margin = round(margin_logical * scale)`,
//! `width = min(round(width_logical * scale), work_width - 2 * margin)` (>= 1), `height = round(height_logical * scale)`
//! (>= 1), centred on the anchor midpoint, clamped to `[work.left + margin, work.right - width - margin]`, `top =
//! top_bar.bottom + margin`. `panel_rect(...)` == `anchored_rect(..., PANEL_WIDTH_LOGICAL, PANEL_HEIGHT_LOGICAL,
//! PANEL_MARGIN_LOGICAL)`. The network card window passes `316.0 x 360.0` with margin `2.0`
//! (`shell_windows::NETWORK_CARD_WIDTH_LOGICAL` / `NETWORK_CARD_HEIGHT_LOGICAL`; the 2 px margin is the card's own constant
//! `NETWORK_CARD_MARGIN_LOGICAL` in `network_card.rs`, asserted in `network_card_wiring.rs`).
#![allow(dead_code)]

#[path = "../src/island_panel/placement.rs"]
mod placement;

use placement::{anchored_rect, panel_rect, PxRect, PANEL_HEIGHT_LOGICAL, PANEL_MARGIN_LOGICAL, PANEL_WIDTH_LOGICAL};

const CARD_W: f64 = 316.0;
const CARD_H: f64 = 360.0;
const CARD_MARGIN: f64 = 2.0;
const SCALES: [f64; 4] = [1.0, 1.25, 1.5, 2.0];

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
    PxRect { left, top, right, bottom }
}

fn px(logical: f64, scale: f64) -> i32 {
    (logical * scale).round() as i32
}

fn card(top_bar: PxRect, work: PxRect, left: f64, width: f64, scale: f64) -> PxRect {
    anchored_rect(top_bar, work, left, width, scale, CARD_W, CARD_H, CARD_MARGIN)
}

/// A 1920x1080 logical monitor at `origin_x`; the top bar is 23.4 logical px tall (the real shell value), work area = monitor.
fn monitor(origin_x: i32, scale: f64) -> (PxRect, PxRect) {
    let width = px(1920.0, scale);
    let height = px(1080.0, scale);
    let bar_h = px(23.4, scale);
    (rect(origin_x, 0, origin_x + width, bar_h), rect(origin_x, 0, origin_x + width, height))
}

#[test]
fn anchored_rect_with_the_island_constants_equals_panel_rect_everywhere() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        for (left, width) in [(0.0, 20.0), (900.0, 120.0), (1850.0, 30.0), (-50.0, 10.0), (5000.0, 10.0), (f64::NAN, 5.0)] {
            assert_eq!(
                anchored_rect(bar, work, left, width, scale, PANEL_WIDTH_LOGICAL, PANEL_HEIGHT_LOGICAL, PANEL_MARGIN_LOGICAL),
                panel_rect(bar, work, left, width, scale),
                "scale {scale} anchor {left}/{width}"
            );
        }
    }
}

#[test]
fn the_card_is_centred_on_the_readout_and_sits_one_margin_below_the_bar() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        let r = card(bar, work, 1500.0, 18.0, scale);
        assert_eq!(r.top, bar.bottom + px(CARD_MARGIN, scale), "scale {scale}");
        assert_eq!(r.right - r.left, px(CARD_W, scale));
        assert_eq!(r.bottom - r.top, px(CARD_H, scale));
        let mid = px(1500.0 + 9.0, scale);
        assert_eq!(r.left, mid - px(CARD_W, scale) / 2, "centred on the readout midpoint");
    }
}

#[test]
fn the_card_never_overlaps_the_bar_and_never_leaves_the_work_area_horizontally() {
    for scale in SCALES {
        let (bar, work) = monitor(0, scale);
        for (left, width) in [(0.0, 18.0), (4.0, 18.0), (1900.0, 18.0), (1919.0, 1.0), (-300.0, 10.0), (99_999.0, 10.0)] {
            let r = card(bar, work, left, width, scale);
            assert!(r.top >= bar.bottom, "below the bar: {r:?}");
            assert!(r.left >= work.left && r.right <= work.right, "{r:?} inside {work:?} (anchor {left})");
            assert_eq!(r.right - r.left, px(CARD_W, scale));
        }
    }
}

#[test]
fn near_the_right_edge_the_card_is_clamped_with_the_margin() {
    let scale = 1.0;
    let (bar, work) = monitor(0, scale);
    let r = card(bar, work, 1900.0, 18.0, scale);
    assert_eq!(r.right, work.right - px(CARD_MARGIN, scale));
    let l = card(bar, work, 0.0, 18.0, scale);
    assert_eq!(l.left, work.left + px(CARD_MARGIN, scale));
}

#[test]
fn a_secondary_monitor_with_a_negative_origin_keeps_the_card_on_that_monitor() {
    let scale = 1.5;
    let (bar, work) = monitor(-px(1920.0, scale), scale);
    let r = card(bar, work, 1700.0, 18.0, scale);
    assert!(r.left >= work.left && r.right <= work.right, "{r:?}");
    assert_eq!(r.top, bar.bottom + px(CARD_MARGIN, scale));
}

#[test]
fn a_work_area_narrower_than_the_card_shrinks_the_card_instead_of_overflowing() {
    let work = rect(0, 0, 200, 600);
    let bar = rect(0, 0, 200, 23);
    let r = anchored_rect(bar, work, 100.0, 10.0, 1.0, CARD_W, CARD_H, CARD_MARGIN);
    assert!(r.left >= work.left && r.right <= work.right, "{r:?}");
    assert!(r.right > r.left);
}

#[test]
fn degenerate_scale_and_non_finite_anchors_never_panic_and_stay_inside() {
    let (bar, work) = monitor(0, 1.0);
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let r = anchored_rect(bar, work, 500.0, 18.0, scale, CARD_W, CARD_H, CARD_MARGIN);
        assert!(r.right > r.left && r.bottom > r.top, "{scale}: {r:?}");
        assert!(r.left >= work.left && r.right <= work.right, "{scale}: {r:?}");
    }
    for left in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let r = card(bar, work, left, 18.0, 1.0);
        assert!(r.left >= work.left && r.right <= work.right, "{left}: {r:?}");
        assert!(r.top >= bar.bottom);
    }
}
