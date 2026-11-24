//! Unit tests for `watchdog`.

use super::*;
use std::collections::VecDeque;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn command_args_roundtrip_through_strict_parser() {
    let args = command_args(4242, 133_456_789_012_345_678);
    assert_eq!(
        parse_args(&args),
        Ok(WatchdogArgs {
            parent_pid: 4242,
            parent_start: 133_456_789_012_345_678
        })
    );
}

#[test]
fn parser_rejects_every_non_exact_shape() {
    let good = command_args(4242, 99);
    assert!(parse_args(&good).is_ok());

    let mut extra = good.clone();
    extra.push("--extra".into());
    assert!(parse_args(&extra).is_err());
    assert!(parse_args(&good[..4]).is_err());
    assert!(parse_args(&[]).is_err());

    let mut swapped = good.clone();
    swapped.swap(1, 3);
    assert!(parse_args(&swapped).is_err());

    for bad_pid in [
        "+4242",
        " 4242",
        "04242",
        "0x10",
        "-1",
        "",
        "4242 ",
        "99999999999",
    ] {
        let mut args = good.clone();
        args[2] = bad_pid.to_string();
        assert!(
            parse_args(&args).is_err(),
            "pid {bad_pid:?} must be rejected"
        );
    }
    for bad_start in ["0", "007", "-5", "1e3", ""] {
        let mut args = good.clone();
        args[4] = bad_start.to_string();
        assert!(
            parse_args(&args).is_err(),
            "start {bad_start:?} must be rejected"
        );
    }
    let mut zero_pid = good.clone();
    zero_pid[2] = "0".into();
    assert!(parse_args(&zero_pid).is_err());
}

#[test]
fn parser_refuses_to_watch_itself() {
    let args = command_args(std::process::id(), 5);
    assert!(parse_args(&args).is_err());
}

#[test]
fn any_mention_of_the_flag_is_a_watchdog_invocation() {
    assert!(is_watchdog_invocation(&strings(&[WATCHDOG_FLAG])));
    assert!(is_watchdog_invocation(&strings(&["x", WATCHDOG_FLAG, "y"])));
    assert!(!is_watchdog_invocation(&strings(&[
        "--internal-shell-watchdo"
    ])));
    assert!(!is_watchdog_invocation(&[]));
}

fn marker(owner: Option<u32>, start: Option<u64>) -> MarkerData {
    MarkerData {
        v2: owner.is_some(),
        owner_pid: owner,
        owner_start: start,
        work_area: None,
        monitor: None,
    }
}

#[test]
fn decision_table() {
    let (pid, start) = (100, 5000);
    let nobody_alive = |_: u32, _: Option<u64>| false;
    let everybody_alive = |_: u32, _: Option<u64>| true;
    // No marker => clean exit (or never hid anything): do nothing.
    assert_eq!(
        decide(None, pid, start, nobody_alive),
        Decision::DoNothing(NoRestoreReason::NoMarker)
    );
    // Legacy marker => restore (conservative).
    assert_eq!(
        decide(Some(&marker(None, None)), pid, start, everybody_alive),
        Decision::Restore
    );
    // Marker names this shell => restore.
    assert_eq!(
        decide(
            Some(&marker(Some(100), Some(5000))),
            pid,
            start,
            everybody_alive
        ),
        Decision::Restore
    );
    // Owner without start time still matches on pid.
    assert_eq!(
        decide(Some(&marker(Some(100), None)), pid, start, everybody_alive),
        Decision::Restore
    );
    // A different LIVE shell re-hid it: hands off.
    assert_eq!(
        decide(
            Some(&marker(Some(200), Some(9000))),
            pid,
            start,
            everybody_alive
        ),
        Decision::DoNothing(NoRestoreReason::OtherOwner)
    );
    // The other owner is dead too: its marker is stale, restore.
    assert_eq!(
        decide(
            Some(&marker(Some(200), Some(9000))),
            pid,
            start,
            nobody_alive
        ),
        Decision::Restore
    );
    // Same PID, different creation time => a different (recycled) process.
    assert_eq!(
        decide(
            Some(&marker(Some(100), Some(7777))),
            pid,
            start,
            everybody_alive
        ),
        Decision::DoNothing(NoRestoreReason::OtherOwner)
    );
    assert_eq!(
        decide(
            Some(&marker(Some(100), Some(7777))),
            pid,
            start,
            nobody_alive
        ),
        Decision::Restore
    );
}

#[test]
fn marker_clearing_requires_verified_visibility_and_work_area() {
    use WorkAreaCheck::*;
    for ok in [NotRecorded, Matches, MonitorChanged] {
        assert!(can_clear_marker(true, ok), "{ok:?}");
        assert!(!can_clear_marker(false, ok), "{ok:?} with hidden taskbar");
    }
    for bad in [Mismatch, Unreadable] {
        assert!(!can_clear_marker(true, bad), "{bad:?}");
    }
}

#[test]
fn dpi_unaware_watchdog_never_concludes_the_monitor_changed() {
    let recorded = [0, 0, 2560, 1440];
    // At 150% an unaware process would see 1707x960: a naive comparison reads
    // that as "monitor changed" and would skip the restore AND clear the marker.
    let virtualized = Some([0, 0, 1707, 960]);
    assert_eq!(
        monitor_check(false, recorded, virtualized),
        MonitorCheck::Unknowable
    );
    assert_eq!(
        monitor_check(false, recorded, None),
        MonitorCheck::Unknowable
    );
    assert_eq!(
        monitor_check(true, recorded, None),
        MonitorCheck::Unknowable
    );
    assert_eq!(
        monitor_check(true, recorded, Some(recorded)),
        MonitorCheck::Same
    );
    assert_eq!(
        monitor_check(true, recorded, virtualized),
        MonitorCheck::Changed
    );
}

#[test]
fn unknowable_monitor_keeps_the_marker_via_unreadable() {
    // Unknowable maps to Unreadable in the real ops; Unreadable never clears.
    assert!(!can_clear_marker(true, WorkAreaCheck::Unreadable));
}

#[test]
fn the_watchdog_requests_per_monitor_v2_awareness() {
    // The test process may already be aware (or not); either way the helper
    // must report awareness consistently and never panic.
    let first = ensure_per_monitor_aware_v2();
    let second = ensure_per_monitor_aware_v2();
    assert_eq!(first, second);
}

/// Scripted desktop for the orchestration tests.
#[derive(Default)]
struct FakeOps {
    markers: VecDeque<Option<MarkerData>>,
    last_marker: Option<MarkerData>,
    alive: bool,
    new_instance: VecDeque<bool>,
    show: VecDeque<bool>,
    work_area: VecDeque<WorkAreaCheck>,
    clear_result: Option<std::io::Result<bool>>,
    log: Vec<&'static str>,
    cleared_against: Option<MarkerData>,
}

impl RestoreOps for FakeOps {
    fn read_marker(&mut self) -> Option<MarkerData> {
        self.log.push("read");
        if let Some(next) = self.markers.pop_front() {
            self.last_marker = next;
        }
        self.last_marker.clone()
    }
    fn owner_alive(&mut self, _: u32, _: Option<u64>) -> bool {
        self.alive
    }
    fn new_instance_running(&mut self) -> bool {
        self.log.push("instance?");
        self.new_instance.pop_front().unwrap_or(false)
    }
    fn show_taskbars(&mut self) -> bool {
        self.log.push("show");
        self.show.pop_front().unwrap_or(true)
    }
    fn restore_work_area(&mut self, _: &MarkerData) -> WorkAreaCheck {
        self.log.push("work_area");
        self.work_area.pop_front().unwrap_or(WorkAreaCheck::Matches)
    }
    fn clear_marker_if_unchanged(&mut self, expected: &MarkerData) -> std::io::Result<bool> {
        self.log.push("clear");
        self.cleared_against = Some(expected.clone());
        self.clear_result.take().unwrap_or(Ok(true))
    }
    fn pause(&mut self, _: Duration) {
        self.log.push("pause");
    }
}

fn ours() -> MarkerData {
    marker(Some(100), Some(5000))
}

fn run(ops: &mut FakeOps, attempts: u32) -> RestoreOutcome {
    restore_with(ops, 100, 5000, attempts, Duration::ZERO)
}

#[test]
fn restore_clears_marker_only_after_both_checks_pass() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 3), RestoreOutcome::Cleared);
    assert_eq!(ops.log.last(), Some(&"clear"));
    assert_eq!(ops.cleared_against, Some(ours()));
}

#[test]
fn restore_retries_until_verified_and_never_clears_early() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        show: VecDeque::from([false, true, true]),
        work_area: VecDeque::from([
            WorkAreaCheck::Matches,
            WorkAreaCheck::Mismatch,
            WorkAreaCheck::Matches,
        ]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 5), RestoreOutcome::Cleared);
    assert_eq!(ops.log.iter().filter(|entry| **entry == "clear").count(), 1);
    assert_eq!(ops.log.iter().filter(|entry| **entry == "pause").count(), 2);
}

#[test]
fn restore_gives_up_leaving_the_marker_when_verification_never_passes() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        work_area: VecDeque::from([WorkAreaCheck::Mismatch; 3]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 3), RestoreOutcome::Incomplete);
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn unreadable_work_area_never_clears() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        work_area: VecDeque::from([WorkAreaCheck::Unreadable; 2]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 2), RestoreOutcome::Incomplete);
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn failed_marker_removal_is_reported_incomplete() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        clear_result: Some(Err(std::io::Error::other("denied"))),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 1), RestoreOutcome::Incomplete);
}

#[test]
fn a_marker_that_changed_before_the_delete_is_not_deleted() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        clear_result: Some(Ok(false)),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 1), RestoreOutcome::NotOurs);
}

#[test]
fn ownership_change_between_attempts_stops_the_restore() {
    // Attempt 1: our marker, but the taskbar could not be verified. Before
    // attempt 2 a new shell re-hid the taskbar and rewrote the marker.
    let theirs = marker(Some(777), Some(8888));
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours()), Some(theirs)]),
        alive: true,
        show: VecDeque::from([false]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 5), RestoreOutcome::NotOurs);
    assert_eq!(
        ops.log.iter().filter(|entry| **entry == "show").count(),
        1,
        "the second attempt must not show the new shell's hidden taskbar"
    );
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn ownership_change_right_before_the_delete_stops_the_restore() {
    let theirs = marker(Some(777), Some(8888));
    let mut ops = FakeOps {
        // attempt start: ours; just before delete: someone else's.
        markers: VecDeque::from([Some(ours()), Some(theirs)]),
        alive: true,
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 3), RestoreOutcome::NotOurs);
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn marker_removed_by_someone_else_ends_the_restore() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours()), None]),
        show: VecDeque::from([false]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 5), RestoreOutcome::NotOurs);
}

#[test]
fn a_new_shell_instance_holding_the_mutex_aborts_before_touching_anything() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        new_instance: VecDeque::from([true]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 3), RestoreOutcome::NewInstance);
    assert!(!ops.log.contains(&"show"));
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn a_new_shell_appearing_before_the_delete_aborts_the_clear() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        new_instance: VecDeque::from([false, true]),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 3), RestoreOutcome::NewInstance);
    assert!(!ops.log.contains(&"clear"));
}

#[test]
fn stale_marker_of_a_dead_other_owner_is_restored() {
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(marker(Some(555), Some(1234)))]),
        alive: false,
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 2), RestoreOutcome::Cleared);
}

#[test]
fn compare_and_delete_never_deletes_without_the_marker_lock() {
    let expected = ours();
    let mut deleted = false;
    let result = compare_and_delete(false, Some(expected.clone()), &expected, || {
        deleted = true;
        Ok(())
    });
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    assert!(!deleted);

    // A lock timeout surfaces as Incomplete through restore_with.
    let mut ops = FakeOps {
        markers: VecDeque::from([Some(ours())]),
        clear_result: Some(Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))),
        ..Default::default()
    };
    assert_eq!(run(&mut ops, 1), RestoreOutcome::Incomplete);
}

#[test]
fn compare_and_delete_decisions() {
    let expected = ours();
    let mut deleted = 0;
    let mut del = || {
        deleted += 1;
        Ok(())
    };
    assert!(compare_and_delete(true, Some(expected.clone()), &expected, &mut del).unwrap());
    assert!(!compare_and_delete(true, Some(marker(Some(9), None)), &expected, &mut del).unwrap());
    assert!(compare_and_delete(true, None, &expected, &mut del).unwrap());
    assert_eq!(deleted, 1, "only an unchanged marker is deleted");
}

#[test]
fn marker_file_reading_handles_legacy_v2_and_missing() {
    let dir = std::env::temp_dir().join(format!(
        "jasonshell-watchdog-marker-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(crate::explorer::HIDDEN_MARKER_FILE_NAME);

    assert_eq!(read_marker_from(&dir), None, "missing marker");

    std::fs::write(&file, b"hidden\n").unwrap();
    assert_eq!(read_marker_from(&dir), Some(MarkerData::default()));

    let v2 = MarkerData {
        v2: true,
        owner_pid: Some(77),
        owner_start: Some(88),
        work_area: Some([0, 0, 1920, 1040]),
        monitor: Some([0, 0, 1920, 1080]),
    };
    std::fs::write(&file, marker::render(&v2)).unwrap();
    assert_eq!(read_marker_from(&dir), Some(v2));

    let _ = std::fs::remove_dir_all(&dir);
}
