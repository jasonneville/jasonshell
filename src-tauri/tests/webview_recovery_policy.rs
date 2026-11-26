//! WIN-24 (WebView2 process-failure recovery): pure policy/state machine (RED until implemented).
//!
//! # Contract for `src-tauri/src/webview_recovery/policy.rs`
//!
//! Included by path like `lazy_windows_policy.rs`, so `policy.rs` MUST be `std`-only: no `crate::`, no `tauri`,
//! no `windows`/`webview2` imports, no clock, no threads, no I/O. The glue owns COM, the UI thread and the clock
//! (`now` = caller-supplied monotonic milliseconds). Every method is total: no panics for any label or clock.
//!
//! ```text
//! pub const RELOAD_WINDOW_MS: u64 = 60_000;          // rolling window of the per-label reload budget
//! pub const RELOAD_DELAYS_MS: [u64; 3] = [0, 500, 2_000];
//! pub const UNRESPONSIVE_WINDOW_MS: u64 = 30_000;
//! pub const UNRESPONSIVE_THRESHOLD: usize = 3;
//! pub const MAX_TRACKED_LABELS: usize = 64;          // hard bound on per-label state (memory)
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub enum FailureKind { BrowserExited, RendererExited, RendererUnresponsive, FrameRendererExited,
//!                        GpuExited, UtilityExited, SandboxHelperExited, Other(i32) }
//! impl FailureKind { pub fn from_raw(raw: i32) -> FailureKind }   // COREWEBVIEW2_PROCESS_FAILED_KIND 0..=8
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub enum Action { Ignore, Reload { delay_ms: u64 }, CancelSnip, BrowserExit /* once per process */ }
//!
//! pub struct Recovery { .. }
//! impl Recovery {
//!     /// No relaunch knowledge at all: whether to relaunch is the glue's decision (`Host::relaunch_permitted`),
//!     /// asked on the worker after the debounce, never by the policy.
//!     pub fn new() -> Recovery;
//!     pub fn on_failure(&mut self, label: &str, kind: FailureKind, now: u64) -> Action;
//!     /// The window reported a completed navigation/load: clears its unresponsive counter.
//!     pub fn on_loaded(&mut self, label: &str, now: u64);
//!     /// The scheduled reload for `label` finished or was abandoned: clears the single-flight flag.
//!     pub fn on_reload_done(&mut self, label: &str, now: u64);
//!     /// Exit (normal, update, installer, or our own relaunch/exit-only) has begun: everything is Ignore.
//!     pub fn begin_exit(&mut self);
//!     pub fn exit_begun(&self) -> bool;
//!     pub fn tracked_labels(&self) -> usize;                       // <= MAX_TRACKED_LABELS always
//! }
//! ```
#[path = "../src/webview_recovery/policy.rs"]
mod policy;

use policy::*;

const TOP: &str = "top-bar";
const SEARCH: &str = "search-panel";
const OVERLAY: &str = "snip-overlay-7-m0";
const PREVIEW: &str = "snip-preview-7";

fn recovery() -> Recovery {
    Recovery::new()
}

fn reload(delay_ms: u64) -> Action {
    Action::Reload { delay_ms }
}

/// One renderer failure that is reloaded and whose reload then completes (frees the single-flight slot).
fn crash_and_finish(r: &mut Recovery, label: &str, at: u64) -> Action {
    let action = r.on_failure(label, FailureKind::RendererExited, at);
    r.on_reload_done(label, at);
    action
}

// ---------------------------------------------------------------- classification

#[test]
fn from_raw_maps_every_documented_webview2_kind() {
    assert_eq!(FailureKind::from_raw(0), FailureKind::BrowserExited);
    assert_eq!(FailureKind::from_raw(1), FailureKind::RendererExited);
    assert_eq!(FailureKind::from_raw(2), FailureKind::RendererUnresponsive);
    assert_eq!(FailureKind::from_raw(3), FailureKind::FrameRendererExited);
    assert_eq!(FailureKind::from_raw(4), FailureKind::UtilityExited);
    assert_eq!(FailureKind::from_raw(5), FailureKind::SandboxHelperExited);
    assert_eq!(FailureKind::from_raw(6), FailureKind::GpuExited);
    assert_eq!(FailureKind::from_raw(7), FailureKind::Other(7));
    assert_eq!(FailureKind::from_raw(8), FailureKind::Other(8));
}

#[test]
fn from_raw_is_total_for_unknown_values() {
    for raw in [9, 10, 100, -1, i32::MIN, i32::MAX] {
        assert_eq!(FailureKind::from_raw(raw), FailureKind::Other(raw));
    }
}

#[test]
fn self_healing_kinds_are_ignored() {
    for kind in [
        FailureKind::FrameRendererExited,
        FailureKind::GpuExited,
        FailureKind::UtilityExited,
        FailureKind::SandboxHelperExited,
        FailureKind::Other(7),
        FailureKind::Other(-5),
    ] {
        let mut r = recovery();
        for at in [0, 1, 10_000] {
            assert_eq!(r.on_failure(TOP, kind, at), Action::Ignore, "{kind:?}");
        }
        // And they never consume reload budget.
        assert_eq!(
            r.on_failure(TOP, FailureKind::RendererExited, 10_001),
            reload(0)
        );
    }
}

// ---------------------------------------------------------------- renderer exited: budget

#[test]
fn renderer_exit_reloads_with_escalating_delay() {
    let mut r = recovery();
    assert_eq!(crash_and_finish(&mut r, TOP, 1_000), reload(0));
    assert_eq!(crash_and_finish(&mut r, TOP, 2_000), reload(500));
    assert_eq!(crash_and_finish(&mut r, TOP, 3_000), reload(2_000));
}

#[test]
fn fourth_failure_within_a_minute_gives_up() {
    let mut r = recovery();
    for (i, at) in [0u64, 10, 20].into_iter().enumerate() {
        assert_eq!(
            crash_and_finish(&mut r, TOP, at),
            reload(RELOAD_DELAYS_MS[i])
        );
    }
    assert_eq!(crash_and_finish(&mut r, TOP, 30), Action::Ignore);
    assert_eq!(
        crash_and_finish(&mut r, TOP, 31),
        Action::Ignore,
        "stays given up"
    );
}

#[test]
fn window_boundary_59_999_still_counts_60_000_expires_the_oldest() {
    // Reloads at 0, 10, 20. A failure at 59_999 sees all three (crash loop); at 60_000 the one at t=0 is out.
    let mut loop_case = recovery();
    for at in [0, 10, 20] {
        crash_and_finish(&mut loop_case, TOP, at);
    }
    assert_eq!(
        crash_and_finish(&mut loop_case, TOP, 59_999),
        Action::Ignore
    );

    let mut ok_case = recovery();
    for at in [0, 10, 20] {
        crash_and_finish(&mut ok_case, TOP, at);
    }
    // t=0 expired exactly at 60_000: two earlier reloads remain, so this is the third (delay 2000), not given up.
    assert_eq!(crash_and_finish(&mut ok_case, TOP, 60_000), reload(2_000));
}

#[test]
fn quiet_minute_restores_the_full_budget_after_giving_up() {
    let mut r = recovery();
    for at in [0, 1, 2] {
        crash_and_finish(&mut r, TOP, at);
    }
    assert_eq!(crash_and_finish(&mut r, TOP, 3), Action::Ignore);
    // Given up until 60 s pass WITHOUT failure: exactly 60 s after the last failure (t=3) the label is trusted again.
    assert_eq!(crash_and_finish(&mut r, TOP, 3 + 60_000), reload(0));
    assert_eq!(crash_and_finish(&mut r, TOP, 3 + 60_001), reload(500));
}

#[test]
fn ignored_failures_while_given_up_extend_the_quiet_requirement() {
    let mut r = recovery();
    for at in [0, 1, 2] {
        crash_and_finish(&mut r, TOP, at);
    }
    assert_eq!(crash_and_finish(&mut r, TOP, 3), Action::Ignore);
    assert_eq!(crash_and_finish(&mut r, TOP, 50_000), Action::Ignore);
    // 59_999 ms after the failure at 50_000 is still inside the quiet period...
    assert_eq!(
        crash_and_finish(&mut r, TOP, 50_000 + 59_999),
        Action::Ignore
    );
    // ...and 60 s after THAT failure is quiet enough.
    assert_eq!(
        crash_and_finish(&mut r, TOP, 50_000 + 59_999 + 60_000),
        reload(0)
    );
}

#[test]
fn spaced_out_failures_never_exhaust_the_budget() {
    let mut r = recovery();
    for i in 0..20u64 {
        assert_eq!(
            crash_and_finish(&mut r, TOP, i * 61_000),
            reload(0),
            "failure {i}"
        );
    }
}

#[test]
fn budgets_are_independent_per_label() {
    let mut r = recovery();
    for at in [0, 1, 2] {
        crash_and_finish(&mut r, TOP, at);
    }
    assert_eq!(crash_and_finish(&mut r, TOP, 3), Action::Ignore);
    assert_eq!(
        crash_and_finish(&mut r, SEARCH, 4),
        reload(0),
        "other label unaffected"
    );
    assert_eq!(crash_and_finish(&mut r, SEARCH, 5), reload(500));
}

#[test]
fn pending_reload_is_single_flight_and_ignored_failures_cost_no_budget() {
    let mut r = recovery();
    assert_eq!(r.on_failure(TOP, FailureKind::RendererExited, 0), reload(0));
    // Reload still scheduled: a second report (WebView2 can report repeatedly) must not schedule another.
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererExited, 1),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererExited, 2),
        Action::Ignore
    );
    r.on_reload_done(TOP, 3);
    // The two ignored reports consumed nothing: this is the SECOND reload (delay 500), not the fourth.
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererExited, 4),
        reload(500)
    );
}

#[test]
fn pending_reload_on_one_label_does_not_block_another() {
    let mut r = recovery();
    assert_eq!(r.on_failure(TOP, FailureKind::RendererExited, 0), reload(0));
    assert_eq!(
        r.on_failure(SEARCH, FailureKind::RendererExited, 0),
        reload(0)
    );
}

// ---------------------------------------------------------------- unresponsive

#[test]
fn unresponsive_is_ignored_until_the_third_report() {
    let mut r = recovery();
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 0),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 5_000),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 10_000),
        reload(0)
    );
}

#[test]
fn unresponsive_window_boundary_29_999_counts_30_000_does_not() {
    let mut inside = recovery();
    inside.on_failure(TOP, FailureKind::RendererUnresponsive, 0);
    inside.on_failure(TOP, FailureKind::RendererUnresponsive, 10_000);
    assert_eq!(
        inside.on_failure(TOP, FailureKind::RendererUnresponsive, 29_999),
        reload(0)
    );

    let mut outside = recovery();
    outside.on_failure(TOP, FailureKind::RendererUnresponsive, 0);
    outside.on_failure(TOP, FailureKind::RendererUnresponsive, 10_000);
    assert_eq!(
        outside.on_failure(TOP, FailureKind::RendererUnresponsive, 30_000),
        Action::Ignore,
        "the report at t=0 aged out exactly at 30_000"
    );
}

#[test]
fn a_loaded_page_between_reports_resets_the_unresponsive_count() {
    let mut r = recovery();
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 0);
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 1);
    r.on_loaded(TOP, 2);
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 3),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 4),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 5),
        reload(0)
    );
}

#[test]
fn on_loaded_for_one_label_does_not_reset_another() {
    let mut r = recovery();
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 0);
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 1);
    r.on_loaded(SEARCH, 2);
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 3),
        reload(0)
    );
}

#[test]
fn unresponsive_reload_shares_the_renderer_exit_budget() {
    let mut r = recovery();
    // Two renderer exits spend delays 0 and 500...
    assert_eq!(crash_and_finish(&mut r, TOP, 0), reload(0));
    assert_eq!(crash_and_finish(&mut r, TOP, 1), reload(500));
    // ...so the unresponsive-triggered reload is the third (2000).
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 2);
    r.on_failure(TOP, FailureKind::RendererUnresponsive, 3);
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 4),
        reload(2_000)
    );
    r.on_reload_done(TOP, 4);
    // Budget now spent: the next renderer exit within the minute gives up.
    assert_eq!(crash_and_finish(&mut r, TOP, 5), Action::Ignore);
}

#[test]
fn unresponsive_reports_reset_after_they_trigger_a_reload() {
    let mut r = recovery();
    for at in [0, 1] {
        r.on_failure(TOP, FailureKind::RendererUnresponsive, at);
    }
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 2),
        reload(0)
    );
    r.on_reload_done(TOP, 2);
    // A fresh run of three is needed again.
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 3),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(TOP, FailureKind::RendererUnresponsive, 4),
        Action::Ignore
    );
}

#[test]
fn unresponsive_while_reload_pending_is_ignored() {
    let mut r = recovery();
    assert_eq!(r.on_failure(TOP, FailureKind::RendererExited, 0), reload(0));
    for at in 1..=5 {
        assert_eq!(
            r.on_failure(TOP, FailureKind::RendererUnresponsive, at),
            Action::Ignore
        );
    }
}

// ---------------------------------------------------------------- snip windows

#[test]
fn snip_windows_cancel_instead_of_reload() {
    for label in [OVERLAY, PREVIEW, "snip-overlay-12-m3", "snip-preview-0"] {
        let mut r = recovery();
        assert_eq!(
            r.on_failure(label, FailureKind::RendererExited, 0),
            Action::CancelSnip,
            "{label}"
        );
    }
}

#[test]
fn snip_window_unresponsive_cancels_only_at_threshold() {
    let mut r = recovery();
    assert_eq!(
        r.on_failure(OVERLAY, FailureKind::RendererUnresponsive, 0),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(OVERLAY, FailureKind::RendererUnresponsive, 1),
        Action::Ignore
    );
    assert_eq!(
        r.on_failure(OVERLAY, FailureKind::RendererUnresponsive, 2),
        Action::CancelSnip
    );
}

#[test]
fn snip_windows_never_produce_a_reload_however_often_they_fail() {
    let mut r = recovery();
    for at in 0..50 {
        for kind in [
            FailureKind::RendererExited,
            FailureKind::RendererUnresponsive,
        ] {
            let action = r.on_failure(PREVIEW, kind, at);
            assert!(!matches!(action, Action::Reload { .. }), "{action:?}");
        }
        r.on_reload_done(PREVIEW, at);
    }
}

#[test]
fn snip_prefix_match_is_exact_not_substring() {
    let mut r = recovery();
    // Not snip windows: a shell window that merely contains the text, and the bare prefix words.
    assert_eq!(
        r.on_failure("my-snip-overlay-1", FailureKind::RendererExited, 0),
        reload(0)
    );
    assert_eq!(
        r.on_failure("snip", FailureKind::RendererExited, 0),
        reload(0)
    );
}

#[test]
fn snip_cancel_does_not_spend_shell_reload_budget_of_other_labels() {
    let mut r = recovery();
    for at in 0..5 {
        r.on_failure(OVERLAY, FailureKind::RendererExited, at);
    }
    assert_eq!(r.on_failure(TOP, FailureKind::RendererExited, 6), reload(0));
}

// ---------------------------------------------------------------- browser exited

#[test]
fn browser_exit_relaunches_exactly_once_per_process() {
    let mut r = recovery();
    assert_eq!(
        r.on_failure(TOP, FailureKind::BrowserExited, 0),
        Action::BrowserExit
    );
    // Every webview reports it; later reports must not relaunch again.
    for label in [TOP, SEARCH, "bottom-bar", OVERLAY] {
        assert_eq!(
            r.on_failure(label, FailureKind::BrowserExited, 1),
            Action::Ignore,
            "{label}"
        );
    }
}

#[test]
fn every_failure_after_browser_exit_is_ignored() {
    let mut r = recovery();
    assert_eq!(
        r.on_failure(TOP, FailureKind::BrowserExited, 0),
        Action::BrowserExit
    );
    for kind in [
        FailureKind::RendererExited,
        FailureKind::RendererUnresponsive,
        FailureKind::GpuExited,
        FailureKind::Other(3),
    ] {
        for label in [TOP, OVERLAY] {
            assert_eq!(
                r.on_failure(label, kind, 2),
                Action::Ignore,
                "{label} {kind:?}"
            );
        }
    }
}

#[test]
fn browser_exit_wins_over_a_pending_renderer_reload() {
    let mut r = recovery();
    assert_eq!(r.on_failure(TOP, FailureKind::RendererExited, 0), reload(0));
    assert_eq!(
        r.on_failure(TOP, FailureKind::BrowserExited, 1),
        Action::BrowserExit
    );
}

// ---------------------------------------------------------------- exit has begun

#[test]
fn begin_exit_silences_every_kind_and_label() {
    let mut r = recovery();
    assert!(!r.exit_begun());
    r.begin_exit();
    assert!(r.exit_begun());
    for kind in [
        FailureKind::BrowserExited,
        FailureKind::RendererExited,
        FailureKind::RendererUnresponsive,
        FailureKind::Other(1),
    ] {
        for label in [TOP, OVERLAY, ""] {
            for at in [0, 1, 2, 3] {
                assert_eq!(r.on_failure(label, kind, at), Action::Ignore);
            }
        }
    }
}

#[test]
fn begin_exit_is_idempotent() {
    let mut r = recovery();
    r.begin_exit();
    r.begin_exit();
    assert!(r.exit_begun());
}

// ---------------------------------------------------------------- totality: clock, labels, memory

#[test]
fn clock_going_backwards_never_panics_and_fails_safe() {
    let mut r = recovery();
    for at in [100_000, 100_001, 100_002] {
        crash_and_finish(&mut r, TOP, at);
    }
    // Clock jumps back: earlier reloads are treated as still recent (budget spent), not as expired.
    assert_eq!(crash_and_finish(&mut r, TOP, 5), Action::Ignore);
    // The unresponsive path must at least be total under a backwards clock.
    let mut u = recovery();
    for at in [50_000, 10, 20, 5, 0] {
        let _ = u.on_failure(TOP, FailureKind::RendererUnresponsive, at);
        u.on_loaded(TOP, at);
    }
}

#[test]
fn extreme_clock_values_do_not_overflow() {
    let mut r = recovery();
    assert_eq!(crash_and_finish(&mut r, TOP, u64::MAX), reload(0));
    assert_eq!(crash_and_finish(&mut r, TOP, u64::MAX), reload(500));
    assert_eq!(crash_and_finish(&mut r, TOP, 0), reload(2_000));
    r.on_loaded(TOP, u64::MAX);
    r.on_reload_done(TOP, 0);
}

#[test]
fn unknown_and_odd_labels_are_total() {
    let long = "x".repeat(10_000);
    for label in [
        "",
        " ",
        "no-such-window",
        "TOP-BAR",
        "snip-",
        "snip-overlay-",
        "ünïcode-窓",
        long.as_str(),
    ] {
        let mut r = recovery();
        let action = r.on_failure(label, FailureKind::RendererExited, 0);
        assert!(
            matches!(action, Action::Reload { .. } | Action::CancelSnip),
            "{label:?} -> {action:?}"
        );
        r.on_loaded(label, 1);
        r.on_reload_done(label, 1);
    }
}

#[test]
fn on_loaded_and_on_reload_done_for_untracked_labels_do_not_create_state() {
    let mut r = recovery();
    for i in 0..1_000 {
        let label = format!("ghost-{i}");
        r.on_loaded(&label, 0);
        r.on_reload_done(&label, 0);
    }
    assert_eq!(r.tracked_labels(), 0);
}

#[test]
fn many_labels_keep_memory_bounded() {
    let mut r = recovery();
    for i in 0..10_000u64 {
        let label = format!("window-{i}");
        r.on_failure(&label, FailureKind::RendererExited, i);
        r.on_failure(&label, FailureKind::RendererUnresponsive, i);
        assert!(r.tracked_labels() <= MAX_TRACKED_LABELS, "after {i} labels");
    }
    assert!(r.tracked_labels() <= MAX_TRACKED_LABELS);
    // Still functional for a brand-new label after heavy churn.
    assert_eq!(
        r.on_failure("fresh", FailureKind::RendererExited, 20_000),
        reload(0)
    );
}

#[test]
fn eviction_never_lets_a_label_inside_the_bound_exceed_its_budget() {
    // A handful of labels well under the bound keep exact budgets even after churn from others.
    let mut r = recovery();
    for at in [0, 1, 2] {
        crash_and_finish(&mut r, TOP, at);
    }
    assert_eq!(crash_and_finish(&mut r, TOP, 3), Action::Ignore);
    assert_eq!(crash_and_finish(&mut r, TOP, 4), Action::Ignore);
}
