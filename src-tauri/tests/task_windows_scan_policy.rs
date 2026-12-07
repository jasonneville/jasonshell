//! S1: scan churn. Native WinEvent scans emit only on a snapshot diff; NAMECHANGE-only bursts get a
//! 150 ms trailing debounce (30 ms for everything else); the WM_GETICON result is cached per
//! (hwnd, pid) and refreshed on NAMECHANGE for that hwnd or after 10 s.
//!
//! RED until the std-only module `src/task_windows/scan_policy.rs` exists (`windows.rs` and
//! `native_hooks.rs` consume it; `icons.rs` routes `WM_GETICON` through `WmGetIconCache`):
//!
//! ```ignore
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum RefreshKind { Native, Manual, PostActivation, FirstSubscriber, Heartbeat }
//! /// Whether the scan must emit even when the snapshot is unchanged.
//! /// Native => false; Heartbeat => false (existing 1 s max-age rule stays in `heartbeat_must_emit`);
//! /// Manual / PostActivation / FirstSubscriber => true.
//! pub fn force_emit(kind: RefreshKind) -> bool;
//!
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum NativeEvent { Create, Destroy, Foreground, Minimize, NameChange }
//! pub const NATIVE_COALESCE_MS: u64 = 30;
//! pub const NAMECHANGE_DEBOUNCE_MS: u64 = 150;
//! /// Trailing debounce for a burst of native events. NAMECHANGE-only (non-empty) => 150 ms.
//! /// Any non-NAMECHANGE event in the burst, or an empty burst => 30 ms.
//! pub fn native_burst_delay(burst: &[NativeEvent]) -> std::time::Duration;
//!
//! pub const WM_GETICON_REFRESH: std::time::Duration = Duration::from_secs(10);
//! /// Caches the resolved WM_GETICON identity per (hwnd, pid).
//! pub struct WmGetIconCache<T: Clone> { .. }
//! impl<T: Clone> WmGetIconCache<T> {
//!     pub fn new() -> Self;
//!     /// Miss/expired/pid-changed => `resolve()` runs once and the value is stored with `now`.
//!     pub fn get_or_resolve(&mut self, hwnd: isize, pid: u32, now: Instant, resolve: impl FnOnce() -> T) -> T;
//!     /// NAMECHANGE for this hwnd only.
//!     pub fn invalidate_hwnd(&mut self, hwnd: isize);
//!     pub fn len(&self) -> usize;
//!     pub fn retain_hwnds(&mut self, live: &std::collections::HashSet<isize>); // prune closed windows
//! }
//! ```
#[path = "../src/task_windows/scan_policy.rs"]
mod scan_policy;

use scan_policy::*;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[test]
fn native_scans_emit_only_on_diff() {
    assert!(!force_emit(RefreshKind::Native));
}

#[test]
fn manual_post_activation_and_first_subscriber_scans_force_emit() {
    for kind in [
        RefreshKind::Manual,
        RefreshKind::PostActivation,
        RefreshKind::FirstSubscriber,
    ] {
        assert!(force_emit(kind), "{kind:?}");
    }
}

#[test]
fn heartbeat_does_not_force_emit() {
    assert!(!force_emit(RefreshKind::Heartbeat));
}

#[test]
fn debounce_constants() {
    assert_eq!(NATIVE_COALESCE_MS, 30);
    assert_eq!(NAMECHANGE_DEBOUNCE_MS, 150);
}

#[test]
fn namechange_only_burst_uses_the_150ms_debounce() {
    assert_eq!(
        native_burst_delay(&[NativeEvent::NameChange]),
        Duration::from_millis(150)
    );
    assert_eq!(
        native_burst_delay(&[NativeEvent::NameChange; 5]),
        Duration::from_millis(150)
    );
}

#[test]
fn any_other_event_keeps_the_30ms_coalesce() {
    for other in [
        NativeEvent::Create,
        NativeEvent::Destroy,
        NativeEvent::Foreground,
        NativeEvent::Minimize,
    ] {
        assert_eq!(
            native_burst_delay(&[other]),
            Duration::from_millis(30),
            "{other:?}"
        );
        assert_eq!(
            native_burst_delay(&[NativeEvent::NameChange, other, NativeEvent::NameChange]),
            Duration::from_millis(30),
            "a mixed burst must not be delayed: {other:?}"
        );
    }
}

#[test]
fn empty_burst_uses_the_default_coalesce() {
    assert_eq!(native_burst_delay(&[]), Duration::from_millis(30));
}

#[test]
fn icon_cache_resolves_once_per_hwnd_pid_within_ten_seconds() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    let mut calls = 0;
    for step in [0u64, 1, 5, 9_999] {
        let got = cache.get_or_resolve(10, 4, t0 + Duration::from_millis(step), || {
            calls += 1;
            77
        });
        assert_eq!(got, 77);
    }
    assert_eq!(calls, 1);
}

#[test]
fn icon_cache_refreshes_at_ten_seconds() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    cache.get_or_resolve(10, 4, t0, || 1);
    assert_eq!(WM_GETICON_REFRESH, Duration::from_secs(10));
    let got = cache.get_or_resolve(10, 4, t0 + Duration::from_secs(10), || 2);
    assert_eq!(got, 2, "expired entry resolves again");
    let again = cache.get_or_resolve(10, 4, t0 + Duration::from_secs(11), || 3);
    assert_eq!(again, 2, "refreshed entry is cached from the refresh time");
}

#[test]
fn namechange_invalidates_only_that_hwnd() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    cache.get_or_resolve(1, 9, t0, || 10);
    cache.get_or_resolve(2, 9, t0, || 20);
    cache.invalidate_hwnd(1);
    assert_eq!(cache.get_or_resolve(1, 9, t0, || 11), 11);
    assert_eq!(cache.get_or_resolve(2, 9, t0, || 21), 20);
}

#[test]
fn pid_reuse_for_the_same_hwnd_is_a_miss() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    cache.get_or_resolve(1, 100, t0, || 1);
    assert_eq!(cache.get_or_resolve(1, 200, t0, || 2), 2);
}

#[test]
fn closed_windows_are_pruned() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    for hwnd in 1..=3 {
        cache.get_or_resolve(hwnd, 1, t0, || 0);
    }
    cache.retain_hwnds(&HashSet::from([2]));
    assert_eq!(cache.len(), 1);
}

#[test]
fn get_fresh_misses_then_hits_after_insert() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    let generation = cache.get_fresh(1, 100, t0).expect_err("empty cache misses");
    cache.insert(1, 100, t0, 7, generation);
    assert_eq!(cache.get_fresh(1, 100, t0), Ok(7));
    assert_eq!(
        cache.get_fresh(1, 100, t0 + Duration::from_secs(10)).ok(),
        None,
        "expired at the refresh boundary"
    );
    assert!(cache.get_fresh(1, 200, t0).is_err(), "pid change misses");
}

#[test]
fn invalidate_between_miss_and_insert_drops_the_insert() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    let generation = cache.get_fresh(1, 100, t0).expect_err("miss");
    cache.invalidate_hwnd(1);
    cache.insert(1, 100, t0, 7, generation);
    assert!(cache.get_fresh(1, 100, t0).is_err());
    assert_eq!(cache.len(), 0);
    let generation = cache.get_fresh(1, 100, t0).expect_err("miss again");
    cache.insert(1, 100, t0, 8, generation);
    assert_eq!(cache.get_fresh(1, 100, t0), Ok(8));
}

#[test]
fn invalidate_of_another_hwnd_does_not_drop_the_insert() {
    let mut cache = WmGetIconCache::<u32>::new();
    let t0 = Instant::now();
    let generation = cache.get_fresh(1, 100, t0).expect_err("miss");
    cache.invalidate_hwnd(2);
    cache.insert(1, 100, t0, 7, generation);
    assert_eq!(cache.get_fresh(1, 100, t0), Ok(7));
}

#[test]
fn retain_hwnds_prunes_generations() {
    let mut cache = WmGetIconCache::<u32>::new();
    for hwnd in 1..=3 {
        cache.invalidate_hwnd(hwnd);
    }
    assert_eq!(cache.tracked_generations(), 3);
    cache.retain_hwnds(&HashSet::from([2]));
    assert_eq!(cache.tracked_generations(), 1);
}
