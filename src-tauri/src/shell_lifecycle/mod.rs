//! Shell lifecycle for the Explorer-companion boundary (audit WIN-01/02/03/08/09/
//! 19/20/21/31).
//!
//! ```text
//!  Explorer / OS ──► lifecycle window (own thread)  ┐
//!  Explorer ──ABN_*► bar subclass (main thread)     ├─► bounded Mailbox ─► Worker
//!                                                    ┘        │             │
//!                       classify only, no locks, no IPC       │      Planner (pure,
//!                                                             │      debounce/coalesce)
//!                                                             ▼             │
//!                                       AppExecutor ◄── Plan ◄──────────────┘
//!                                   (appbar::lifecycle_ops, explorer, tray, hooks)
//! ```
//!
//! - `events`, `planner`, `marker` and the decision parts of `watchdog` and
//!   `forward` are pure and unit-tested without touching the desktop.
//! - `window` / `worker` / `executor` are the runtime; `appbar_ops` is compiled
//!   as a child of `appbar` to reuse its private primitives.
//! - `single_instance` and `watchdog` are process-level: the instance mutex and
//!   forwarding pipe, and the out-of-process crash restorer.

pub mod events;
pub mod forward;
pub mod installer_helper;
pub mod marker;
pub mod planner;
pub mod pollers;
pub mod single_instance;
pub mod watchdog;
pub mod window;
pub mod worker;

mod executor;
pub(crate) mod win;

use crate::sync_ext::LockExt;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use tauri::{AppHandle, WebviewWindow};

static SESSION_ENDING: AtomicBool = AtomicBool::new(false);

/// The Windows session is ending (logoff or shutdown): set on `WM_QUERYENDSESSION` and `WM_ENDSESSION(TRUE)`,
/// cleared on `WM_ENDSESSION(FALSE)` (another app vetoed). Observation only; no lifecycle behaviour depends on it.
pub(crate) fn session_ending() -> bool {
    SESSION_ENDING.load(Ordering::Acquire)
}

pub(crate) fn set_session_ending(ending: bool) {
    SESSION_ENDING.store(ending, Ordering::Release);
}

struct Runtime {
    window: Option<window::LifecycleWindow>,
    worker: Option<worker::Worker>,
    mailbox: Option<std::sync::Arc<worker::Mailbox>>,
}

/// Set when a verification was requested before `install` finished.
static VERIFY_PENDING: AtomicBool = AtomicBool::new(false);

/// Asks the worker for one verification pass. AppBar activation finishes on a
/// worker thread; lifecycle events handled before its commit are skipped, so
/// the commit calls this. If `install` has not completed yet it posts on finish.
pub(crate) fn request_verification() {
    let posted = RUNTIME
        .lock_or_recover()
        .as_ref()
        .and_then(|runtime| runtime.mailbox.clone())
        .map(|mailbox| mailbox.post(events::LifecycleEvent::DisplayChange))
        .is_some();
    if !posted {
        VERIFY_PENDING.store(true, Ordering::Release);
    }
}

/// Asks the worker to reconcile the opt-in secondary-monitor strips (after a committed settings save, after the
/// primary activation commits). Never blocks; a no-op before `install` (the install pass relayouts anyway).
pub(crate) fn request_secondary_reconcile() {
    if let Some(mailbox) = RUNTIME
        .lock_or_recover()
        .as_ref()
        .and_then(|runtime| runtime.mailbox.clone())
    {
        mailbox.post(events::LifecycleEvent::SecondaryBarsRequested);
    }
}

/// Asks the worker to reconcile the secondary strips at `at` (a device's failure backoff ends then). Never blocks;
/// a no-op before `install`.
pub(crate) fn request_secondary_reconcile_at(at: std::time::Instant) {
    if let Some(mailbox) = RUNTIME
        .lock_or_recover()
        .as_ref()
        .and_then(|runtime| runtime.mailbox.clone())
    {
        mailbox.post(events::LifecycleEvent::SecondaryBarsRetry { at });
    }
}

/// Subclasses a freshly built secondary strip like the primary bars: its `ABN_*` callbacks reach the planner and
/// its `WM_ACTIVATE`/`WM_WINDOWPOSCHANGED` are forwarded to Explorer as `ABM_ACTIVATE`/`ABM_WINDOWPOSCHANGED`.
/// UI thread only (the thread that owns the window). Without an installed lifecycle the strip still works; it only
/// misses those notifications.
pub(crate) fn subclass_secondary_bar(hwnd: isize) {
    let Some(mailbox) = RUNTIME
        .lock_or_recover()
        .as_ref()
        .and_then(|runtime| runtime.mailbox.clone())
    else {
        return;
    };
    if let Err(error) =
        window::subclass_bar(windows::Win32::Foundation::HWND(hwnd as *mut _), mailbox)
    {
        tracing::warn!(
            "lifecycle: secondary bar not subclassed: {}",
            crate::observability::one_line(&error)
        );
    }
}

static RUNTIME: Mutex<Option<Runtime>> = Mutex::new(None);

/// Starts the lifecycle window, the AppBar subclasses and the worker. Must run
/// on the main thread after the bars exist and are registered. Failure is not
/// fatal: the shell keeps running on its pollers (fullscreen at 250 ms).
pub fn install(app: &AppHandle, top: &WebviewWindow, bottom: &WebviewWindow) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;

    let (mailbox, receiver) = worker::Mailbox::channel();
    let latch = window::EndSessionLatch::new();
    let lifecycle_window = window::create(mailbox.clone(), latch.clone())?;

    let mut subclassed = 0;
    for bar in [top, bottom] {
        let hwnd = match bar.hwnd() {
            Ok(hwnd) => HWND(hwnd.0 as *mut _),
            Err(error) => {
                tracing::warn!(
                    "lifecycle: no window handle for {}: {}",
                    bar.label(),
                    crate::observability::one_line(&error)
                );
                continue;
            }
        };
        match window::subclass_bar(hwnd, mailbox.clone()) {
            Ok(()) => subclassed += 1,
            Err(error) => tracing::warn!(
                "lifecycle: {} not subclassed: {}",
                bar.label(),
                crate::observability::one_line(&error)
            ),
        }
    }
    // Fullscreen hints are only trustworthy when both bars can receive them.
    pollers::set_hints_live(subclassed == 2);

    let verify_mailbox = mailbox.clone();
    let worker = match worker::Worker::spawn(
        receiver,
        mailbox,
        executor::AppExecutor {
            app: app.clone(),
            latch,
        },
    ) {
        Ok(worker) => worker,
        Err(error) => {
            pollers::set_hints_live(false);
            lifecycle_window.close();
            return Err(format!("lifecycle worker failed to start: {error}"));
        }
    };
    // Anything that happened between activation and now (before the subclass and
    // window existed) is covered by one verification pass.
    verify_mailbox.post(events::LifecycleEvent::DisplayChange);
    if !lifecycle_window.session_notifications {
        tracing::warn!(
            "lifecycle: session notifications unavailable; lock/unlock will not pause pollers"
        );
    }
    if !lifecycle_window.power_notifications {
        tracing::warn!(
            "lifecycle: power notifications unavailable; resume will not trigger a resync"
        );
    }
    {
        let mut runtime = RUNTIME.lock_or_recover();
        *runtime = Some(Runtime {
            window: Some(lifecycle_window),
            worker: Some(worker),
            mailbox: Some(verify_mailbox.clone()),
        });
    }
    if VERIFY_PENDING.swap(false, Ordering::AcqRel) {
        verify_mailbox.post(events::LifecycleEvent::DisplayChange);
    }
    Ok(())
}

/// Starts accepting forwarded argv from second launches.
pub fn start_forwarding(app: AppHandle) {
    single_instance::start_server(forward::app_handler(app));
}

/// Stops the worker and closes the window. Not required for correctness at
/// exit (the process is terminated), but used by tests and orderly teardown.
#[allow(dead_code)]
pub fn shutdown() {
    let runtime = RUNTIME.lock_or_recover().take();
    if let Some(mut runtime) = runtime {
        if let Some(worker) = runtime.worker.take() {
            worker.stop();
        }
        if let Some(window) = runtime.window.take() {
            window.close();
        }
    }
    pollers::set_hints_live(false);
    pollers::set_paused(false);
}
