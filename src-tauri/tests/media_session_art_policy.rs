//! D1: the pure art cache policy and the bare-exe rule (`src-tauri/src/media_session/art_policy.rs`, std only).
//! The clock is injected and the reader is a closure, so every decision is tested without WinRT or sleeping.
#![allow(dead_code)]
#[path = "../src/media_session/art_policy.rs"]
mod art_policy;

use art_policy::{is_bare_exe_name, ArtCache, ART_RETRY, MAX_ART_ATTEMPTS};
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Runs `resolve` with a reader that counts its calls and yields `result`.
fn step(
    cache: &mut ArtCache<&'static str>,
    key: u64,
    now: Instant,
    result: Option<&'static str>,
) -> (Option<&'static str>, u32) {
    let calls = Cell::new(0);
    let got = cache
        .resolve(key, now, || {
            calls.set(calls.get() + 1);
            result
        })
        .map(|entry| *entry);
    (got, calls.get())
}

#[test]
fn constants_are_the_decided_policy() {
    assert_eq!(ART_RETRY, Duration::from_secs(2));
    assert_eq!(MAX_ART_ATTEMPTS, 3);
}

#[test]
fn a_successful_first_read_is_stored_and_arms_no_retry() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    assert_eq!(step(&mut cache, 1, t0, Some("art")), (Some("art"), 1));
    assert!(cache.has_entry());
    assert_eq!(cache.retry_in(t0), None);
    assert_eq!(cache.attempts(), 0);
}

#[test]
fn a_cached_entry_is_not_read_again_for_the_same_key() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, Some("art"));
    for i in 1..5 {
        let (got, calls) = step(&mut cache, 1, t0 + Duration::from_secs(i), Some("other"));
        assert_eq!(
            (got, calls),
            (Some("art"), 0),
            "PlaybackInfoChanged must not re-decode"
        );
    }
}

#[test]
fn a_key_change_resets_the_entry_attempts_and_retry() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, Some("one"));
    assert_eq!(step(&mut cache, 2, t0, Some("two")), (Some("two"), 1));
    let mut failing = ArtCache::new();
    step(&mut failing, 1, t0, None);
    assert!(failing.retry_in(t0).is_some());
    assert_eq!(
        step(&mut failing, 2, t0, Some("fresh")),
        (Some("fresh"), 1),
        "new track reads at once, no throttle"
    );
    assert_eq!(failing.attempts(), 0);
    assert_eq!(failing.retry_in(t0), None);
}

#[test]
fn a_failed_read_counts_an_attempt_and_arms_a_retry_one_window_later() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    assert_eq!(step(&mut cache, 1, t0, None), (None, 1));
    assert!(!cache.has_entry());
    assert_eq!(cache.attempts(), 1);
    assert_eq!(cache.retry_in(t0), Some(ART_RETRY));
    assert_eq!(
        cache.retry_in(t0 + Duration::from_millis(500)),
        Some(ART_RETRY - Duration::from_millis(500))
    );
}

#[test]
fn a_call_inside_the_window_does_not_read_and_keeps_the_retry_at_last_failure_plus_window() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, None);
    let soon = t0 + Duration::from_millis(700);
    assert_eq!(step(&mut cache, 1, soon, Some("art")), (None, 0));
    assert_eq!(cache.attempts(), 1, "a throttled call is not an attempt");
    assert_eq!(
        cache.retry_in(soon),
        Some(ART_RETRY - Duration::from_millis(700)),
        "re-armed for last_failed + window, not now + window"
    );
    cache.disarm();
    assert_eq!(cache.retry_in(soon), None);
    assert_eq!(step(&mut cache, 1, soon, Some("art")), (None, 0));
    assert_eq!(
        cache.retry_in(soon),
        Some(ART_RETRY - Duration::from_millis(700)),
        "a refresh that reaches resolve re-arms after disarm"
    );
}

#[test]
fn a_retry_after_the_window_reads_and_a_late_thumbnail_is_kept() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, None);
    assert_eq!(
        step(&mut cache, 1, t0 + ART_RETRY, Some("late")),
        (Some("late"), 1)
    );
    assert!(cache.has_entry());
    assert_eq!(
        cache.retry_in(t0 + ART_RETRY),
        None,
        "success clears the armed retry"
    );
}

#[test]
fn success_after_failures_clears_the_retry_and_stops_reading() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, None);
    step(&mut cache, 1, t0 + ART_RETRY, None);
    assert!(cache.retry_in(t0 + ART_RETRY).is_some());
    assert_eq!(
        step(&mut cache, 1, t0 + ART_RETRY * 2, Some("art")),
        (Some("art"), 1)
    );
    assert_eq!(cache.retry_in(t0 + ART_RETRY * 2), None);
    assert_eq!(
        step(&mut cache, 1, t0 + ART_RETRY * 9, Some("x")),
        (Some("art"), 0)
    );
}

#[test]
fn reads_stop_after_the_attempt_cap_and_no_retry_remains() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    for n in 0..MAX_ART_ATTEMPTS {
        let now = t0 + ART_RETRY * n;
        assert_eq!(
            step(&mut cache, 1, now, None),
            (None, 1),
            "attempt {}",
            n + 1
        );
    }
    assert_eq!(cache.attempts(), MAX_ART_ATTEMPTS);
    let after = t0 + ART_RETRY * 10;
    assert_eq!(cache.retry_in(after), None, "the last failure arms nothing");
    assert_eq!(
        step(&mut cache, 1, after, Some("art")),
        (None, 0),
        "no fourth read, even if one would now succeed"
    );
    assert_eq!(cache.retry_in(after), None);
    assert_eq!(
        step(&mut cache, 2, after, Some("next")),
        (Some("next"), 1),
        "the cap is per track"
    );
}

#[test]
fn retry_in_is_zero_once_due_and_none_when_nothing_is_armed() {
    let t0 = Instant::now();
    let mut cache: ArtCache<&'static str> = ArtCache::new();
    assert_eq!(cache.retry_in(t0), None);
    step(&mut cache, 1, t0, None);
    assert_eq!(cache.retry_in(t0 + ART_RETRY), Some(Duration::ZERO));
    assert_eq!(cache.retry_in(t0 + ART_RETRY * 5), Some(Duration::ZERO));
}

#[test]
fn disarm_clears_the_retry_without_touching_the_cache() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, None);
    cache.disarm();
    assert_eq!(cache.retry_in(t0), None);
    assert_eq!(cache.attempts(), 1);
    let mut stored = ArtCache::new();
    step(&mut stored, 1, t0, Some("art"));
    stored.disarm();
    assert!(stored.has_entry());
}

#[test]
fn reset_forgets_the_track_so_the_same_key_reads_again() {
    let t0 = Instant::now();
    let mut cache = ArtCache::new();
    step(&mut cache, 1, t0, Some("art"));
    cache.reset();
    assert!(!cache.has_entry());
    assert_eq!(step(&mut cache, 1, t0, Some("again")), (Some("again"), 1));
}

#[test]
fn bare_exe_names_are_accepted_case_insensitively() {
    for id in [
        "chrome.exe",
        "CHROME.EXE",
        "Brave.Exe",
        "a.exe",
        "my app.exe",
        "vlc.exe",
    ] {
        assert!(is_bare_exe_name(id), "{id}");
    }
}

#[test]
fn everything_else_is_rejected() {
    for id in [
        "",
        ".exe",
        "exe",
        "chrome",
        "chrome.exe.lnk",
        "chrome.exe ",
        "C:\\Apps\\chrome.exe",
        "dir/chrome.exe",
        "\\chrome.exe",
        "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic.exe",
        "pkg!app.exe",
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\chrome.exe",
        "{guid}chrome.exe",
        "c:chrome.exe",
        "chrome}.exe",
    ] {
        assert!(!is_bare_exe_name(id), "`{id}` must be rejected");
    }
}

#[test]
fn non_ascii_text_never_panics_and_is_judged_by_its_ending() {
    for id in [
        "é.exe",
        "音楽.exe",
        "\u{1F3B5}.exe",
        "\u{1F3B5}",
        "ab\u{1F3B5}",
        "x\u{e9}exe",
        "日本語",
        "\u{e9}e",
        "ñ",
        "a\u{1F3B5}exe",
    ] {
        let _ = is_bare_exe_name(id);
    }
    assert!(is_bare_exe_name("é.exe"));
    assert!(is_bare_exe_name("\u{1F3B5}.exe"));
    assert!(!is_bare_exe_name("x\u{e9}exe"));
    assert!(!is_bare_exe_name("\u{1F3B5}"));
}
