//! RS-05 (event-driven scheduler) and RS-18 (in-process fixed-drive probe) acceptance.
use super::native_runtime::{next_wait, Wake};
use super::system_info::*;
use super::volume_probe::{self, InProcessOutcome};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn active_inner() -> (Arc<Mutex<RuntimeInner>>, u64, u64) {
    let inner = Arc::new(Mutex::new(RuntimeInner::default()));
    let (generation, revision) = {
        let mut state = inner.lock().unwrap();
        let opened = state.coordinator.open(None).unwrap();
        let context = state
            .coordinator
            .activate(
                opened.open_generation,
                opened.tab_revision + 1,
                ProcessManagerTab::SystemInfo,
                true,
                true,
            )
            .unwrap();
        (context.open_generation, context.tab_revision)
    };
    (inner, generation, revision)
}

#[test]
fn next_due_reports_soonest_free_lane_only_on_active_system_info() {
    let mut coordinator = Coordinator::default();
    assert_eq!(
        coordinator.next_due_in(0),
        None,
        "hidden: nothing to wait for"
    );
    let opened = coordinator.open(None).unwrap();
    assert_eq!(
        coordinator.next_due_in(0),
        None,
        "Processes tab: scheduler parks"
    );
    let context = coordinator
        .activate(
            opened.open_generation,
            opened.tab_revision + 1,
            ProcessManagerTab::SystemInfo,
            true,
            true,
        )
        .unwrap();
    assert_eq!(
        coordinator.next_due_in(0),
        Some(0),
        "all lanes due on activation"
    );
    for lane in [Lane::Live, Lane::Storage, Lane::Inventory] {
        let token = coordinator
            .admit(
                lane,
                context.open_generation,
                context.tab_revision,
                100,
                true,
                true,
            )
            .unwrap();
        assert!(coordinator.complete(token, 100));
    }
    // Live 2 s, Storage 15 s, Inventory 60 s after completion at 100 ms.
    assert_eq!(coordinator.next_due_in(100), Some(2_000));
    assert_eq!(coordinator.next_due_in(1_500), Some(600));
    assert_eq!(
        coordinator.next_due_in(5_000),
        Some(0),
        "overdue saturates to zero"
    );
    // A lane in flight is waited on through completion, not a timer.
    let token = coordinator
        .admit(
            Lane::Live,
            context.open_generation,
            context.tab_revision,
            5_000,
            true,
            true,
        )
        .unwrap();
    assert_eq!(coordinator.next_due_in(5_000), Some(10_100));
    let _ = token;
}

#[test]
fn next_wait_parks_unless_a_due_time_is_known() {
    assert_eq!(
        next_wait(false, Some(0)),
        None,
        "inactive parks regardless of due"
    );
    assert_eq!(
        next_wait(true, None),
        None,
        "only in-flight lanes: wake on completion"
    );
    assert_eq!(
        next_wait(true, Some(1_800)),
        Some(Duration::from_millis(1_800))
    );
    assert!(
        next_wait(true, Some(0)).unwrap() >= Duration::from_millis(25),
        "a floor prevents a spin loop"
    );
}

#[test]
fn wake_never_loses_a_notification_and_honours_timeout() {
    let wake = Arc::new(Wake::default());
    let ticket = wake.ticket();
    wake.notify();
    let started = Instant::now();
    wake.wait(ticket, None);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "stale ticket returns at once"
    );

    let ticket = wake.ticket();
    let started = Instant::now();
    wake.wait(ticket, Some(Duration::from_millis(80)));
    assert!(
        started.elapsed() >= Duration::from_millis(70),
        "timeout elapsed"
    );

    let ticket = wake.ticket();
    let remote = wake.clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        remote.notify();
    });
    let started = Instant::now();
    wake.wait(ticket, None);
    assert!(started.elapsed() < Duration::from_secs(5));
    handle.join().unwrap();
}

#[test]
fn in_process_probe_publishes_and_releases_its_slot() {
    let (inner, generation, revision) = active_inner();
    let (work, token) = {
        let mut state = inner.lock().unwrap();
        let work = state
            .coordinator
            .admit(Lane::Storage, generation, revision, 0, true, true)
            .unwrap();
        let token = state
            .probes
            .reserve("C:\\", generation, revision, 0)
            .unwrap();
        (work, token)
    };
    let outcome = volume_probe::run_bounded_in_process(
        &inner,
        work,
        token,
        Duration::from_millis(1_500),
        || volume_probe::unavailable_for_test("C:\\"),
    );
    assert!(matches!(outcome, InProcessOutcome::Published(root) if root.root == "C:\\"));
    assert!(
        inner
            .lock()
            .unwrap()
            .probes
            .reserve("C:\\", generation, revision, 1)
            .is_some(),
        "slot released after publish"
    );
}

#[test]
fn overrunning_in_process_probe_keeps_its_slot_until_the_thread_really_finishes() {
    let (inner, generation, revision) = active_inner();
    let (work, token) = {
        let mut state = inner.lock().unwrap();
        let work = state
            .coordinator
            .admit(Lane::Storage, generation, revision, 0, true, true)
            .unwrap();
        let token = state
            .probes
            .reserve("C:\\", generation, revision, 0)
            .unwrap();
        (work, token)
    };
    let outcome = volume_probe::run_bounded_in_process(
        &inner,
        work,
        token,
        Duration::from_millis(40),
        || {
            std::thread::sleep(Duration::from_millis(500));
            volume_probe::unavailable_for_test("C:\\")
        },
    );
    assert!(matches!(outcome, InProcessOutcome::TimedOut));
    assert!(
        inner
            .lock()
            .unwrap()
            .probes
            .reserve("C:\\", generation, revision, 50)
            .is_none(),
        "a probe still running must not report its slot free"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if inner
            .lock()
            .unwrap()
            .probes
            .reserve("C:\\", generation, revision, 600)
            .is_some()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "slot released once the thread finished"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn retired_context_discards_in_process_probe_result() {
    let (inner, generation, revision) = active_inner();
    let (work, token) = {
        let mut state = inner.lock().unwrap();
        let work = state
            .coordinator
            .admit(Lane::Storage, generation, revision, 0, true, true)
            .unwrap();
        let token = state
            .probes
            .reserve("C:\\", generation, revision, 0)
            .unwrap();
        (work, token)
    };
    let retire = inner.clone();
    let outcome = volume_probe::run_bounded_in_process(
        &inner,
        work,
        token,
        Duration::from_millis(1_500),
        move || {
            retire.lock().unwrap().suspend();
            volume_probe::unavailable_for_test("C:\\")
        },
    );
    assert!(matches!(outcome, InProcessOutcome::Discarded));
    // The thread releases the slot itself; allow it to finish.
    let deadline = Instant::now() + Duration::from_secs(5);
    while inner
        .lock()
        .unwrap()
        .probes
        .reserve("C:\\", generation, revision, 2)
        .is_none()
    {
        assert!(Instant::now() < deadline, "slot released after discard");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn only_fixed_drives_probe_in_process() {
    let system = format!(
        "{}\\",
        std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into())
    );
    assert!(
        volume_probe::probes_in_process(&system),
        "system drive is DRIVE_FIXED"
    );
    assert!(
        !volume_probe::probes_in_process("?:\\"),
        "unknown stays on the killable helper"
    );
    let result = volume_probe::probe_root(&system);
    assert_eq!(result.kind, "fixed");
    assert!(matches!(result.total_bytes.state, SampleState::Ready));
}
