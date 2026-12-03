//! WIN-07: the shell bar resize runs off the UI thread and never holds the shell
//! runtime lock across an ABM_*, SPI_* or SetWindowPos call.
use super::*;
use std::cell::{Cell, RefCell};

fn rect(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

fn monitor() -> RECT {
    rect(0, 0, 1920, 1080)
}

fn baseline() -> RECT {
    rect(0, 0, 1920, 1040)
}

fn layout() -> ShellSurfaceLayout {
    ShellSurfaceLayout {
        monitor_rect: monitor(),
        top_hwnd: 1,
        bottom_hwnd: 2,
        top_rect: rect(0, 0, 1920, 28),
        bottom_rect: rect(0, 1032, 1920, 1080),
    }
}

fn committed_runtime() -> Mutex<ShellRuntimeState> {
    Mutex::new(ShellRuntimeState {
        baseline_work_area: Some(baseline()),
        shell_layout: Some(layout()),
        bar_heights_logical: Some((28.0, 48.0)),
        activation_phase: ActivationPhase::CommittedReserved,
        ..ShellRuntimeState::default()
    })
}

#[derive(Debug, PartialEq)]
enum Call {
    Reserve(isize),
    Work(RECT),
    Move(isize),
}

fn echo_reserve(hwnd: HWND, _edge: AppBarEdge, desired: RECT) -> AppResult<RECT> {
    let _ = hwnd;
    Ok(desired)
}

#[test]
fn resize_commits_layout_and_heights_and_returns_the_new_bottom_top() {
    let runtime = committed_runtime();
    let calls = RefCell::new(Vec::new());
    let bottom_top = resize_shell_bar_with(
        &runtime,
        &|| false,
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        |hwnd, edge, desired| {
            calls.borrow_mut().push(Call::Reserve(hwnd.0 as isize));
            echo_reserve(hwnd, edge, desired)
        },
        |work| {
            calls.borrow_mut().push(Call::Work(work));
            Ok(())
        },
        |hwnd, _| {
            calls.borrow_mut().push(Call::Move(hwnd.0 as isize));
            Ok(())
        },
    )
    .expect("resize succeeds");

    assert_eq!(bottom_top, 1032);
    assert_eq!(
        *calls.borrow(),
        [
            Call::Reserve(1),
            Call::Reserve(2),
            Call::Work(rect(0, 40, 1920, 1032)),
            Call::Move(1),
            Call::Move(2),
        ]
    );
    let state = runtime.lock().unwrap();
    assert_eq!(state.bar_heights_logical, Some((40.0, 48.0)));
    assert_eq!(state.shell_layout.unwrap().top_rect.bottom, 40);
}

#[test]
fn resize_never_holds_the_runtime_lock_across_native_calls() {
    let runtime = committed_runtime();
    let lock_free_checks = Cell::new(0);
    let probe = || {
        assert!(
            runtime.try_lock().is_ok(),
            "runtime lock held across a native AppBar/SPI/SetWindowPos call"
        );
        lock_free_checks.set(lock_free_checks.get() + 1);
    };
    resize_shell_bar_with(
        &runtime,
        &|| false,
        ShellBarResizeEdge::Bottom,
        60,
        60.0,
        1.0,
        |hwnd, edge, desired| {
            probe();
            echo_reserve(hwnd, edge, desired)
        },
        |_| {
            probe();
            Ok(())
        },
        |_, _| {
            probe();
            Ok(())
        },
    )
    .expect("resize succeeds");
    assert_eq!(lock_free_checks.get(), 5);
}

#[test]
fn resize_after_accepted_exit_touches_nothing() {
    let runtime = committed_runtime();
    let touched = Cell::new(false);
    let error = resize_shell_bar_with(
        &runtime,
        &|| true,
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        |_, _, desired| {
            touched.set(true);
            Ok(desired)
        },
        |_| {
            touched.set(true);
            Ok(())
        },
        |_, _| {
            touched.set(true);
            Ok(())
        },
    )
    .expect_err("exiting shell rejects resize");
    assert_eq!(error.to_string(), "JasonShell is exiting");
    assert!(!touched.get());
}

#[test]
fn exit_accepted_mid_resize_stops_further_effects_without_committing() {
    let runtime = committed_runtime();
    let exiting = Cell::new(false);
    let calls = RefCell::new(Vec::new());
    let error = resize_shell_bar_with(
        &runtime,
        &|| exiting.get(),
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        |hwnd, edge, desired| {
            calls.borrow_mut().push(Call::Reserve(hwnd.0 as isize));
            echo_reserve(hwnd, edge, desired)
        },
        |work| {
            calls.borrow_mut().push(Call::Work(work));
            exiting.set(true); // exit accepted right after the work-area write
            Ok(())
        },
        |hwnd, _| {
            calls.borrow_mut().push(Call::Move(hwnd.0 as isize));
            Ok(())
        },
    )
    .expect_err("resize aborts");
    assert_eq!(error.to_string(), "JasonShell is exiting");
    assert_eq!(
        *calls.borrow(),
        [
            Call::Reserve(1),
            Call::Reserve(2),
            Call::Work(rect(0, 40, 1920, 1032)),
            Call::Work(baseline()),
        ],
        "no window moves after exit; the work area is put back on the baseline"
    );
    let state = runtime.lock().unwrap();
    assert_eq!(state.shell_layout.unwrap().top_rect, rect(0, 0, 1920, 28));
    assert_eq!(state.bar_heights_logical, Some((28.0, 48.0)));
}

#[test]
fn cleanup_during_resize_is_detected_at_commit_and_never_overwritten() {
    let runtime = committed_runtime();
    let error = resize_shell_bar_with(
        &runtime,
        &|| false,
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        echo_reserve,
        |_| Ok(()),
        |hwnd, _| {
            if hwnd.0 as isize == 2 {
                // Cleanup lands between the last window move and the commit.
                runtime.lock().unwrap().cleaned_up = true;
            }
            Ok(())
        },
    )
    .expect_err("resize must not commit over a torn-down shell");
    assert_eq!(
        error.to_string(),
        "Shell AppBar layout changed during the resize"
    );
    let state = runtime.lock().unwrap();
    assert_eq!(state.shell_layout.unwrap().top_rect, rect(0, 0, 1920, 28));
}

#[test]
fn resize_is_rejected_when_fullscreen_released_the_appbars() {
    let runtime = committed_runtime();
    runtime.lock().unwrap().fullscreen_state = FullscreenAppBarState::Released;
    let error = resize_shell_bar_with(
        &runtime,
        &|| false,
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        echo_reserve,
        |_| Ok(()),
        |_, _| Ok(()),
    )
    .expect_err("released AppBars reject resize");
    assert!(error.to_string().contains("temporarily released"));
}

#[test]
fn transition_wait_ends_immediately_on_exit_and_times_out_when_busy() {
    let busy = FullscreenTransitionGuard::try_begin().expect("flag free in test");
    let started = Instant::now();
    assert_eq!(
        begin_resize_transition(&|| true, Duration::from_secs(5))
            .err()
            .map(|e| e.to_string()),
        Some("JasonShell is exiting".to_string())
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(begin_resize_transition(&|| false, Duration::from_millis(30)).is_err());
    drop(busy);
    assert!(begin_resize_transition(&|| false, Duration::from_millis(30)).is_ok());
}

#[test]
fn resize_command_is_async_on_the_blocking_pool() {
    let source = include_str!("appbar.rs");
    let command = source
        .split("pub async fn resize_shell_bar(")
        .nth(1)
        .expect("resize_shell_bar is an async command");
    let body = &command[..command
        .find("pub(crate) fn resize_shell_bar_for_app")
        .unwrap()];
    assert!(body.contains("SHELL_BAR_RESIZE_LANE"));
    assert!(body.contains(".await"));
}

fn crlf_free(source: &str) -> String {
    source.replace("\r\n", "\n")
}

#[test]
fn restore_lane_waits_out_a_busy_activation_instead_of_finishing_early() {
    let calls = Cell::new(0);
    let result = restore_on_shell_exit_with(
        || {
            calls.set(calls.get() + 1);
            if calls.get() < 4 {
                Err("Shell AppBar activation is in progress; cleanup is busy".into())
            } else {
                Ok(())
            }
        },
        Duration::from_secs(5),
        Duration::from_millis(1),
    );
    assert!(result.is_ok());
    assert_eq!(calls.get(), 4, "retried through the SideEffects phase");
}

#[test]
fn restore_lane_also_waits_for_a_cleanup_already_in_progress() {
    let calls = Cell::new(0);
    let result = restore_on_shell_exit_with(
        || {
            calls.set(calls.get() + 1);
            if calls.get() < 3 {
                Err("Shell AppBar cleanup is already in progress".into())
            } else {
                Ok(())
            }
        },
        Duration::from_secs(5),
        Duration::from_millis(1),
    );
    assert!(result.is_ok());
    assert_eq!(calls.get(), 3);
}

#[test]
fn restore_lane_gives_up_at_its_budget_and_does_not_retry_real_errors() {
    let busy = Cell::new(0);
    let started = Instant::now();
    let result = restore_on_shell_exit_with(
        || {
            busy.set(busy.get() + 1);
            Err("Shell AppBar activation is in progress; cleanup is busy".into())
        },
        Duration::from_millis(60),
        Duration::from_millis(5),
    );
    assert!(result.is_err());
    assert!(started.elapsed() >= Duration::from_millis(55));
    assert!(busy.get() > 1);

    let hard = Cell::new(0);
    let result = restore_on_shell_exit_with(
        || {
            hard.set(hard.get() + 1);
            Err("failed to remove tracked Shell AppBars".into())
        },
        Duration::from_secs(5),
        Duration::from_millis(1),
    );
    assert!(result.is_err());
    assert_eq!(hard.get(), 1);
}

#[test]
fn activation_worker_is_an_exit_lane_taken_before_the_thread_starts() {
    let source = crlf_free(include_str!("appbar.rs"));
    let production = source.split("\nmod tests {").next().unwrap();
    assert!(production.len() < source.len(), "test module marker found");
    let lane = production
        .find("start_lane(&app_handle, \"shell-activation\")")
        .expect("activation lane registered");
    let spawn = production
        .find(".name(\"jasonshell-shell-activation\".into())")
        .unwrap();
    assert!(lane < spawn, "guard exists before the worker thread");
    assert!(production.contains("let _activation_lane = activation_lane;"));
}

#[test]
fn resize_wakes_the_fullscreen_guard_after_releasing_the_transition_flag() {
    let source = crlf_free(include_str!("appbar.rs"));
    let production = source.split("\nmod tests {").next().unwrap();
    assert!(production.len() < source.len(), "test module marker found");
    let drop_at = production.find("drop(transition);").unwrap();
    let wake_at = production.find("pollers::wake_fullscreen();").unwrap();
    assert!(drop_at < wake_at);
    // The guard re-evaluates from state every poll, so a hide dropped while the
    // flag was taken is retried (state stays Reserved, target stays Hide).
    assert_eq!(
        fullscreen_sync_action_for_state(
            FullscreenAppBarState::Reserved,
            FullscreenGuardTarget::Hide
        ),
        FullscreenSyncAction::Hide
    );
}

#[test]
fn normal_resize_writes_the_work_area_once_through_the_forward_writer_only() {
    let runtime = committed_runtime();
    let forward = RefCell::new(Vec::new());
    let rollback = RefCell::new(Vec::new());
    resize_shell_bar_with_rollback(
        &runtime,
        &|| false,
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        echo_reserve,
        |work| {
            forward.borrow_mut().push(work);
            Ok(())
        },
        |work| {
            rollback.borrow_mut().push(work);
            Ok(())
        },
        |_, _| Ok(()),
    )
    .expect("resize succeeds");
    assert_eq!(*forward.borrow(), [rect(0, 40, 1920, 1032)]);
    assert!(rollback.borrow().is_empty(), "no rollback on success");
}

#[test]
fn abort_after_the_work_area_write_restores_the_baseline_through_the_rollback_writer() {
    let runtime = committed_runtime();
    let exiting = Cell::new(false);
    let forward = RefCell::new(Vec::new());
    let rollback = RefCell::new(Vec::new());
    let error = resize_shell_bar_with_rollback(
        &runtime,
        &|| exiting.get(),
        ShellBarResizeEdge::Top,
        40,
        40.0,
        1.0,
        echo_reserve,
        |work| {
            forward.borrow_mut().push(work);
            exiting.set(true); // exit accepted right after the forward write
            Ok(())
        },
        |work| {
            rollback.borrow_mut().push(work);
            Ok(())
        },
        |_, _| Ok(()),
    )
    .expect_err("resize aborts");
    assert_eq!(error.to_string(), "JasonShell is exiting");
    assert_eq!(*forward.borrow(), [rect(0, 40, 1920, 1032)]);
    assert_eq!(
        *rollback.borrow(),
        [baseline()],
        "the baseline goes to the rollback writer, never the forward one"
    );
}
