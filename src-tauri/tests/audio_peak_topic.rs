//! `audio-peak` feed topic wiring + privacy contract (RED until the topic and `src/audio_peak.rs` ship).
//!
//! Source-text level (the hub and sources are crate-private in a binary crate), like `system_status_topic.rs`.
//! Pure maths is in `audio_peak_policy.rs`; the per-window inventory is in `state_feed_acl.rs` (slice10).
//!
//! Contract (module layout): `src/audio_peak.rs` declares `mod policy;` (file `src/audio_peak/policy.rs`) and is
//! declared in `main.rs` as `mod audio_peak;`. It exports, for the hub:
//!   `pub fn snapshot() -> AudioPeakSnapshot` (stored value, no COM read), `pub fn poll_changed() -> bool`
//!   (one meter read, quantize, store, true only on change) and `pub fn reset()` (clear stored value + COM meter).
//!   `#[derive(Serialize, specta::Type)] #[serde(rename_all = "camelCase")] pub struct AudioPeakSnapshot { pub peak: f32 }`.
use std::fs;
use std::path::PathBuf;

fn read(relative: &str) -> String {
    fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(relative))
        .unwrap_or_else(|_| panic!("{relative} must exist"))
        .replace("\r\n", "\n")
}

fn fn_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found"));
    let open = start + source[start..].find('{').expect("fn body");
    let mut depth = 0usize;
    for (offset, ch) in source[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return source[start..open + offset + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unterminated `{signature}`");
}

fn code_only(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_state_topic_enum_has_audio_peak_with_a_small_frame_cap() {
    let state = read("src/state_feed/mod.rs");
    assert!(
        state.contains("AudioPeak,"),
        "StateTopic needs an AudioPeak variant"
    );
    let all_start = state
        .find("pub const ALL: [StateTopic;")
        .expect("StateTopic::ALL");
    let all_end = all_start + state[all_start..].find("];").expect("end of ALL");
    assert!(
        state[all_start..all_end].contains("StateTopic::AudioPeak"),
        "StateTopic::ALL must list AudioPeak"
    );
    let name = fn_body(&state, "pub const fn name(self)");
    assert!(
        name.contains("StateTopic::AudioPeak => \"audio-peak\""),
        "wire name must be kebab-case `audio-peak`"
    );
    let cap = fn_body(&state, "const fn max_frame_bytes(self)");
    let arm = cap
        .lines()
        .find(|line| line.contains("StateTopic::AudioPeak") && line.contains("=>"))
        .unwrap_or_else(|| {
            panic!("max_frame_bytes needs its own `StateTopic::AudioPeak => N` arm")
        });
    let value = arm
        .split("=>")
        .nth(1)
        .unwrap()
        .trim()
        .trim_end_matches(',')
        .trim();
    let bytes: usize = match value.split_once('*') {
        Some((n, unit)) => {
            n.trim().parse::<usize>().expect("number") * unit.trim().parse::<usize>().expect("unit")
        }
        None => value.parse().expect("literal byte cap"),
    };
    assert!(
        (64..=4096).contains(&bytes),
        "a one-float frame needs a small cap (64..=4096 bytes), got {bytes}"
    );
}

#[test]
fn the_inventory_row_authorises_exactly_the_island_panel_and_the_top_bar() {
    let topics = read("src/state_feed/topics.rs");
    assert!(
        topics.contains("(\"audio-peak\", &[\"island-panel\", \"top-bar\"])"),
        "inventory entry must authorise exactly the island panel (D1 live waveform) and the top bar"
    );
}

#[test]
fn sources_poll_at_thirty_hertz_and_never_read_the_meter_in_snapshot() {
    let sources = read("src/state_feed/sources.rs");
    let interval = fn_body(&sources, "pub(super) fn poll_interval(");
    let arm = interval
        .lines()
        .find(|line| line.contains("StateTopic::AudioPeak"))
        .unwrap_or_else(|| panic!("poll_interval needs a StateTopic::AudioPeak arm"));
    assert!(
        arm.contains("Some("),
        "AudioPeak must have a poll interval: {arm}"
    );
    assert!(
        arm.contains("33")
            || arm.contains("POLL_INTERVAL_MS")
            || sources.contains("from_millis(33)"),
        "AudioPeak poll interval must be 33 ms: {arm}"
    );
    let poll = fn_body(&sources, "pub(super) fn poll(topic: StateTopic)");
    assert!(
        poll.contains("StateTopic::AudioPeak") && poll.contains("audio_peak::poll_changed"),
        "poll must delegate AudioPeak to audio_peak::poll_changed"
    );
    assert!(
        sources.contains("crate::audio_peak::snapshot()"),
        "snapshot must come from audio_peak::snapshot (the stored value)"
    );
    let demand = fn_body(&sources, "pub(super) fn demand_changed(");
    assert!(
        demand.contains("StateTopic::AudioPeak") && demand.contains("audio_peak::reset"),
        "losing the last subscriber must reset the stored value and release the meter"
    );
}

#[test]
fn the_module_is_wired_and_the_payload_is_a_camel_case_specta_type() {
    let main = read("src/main.rs");
    assert!(
        main.contains("mod audio_peak;"),
        "main.rs must declare `mod audio_peak;`"
    );
    let module = read("src/audio_peak.rs");
    assert!(
        module.contains("mod policy;"),
        "audio_peak.rs must split the pure part into `mod policy;`"
    );
    let compact: String = module.chars().filter(|c| !c.is_whitespace()).collect();
    assert!(
        compact
            .contains("#[serde(rename_all=\"camelCase\")]pubstructAudioPeakSnapshot{pubpeak:f32,}")
            || compact.contains(
                "#[serde(rename_all=\"camelCase\")]pubstructAudioPeakSnapshot{pubpeak:f32}"
            ),
        "AudioPeakSnapshot {{ pub peak: f32 }} must be camelCase"
    );
    assert!(
        compact.contains("specta::Type"),
        "AudioPeakSnapshot must derive specta::Type"
    );
    for name in ["pubfnsnapshot(", "pubfnpoll_changed(", "pubfnreset("] {
        assert!(compact.contains(name), "audio_peak.rs must export `{name}`");
    }
}

#[test]
fn the_meter_never_logs_device_names_never_persists_and_never_captures_audio() {
    let module = code_only(&read("src/audio_peak.rs"));
    let policy = code_only(&read("src/audio_peak/policy.rs"));
    for (file, text) in [("audio_peak.rs", &module), ("policy.rs", &policy)] {
        for banned in [
            "println!",
            "eprintln!",
            "dbg!",
            "log::",
            "tracing::",
            "info!(",
            "warn!(",
            "error!(",
            "debug!(",
            "trace!(",
            "FriendlyName",
            "GetId",
            "PKEY_Device",
            "OpenPropertyStore",
            "std::fs",
            "File::",
            "write(",
            "fs::write",
            "save_",
            "persist",
            "IAudioClient",
            "IAudioCaptureClient",
            "AUDCLNT_STREAMFLAGS_LOOPBACK",
            "GetBuffer",
        ] {
            assert!(!text.contains(banned), "{file} must not use `{banned}`");
        }
    }
    assert!(
        module.contains("IAudioMeterInformation") || !cfg!(windows),
        "the Windows source must read the peak meter (not capture)"
    );
    assert!(
        policy.contains("pub fn quantize"),
        "pure policy must define quantize"
    );
}

#[test]
fn the_policy_module_is_std_only() {
    let policy = code_only(&read("src/audio_peak/policy.rs"));
    for banned in [
        "use windows",
        "use tauri",
        "use serde",
        "windows::",
        "tauri::",
        "std::thread",
        "spawn",
    ] {
        assert!(
            !policy.contains(banned),
            "policy.rs must stay pure: `{banned}`"
        );
    }
}

#[test]
fn poll_changed_settles_races_the_reset_generation_and_rate_limits_resolving() {
    let module = code_only(&read("src/audio_peak.rs"));
    let poll = fn_body(&module, "pub fn poll_changed()");
    assert!(
        poll.contains("should_notify"),
        "poll_changed must notify through policy::should_notify (settle repeats)"
    );
    assert!(
        poll.matches("GENERATION").count() >= 2,
        "poll_changed must compare GENERATION before and after the read and skip the store when reset raced it"
    );
    let read_peak = fn_body(
        &module,
        "pub(super) fn read_peak(generation: u64) -> f32 {
        STATE",
    );
    assert!(
        !read_peak.contains("meter.is_none() ||") && !read_peak.contains("meter.is_none()||"),
        "an absent meter must not re-resolve on every poll; retries stay rate limited by ENDPOINT_REFRESH_MS"
    );
    assert!(
        read_peak.contains("ENDPOINT_REFRESH_MS"),
        "resolve retry must be rate limited by ENDPOINT_REFRESH_MS"
    );
}
