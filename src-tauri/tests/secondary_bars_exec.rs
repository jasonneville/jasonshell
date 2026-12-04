//! PRD-25 / WIN-23: secondary-bar registry + executor driven through a fake ops trait (no OS, no Tauri, no ABM).
//! RED until `src-tauri/src/secondary_bars/exec.rs` exists.
//!
//! # Contract (std + `super::plan` + `crate::layout::Rect` only)
//!
//! ```text
//! pub trait SecondaryBarOps {
//!     fn exiting(&self) -> bool;                                     // exit admitted: abort + clean up
//!     fn build_window(&self, label: &str, device: &str) -> Result<isize, String>;   // hidden window, returns hwnd
//!     fn abm_new(&self, hwnd: isize) -> Result<(), String>;
//!     fn reserve_bottom(&self, hwnd: isize, rect: Rect) -> Result<(), String>;      // ABM_QUERYPOS + ABM_SETPOS
//!     fn place_and_show(&self, hwnd: isize, rect: Rect) -> Result<(), String>;      // first show, no activate
//!     fn move_window(&self, hwnd: isize, rect: Rect) -> Result<(), String>;        // existing bar re-placed
//!     fn abm_remove(&self, hwnd: isize);
//!     fn destroy_window(&self, label: &str, hwnd: isize);
//! }
//! pub struct SecondaryBars<O: SecondaryBarOps>;
//! impl<O: SecondaryBarOps> SecondaryBars<O> {
//!     pub fn new(ops: O) -> Self;
//!     pub fn ops(&self) -> &O;
//!     /// plan + apply under one call; returns labels whose effects failed. Zero ops when disabled and empty.
//!     pub fn reconcile(&self, enabled: bool, monitors: &[PlannerMonitor], bottom_logical: f64) -> Vec<String>;
//!     pub fn apply(&self, actions: &[Action]) -> Vec<String>;
//!     pub fn is_live(&self, label: &str) -> bool;                   // registered (ABM_NEW done) and not destroyed
//!     pub fn live_labels(&self) -> Vec<String>;                     // sorted
//!     pub fn current(&self) -> Vec<CurrentBar>;                     // every entry, registered or not (planner input)
//!     pub fn next_id(&self) -> u32;                                 // monotonic, failed creates consume ids
//!     pub fn mark_all_unregistered(&self);                          // TaskbarCreated: Explorer restarted
//!     pub fn reregister_all(&self) -> Vec<String>;                  // abm_new + reserve_bottom per entry; failures removed
//!     pub fn shutdown(&self);                                       // abm_remove then destroy each; later reconciles are no-ops
//!     pub fn registry_unlocked(&self) -> bool;                      // registry Mutex::try_lock succeeds
//! }
//! ```
//!
//! Hard rules pinned here: the registry lock is never held while an op runs; a failed step removes the ABM
//! registration (when one exists) and destroys the window; exit admission is rechecked before every step.
#[path = "../src/secondary_bars/exec.rs"]
#[allow(dead_code)]
mod exec;
#[path = "../src/layout.rs"]
#[allow(dead_code)]
mod layout;
#[path = "../src/secondary_bars/plan.rs"]
#[allow(dead_code)]
mod plan;

use exec::{SecondaryBarOps, SecondaryBars};
use layout::Rect;
use plan::{Action, PlannerMonitor};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};

const BOTTOM: f64 = 32.4;

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

fn monitor(device: &str, bounds: Rect, primary: bool) -> PlannerMonitor {
    PlannerMonitor {
        device: device.into(),
        bounds,
        scale_factor: 1.0,
        is_primary: primary,
        has_explorer_taskbar: false,
    }
}

fn one_secondary() -> Vec<PlannerMonitor> {
    vec![
        monitor("P", rect(0, 0, 1920, 1080), true),
        monitor("D2", rect(1920, 0, 3840, 1080), false),
    ]
}

fn two_secondaries() -> Vec<PlannerMonitor> {
    let mut m = one_secondary();
    m.push(monitor("D3", rect(3840, 0, 5760, 1080), false));
    m
}

#[derive(Default)]
struct Fake {
    log: Mutex<Vec<String>>,
    fail: Mutex<BTreeSet<&'static str>>,
    next_hwnd: Mutex<isize>,
    /// `exiting()` turns true once this op name has been executed.
    exit_after: Mutex<Option<&'static str>>,
    exit_now: Mutex<bool>,
    /// Back-reference to the registry under test: every op asserts the lock is free.
    bars: OnceLock<Weak<SecondaryBars<Fake>>>,
    lock_was_free: Mutex<Vec<bool>>,
}

impl Fake {
    fn record(&self, entry: String) {
        if let Some(bars) = self.bars.get().and_then(Weak::upgrade) {
            self.lock_was_free
                .lock()
                .unwrap()
                .push(bars.registry_unlocked());
        }
        let name = entry.split('(').next().unwrap_or_default().to_owned();
        self.log.lock().unwrap().push(entry);
        let trigger = *self.exit_after.lock().unwrap();
        if trigger == Some(name.as_str()) {
            *self.exit_now.lock().unwrap() = true;
        }
    }
    fn fails(&self, op: &'static str) -> bool {
        self.fail.lock().unwrap().contains(op)
    }
    fn names(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.split('(').next().unwrap().to_owned())
            .collect()
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
    fn clear(&self) {
        self.log.lock().unwrap().clear();
    }
}

impl SecondaryBarOps for Fake {
    fn exiting(&self) -> bool {
        *self.exit_now.lock().unwrap()
    }
    fn build_window(&self, label: &str, device: &str) -> Result<isize, String> {
        self.record(format!("build_window({label},{device})"));
        if self.fails("build_window") {
            return Err("build failed".into());
        }
        let mut next = self.next_hwnd.lock().unwrap();
        *next += 1;
        Ok(100 + *next)
    }
    fn abm_new(&self, hwnd: isize) -> Result<(), String> {
        self.record(format!("abm_new({hwnd})"));
        if self.fails("abm_new") {
            Err("ABM_NEW failed".into())
        } else {
            Ok(())
        }
    }
    fn reserve_bottom(&self, hwnd: isize, r: Rect) -> Result<(), String> {
        self.record(format!(
            "reserve_bottom({hwnd},{},{},{},{})",
            r.left, r.top, r.right, r.bottom
        ));
        if self.fails("reserve_bottom") {
            Err("ABM_SETPOS failed".into())
        } else {
            Ok(())
        }
    }
    fn place_and_show(&self, hwnd: isize, r: Rect) -> Result<(), String> {
        self.record(format!(
            "place_and_show({hwnd},{},{},{},{})",
            r.left, r.top, r.right, r.bottom
        ));
        if self.fails("place_and_show") {
            Err("show failed".into())
        } else {
            Ok(())
        }
    }
    fn move_window(&self, hwnd: isize, r: Rect) -> Result<(), String> {
        self.record(format!(
            "move_window({hwnd},{},{},{},{})",
            r.left, r.top, r.right, r.bottom
        ));
        if self.fails("move_window") {
            Err("move failed".into())
        } else {
            Ok(())
        }
    }
    fn abm_remove(&self, hwnd: isize) {
        self.record(format!("abm_remove({hwnd})"));
    }
    fn destroy_window(&self, label: &str, hwnd: isize) {
        self.record(format!("destroy_window({label},{hwnd})"));
    }
}

fn bars() -> Arc<SecondaryBars<Fake>> {
    let bars = Arc::new(SecondaryBars::new(Fake::default()));
    bars.ops()
        .bars
        .set(Arc::downgrade(&bars))
        .expect("single init");
    bars
}

fn assert_never_locked(bars: &SecondaryBars<Fake>) {
    let seen = bars.ops().lock_was_free.lock().unwrap().clone();
    assert!(
        !seen.is_empty(),
        "no op ran, so the lock check proved nothing"
    );
    assert!(
        seen.iter().all(|free| *free),
        "registry lock held across an op: {seen:?}"
    );
}

// ------------------------------------------------------------------------------------------ happy path

#[test]
fn create_runs_build_register_reserve_show_in_that_order_and_becomes_live() {
    let bars = bars();
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(failed.is_empty());
    assert_eq!(
        bars.ops().names(),
        [
            "build_window",
            "abm_new",
            "reserve_bottom",
            "place_and_show"
        ]
    );
    assert_eq!(bars.ops().log()[0], "build_window(secondary-bar-1,D2)");
    assert_eq!(
        bars.ops().log()[2],
        "reserve_bottom(101,1920,1048,3840,1080)"
    );
    assert!(bars.is_live("secondary-bar-1"));
    assert_eq!(bars.live_labels(), ["secondary-bar-1"]);
    assert_never_locked(&bars);
}

#[test]
fn a_matching_second_reconcile_performs_zero_ops() {
    let bars = bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.ops().clear();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(
        bars.ops().log().is_empty(),
        "read-only reconcile must not re-reserve (ABM echo loop): {:?}",
        bars.ops().log()
    );
}

#[test]
fn only_registered_bars_are_live_and_unknown_or_malformed_labels_never_are() {
    let bars = bars();
    assert!(!bars.is_live("secondary-bar-1"));
    bars.reconcile(true, &one_secondary(), BOTTOM);
    for label in [
        "secondary-bar-2",
        "secondary-bar-0",
        "secondary-bar-",
        "bottom-bar",
        "",
        "secondary-bar-1 ",
    ] {
        assert!(!bars.is_live(label), "{label:?}");
    }
}

#[test]
fn resolution_change_reserves_and_moves_without_recreating_the_window() {
    let bars = bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.ops().clear();
    let resized = vec![
        monitor("P", rect(0, 0, 1920, 1080), true),
        monitor("D2", rect(1920, 0, 3584, 1344), false),
    ];
    assert!(bars.reconcile(true, &resized, BOTTOM).is_empty());
    assert_eq!(bars.ops().names(), ["reserve_bottom", "move_window"]);
    assert!(bars.is_live("secondary-bar-1"));
    assert_eq!(bars.current()[0].rect, rect(1920, 1312, 3584, 1344));
}

#[test]
fn move_failure_removes_the_registration_and_destroys_the_bar() {
    let bars = bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.ops().clear();
    bars.ops().fail.lock().unwrap().insert("move_window");
    let resized = vec![
        monitor("P", rect(0, 0, 1920, 1080), true),
        monitor("D2", rect(1920, 0, 3584, 1344), false),
    ];
    let failed = bars.reconcile(true, &resized, BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    assert_eq!(
        bars.ops().names(),
        [
            "reserve_bottom",
            "move_window",
            "abm_remove",
            "destroy_window"
        ]
    );
    assert!(!bars.is_live("secondary-bar-1"));
    assert!(bars.current().is_empty());
}

// ------------------------------------------------------------------------------------------ failure paths

#[test]
fn setpos_failure_removes_the_abm_registration_and_destroys_the_window() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("reserve_bottom");
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    assert_eq!(
        bars.ops().names(),
        [
            "build_window",
            "abm_new",
            "reserve_bottom",
            "abm_remove",
            "destroy_window"
        ]
    );
    assert!(
        !bars.ops().names().contains(&"place_and_show".to_owned()),
        "never shown without a reservation"
    );
    assert!(!bars.is_live("secondary-bar-1"));
    assert!(bars.current().is_empty());
    assert_never_locked(&bars);
}

#[test]
fn failed_creates_consume_their_id_so_a_retry_never_reuses_the_label() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("reserve_bottom");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(bars.next_id() >= 2);
    bars.ops().fail.lock().unwrap().clear();
    bars.ops().clear();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(bars.ops().log()[0].starts_with("build_window(secondary-bar-"));
    assert!(
        !bars.ops().log()[0].starts_with("build_window(secondary-bar-1,"),
        "label reused after failure"
    );
    assert!(!bars.is_live("secondary-bar-1"));
}

#[test]
fn abm_new_failure_destroys_the_window_and_leaves_nothing_registered() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("abm_new");
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    let names = bars.ops().names();
    assert!(!names.contains(&"reserve_bottom".to_owned()));
    assert!(!names.contains(&"place_and_show".to_owned()));
    assert_eq!(names.last().map(String::as_str), Some("destroy_window"));
    assert!(bars.current().is_empty());
}

#[test]
fn build_window_failure_runs_no_abm_ops_at_all() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("build_window");
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    assert_eq!(bars.ops().names(), ["build_window"]);
    assert!(bars.current().is_empty());
}

#[test]
fn show_failure_removes_the_registration_and_destroys_the_window() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    let names = bars.ops().names();
    assert_eq!(&names[names.len() - 2..], ["abm_remove", "destroy_window"]);
    assert!(!bars.is_live("secondary-bar-1"));
}

#[test]
fn one_secondary_failing_never_blocks_the_next_secondary() {
    let bars = bars();
    bars.ops().fail.lock().unwrap().insert("reserve_bottom");
    let first = bars.reconcile(true, &two_secondaries(), BOTTOM);
    assert_eq!(first.len(), 2, "both fail while the fault is injected");
    bars.ops().fail.lock().unwrap().clear();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    assert_eq!(bars.live_labels().len(), 2);
}

// ------------------------------------------------------------------------------------------ exit admission

#[test]
fn exit_admitted_before_a_create_runs_zero_ops() {
    let bars = bars();
    *bars.ops().exit_now.lock().unwrap() = true;
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(bars.ops().log().is_empty(), "{:?}", bars.ops().log());
    assert!(bars.current().is_empty());
}

#[test]
fn exit_admitted_mid_create_aborts_removes_the_registration_and_never_shows() {
    let bars = bars();
    *bars.ops().exit_after.lock().unwrap() = Some("abm_new");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(
        bars.ops().names(),
        ["build_window", "abm_new", "abm_remove", "destroy_window"]
    );
    assert!(!bars.is_live("secondary-bar-1"));
    assert!(bars.current().is_empty());
}

#[test]
fn exit_admitted_right_after_build_destroys_without_ever_registering() {
    let bars = bars();
    *bars.ops().exit_after.lock().unwrap() = Some("build_window");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    let names = bars.ops().names();
    assert!(!names.contains(&"abm_new".to_owned()), "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("destroy_window"));
    assert!(bars.current().is_empty());
}

#[test]
fn exit_admitted_between_reserve_and_show_removes_and_destroys() {
    let bars = bars();
    *bars.ops().exit_after.lock().unwrap() = Some("reserve_bottom");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    let names = bars.ops().names();
    assert!(!names.contains(&"place_and_show".to_owned()), "{names:?}");
    assert_eq!(&names[names.len() - 2..], ["abm_remove", "destroy_window"]);
    assert!(bars.current().is_empty());
}

// ------------------------------------------------------------------------------------------ setting off / destroy

#[test]
fn setting_off_with_nothing_live_performs_zero_ops() {
    let bars = bars();
    assert!(bars.reconcile(false, &two_secondaries(), BOTTOM).is_empty());
    assert!(bars.ops().log().is_empty());
    assert!(bars.current().is_empty());
}

#[test]
fn turning_the_setting_off_removes_then_destroys_every_bar_and_builds_nothing() {
    let bars = bars();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    bars.ops().clear();
    assert!(bars.reconcile(false, &two_secondaries(), BOTTOM).is_empty());
    assert_eq!(
        bars.ops().names(),
        [
            "abm_remove",
            "destroy_window",
            "abm_remove",
            "destroy_window"
        ]
    );
    assert!(bars.live_labels().is_empty());
    assert!(bars.current().is_empty());
    assert_never_locked(&bars);
}

#[test]
fn unplug_destroys_only_that_bar() {
    let bars = bars();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    bars.ops().clear();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(bars.ops().names(), ["abm_remove", "destroy_window"]);
    assert_eq!(bars.live_labels(), ["secondary-bar-1"]);
}

#[test]
fn destroy_of_an_unknown_label_is_a_noop() {
    let bars = bars();
    let failed = bars.apply(&[Action::Destroy {
        label: "secondary-bar-9".into(),
    }]);
    assert!(failed.is_empty());
    assert!(bars.ops().log().is_empty());
}

// ------------------------------------------------------------------------------------------ Explorer restart

#[test]
fn explorer_restart_marks_unregistered_then_reregisters_every_bar() {
    let bars = bars();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    bars.ops().clear();

    bars.mark_all_unregistered();
    assert!(
        !bars.is_live("secondary-bar-1") && !bars.is_live("secondary-bar-2"),
        "no command may reach a stale registration"
    );
    assert_eq!(
        bars.current().len(),
        2,
        "windows survive; only the ABM registration is stale"
    );
    assert!(bars.ops().log().is_empty(), "marking performs no OS work");

    assert!(bars.reregister_all().is_empty());
    let names = bars.ops().names();
    assert_eq!(
        names,
        ["abm_new", "reserve_bottom", "abm_new", "reserve_bottom"]
    );
    assert!(bars.is_live("secondary-bar-1") && bars.is_live("secondary-bar-2"));
    assert_never_locked(&bars);
}

#[test]
fn reregister_failure_removes_and_destroys_that_bar_and_keeps_the_other() {
    let bars = bars();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    bars.ops().clear();
    bars.mark_all_unregistered();
    bars.ops().fail.lock().unwrap().insert("reserve_bottom");
    let failed = bars.reregister_all();
    assert_eq!(failed.len(), 2, "fault injected for every bar");
    assert!(bars.live_labels().is_empty());
    assert!(bars.current().is_empty());
    assert!(
        bars.ops()
            .names()
            .iter()
            .filter(|n| *n == "destroy_window")
            .count()
            == 2
    );
}

#[test]
fn reregister_after_exit_admitted_does_nothing() {
    let bars = bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.mark_all_unregistered();
    bars.ops().clear();
    *bars.ops().exit_now.lock().unwrap() = true;
    bars.reregister_all();
    assert!(!bars.ops().names().contains(&"abm_new".to_owned()));
}

// ------------------------------------------------------------------------------------------ shutdown

#[test]
fn shutdown_removes_reservations_then_destroys_each_window_without_holding_the_lock() {
    let bars = bars();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    bars.ops().clear();
    bars.shutdown();
    let names = bars.ops().names();
    assert_eq!(names.iter().filter(|n| *n == "abm_remove").count(), 2);
    assert_eq!(names.iter().filter(|n| *n == "destroy_window").count(), 2);
    for pair in names.chunks(2) {
        assert_eq!(
            pair,
            ["abm_remove", "destroy_window"],
            "remove before destroy per bar: {names:?}"
        );
    }
    assert!(bars.live_labels().is_empty());
    assert_never_locked(&bars);
}

#[test]
fn after_shutdown_reconcile_creates_nothing() {
    let bars = bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.shutdown();
    bars.ops().clear();
    bars.reconcile(true, &two_secondaries(), BOTTOM);
    assert!(bars.ops().log().is_empty(), "{:?}", bars.ops().log());
}

#[test]
fn shutdown_with_nothing_registered_performs_zero_ops() {
    let bars = bars();
    bars.shutdown();
    assert!(bars.ops().log().is_empty());
}
