//! `audio-peak` pure policy contract (RED until `src/audio_peak/policy.rs` exists).
//!
//! Settle contract (a constant level must keep scrolling the pill's bars until its history is flat):
//!   * `pub const SETTLE_POLLS: u32 = 12;` (> the 9 max pill bars)
//!   * `pub fn should_notify(prev: Option<f32>, next: f32, repeats: u32) -> bool` = `changed(prev, next) || repeats < SETTLE_POLLS`,
//!     `repeats` = consecutive prior polls equal to the current quantized value (0 right after a change).
//!
//! Contract: `src-tauri/src/audio_peak/policy.rs` is `std` only (no `windows`, no `tauri`, no `serde`) and exports
//!   * `pub const POLL_INTERVAL_MS: u64 = 33;`        (~30 Hz hub poll)
//!   * `pub const ENDPOINT_REFRESH_MS: u64 = 2000;`   (re-resolve the default render endpoint at most this often)
//!   * `pub const QUANTUM: f32 = 0.01;`
//!   * `pub fn sanitize(raw: f32) -> f32`  NaN, infinities-below-zero and negatives -> 0.0; above 1 (incl. +inf) -> 1.0
//!   * `pub fn quantize(raw: f32) -> f32`  `sanitize` then round to the nearest 0.01 (result stays in 0.0..=1.0)
//!   * `pub fn changed(prev: Option<f32>, next: f32) -> bool`  true when there is no previous value, else true only when
//!     the two quantized values differ by at least one quantum (callers pass already quantized values).
#[path = "../src/audio_peak/policy.rs"]
mod policy;

use policy::{
    changed, quantize, sanitize, should_notify, ENDPOINT_REFRESH_MS, POLL_INTERVAL_MS, QUANTUM,
    SETTLE_POLLS,
};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn cadence_is_about_thirty_hertz_and_endpoint_refresh_is_two_seconds() {
    assert_eq!(POLL_INTERVAL_MS, 33);
    assert_eq!(ENDPOINT_REFRESH_MS, 2000);
    assert!(close(QUANTUM, 0.01));
}

#[test]
fn sanitize_clamps_nan_negative_and_overshoot() {
    assert_eq!(sanitize(f32::NAN), 0.0);
    assert_eq!(sanitize(-0.5), 0.0);
    assert_eq!(sanitize(-0.0), 0.0);
    assert_eq!(sanitize(f32::NEG_INFINITY), 0.0);
    assert_eq!(sanitize(1.5), 1.0);
    assert_eq!(sanitize(f32::INFINITY), 1.0);
    assert!(close(sanitize(0.25), 0.25));
    assert_eq!(sanitize(0.0), 0.0);
    assert_eq!(sanitize(1.0), 1.0);
}

#[test]
fn quantize_rounds_to_hundredths_and_stays_in_range() {
    assert!(close(quantize(0.0), 0.0));
    assert!(close(quantize(1.0), 1.0));
    assert!(close(quantize(0.004), 0.0));
    assert!(close(quantize(0.006), 0.01));
    assert!(close(quantize(0.374), 0.37));
    assert!(close(quantize(0.376), 0.38));
    assert!(close(quantize(0.999), 1.0));
    assert!(close(quantize(7.0), 1.0));
    assert!(close(quantize(-3.0), 0.0));
    assert!(close(quantize(f32::NAN), 0.0));
}

#[test]
fn quantize_is_idempotent_and_monotonic() {
    let mut last = 0.0_f32;
    for step in 0..=1000 {
        let raw = step as f32 / 1000.0;
        let q = quantize(raw);
        assert!((0.0..=1.0).contains(&q), "{raw} -> {q}");
        assert!(q >= last, "monotonic at {raw}");
        assert!(close(quantize(q), q), "idempotent at {raw}");
        last = q;
    }
}

#[test]
fn changed_is_true_without_a_baseline_and_only_on_a_real_step() {
    assert!(changed(None, 0.0));
    assert!(changed(None, 0.5));
    assert!(!changed(Some(0.0), 0.0));
    assert!(!changed(Some(0.37), 0.37));
    assert!(changed(Some(0.37), 0.38));
    assert!(changed(Some(0.38), 0.37));
    assert!(changed(Some(0.0), 1.0));
    assert!(changed(Some(1.0), 0.0));
}

#[test]
fn jitter_below_one_quantum_never_notifies_after_quantizing() {
    // A steady 0.3702..0.3749 reading quantizes to one value: no frame spam.
    let baseline = quantize(0.3702);
    for raw in [0.3702_f32, 0.3711, 0.3733, 0.3749] {
        assert!(!changed(Some(baseline), quantize(raw)), "{raw}");
    }
    // Silence jitter (denormal-ish noise) stays silent.
    assert!(!changed(Some(quantize(0.0)), quantize(0.003)));
}

#[test]
fn settle_polls_outlast_the_widest_waveform() {
    const {
        assert!(
            SETTLE_POLLS > 9,
            "must exceed the max bar count so a flat level fills the history"
        )
    };
    assert_eq!(SETTLE_POLLS, 12);
}

#[test]
fn should_notify_is_true_on_any_change_regardless_of_repeats() {
    for repeats in [
        0,
        1,
        SETTLE_POLLS - 1,
        SETTLE_POLLS,
        SETTLE_POLLS + 100,
        u32::MAX,
    ] {
        assert!(should_notify(Some(0.0), 0.5, repeats), "repeats {repeats}");
        assert!(should_notify(Some(0.5), 0.0, repeats), "repeats {repeats}");
    }
}

#[test]
fn should_notify_keeps_repeating_equal_values_until_settled() {
    for repeats in 0..SETTLE_POLLS {
        assert!(
            should_notify(Some(0.0), 0.0, repeats),
            "silence, repeats {repeats}"
        );
        assert!(
            should_notify(Some(0.37), 0.37, repeats),
            "steady, repeats {repeats}"
        );
    }
}

#[test]
fn should_notify_stops_once_settled() {
    for repeats in [SETTLE_POLLS, SETTLE_POLLS + 1, 1000, u32::MAX] {
        assert!(!should_notify(Some(0.0), 0.0, repeats), "repeats {repeats}");
        assert!(
            !should_notify(Some(0.37), 0.37, repeats),
            "repeats {repeats}"
        );
    }
}

#[test]
fn should_notify_with_no_previous_value_is_always_true() {
    for repeats in [0, SETTLE_POLLS - 1, SETTLE_POLLS, u32::MAX] {
        assert!(should_notify(None, 0.0, repeats), "repeats {repeats}");
    }
}
