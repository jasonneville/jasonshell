//! Closing motion for the nine participating panels.
//!
//! `policy.rs` is the pure state machine; this file owns Tauri, the UI-thread hop, the clock and the
//! one timer thread.
//!
//! # Protocol
//!
//! A dismissal ([`request_hide`]) first runs [`crate::lazy_windows::hide`] synchronously, exactly as
//! every hide always did: it retires the window's visible intent, bumps its generation and clears its
//! show tickets, so show/hide arrival order is untouched. Only the *native* `window.hide()` is
//! deferred, together with the panel-facing `after_hide` cleanup. Everything the old synchronous hide did
//! for the rest of the shell (`on_dismissed`: the bars' closed notifications, registry and session
//! retirement) runs at the request, so toggle state, visible intent and top-bar flags agree at once.
//! A user dismissal of a ready panel (close button, toggle, focus loss) emits
//! `surface:closing {nonce, reason, maxMs}` to the panel; the renderer plays its exit and answers
//! `surface_closed_ack(nonce)`, or the timeout (180 ms, one lazily started timer thread, no thread per
//! hide) expires. Either way the window hides on the UI thread after re-checking that no newer show
//! cancelled the closing, and then `after_hide` runs exactly once, strictly after the native hide (or
//! when the window is destroyed). A newer show (arrival or open) cancels the closing and drops
//! `after_hide`; focus gain does not.
//!
//! Everything else hides at once through the same function: snipping capture ([`settle`]), session
//! lock, relayout, activation, synchronous contracts, a window whose renderer is not ready, and an OS
//! with client-area animation off. They retire a closing of the label and run its `after_hide` after
//! their own hide.
//!
//! # Locks
//!
//! One mutex guards the machine and the pending tails. It is never held across a window call, an emit
//! (except through [`Shared::gate`], which orders `closing` before `closing-cancelled` and is not a
//! window call), a `finish` tail or a hop to the UI thread. `gate` is always taken before `inner`.

mod policy;

#[cfg(test)]
mod glue_tests;

#[cfg(all(test, windows))]
mod raw_hide_tests;

use crate::contracts::events::{SURFACE_CLOSING, SURFACE_CLOSING_CANCELLED, SURFACE_SHOWN};
use crate::ipc::IpcError;
pub(crate) use policy::Reason;
use policy::{AckStep, Ctx, HideStep, Machine, Millis, Nonce, EXIT_MOTION_MAX_MS};
use serde::Serialize;
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};

pub(crate) const CLOSING_EVENT: &str = SURFACE_CLOSING;
pub(crate) const CLOSING_CANCELLED_EVENT: &str = SURFACE_CLOSING_CANCELLED;
pub(crate) const SHOWN_EVENT: &str = SURFACE_SHOWN;

/// How long a worker waits for [`settle`]'s UI-thread commit. The snip prepare deadline is 5 s
/// (`snipping::runtime`), which the wait must leave room in, so it is a tenth of that.
const SETTLE_WAIT: Duration = Duration::from_millis(500);

/// The `after_hide` cleanup of a dismissal (panel-facing events and state).
type Tail<R> = Box<dyn FnOnce(&AppHandle<R>) + Send + 'static>;

pub(crate) struct Config {
    pub ack_timeout_ms: u64,
}

impl Config {
    pub(crate) const PRODUCT: Self = Self {
        ack_timeout_ms: policy::ACK_TIMEOUT_MS,
    };
}

/// What [`request_hide`] did.
pub(crate) enum Outcome {
    /// The window does not exist: it is already hidden and no tail runs.
    Absent,
    /// The window is hidden now (or already was) and the tail ran.
    Done,
    /// The window stays up for its exit motion; the tail runs after the native hide.
    Closing,
    /// The native hide failed; the tail did not run.
    Failed(tauri::Error),
}

struct Pending<R: Runtime> {
    label: &'static str,
    nonce: Nonce,
    /// Acknowledged or timed out: the UI-thread commit is queued.
    committing: bool,
    tails: Vec<Tail<R>>,
}

struct Inner<R: Runtime> {
    machine: Machine,
    pending: Vec<Pending<R>>,
    timer_running: bool,
    exiting: bool,
}

struct Shared<R: Runtime> {
    inner: Mutex<Inner<R>>,
    /// Wakes the timer thread: a deadline appeared, or exit began.
    wake: Condvar,
    /// Orders the `closing` emit of a request before the `closing-cancelled` emit of a cancel.
    gate: Mutex<()>,
    origin: Instant,
}

/// Managed state. Cheap to clone out of the app (`Arc`).
struct SurfaceHide<R: Runtime>(Arc<Shared<R>>);

impl<R: Runtime> Shared<R> {
    fn lock(&self) -> MutexGuard<'_, Inner<R>> {
        // A poisoned lock only means a panic elsewhere; every transition leaves the state consistent.
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn gate(&self) -> MutexGuard<'_, ()> {
        self.gate
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn now(&self) -> Millis {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

impl<R: Runtime> Inner<R> {
    fn position(&self, label: &str, nonce: Nonce) -> Option<usize> {
        self.pending
            .iter()
            .position(|pending| pending.label == label && pending.nonce == nonce)
    }

    fn mark_committing(&mut self, label: &str, nonce: Nonce) {
        if let Some(at) = self.position(label, nonce) {
            self.pending[at].committing = true;
        }
    }

    /// Removes every pending entry of `label`, returning their tails in arrival order.
    fn take_label(&mut self, label: &str) -> Vec<Tail<R>> {
        let mut tails = Vec::new();
        self.pending.retain_mut(|pending| {
            let hit = pending.label == label;
            if hit {
                tails.append(&mut pending.tails);
            }
            !hit
        });
        tails
    }
}

fn shared<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Shared<R>>> {
    app.try_state::<SurfaceHide<R>>()
        .map(|state| state.0.clone())
}

/// A show of `label` right now is the click of the press whose blur just dismissed it (`Reason::FocusLoss`
/// less than `policy::REOPEN_REFUSAL_MS` ago): the caller shows nothing. False when the module is not installed.
pub(crate) fn refuse_show<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    let Some(shared) = shared(app) else {
        return false;
    };
    let now = shared.now();
    let refused = shared.lock().machine.refuse_show(label, now);
    refused
}

/// Registers the module. Called once from setup. The timer thread starts with the first closing.
pub(crate) fn install<R: Runtime>(app: &AppHandle<R>, config: Config) {
    let installed = app.manage(SurfaceHide::<R>(Arc::new(Shared {
        inner: Mutex::new(Inner::<R> {
            machine: Machine::with_timeout(config.ack_timeout_ms),
            pending: Vec::new(),
            timer_running: false,
            exiting: false,
        }),
        wake: Condvar::new(),
        gate: Mutex::new(()),
        origin: Instant::now(),
    })));
    debug_assert!(installed, "surface_hide is installed once");
}

// ------------------------------------------------------------------ events

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClosingPayload {
    nonce: Nonce,
    reason: &'static str,
    max_ms: u64,
}

#[derive(Clone, Serialize)]
struct NoncePayload {
    nonce: Nonce,
}

/// `surface:shown` carries no fields.
#[derive(Clone, Serialize)]
struct ShownPayload {}

fn emit_to<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    event: &str,
    payload: impl Serialize + Clone,
) {
    // A window that is gone has nothing to tell; a failed delivery is covered by the timeout.
    let _ = crate::ipc::emit::to_label(app, label, event, payload);
}

// ------------------------------------------------------------------ hide

/// Whether the renderer of `label` can play an exit now.
fn motion_allowed<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    os_animations_enabled() && crate::lazy_windows::renderer_ready(app, label)
}

/// SPI_GETCLIENTAREAANIMATION. The renderer also reads it (as reduced motion) and acks at once, so
/// this only saves the round trip. Assumed on when the query fails.
#[cfg(all(windows, not(test)))]
fn os_animations_enabled() -> bool {
    use windows::core::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut enabled = BOOL(1);
    // SAFETY: `enabled` is a live BOOL for the duration of the call, which is the size the action wants.
    let queried = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::addr_of_mut!(enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    queried.is_err() || enabled.as_bool()
}

#[cfg(any(not(windows), test))]
fn os_animations_enabled() -> bool {
    true
}

fn native_hide<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.hide()?;
    // Load-bearing for the tray hover preview; `raw_hide_tests` cover the helper, not this wiring.
    hide_raw_shown(window);
    Ok(())
}

/// tao's `hide()` only calls `SW_HIDE` when its own cached VISIBLE flag changes. A panel shown with a
/// raw non-activating `ShowWindow` (the tray hover preview) is on screen while that flag is still clear,
/// so tao skips the hide: the content plays its exit, but the window and its backdrop stay up. Hide the
/// HWND itself whenever it is still visible.
#[cfg(windows)]
fn hide_raw_shown<R: Runtime>(window: &WebviewWindow<R>) {
    if let Ok(hwnd) = window.hwnd() {
        hide_hwnd_if_visible(hwnd);
    }
}

#[cfg(not(windows))]
fn hide_raw_shown<R: Runtime>(_window: &WebviewWindow<R>) {}

/// `SW_HIDE` for a window that is still visible; a hidden or destroyed HWND is left alone.
#[cfg(windows)]
pub(crate) fn hide_hwnd_if_visible(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_HIDE};
    // SAFETY: both calls take any HWND value; a stale handle makes them fail harmlessly.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

/// Hides the native window, once more if the first attempt fails.
fn hide_with_retry<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    native_hide(window).or_else(|_| native_hide(window))
}

/// Dismisses `label` for `reason`.
///
/// A dismissal takes logical effect at the request: the visibility intent is retired first and
/// synchronously ([`crate::lazy_windows::hide`]) and `on_dismissed` (everything the old synchronous hide
/// did: the bars' closed notifications, session and registry retirement) runs exactly once, here. Only the
/// native hide, and `after_hide` (panel-facing events and cleanup whose early run would flash an emptied
/// panel), wait for the exit motion. `after_hide` runs exactly once, after the native hide, or when the
/// window is destroyed, or when the hide fails twice; it is dropped only when a newer show supersedes the
/// closing.
///
/// An absent window is already hidden: nothing is created and `after_hide` does not run. A user dismissal
/// of a ready panel returns [`Outcome::Closing`]; every other reason hides before this returns (the
/// immediate order is hide, `on_dismissed`, `after_hide`).
pub(crate) fn request_hide<R: Runtime>(
    app: &AppHandle<R>,
    label: &str,
    reason: Reason,
    on_dismissed: impl FnOnce(&AppHandle<R>),
    after_hide: impl FnOnce(&AppHandle<R>) + Send + 'static,
) -> Outcome {
    let Some(window) = crate::lazy_windows::hide(app, label) else {
        // No window: nothing to hide, and a closing that was waiting for it is moot.
        if let Some(shared) = shared(app) {
            let retired = shared.lock().take_label(label);
            drop(retired);
        }
        on_dismissed(app);
        return Outcome::Absent;
    };
    let Some(shared) = shared(app) else {
        // A harness without the module: hide like every other path.
        let hidden = hide_with_retry(&window);
        on_dismissed(app);
        after_hide(app);
        return hidden.map_or_else(Outcome::Failed, |()| Outcome::Done);
    };
    let animated = reason.is_animated();
    let ctx = Ctx {
        visible: window.is_visible().unwrap_or(false),
        motion_allowed: animated && motion_allowed(app, label),
    };
    // `closing` must reach the renderer before any `closing-cancelled` of the same label.
    let mut gate = animated.then(|| shared.gate());
    let now = shared.now();
    let mut inner = shared.lock();
    if animated {
        // A closing that is already committing (acked, hide queued) is joined, never restarted.
        if let Some(at) = inner
            .pending
            .iter()
            .position(|pending| pending.label == label && pending.committing)
        {
            inner.pending[at].tails.push(Box::new(after_hide));
            drop(inner);
            drop(gate.take());
            on_dismissed(app);
            return Outcome::Closing;
        }
    }
    let step = inner.machine.request(label, reason, now, ctx);
    match step {
        HideStep::HideNow | HideStep::Hidden => {
            let retired = inner.take_label(label);
            drop(inner);
            drop(gate.take());
            let hidden = if step == HideStep::HideNow {
                hide_with_retry(&window)
            } else {
                Ok(())
            };
            on_dismissed(app);
            after_hide(app);
            for tail in retired {
                tail(app);
            }
            hidden.map_or_else(Outcome::Failed, |()| Outcome::Done)
        }
        HideStep::Closing { nonce, .. } => {
            let Some(label) = policy::participant(label) else {
                return Outcome::Done; // unreachable: the machine only closes participants
            };
            inner.pending.push(Pending {
                label,
                nonce,
                committing: false,
                tails: vec![Box::new(after_hide)],
            });
            let start_timer = !std::mem::replace(&mut inner.timer_running, true);
            drop(inner);
            if start_timer && !start_timer_thread(app, &shared) {
                // No timer means no timeout: do not wait for an ack nobody guarantees.
                drop(gate.take());
                on_dismissed(app);
                return commit_now(app, &shared, label, nonce);
            }
            shared.wake.notify_all();
            if let Some(wire) = reason.wire() {
                emit_to(
                    app,
                    label,
                    CLOSING_EVENT,
                    ClosingPayload {
                        nonce,
                        reason: wire,
                        max_ms: EXIT_MOTION_MAX_MS,
                    },
                );
            }
            drop(gate.take());
            on_dismissed(app);
            Outcome::Closing
        }
        HideStep::AlreadyClosing { nonce } => {
            if let Some(at) = inner.position(label, nonce) {
                inner.pending[at].tails.push(Box::new(after_hide));
            }
            drop(inner);
            drop(gate.take());
            on_dismissed(app);
            Outcome::Closing
        }
    }
}

/// The timer failed to start: commit the closing that just began without waiting.
fn commit_now<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
    nonce: Nonce,
) -> Outcome {
    {
        let mut inner = shared.lock();
        if inner.machine.ack(label, nonce) != AckStep::Commit {
            return Outcome::Closing;
        }
        inner.mark_committing(label, nonce);
    }
    dispatch_commit(app, shared, label, nonce);
    Outcome::Closing
}

// ------------------------------------------------------------------ commit

/// Queues the UI-thread commit of an acknowledged or expired closing.
fn dispatch_commit<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
    nonce: Nonce,
) {
    let ui = app.clone();
    let shared = shared.clone();
    // A refused dispatch (event loop gone) drops the commit with the process.
    let _ = app.run_on_main_thread(move || commit_on_ui(&ui, &shared, label, nonce));
}

/// UI thread. Hides the window only if this exact closing is still the live one: a newer show or focus
/// removes it ([`cancel`]) and an immediate hide takes its tails over.
fn commit_on_ui<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
    nonce: Nonce,
) {
    let tails = {
        let mut inner = shared.lock();
        let Some(at) = inner.position(label, nonce) else {
            return;
        };
        if !inner.pending[at].committing {
            return;
        }
        inner.pending.swap_remove(at).tails
    };
    // A window destroyed meanwhile has nothing to close, but its cleanup still runs.
    if let Some(window) = app.get_webview_window(label) {
        if let Err(error) = hide_with_retry(&window) {
            // The dismissal already took effect; the panel's own restore guard brings a window that is
            // still visible back, and the cleanup must not be lost.
            tracing::warn!(label, %error, "native hide after the exit motion failed twice");
        }
    }
    for tail in tails {
        tail(app);
    }
}

/// The renderer of `caller_label` finished its exit for `nonce`. A nonce of another label, an old one
/// or a cancelled one is a stale no-op.
pub(crate) fn closed_ack<R: Runtime>(app: &AppHandle<R>, caller_label: &str, nonce: Nonce) {
    let Some(shared) = shared(app) else {
        return;
    };
    let label = {
        let mut inner = shared.lock();
        if inner.machine.ack(caller_label, nonce) != AckStep::Commit {
            return;
        }
        let Some(label) = policy::participant(caller_label) else {
            return;
        };
        inner.mark_committing(label, nonce);
        label
    };
    dispatch_commit(app, &shared, label, nonce);
}

/// The window of `label` was destroyed: a closing that was waiting for it ends, and its `after_hide`
/// cleanup runs (nobody will hide a window that is gone).
pub(crate) fn window_destroyed<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(shared) = shared(app) else {
        return;
    };
    let tails = {
        let mut inner = shared.lock();
        let _ = inner.machine.cancel(label);
        inner.take_label(label)
    };
    for tail in tails {
        tail(app);
    }
}

/// Snipping is about to freeze the screen: no panel may be mid-closing. Every pending closing commits
/// now (the native hide and its cleanup), on the UI thread; a worker waits briefly for it.
pub(crate) fn settle<R: Runtime>(app: &AppHandle<R>, reason: Reason) {
    debug_assert!(!reason.is_animated(), "settling is an immediate path");
    let Some(shared) = shared(app) else {
        return;
    };
    let commits: Vec<(&'static str, Nonce)> = {
        let mut inner = shared.lock();
        for expired in inner.machine.expire(Millis::MAX) {
            inner.mark_committing(expired.label, expired.nonce);
        }
        inner
            .pending
            .iter()
            .filter(|pending| pending.committing)
            .map(|pending| (pending.label, pending.nonce))
            .collect()
    };
    if commits.is_empty() {
        return;
    }
    let (done, finished) = std::sync::mpsc::channel();
    let ui = app.clone();
    let queued = app.run_on_main_thread(move || {
        for (label, nonce) in commits {
            commit_on_ui(&ui, &shared, label, nonce);
        }
        let _ = done.send(());
    });
    // Inline on the UI thread (the send is already there); a bounded wait from a worker.
    if queued.is_ok() {
        let _ = finished.recv_timeout(SETTLE_WAIT);
    }
}

/// A newer show supersedes a closing of `label`: it stays up, its `after_hide` never runs and the
/// renderer restores its panel. (Focus gain does not: a closing panel is inert, so refocus is harmless.)
pub(crate) fn cancel<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(shared) = shared(app) else {
        return;
    };
    let _gate = shared.gate();
    let (nonce, tails) = {
        let mut inner = shared.lock();
        let nonce = inner.machine.cancel(label).or_else(|| {
            // Acknowledged or expired, hide still queued: that commit must not run either.
            inner
                .pending
                .iter()
                .find(|pending| pending.label == label)
                .map(|pending| pending.nonce)
        });
        (nonce, inner.take_label(label))
    };
    // Dropped outside the lock: a tail owns arbitrary captures.
    drop(tails);
    if let Some(nonce) = nonce {
        emit_to(app, label, CLOSING_CANCELLED_EVENT, NoncePayload { nonce });
    }
}

/// Native just showed `label`. `was_visible` is the window's state before that show: only a real
/// hidden -> shown change of a participant is announced (a re-show of a visible window and a cancelled
/// closing are not shows).
pub(crate) fn announce_shown<R: Runtime>(app: &AppHandle<R>, label: &str, was_visible: bool) {
    if policy::should_announce_shown(label, was_visible) {
        emit_to(app, label, SHOWN_EVENT, ShownPayload {});
    }
}

/// Graceful exit: every pending closing commits now and nothing animates afterwards. The commits hide
/// inline when this runs on the UI thread (the runtime executes a task queued from there at once);
/// from any other thread they are queued to it and not awaited, because exit must not block on a stalled
/// UI thread and the windows die with the process anyway.
pub(crate) fn begin_exit<R: Runtime>(app: &AppHandle<R>) {
    let Some(shared) = shared(app) else {
        return;
    };
    let due = {
        let mut inner = shared.lock();
        inner.exiting = true;
        let due = inner.machine.begin_exit();
        for expired in &due {
            inner.mark_committing(expired.label, expired.nonce);
        }
        due
    };
    shared.wake.notify_all();
    for expired in due {
        dispatch_commit(app, &shared, expired.label, expired.nonce);
    }
}

// ------------------------------------------------------------------ timer

/// Starts the one timer thread. False when the OS refused the thread.
fn start_timer_thread<R: Runtime>(app: &AppHandle<R>, shared: &Arc<Shared<R>>) -> bool {
    let timer_app = app.clone();
    let timer_shared = shared.clone();
    let started = std::thread::Builder::new()
        .name("jasonshell-surface-hide-timer".into())
        .spawn(move || timer_loop(&timer_app, &timer_shared));
    if started.is_err() {
        shared.lock().timer_running = false;
    }
    started.is_ok()
}

/// Sleeps until the earliest deadline, commits what expired, repeats; returns when exit begins. With no
/// closing it waits for a wake-up indefinitely.
fn timer_loop<R: Runtime>(app: &AppHandle<R>, shared: &Arc<Shared<R>>) {
    let mut inner = shared.lock();
    loop {
        if inner.exiting {
            return;
        }
        let now = shared.now();
        let due = inner.machine.expire(now);
        if !due.is_empty() {
            for expired in &due {
                inner.mark_committing(expired.label, expired.nonce);
            }
            drop(inner);
            for expired in due {
                dispatch_commit(app, shared, expired.label, expired.nonce);
            }
            inner = shared.lock();
            continue;
        }
        inner = match inner.machine.next_deadline() {
            None => shared
                .wake
                .wait(inner)
                .unwrap_or_else(|poison| poison.into_inner()),
            Some(deadline) => {
                shared
                    .wake
                    .wait_timeout(inner, Duration::from_millis(deadline.saturating_sub(now)))
                    .unwrap_or_else(|poison| poison.into_inner())
                    .0
            }
        };
    }
}

// ------------------------------------------------------------------ the renderer's answer

/// The renderer finished the exit it was asked to play. Window-scoped: a nonce that does not belong to
/// the calling webview's label is a stale no-op, never an error.
#[tauri::command]
#[specta::specta]
pub async fn surface_closed_ack(
    window: tauri::WebviewWindow,
    nonce: crate::ipc::wire::SafeU64,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "surface_closed_ack")?;
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    crate::ipc::blocking::run_blocking_value("surface_closed_ack", move || {
        closed_ack(&app, &label, nonce.0);
    })
    .await
    .map_err(IpcError::from)
}
