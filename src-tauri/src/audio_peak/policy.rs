//! Pure maths of the `audio-peak` feed: cadence, sanitising and quantising the raw meter value. `std` only.

/// Hub poll cadence (~30 Hz) while a window holds the topic.
pub const POLL_INTERVAL_MS: u64 = 33;

/// The default render endpoint is re-resolved at most this often (and after any read failure).
pub const ENDPOINT_REFRESH_MS: u64 = 2000;

/// Step of the quantised peak; smaller jitter never produces a frame.
pub const QUANTUM: f32 = 0.01;

/// After a change the topic keeps notifying for this many equal polls (more than the 9 waveform bars), so a steady
/// level or silence scrolls fully into the renderer's history and then goes quiet.
pub const SETTLE_POLLS: u32 = 12;

/// Clamps a raw meter value into `0.0..=1.0`; NaN and negatives become 0, overshoot becomes 1.
pub fn sanitize(raw: f32) -> f32 {
    if raw.is_nan() || raw <= 0.0 {
        0.0
    } else if raw >= 1.0 {
        1.0
    } else {
        raw
    }
}

/// `sanitize`, then rounded to the nearest [`QUANTUM`].
pub fn quantize(raw: f32) -> f32 {
    let steps = (sanitize(raw) / QUANTUM).round();
    (steps * QUANTUM).clamp(0.0, 1.0)
}

/// True when there is no previous value or the values differ by at least one quantum.
pub fn changed(prev: Option<f32>, next: f32) -> bool {
    match prev {
        None => true,
        Some(prev) => (prev - next).abs() >= QUANTUM * 0.5,
    }
}

/// Whether a poll should notify: any change, or fewer than [`SETTLE_POLLS`] equal polls since the last change.
/// `repeats` counts the equal polls already reported since the change (0 right after it).
pub fn should_notify(prev: Option<f32>, next: f32, repeats: u32) -> bool {
    changed(prev, next) || repeats < SETTLE_POLLS
}
