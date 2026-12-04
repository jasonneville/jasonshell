//! PRD-25 / WIN-23 review follow-ups for the secondary-bar registry: per-device failure backoff, ownership-based
//! liveness (independent of the ABM registration), re-registration on a later reconcile, and the workspace-coordinate
//! conversion for minimized windows. Fake ops with a controllable clock; no OS, no Tauri.
#[path = "../src/secondary_bars/exec.rs"]
#[allow(dead_code)]
mod exec;
#[path = "../src/layout.rs"]
#[allow(dead_code)]
mod layout;
#[path = "../src/secondary_bars/plan.rs"]
#[allow(dead_code)]
mod plan;

use exec::{SecondaryBarOps, SecondaryBars, BACKOFF_SCHEDULE};
use layout::Rect;
use plan::{monitor_key_for_workspace_rect, PlannerMonitor};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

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

struct Fake {
    log: Mutex<Vec<String>>,
    fail: Mutex<BTreeSet<&'static str>>,
    next_hwnd: Mutex<isize>,
    origin: Instant,
    elapsed: Mutex<Duration>,
    bars: OnceLock<Weak<SecondaryBars<Fake>>>,
    /// `owns(label)` observed from inside `build_window`.
    owned_during_build: Mutex<Vec<bool>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            log: Mutex::default(),
            fail: Mutex::default(),
            next_hwnd: Mutex::default(),
            origin: Instant::now(),
            elapsed: Mutex::default(),
            bars: OnceLock::new(),
            owned_during_build: Mutex::default(),
        }
    }
}

impl Fake {
    fn record(&self, entry: String) {
        self.log.lock().unwrap().push(entry);
    }
    fn fails(&self, op: &'static str) -> bool {
        self.fail.lock().unwrap().contains(op)
    }
    fn count(&self, op: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.split('(').next() == Some(op))
            .count()
    }
    fn names(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.split('(').next().unwrap().to_owned())
            .collect()
    }
    fn clear(&self) {
        self.log.lock().unwrap().clear();
    }
    fn advance(&self, by: Duration) {
        *self.elapsed.lock().unwrap() += by;
    }
}

impl SecondaryBarOps for Fake {
    fn exiting(&self) -> bool {
        false
    }
    fn build_window(&self, label: &str, device: &str) -> Result<isize, String> {
        if let Some(bars) = self.bars.get().and_then(Weak::upgrade) {
            self.owned_during_build
                .lock()
                .unwrap()
                .push(bars.owns(label));
        }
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
    fn reserve_bottom(&self, hwnd: isize, _rect: Rect) -> Result<(), String> {
        self.record(format!("reserve_bottom({hwnd})"));
        if self.fails("reserve_bottom") {
            Err("ABM_SETPOS failed".into())
        } else {
            Ok(())
        }
    }
    fn place_and_show(&self, hwnd: isize, _rect: Rect) -> Result<(), String> {
        self.record(format!("place_and_show({hwnd})"));
        if self.fails("place_and_show") {
            Err("show failed".into())
        } else {
            Ok(())
        }
    }
    fn move_window(&self, hwnd: isize, _rect: Rect) -> Result<(), String> {
        self.record(format!("move_window({hwnd})"));
        Ok(())
    }
    fn abm_remove(&self, hwnd: isize) {
        self.record(format!("abm_remove({hwnd})"));
    }
    fn destroy_window(&self, label: &str, hwnd: isize) {
        self.record(format!("destroy_window({label},{hwnd})"));
    }
    fn now(&self) -> Instant {
        self.origin + *self.elapsed.lock().unwrap()
    }
}

fn backing_off_bars() -> Arc<SecondaryBars<Fake>> {
    let bars = Arc::new(SecondaryBars::with_backoff(
        Fake::default(),
        &BACKOFF_SCHEDULE,
    ));
    assert!(
        bars.ops().bars.set(Arc::downgrade(&bars)).is_ok(),
        "single init"
    );
    bars
}

/// Reconciles `times` times at the current fake time and returns how many windows were built.
fn builds_after(bars: &SecondaryBars<Fake>, times: usize) -> usize {
    bars.ops().clear();
    for _ in 0..times {
        bars.reconcile(true, &one_secondary(), BOTTOM);
    }
    bars.ops().count("build_window")
}

// ------------------------------------------------------------------------------------------ backoff

#[test]
fn production_schedule_is_one_five_thirty_seconds() {
    assert_eq!(
        BACKOFF_SCHEDULE,
        [
            Duration::from_secs(1),
            Duration::from_secs(5),
            Duration::from_secs(30)
        ]
    );
}

#[test]
fn a_persistently_failing_show_is_built_at_most_once_per_backoff_window_then_given_up() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 10), 1, "first failure, then 1 s wait");
    bars.ops().advance(Duration::from_millis(999));
    assert_eq!(builds_after(&bars, 10), 0, "still inside the 1 s window");
    bars.ops().advance(Duration::from_millis(1));
    assert_eq!(
        builds_after(&bars, 10),
        1,
        "1 s elapsed: one retry, then 5 s wait"
    );
    bars.ops().advance(Duration::from_millis(4_999));
    assert_eq!(builds_after(&bars, 10), 0);
    bars.ops().advance(Duration::from_millis(1));
    assert_eq!(
        builds_after(&bars, 10),
        1,
        "5 s elapsed: one retry, then 30 s wait"
    );
    bars.ops().advance(Duration::from_secs(30));
    assert_eq!(builds_after(&bars, 10), 1, "30 s elapsed: the last retry");
    bars.ops().advance(Duration::from_secs(3_600));
    assert_eq!(builds_after(&bars, 10), 0, "given up until a reset");
    assert!(bars.current().is_empty());
    assert!(!bars.owns("secondary-bar-1"));
}

#[test]
fn after_one_failure_and_no_other_event_retries_are_due_at_one_six_and_thirty_six_seconds_then_never(
) {
    // Plays the lifecycle worker: reconcile only when `next_retry_at` says so.
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    let origin = bars.ops().now();
    let mut due = Vec::new();
    while let Some(at) = bars.next_retry_at() {
        assert!(due.len() < 10, "retries must end");
        due.push(at - origin);
        let wait = at - bars.ops().now();
        bars.ops().advance(wait);
        bars.reconcile(true, &one_secondary(), BOTTOM);
    }
    assert_eq!(
        due,
        [
            Duration::from_secs(1),
            Duration::from_secs(6),
            Duration::from_secs(36)
        ]
    );
    assert_eq!(
        bars.ops().count("build_window"),
        4,
        "the first attempt plus three retries"
    );
    bars.ops().advance(Duration::from_secs(3_600));
    assert_eq!(bars.next_retry_at(), None, "given up: nothing is scheduled");
}

#[test]
fn an_expired_backoff_for_a_vanished_monitor_schedules_nothing() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(bars.next_retry_at().is_some());
    bars.ops().advance(Duration::from_secs(1));
    // The wait ended without a retry reconcile (for example D2 was unplugged meanwhile).
    assert_eq!(
        bars.next_retry_at(),
        None,
        "an expired record is never re-reported (no reconcile loop)"
    );
    assert!(bars
        .reconcile(true, &[monitor("P", rect(0, 0, 1920, 1080), true)], BOTTOM)
        .is_empty());
    assert_eq!(bars.next_retry_at(), None);
}

#[test]
fn every_failing_step_feeds_the_same_backoff() {
    for step in [
        "build_window",
        "abm_new",
        "reserve_bottom",
        "place_and_show",
    ] {
        let bars = backing_off_bars();
        bars.ops().fail.lock().unwrap().insert(step);
        assert_eq!(builds_after(&bars, 5), 1, "{step}");
    }
}

#[test]
fn a_display_change_resets_the_backoff() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 3), 1);
    let resized = vec![
        monitor("P", rect(0, 0, 1920, 1080), true),
        monitor("D2", rect(1920, 0, 4480, 1440), false),
    ];
    bars.ops().clear();
    bars.reconcile(true, &resized, BOTTOM);
    assert_eq!(
        bars.ops().count("build_window"),
        1,
        "new monitor geometry: retried at once"
    );
}

#[test]
fn switching_the_setting_off_and_on_resets_the_backoff() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 3), 1);
    bars.reconcile(false, &one_secondary(), BOTTOM);
    assert_eq!(builds_after(&bars, 3), 1, "setting change: retried at once");
}

#[test]
fn reset_backoff_and_explorer_restart_each_reset_the_backoff() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 3), 1);
    bars.reset_backoff();
    assert_eq!(builds_after(&bars, 3), 1);
    bars.mark_all_unregistered();
    assert_eq!(builds_after(&bars, 3), 1);
}

#[test]
fn a_successful_create_clears_the_device_failure_record() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 1), 1);
    bars.ops().fail.lock().unwrap().clear();
    bars.ops().advance(Duration::from_secs(1));
    assert_eq!(builds_after(&bars, 1), 1);
    assert_eq!(bars.live_labels().len(), 1);
    // The strip goes away and the device fails again (same monitors, so no reset): the backoff starts over at
    // 1 s, not at the 5 s second step.
    let live = bars.live_labels()[0].clone();
    bars.apply(&[plan::Action::Destroy { label: live }]);
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 3), 1);
    bars.ops().advance(Duration::from_secs(1));
    assert_eq!(
        builds_after(&bars, 3),
        1,
        "first-step (1 s) wait: the success cleared the failure count"
    );
}

#[test]
fn without_a_schedule_a_failed_device_is_retried_by_the_next_reconcile() {
    let bars = Arc::new(SecondaryBars::new(Fake::default()));
    bars.ops().fail.lock().unwrap().insert("place_and_show");
    assert_eq!(builds_after(&bars, 3), 3);
}

// ------------------------------------------------------------------------------------------ ownership

#[test]
fn the_label_is_owned_before_its_window_is_built_and_while_registered() {
    let bars = backing_off_bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(
        *bars.ops().owned_during_build.lock().unwrap(),
        [true],
        "renderer can subscribe as soon as it boots"
    );
    assert!(bars.owns("secondary-bar-1") && bars.is_live("secondary-bar-1"));
}

#[test]
fn an_explorer_restart_keeps_ownership_but_drops_the_abm_registration() {
    let bars = backing_off_bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.mark_all_unregistered();
    assert!(
        bars.owns("secondary-bar-1"),
        "feed and IPC keep working while unregistered"
    );
    assert!(
        !bars.is_live("secondary-bar-1"),
        "ABM bookkeeping says unregistered"
    );
}

#[test]
fn ownership_ends_with_teardown_and_never_covers_unknown_or_failed_labels() {
    let bars = backing_off_bars();
    bars.ops().fail.lock().unwrap().insert("reserve_bottom");
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(
        !bars.owns("secondary-bar-1"),
        "a failed create is torn down"
    );
    bars.ops().fail.lock().unwrap().clear();
    bars.ops().advance(Duration::from_secs(1));
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(bars.owns("secondary-bar-2"));
    for label in ["secondary-bar-1", "secondary-bar-3", "bottom-bar", ""] {
        assert!(!bars.owns(label), "{label:?}");
    }
    bars.reconcile(false, &one_secondary(), BOTTOM);
    assert!(!bars.owns("secondary-bar-2"));
}

// ------------------------------------------------------------------------------------------ re-registration

#[test]
fn a_later_reconcile_re_registers_every_strip_that_lost_its_registration() {
    let bars = backing_off_bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.mark_all_unregistered();
    bars.ops().clear();
    assert!(bars.reconcile(true, &one_secondary(), BOTTOM).is_empty());
    assert_eq!(
        bars.ops().names(),
        ["abm_new", "reserve_bottom"],
        "re-register only: no new window"
    );
    assert!(bars.is_live("secondary-bar-1"));
    bars.ops().clear();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    assert!(
        bars.ops().names().is_empty(),
        "registered again: the next reconcile is read-only"
    );
}

#[test]
fn a_failed_re_registration_tears_the_strip_down_and_backs_off() {
    let bars = backing_off_bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.mark_all_unregistered();
    bars.ops().fail.lock().unwrap().insert("abm_new");
    bars.ops().clear();
    let failed = bars.reconcile(true, &one_secondary(), BOTTOM);
    assert_eq!(failed, ["secondary-bar-1"]);
    assert!(
        !bars.ops().names().contains(&"abm_remove".to_owned()),
        "never registered: nothing to remove"
    );
    assert_eq!(bars.ops().count("destroy_window"), 1);
    assert_eq!(
        bars.ops().count("build_window"),
        0,
        "the device backs off before a rebuild"
    );
}

#[test]
fn turning_the_setting_off_while_unregistered_destroys_without_abm_remove() {
    let bars = backing_off_bars();
    bars.reconcile(true, &one_secondary(), BOTTOM);
    bars.mark_all_unregistered();
    bars.ops().clear();
    bars.reconcile(false, &one_secondary(), BOTTOM);
    assert_eq!(bars.ops().names(), ["destroy_window"]);
}

// ------------------------------------------------------------------------------------------ workspace coordinates

fn monitors_with_work() -> Vec<(String, Rect, Rect)> {
    vec![
        // Primary with a 30 px top bar and a 40 px bottom bar reserved.
        (
            "\\\\.\\DISPLAY1".to_owned(),
            rect(0, 0, 1920, 1080),
            rect(0, 30, 1920, 1040),
        ),
        // Secondary with a 200 px AppBar on its left edge.
        (
            "\\\\.\\DISPLAY2".to_owned(),
            rect(1920, 0, 3840, 1080),
            rect(2120, 0, 3840, 1080),
        ),
    ]
}

#[test]
fn workspace_rects_are_shifted_by_their_monitors_work_area_origin() {
    let monitors = monitors_with_work();
    // Mostly on DISPLAY2 (180 px vs 20 px): shifted by DISPLAY2's 200 px left work-area offset, still DISPLAY2.
    assert_eq!(
        monitor_key_for_workspace_rect(rect(1900, 100, 2100, 300), &monitors),
        "\\\\.\\DISPLAY2"
    );
    // Mostly on DISPLAY1 (120 px vs 80 px): DISPLAY1 has only a vertical offset, so it stays DISPLAY1.
    let bounds: Vec<(String, Rect)> = monitors.iter().map(|(d, m, _)| (d.clone(), *m)).collect();
    assert_eq!(
        plan::monitor_key_for_rect(rect(1800, 100, 2000, 300), &bounds),
        "\\\\.\\DISPLAY1"
    );
    assert_eq!(
        monitor_key_for_workspace_rect(rect(1800, 100, 2000, 300), &monitors),
        "\\\\.\\DISPLAY1",
        "DISPLAY1's work area starts at x 0: no horizontal shift there"
    );
}

#[test]
fn the_work_area_shift_can_move_a_restore_rect_onto_the_next_monitor() {
    let mut monitors = monitors_with_work();
    monitors.push((
        "\\\\.\\DISPLAY3".to_owned(),
        rect(0, 1080, 1920, 2160),
        rect(0, 1080, 1920, 2160),
    ));
    // Read as screen coordinates: 40 px on DISPLAY1, 20 px on DISPLAY3. In workspace coordinates DISPLAY1's 30 px
    // top bar pushes it to 1070..1130: 10 px on DISPLAY1, 50 px on DISPLAY3.
    let bounds: Vec<(String, Rect)> = monitors.iter().map(|(d, m, _)| (d.clone(), *m)).collect();
    assert_eq!(
        plan::monitor_key_for_rect(rect(100, 1040, 900, 1100), &bounds),
        "\\\\.\\DISPLAY1"
    );
    assert_eq!(
        monitor_key_for_workspace_rect(rect(100, 1040, 900, 1100), &monitors),
        "\\\\.\\DISPLAY3"
    );
}

#[test]
fn workspace_conversion_keeps_ordinary_rects_and_empty_input_safe() {
    let monitors = monitors_with_work();
    assert_eq!(
        monitor_key_for_workspace_rect(rect(100, 100, 900, 700), &monitors),
        "\\\\.\\DISPLAY1"
    );
    assert_eq!(
        monitor_key_for_workspace_rect(rect(2500, 100, 3000, 700), &monitors),
        "\\\\.\\DISPLAY2"
    );
    assert_eq!(monitor_key_for_workspace_rect(rect(0, 0, 10, 10), &[]), "");
    // Saturating shift: extreme coordinates never panic.
    let key = monitor_key_for_workspace_rect(
        rect(i32::MAX - 5, i32::MAX - 5, i32::MAX, i32::MAX),
        &monitors,
    );
    assert!(!key.is_empty());
}
