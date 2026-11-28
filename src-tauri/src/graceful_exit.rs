//! A one-way native exit request. Renderer liveness is not part of shutdown.

use crate::ipc::IpcError;
use std::{
    sync::{mpsc, Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, State, WebviewWindow};

#[cfg(all(test, windows))]
#[path = "../tests/fixtures/graceful_exit_owned_e2e.rs"]
mod owned_e2e;

const DEADLINE: Duration = Duration::from_secs(3);
const UNAVAILABLE: &str = "shutdown authority unavailable";

/// What a request to begin the graceful exit did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitRequest {
    /// This call armed the restore, cleanup and hard-exit lanes.
    Accepted,
    /// An earlier request already did; this call changed nothing.
    AlreadyAccepted,
}

/// Completion tracker for the exit lanes (restore, cleanup and each cleanup owner).
/// The watchdog waits on it with a deadline instead of always sleeping the full
/// budget: the process leaves as soon as every lane is done, and a lane still
/// running at the deadline is named in the log. No polling; a [`Condvar`] wakes
/// the waiter when a lane ends.
#[derive(Default)]
pub(crate) struct ExitLanes {
    running: Mutex<Vec<String>>,
    changed: Condvar,
}

/// Marks one lane as running until dropped (also when the lane panics).
pub(crate) struct LaneGuard {
    lanes: Arc<ExitLanes>,
    name: String,
}

impl ExitLanes {
    fn running(&self) -> MutexGuard<'_, Vec<String>> {
        // A panicking lane must never keep the exit waiting on a poisoned lock.
        self.running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn start(self: &Arc<Self>, name: impl Into<String>) -> LaneGuard {
        let name = name.into();
        self.running().push(name.clone());
        LaneGuard {
            lanes: Arc::clone(self),
            name,
        }
    }

    /// Blocks until no lane is running or `deadline` passes. Returns the names
    /// of the lanes still running (empty = all finished).
    pub(crate) fn wait_idle(&self, deadline: Instant) -> Vec<String> {
        let mut running = self.running();
        loop {
            if running.is_empty() {
                return Vec::new();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return running.clone();
            }
            running = self
                .changed
                .wait_timeout(running, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for LaneGuard {
    fn drop(&mut self) {
        let mut running = self.lanes.running();
        if let Some(index) = running.iter().position(|name| *name == self.name) {
            running.swap_remove(index);
        }
        drop(running);
        self.lanes.changed.notify_all();
    }
}

#[derive(Default)]
pub(crate) struct ExitCoordinator {
    deadline: Mutex<Option<Instant>>,
    lanes: Arc<ExitLanes>,
}

impl ExitCoordinator {
    #[cfg(all(test, windows))]
    fn request(
        &self,
        restore: impl FnOnce() + Send + 'static,
        cleanup: impl FnOnce(Instant) + Send + 'static,
        hard_exit: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        self.request_checked(|| Ok(()), restore, cleanup, hard_exit)
    }

    fn request_checked(
        &self,
        revalidate: impl FnOnce() -> Result<(), String>,
        restore: impl FnOnce() + Send + 'static,
        cleanup: impl FnOnce(Instant) + Send + 'static,
        hard_exit: impl FnOnce() + Send + 'static,
    ) -> Result<(), String> {
        self.request_outcome(revalidate, restore, cleanup, hard_exit)
            .map(|_| ())
    }

    /// [`Self::request_checked`] that also reports whether this call started the exit or one was already accepted.
    /// In the second case the passed closures are dropped unused, so a one-shot `hard_exit` never runs twice.
    fn request_outcome(
        &self,
        revalidate: impl FnOnce() -> Result<(), String>,
        restore: impl FnOnce() + Send + 'static,
        cleanup: impl FnOnce(Instant) + Send + 'static,
        hard_exit: impl FnOnce() + Send + 'static,
    ) -> Result<ExitRequest, String> {
        let mut accepted = self.deadline.lock().map_err(|_| UNAVAILABLE)?;
        if accepted.is_some() {
            return Ok(ExitRequest::AlreadyAccepted);
        }

        // Provision independent threads before accepting. Until the commit below,
        // a setup failure only drops senders; no effects are authorized.
        let lanes = Arc::clone(&self.lanes);
        let watchdog = spawn_waiting("jasonshell-exit-watchdog", move |deadline: Instant| {
            watchdog_wait(&lanes, deadline);
            hard_exit();
        })?;
        let restore = spawn_waiting(
            "jasonshell-exit-restore",
            move |(_, _lane): (Instant, LaneGuard)| restore(),
        )?;
        let cleanup = spawn_waiting(
            "jasonshell-exit-cleanup",
            move |(deadline, _lane): (Instant, LaneGuard)| cleanup(deadline),
        )?;

        // The caller may have lost focus or been replaced during setup. A
        // rejection drops the senders without arming any of the waiting lanes.
        revalidate()?;
        let deadline = Instant::now() + DEADLINE;
        // The same lock gates tracking and resuming Quick Command roots. No
        // renderer acknowledgement or later cleanup result can reopen it.
        *accepted = Some(deadline);
        crate::observability::on_exit_accepted();
        // Lanes are registered before the watchdog is armed, so it can never
        // observe an empty set while a lane is about to start.
        let restore_lane = self.lanes.start("restore");
        let cleanup_lane = self.lanes.start("cleanup");
        let _ = watchdog.send(deadline);
        let _ = restore.send((deadline, restore_lane));
        let _ = cleanup.send((deadline, cleanup_lane));
        Ok(ExitRequest::Accepted)
    }

    fn while_running<T>(&self, admit: impl FnOnce() -> T) -> Result<T, String> {
        let accepted = self.deadline.lock().map_err(|_| UNAVAILABLE)?;
        if accepted.is_some() {
            return Err("JasonShell is exiting".into());
        }
        Ok(admit())
    }
}

/// Returns when every lane finished or the deadline passed, whichever is first.
/// Buffered log lines are flushed just ahead of the deadline, with a budget
/// smaller than the lead, so the hard-exit time is unchanged. A lane still
/// running at the flush point is logged by name (it is the one the exit may cut
/// short), and again if it is still running at the deadline.
fn watchdog_wait(lanes: &ExitLanes, deadline: Instant) {
    let flush_at = deadline
        .checked_sub(crate::observability::EXIT_FLUSH_LEAD)
        .unwrap_or(deadline);
    let pending = lanes.wait_idle(flush_at);
    if !pending.is_empty() {
        tracing::warn!(
            lanes = %pending.join(","),
            "exit lanes still running at the log flush point; hard exit at the deadline"
        );
    }
    crate::observability::flush_for_exit(crate::observability::EXIT_FLUSH_BUDGET);
    let missed = lanes.wait_idle(deadline);
    if !missed.is_empty() {
        tracing::warn!(lanes = %missed.join(","), "exit lanes missed the deadline");
    }
}

fn spawn_waiting<T: Send + 'static>(
    name: &str,
    run: impl FnOnce(T) + Send + 'static,
) -> Result<mpsc::Sender<T>, String> {
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if let Ok(deadline) = rx.recv() {
                run(deadline);
            }
        })
        .map_err(|_| UNAVAILABLE)?;
    Ok(tx)
}

/// The old draft fence is gone. Already-admitted native actions may finish;
/// this only rejects new actions after the one-way request is accepted.
pub struct Admission;

pub fn admit_mutation(app: &AppHandle) -> Result<Admission, String> {
    while_running(app, || Admission)
}

pub(crate) fn while_running<T>(app: &AppHandle, admit: impl FnOnce() -> T) -> Result<T, String> {
    app.try_state::<ExitCoordinator>()
        .ok_or(UNAVAILABLE)?
        .while_running(admit)
}

/// Registers a long-running native worker as an exit lane: the watchdog will not
/// end the process while the guard lives (the 3 s deadline still bounds it). Take
/// it before the worker starts and drop it when the worker returns, panics included.
/// `None` only when no coordinator is managed (tests).
pub(crate) fn start_lane(app: &AppHandle, name: &str) -> Option<LaneGuard> {
    app.try_state::<ExitCoordinator>()
        .map(|coordinator| coordinator.lanes.start(name))
}

pub(crate) fn is_exit_accepted(app: &AppHandle) -> bool {
    app.try_state::<ExitCoordinator>()
        .is_some_and(|coordinator| {
            coordinator
                .deadline
                .lock()
                .is_ok_and(|deadline| deadline.is_some())
        })
}

// Still used locally by best-effort resource owners. These receipts never
// gate shell lifetime or reach the renderer.
pub(crate) struct DrainReceipt {
    pub finished: bool,
}

#[cfg(windows)]
fn cleanup_native_resources(app: AppHandle, deadline: Instant) {
    // Quick Commands has its own process-handle oracle and runs independently
    // of the other owners (and of the AppBar lane).
    // Every owner is a tracked lane: the watchdog ends the exit as soon as all of
    // them are done and names the ones still running at the deadline.
    let lanes = app
        .try_state::<ExitCoordinator>()
        .map(|coordinator| Arc::clone(&coordinator.lanes));
    for (name, cleanup) in [
        // State feed: every subscriber gets `closed{shutdown}`, the dispatchers stop and later subscriptions
        // are refused. It never waits for a worker, so a blocked source cannot hold the exit.
        ("state-feed", crate::state_feed::shutdown as fn(&AppHandle)),
        (
            "quick-command-notification",
            crate::quick_command_notification::shutdown,
        ),
        ("hotkeys", |_: &AppHandle| {
            let _ = crate::windows_key_hook::stop_and_drain_hotkeys();
        }),
        ("task-tracking", |_: &AppHandle| {
            let _ = crate::task_windows::stop_and_drain_task_tracking();
        }),
        ("speech", |app: &AppHandle| {
            let _ = crate::speech_runtime::stop_and_drain_speech(app);
        }),
        ("snipping", |app: &AppHandle| {
            let _ = app
                .state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
                .stop_and_drain();
        }),
        ("folder-watch", |app: &AppHandle| {
            let _ = crate::stack_popup::folder_watch::stop_and_drain(app);
        }),
        ("system-info", |app: &AppHandle| {
            let _ = app
                .state::<crate::process_manager::SystemInfoRuntime>()
                .stop_and_drain();
        }),
        ("terminal-panel", |app: &AppHandle| {
            stop_terminal(app, crate::shell_windows::TERMINAL_PANEL_LABEL)
        }),
        ("stack-popup-terminal", |app: &AppHandle| {
            stop_terminal(app, crate::shell_windows::STACK_POPUP_LABEL)
        }),
        // Bounded (1 s) flush of the debounced command panel size; the 3 s
        // watchdog is independent of this lane.
        ("command-panel-size", |_: &AppHandle| {
            crate::command_panel::shutdown_command_panel_size_saver()
        }),
        // Long-lived COM workers finish queued jobs, uninitialize COM and exit.
        ("com-workers", |_: &AppHandle| {
            crate::ipc::workers::shutdown_all()
        }),
        // Clipboard history: the rows and the stored previews go first, then the data, then the listener
        // stops (a bounded wait), so nothing can be resolved or shown while the stop is in progress.
        ("clipboard-history", |app: &AppHandle| {
            crate::clipboard_history::stop_and_clear(app)
        }),
    ] {
        let lane = lanes
            .as_ref()
            .map(|lanes| lanes.start(format!("cleanup:{name}")));
        let app = app.clone();
        let _ = thread::Builder::new()
            .name(format!("jasonshell-exit-{name}"))
            .spawn(move || {
                let _lane = lane;
                cleanup(&app)
            });
    }
    let _ = crate::quick_commands::drain_owned_quick_commands(deadline);
}

#[cfg(windows)]
fn stop_terminal(app: &AppHandle, label: &str) {
    let state = app.state::<Mutex<crate::stack_popup::StackTerminalState>>();
    let _ = crate::stack_popup::terminal::stop_terminal_sessions_for_target(app, &state, label);
}

#[cfg(windows)]
pub(crate) fn terminate_current_process() {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // TerminateProcess on this process bypasses UI callbacks and DLL detach,
    // which can deadlock if a stalled thread owns a lock needed by teardown.
    // SAFETY: the pseudo-handle identifies only this process and needs no close.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::abort(); // self-termination does not return on success
}

/// The one graceful exit every non-Settings requester shares: same restore lane (AppBars and taskbar), same cleanup
/// lanes, same 3 s deadline. Only the final lane differs per requester.
#[cfg(windows)]
fn begin_graceful_exit(
    app: &AppHandle,
    revalidate: impl FnOnce() -> Result<(), String>,
    hard_exit: impl FnOnce() + Send + 'static,
) -> Result<ExitRequest, String> {
    let coordinator = app.try_state::<ExitCoordinator>().ok_or(UNAVAILABLE)?;
    let restore_app = app.clone();
    let cleanup_app = app.clone();
    coordinator.request_outcome(
        revalidate,
        move || crate::appbar::restore_on_shell_exit(&restore_app),
        move |deadline| cleanup_native_resources(cleanup_app, deadline),
        hard_exit,
    )
}

/// The installer's confirmed "please exit" request (see `installer_exit`). Ends the process like Settings > Exit.
#[cfg(windows)]
pub(crate) fn request_exit_for_installer(app: &AppHandle) -> Result<ExitRequest, String> {
    begin_graceful_exit(app, || Ok(()), terminate_current_process)
}

/// A confirmed update install. The process still leaves through the full graceful exit: the already staged and hashed
/// installer (written to disk right after the download, never during the exit) is started by the FINAL lane, at the
/// deadline, after the AppBar and taskbar restore and the cleanup lanes had their whole budget. The lane only re-hashes
/// the held file, records the attempt and calls `ShellExecuteExW`, checks its result, and then ends the process with the
/// same `TerminateProcess` as a plain exit. (The plugin's own `install` is not used: it writes the package at this
/// moment, ignores the ShellExecute result and ends the process with `process::exit(0)`.)
#[cfg(windows)]
pub(crate) fn request_exit_for_update(
    app: &AppHandle,
    revalidate: impl FnOnce() -> Result<(), String>,
) -> Result<ExitRequest, String> {
    let install_app = app.clone();
    begin_graceful_exit(app, revalidate, move || {
        crate::updater::install_staged_update(&install_app);
        // The exit was accepted earlier, so the process ends whether or not the installer started.
        terminate_current_process();
    })
}

/// The embedded browser's process died, which the shell cannot repair in place.
/// The process still leaves through the full graceful exit. With `relaunch`, the FINAL lane starts one fresh copy of
/// this program (no arguments, no environment changes, no inherited stdio, no console window) just before it ends the
/// process; a spawn failure is ignored and the exit proceeds. The new copy waits for the single-instance mutex the old
/// one releases when it dies.
#[cfg(windows)]
pub(crate) fn request_exit_for_webview_failure(
    app: &AppHandle,
    relaunch: bool,
) -> Result<ExitRequest, String> {
    begin_graceful_exit(
        app,
        || Ok(()),
        move || {
            if relaunch {
                use crate::process_flags::CREATE_NO_WINDOW;
                use std::{os::windows::process::CommandExt, process::Stdio};
                // CREATE_NO_WINDOW is ignored together with DETACHED_PROCESS; both are kept so that neither a console
                // window nor an inherited console can appear.
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe)
                        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }
            }
            terminate_current_process();
        },
    )
}

#[tauri::command]
#[specta::specta]
pub(crate) fn request_shell_exit(
    window: WebviewWindow,
    coordinator: State<'_, ExitCoordinator>,
) -> Result<(), IpcError> {
    #[cfg(windows)]
    {
        let app = window.app_handle();
        use crate::windows_key_hook::authorize_settings_instance;
        let initial_caller = authorize_settings_instance(&window, app)?;
        let restore_app = app.clone();
        let cleanup_app = app.clone();
        let accepted = coordinator.request_checked(
            || {
                if authorize_settings_instance(&window, app)? != initial_caller {
                    return Err("Unauthorized Settings instance".into());
                }
                Ok(())
            },
            move || crate::appbar::restore_on_shell_exit(&restore_app),
            move |deadline| cleanup_native_resources(cleanup_app, deadline),
            terminate_current_process,
        );
        if accepted.is_ok() {
            // Exit admission: no lazy window is created or opened from here on, and the
            // registry's timer thread stops.
            crate::lazy_windows::begin_exit(app);
        }
        accepted.map_err(IpcError::from)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, coordinator);
        Err("shell exit is only supported on Windows".into())
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    #[test]
    fn empty_lane_set_is_idle_at_once() {
        let lanes = ExitLanes::default();
        let started = Instant::now();
        assert!(lanes.wait_idle(started + Duration::from_secs(5)).is_empty());
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn wait_ends_when_the_last_lane_finishes_not_at_the_deadline() {
        let lanes = Arc::new(ExitLanes::default());
        let first = lanes.start("restore");
        let second = lanes.start("cleanup");
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            drop(first);
            thread::sleep(Duration::from_millis(40));
            drop(second);
        });
        let started = Instant::now();
        assert!(lanes.wait_idle(started + Duration::from_secs(5)).is_empty());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "woke at {:?}, long before the 5 s deadline",
            started.elapsed()
        );
        worker.join().unwrap();
    }

    #[test]
    fn a_lane_past_the_deadline_is_named() {
        let lanes = Arc::new(ExitLanes::default());
        let _done = lanes.start("restore");
        drop(lanes.start("quick"));
        let _slow = lanes.start("cleanup:speech");
        let mut missed = lanes.wait_idle(Instant::now() + Duration::from_millis(50));
        missed.sort();
        assert_eq!(missed, ["cleanup:speech", "restore"]);
    }

    #[test]
    fn a_panicking_lane_does_not_hold_the_exit() {
        let lanes = Arc::new(ExitLanes::default());
        let guard = lanes.start("cleanup:panics");
        let result = thread::spawn(move || {
            let _guard = guard;
            panic!("lane failed");
        })
        .join();
        assert!(result.is_err());
        assert!(lanes
            .wait_idle(Instant::now() + Duration::from_secs(1))
            .is_empty());
    }

    #[test]
    fn watchdog_returns_early_when_lanes_finish_and_at_the_deadline_otherwise() {
        let lanes = Arc::new(ExitLanes::default());
        let quick = lanes.start("restore");
        let started = Instant::now();
        let deadline = started + Duration::from_millis(1200);
        let finisher = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            drop(quick);
        });
        watchdog_wait(&lanes, deadline);
        assert!(started.elapsed() < Duration::from_millis(900), "early exit");
        finisher.join().unwrap();

        let _stuck = lanes.start("cleanup:stuck");
        let started = Instant::now();
        let deadline = started + Duration::from_millis(400);
        watchdog_wait(&lanes, deadline);
        assert!(
            started.elapsed() >= Duration::from_millis(380),
            "waited for the deadline"
        );
    }

    #[test]
    fn production_watchdog_no_longer_sleeps_the_whole_budget() {
        let production = production_source();
        assert!(!production.contains("fn wait_until"));
        assert!(production.contains("lanes.wait_idle(deadline)"));
        assert!(production.contains("TerminateProcess"));
    }

    /// This file's production text with CRLF normalized; the split must find the
    /// marker so the source assertions below can never pass vacuously.
    fn production_source() -> String {
        let source = include_str!("graceful_exit.rs").replace("\r\n", "\n");
        let marker = "#[cfg(test)]\nmod lane_tests";
        let at = source.find(marker).expect("lane_tests marker present");
        source[..at].to_string()
    }

    #[test]
    fn a_held_lane_guard_keeps_the_hard_exit_from_running_until_released() {
        let coordinator = ExitCoordinator::default();
        let held = coordinator.lanes.start("shell-activation");
        let (tx, rx) = mpsc::channel();
        let outcome = coordinator.request_outcome(
            || Ok(()),
            || {},
            |_| {},
            move || {
                let _ = tx.send(Instant::now());
            },
        );
        assert_eq!(outcome, Ok(ExitRequest::Accepted));
        assert!(
            rx.recv_timeout(Duration::from_millis(600)).is_err(),
            "restore and cleanup are done, but the held lane must hold the exit"
        );
        let released = Instant::now();
        drop(held);
        let exited = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("exit runs once the lane is released");
        assert!(exited >= released);
    }

    #[test]
    fn every_cleanup_owner_and_the_activation_worker_hold_a_lane() {
        let production = production_source();
        // Exit-time owners are spawned only by the tracked loop in
        // `cleanup_native_resources`; a bare `thread::Builder::new().spawn` there
        // would be an untracked owner the watchdog could cut short.
        let cleanup = &production[production.find("fn cleanup_native_resources").unwrap()
            ..production.find("fn stop_terminal").unwrap()];
        assert_eq!(
            cleanup.matches(".spawn(").count(),
            1,
            "one tracked spawn site"
        );
        assert!(cleanup.contains("lanes.start(format!(\"cleanup:{name}\"))"));
        assert!(cleanup.contains("let _lane = lane;"));
        // Restore and cleanup lanes are registered before the watchdog is armed.
        assert!(production.contains("self.lanes.start(\"restore\")"));
        assert!(production.contains("self.lanes.start(\"cleanup\")"));
        // Signal-only owners finish their user-visible effect before returning:
        // `state_feed::shutdown` closes every subscriber synchronously (its detached
        // dispatchers are cut by design), `quick_command_notification::shutdown`
        // only drops audio and posts a cosmetic navigation hint, and
        // `request_taskbar_reconcile` merely wakes guards already told to stop.
    }
}
