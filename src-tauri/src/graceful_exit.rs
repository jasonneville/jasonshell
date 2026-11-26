//! A one-way native exit request. Renderer liveness is not part of shutdown.

use crate::ipc::IpcError;
use std::{
    sync::{mpsc, Mutex},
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

#[derive(Default)]
pub(crate) struct ExitCoordinator {
    deadline: Mutex<Option<Instant>>,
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
        let watchdog = spawn_waiting("shell-exit-watchdog", move |deadline| {
            // Buffered log lines are flushed just ahead of the deadline, with a
            // budget smaller than the lead, so the hard-exit time is unchanged.
            let flush_at = deadline
                .checked_sub(crate::observability::EXIT_FLUSH_LEAD)
                .unwrap_or(deadline);
            wait_until(flush_at);
            crate::observability::flush_for_exit(crate::observability::EXIT_FLUSH_BUDGET);
            wait_until(deadline);
            hard_exit();
        })?;
        let restore = spawn_waiting("shell-exit-restore", move |_| restore())?;
        let cleanup = spawn_waiting("shell-exit-cleanup", cleanup)?;

        // The caller may have lost focus or been replaced during setup. A
        // rejection drops the senders without arming any of the waiting lanes.
        revalidate()?;
        let deadline = Instant::now() + DEADLINE;
        // The same lock gates tracking and resuming Quick Command roots. No
        // renderer acknowledgement or later cleanup result can reopen it.
        *accepted = Some(deadline);
        crate::observability::on_exit_accepted();
        let _ = watchdog.send(deadline);
        let _ = restore.send(deadline);
        let _ = cleanup.send(deadline);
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

fn wait_until(deadline: Instant) {
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::sleep(remaining);
    }
}

fn spawn_waiting(
    name: &str,
    run: impl FnOnce(Instant) + Send + 'static,
) -> Result<mpsc::Sender<Instant>, String> {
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
    for cleanup in [
        // State feed: every subscriber gets `closed{shutdown}`, the dispatchers stop and later subscriptions
        // are refused. It never waits for a worker, so a blocked source cannot hold the exit.
        crate::state_feed::shutdown,
        crate::quick_command_notification::shutdown,
        |_: &AppHandle| {
            let _ = crate::windows_key_hook::stop_and_drain_hotkeys();
        },
        |_: &AppHandle| {
            let _ = crate::task_windows::stop_and_drain_task_tracking();
        },
        |app: &AppHandle| {
            let _ = crate::speech_runtime::stop_and_drain_speech(app);
        },
        |app: &AppHandle| {
            let _ = app
                .state::<std::sync::Arc<crate::snipping::runtime::SnipRuntime>>()
                .stop_and_drain();
        },
        |app: &AppHandle| {
            let _ = crate::stack_popup::folder_watch::stop_and_drain(app);
        },
        |app: &AppHandle| {
            let _ = app
                .state::<crate::process_manager::SystemInfoRuntime>()
                .stop_and_drain();
        },
        |app: &AppHandle| stop_terminal(app, crate::shell_windows::TERMINAL_PANEL_LABEL),
        |app: &AppHandle| stop_terminal(app, crate::shell_windows::STACK_POPUP_LABEL),
        // Bounded (1 s) flush of the debounced command panel size; the 3 s
        // watchdog is independent of this lane.
        |_: &AppHandle| crate::command_panel::shutdown_command_panel_size_saver(),
        // Long-lived COM workers finish queued jobs, uninitialize COM and exit.
        |_: &AppHandle| crate::ipc::workers::shutdown_all(),
        // Clipboard history: the rows and the stored previews go first, then the data, then the listener
        // stops (a bounded wait), so nothing can be resolved or shown while the stop is in progress.
        |app: &AppHandle| crate::clipboard_history::stop_and_clear(app),
    ] as [fn(&AppHandle); 13]
    {
        let app = app.clone();
        let _ = thread::Builder::new().spawn(move || cleanup(&app));
    }
    let _ = crate::quick_commands::drain_owned_quick_commands(deadline);
}

#[cfg(windows)]
fn stop_terminal(app: &AppHandle, label: &str) {
    let state = app.state::<Mutex<crate::stack_popup::StackPopupRuntimeState>>();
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
