//! C3 + C4: foreground activation ladder and restore wait, against fake ops.
//!
//! RED until the std-only module `src/task_windows/foreground_ladder.rs` exists
//! (`actions::activate_window` drives it with real Win32 ops):
//!
//! ```ignore
//! pub trait ForegroundOps {
//!     /// BringWindowToTop(target). Not part of the "single SetForegroundWindow" budget.
//!     fn bring_to_top(&mut self);
//!     /// One SetForegroundWindow(target); returns its BOOL result.
//!     fn set_foreground(&mut self) -> bool;
//!     /// GetForegroundWindow() is the target or its root owner.
//!     fn is_target_foreground(&mut self) -> bool;
//!     /// Fallback rung 1: AttachThreadInput + BringWindowToTop + SetForegroundWindow (released by a guard).
//!     fn attach_and_retry(&mut self);
//!     /// Fallback rung 2: SwitchToThisWindow.
//!     fn switch_to_this_window(&mut self);
//! }
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum ForegroundOutcome { Ok, Fallback, Failed }
//! /// Ok: first attempt left the target foreground. Fallback: needed a fallback rung and the target
//! /// ended up foreground. Failed: still not foreground after the whole ladder.
//! pub fn run_foreground_ladder(ops: &mut impl ForegroundOps) -> ForegroundOutcome;
//!
//! #[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
//! pub struct ActivationOutcomeCounters { pub ok: u64, pub fallback: u64, pub failed: u64 }
//! impl ActivationOutcomeCounters { pub fn record(&mut self, outcome: ForegroundOutcome); }
//!
//! /// Process-path lookup runs AFTER activation, and only when activation succeeded.
//! pub fn activate_then_lookup<R>(
//!     activate: impl FnOnce() -> Result<(), String>,
//!     lookup: impl FnOnce() -> Option<R>,
//! ) -> Result<Option<R>, String>;
//!
//! pub const RESTORE_POLL_INTERVAL_MS: u64 = 15;
//! pub const RESTORE_WAIT_CAP_MS: u64 = 500;
//! /// Polls `is_restored` first, then sleeps `RESTORE_POLL_INTERVAL_MS` between polls until restored or
//! /// the summed sleeps reach about `RESTORE_WAIT_CAP_MS`. Returns whether the window restored.
//! pub fn wait_for_restore(
//!     is_restored: impl FnMut() -> bool,
//!     sleep: impl FnMut(std::time::Duration),
//! ) -> bool;
//! ```
#[path = "../src/task_windows/foreground_ladder.rs"]
mod foreground_ladder;

use foreground_ladder::*;
use std::cell::RefCell;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    BringToTop,
    SetForeground,
    IsForeground,
    Attach,
    Switch,
}

struct Fake {
    calls: Vec<Call>,
    /// Result of the first SetForegroundWindow.
    set_result: bool,
    /// Whether the target is foreground after: first attempt / attach rung / switch rung.
    fg_after_first: bool,
    fg_after_attach: bool,
    fg_after_switch: bool,
}

impl Fake {
    fn new(set_result: bool, first: bool, attach: bool, switch: bool) -> Self {
        Fake {
            calls: vec![],
            set_result,
            fg_after_first: first,
            fg_after_attach: attach,
            fg_after_switch: switch,
        }
    }
    fn count(&self, call: Call) -> usize {
        self.calls.iter().filter(|c| **c == call).count()
    }
}

impl ForegroundOps for Fake {
    fn bring_to_top(&mut self) {
        self.calls.push(Call::BringToTop);
    }
    fn set_foreground(&mut self) -> bool {
        self.calls.push(Call::SetForeground);
        self.set_result
    }
    fn is_target_foreground(&mut self) -> bool {
        self.calls.push(Call::IsForeground);
        if self.calls.contains(&Call::Switch) {
            self.fg_after_switch
        } else if self.calls.contains(&Call::Attach) {
            self.fg_after_attach
        } else {
            self.fg_after_first
        }
    }
    fn attach_and_retry(&mut self) {
        self.calls.push(Call::Attach);
    }
    fn switch_to_this_window(&mut self) {
        self.calls.push(Call::Switch);
    }
}

#[test]
fn first_attempt_success_calls_set_foreground_exactly_once_and_no_fallback() {
    let mut ops = Fake::new(true, true, false, false);
    assert_eq!(run_foreground_ladder(&mut ops), ForegroundOutcome::Ok);
    assert_eq!(ops.count(Call::SetForeground), 1);
    assert_eq!(ops.count(Call::Attach), 0);
    assert_eq!(ops.count(Call::Switch), 0);
}

#[test]
fn no_duplicate_back_to_back_set_foreground_before_the_fallback() {
    let mut ops = Fake::new(false, false, true, true);
    let _ = run_foreground_ladder(&mut ops);
    let before_fallback: Vec<_> = ops
        .calls
        .iter()
        .take_while(|c| **c != Call::Attach && **c != Call::Switch)
        .filter(|c| **c == Call::SetForeground)
        .collect();
    assert_eq!(before_fallback.len(), 1, "{:?}", ops.calls);
}

#[test]
fn fallback_rung_that_recovers_reports_fallback() {
    let mut ops = Fake::new(false, false, true, false);
    assert_eq!(run_foreground_ladder(&mut ops), ForegroundOutcome::Fallback);
    assert_eq!(ops.count(Call::Attach), 1);
    assert_eq!(ops.count(Call::Switch), 0, "switch is the last resort");
}

#[test]
fn switch_to_this_window_recovers_as_fallback() {
    let mut ops = Fake::new(false, false, false, true);
    assert_eq!(run_foreground_ladder(&mut ops), ForegroundOutcome::Fallback);
    assert_eq!(ops.count(Call::Attach), 1);
    assert_eq!(ops.count(Call::Switch), 1);
}

#[test]
fn exhausted_ladder_reports_failed() {
    let mut ops = Fake::new(false, false, false, false);
    assert_eq!(run_foreground_ladder(&mut ops), ForegroundOutcome::Failed);
    assert_eq!(ops.count(Call::Switch), 1);
}

#[test]
fn set_foreground_true_but_not_actually_foreground_still_falls_back() {
    let mut ops = Fake::new(true, false, true, true);
    assert_eq!(run_foreground_ladder(&mut ops), ForegroundOutcome::Fallback);
}

#[test]
fn counters_increment_per_outcome() {
    let mut counters = ActivationOutcomeCounters::default();
    counters.record(ForegroundOutcome::Ok);
    counters.record(ForegroundOutcome::Ok);
    counters.record(ForegroundOutcome::Fallback);
    counters.record(ForegroundOutcome::Failed);
    assert_eq!(
        counters,
        ActivationOutcomeCounters {
            ok: 2,
            fallback: 1,
            failed: 1
        }
    );
}

#[test]
fn process_path_lookup_runs_after_activation() {
    let log = RefCell::new(Vec::new());
    let got = activate_then_lookup(
        || {
            log.borrow_mut().push("activate");
            Ok(())
        },
        || {
            log.borrow_mut().push("lookup");
            Some("C:\\app.exe")
        },
    );
    assert_eq!(got, Ok(Some("C:\\app.exe")));
    assert_eq!(*log.borrow(), vec!["activate", "lookup"]);
}

#[test]
fn failed_activation_skips_the_lookup_and_propagates_the_error() {
    let looked_up = RefCell::new(false);
    let got: Result<Option<u8>, String> = activate_then_lookup(
        || Err("Failed to focus task window".into()),
        || {
            *looked_up.borrow_mut() = true;
            Some(1)
        },
    );
    assert_eq!(got, Err("Failed to focus task window".to_string()));
    assert!(!*looked_up.borrow());
}

#[test]
fn restore_poll_constants_are_fifteen_ms_with_a_five_hundred_ms_cap() {
    assert_eq!(RESTORE_POLL_INTERVAL_MS, 15);
    assert_eq!(RESTORE_WAIT_CAP_MS, 500);
}

#[test]
fn already_restored_window_never_sleeps() {
    let sleeps = RefCell::new(Vec::new());
    assert!(wait_for_restore(|| true, |d| sleeps.borrow_mut().push(d)));
    assert!(sleeps.borrow().is_empty());
}

#[test]
fn window_restoring_after_two_polls_is_detected_after_exactly_two_15ms_sleeps() {
    let polls = RefCell::new(0);
    let sleeps = RefCell::new(Vec::new());
    let restored = wait_for_restore(
        || {
            *polls.borrow_mut() += 1;
            *polls.borrow() > 2
        },
        |d| sleeps.borrow_mut().push(d),
    );
    assert!(restored);
    assert_eq!(*sleeps.borrow(), vec![Duration::from_millis(15); 2]);
}

#[test]
fn never_restoring_window_stops_near_the_five_hundred_ms_cap() {
    let sleeps = RefCell::new(Vec::new());
    let restored = wait_for_restore(|| false, |d| sleeps.borrow_mut().push(d));
    assert!(!restored);
    let total: Duration = sleeps.borrow().iter().sum();
    assert!(
        total >= Duration::from_millis(480) && total <= Duration::from_millis(525),
        "total {total:?}"
    );
    assert!(sleeps
        .borrow()
        .iter()
        .all(|d| *d == Duration::from_millis(15)));
}
