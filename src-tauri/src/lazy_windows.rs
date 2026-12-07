//! Lazy window registry: twelve surfaces are created on first use, not at startup.
//!
//! `policy.rs` is the pure state machine (single flight, instance ids, pending open,
//! idle clock, exit admission). This file is the glue that owns Tauri, the UI-thread hop,
//! the clock and the one timer thread.
//!
//! # Opening
//!
//! [`open`] is the only way a lazy window becomes visible. The caller passes a closure that
//! does everything it used to do with the window (position, show, focus, emit its open
//! event). The registry runs it on the UI thread:
//!
//! * window absent: it is created hidden on the UI thread (never inside a synchronous
//!   command, which deadlocks on WebView2), and the closure is held as the pending open
//!   until the renderer reports `surface_ready` (its listeners are live) or the bounded
//!   fallback expires. The window is revealed by the closure, so there is no white flash;
//! * window present and ready: the closure runs on the next UI turn;
//! * a newer open supersedes an older pending one, a hide cancels it. A superseded or
//!   cancelled open completes with `Ok(None)`.
//!
//! Callers never block the UI thread: [`open`] is async, and [`open_blocking`] is for
//! worker threads only.
//!
//! # Hiding and absence
//!
//! [`hide`] never creates a window. Every other path treats an absent window as hidden or
//! closed (`app.get_webview_window(label)` is `None`). `emit_to` an absent label is
//! harmless, so state a hidden window used to consume from events is instead loaded by the
//! surface when it mounts.
//!
//! # Teardown
//!
//! Stateless flyouts ([`policy::IDLE_TEARDOWN_LABELS`]) are destroyed after ten minutes
//! hidden. The one timer thread sleeps until the earliest deadline (it has none while
//! everything is shown, ready or absent), re-checks on the UI thread that the window is
//! hidden and no surface-specific hold is active, and stops when graceful exit begins.
//!
//! # Prewarm
//!
//! [`schedule_prewarm`] (called once, last in setup, after every state the create path needs is managed) builds the kept-alive windows the
//! user opens from the bar ([`policy::PREWARM_LABELS`]) hidden, after an idle delay and staggered, so
//! the first click finds a ready renderer. It goes through [`prepare`], so it shares single flight with
//! user opens; a label that exists or is being created is skipped, an error is logged and the next
//! label still runs, and nothing is built once exit began. Stateless flyouts are never prewarmed.
//!
//! # Locks
//!
//! One mutex guards the registry. It is held only for state transitions: never across a
//! window call, a hop to the UI thread, or an await. The UI thread takes it too, briefly.

mod policy;

#[cfg(test)]
mod glue_tests;

use crate::ipc::{main_thread::run_on_main, IpcError};
use policy::{EnsureStep, InstanceId, Millis, OpenStep, ReadyStep, Refusal, Registry};
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tauri::{
    ipc::Invoke, window::Color, AppHandle, Manager, Runtime, WebviewWindow, WindowEvent, Wry,
};

/// How often an open retries while the previous window of its label is still being destroyed.
const OPEN_ATTEMPTS: usize = 3;
/// Longest one attempt waits for a teardown to finish.
const DESTROY_WAIT: Duration = Duration::from_secs(2);
/// Slack on top of the ready fallback for [`prepare`], so the fallback fires first.
const READY_GRACE: Duration = Duration::from_millis(500);

/// A pending open: runs once with the live window, or is dropped (cancelled).
type Job<R> = Box<dyn FnOnce(&WebviewWindow<R>) + Send + 'static>;

/// Where new opaque lazy windows get their initial background color (the saved theme's surface),
/// so the first frame of a revealed window is never WebView2's default white. Managed by the shell;
/// absent in the mock runtime, where nothing paints.
pub(crate) struct Background(pub Box<dyn Fn() -> Option<Color> + Send + Sync>);

/// Seams for the parts of window creation and teardown that depend on the concrete shell.
pub(crate) struct Hooks<R: Runtime> {
    /// Runs on the UI thread right after a window is built, before it is registered as
    /// created. An error destroys the window and fails the creation.
    pub after_create: fn(&WebviewWindow<R>) -> Result<(), String>,
    /// Runs on the UI thread before an idle teardown; true keeps the window.
    pub teardown_blocked: fn(&AppHandle<R>, &str) -> bool,
}

struct Shared<R: Runtime> {
    registry: Mutex<Registry<Job<R>>>,
    /// Wakes the timer thread: a deadline appeared or moved, or exit began.
    timer: Condvar,
    /// Wakes workers waiting for a teardown to finish.
    settled: Condvar,
    origin: Instant,
    hooks: Hooks<R>,
}

/// Managed state. Cheap to clone out of the app (`Arc`).
pub(crate) struct LazyWindows<R: Runtime>(Arc<Shared<R>>);

impl<R: Runtime> Shared<R> {
    fn lock(&self) -> MutexGuard<'_, Registry<Job<R>>> {
        // A poisoned registry only means a panic elsewhere; its state transitions are atomic.
        self.registry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn now(&self) -> Millis {
        u64::try_from(self.origin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// One state transition. Notifies the timer and teardown waiters afterwards, and
    /// returns whatever the transition produced (dropping it after the lock is released
    /// is the caller's business).
    fn update<T>(&self, transition: impl FnOnce(&mut Registry<Job<R>>, Millis) -> T) -> T {
        let now = self.now();
        let result = transition(&mut self.lock(), now);
        self.timer.notify_all();
        self.settled.notify_all();
        result
    }
}

fn shared<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Shared<R>>, IpcError> {
    app.try_state::<LazyWindows<R>>()
        .map(|state| state.0.clone())
        .ok_or_else(|| IpcError::unavailable("window registry is not installed"))
}

fn lazy_label(label: &str) -> Option<&'static str> {
    policy::LAZY_LABELS
        .iter()
        .copied()
        .find(|known| *known == label)
}

/// Registers the registry and starts its timer thread. Called once from setup.
pub(crate) fn install<R: Runtime>(app: &AppHandle<R>, hooks: Hooks<R>) -> Result<(), String> {
    let shared = Arc::new(Shared {
        registry: Mutex::new(Registry::new(policy::Config::DEFAULT)),
        timer: Condvar::new(),
        settled: Condvar::new(),
        origin: Instant::now(),
        hooks,
    });
    let timer_app = app.clone();
    let timer_shared = shared.clone();
    std::thread::Builder::new()
        .name("jasonshell-lazy-windows-timer".into())
        .spawn(move || timer_loop(&timer_app, &timer_shared))
        .map_err(|error| format!("window timer could not start: {error}"))?;
    if !app.manage(LazyWindows(shared)) {
        return Err("window registry is already installed".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ open / hide

/// Opens `label`: creates it if needed, then runs `run` on the UI thread once the renderer
/// is ready. `Ok(None)` means a hide or a newer open overtook this one before it ran.
///
/// `run` is `Fn` because an open that races a teardown is retried with a fresh job.
pub(crate) async fn open<R, T>(
    app: &AppHandle<R>,
    label: &'static str,
    run: impl Fn(&WebviewWindow<R>) -> Result<T, IpcError> + Send + Sync + 'static,
) -> Result<Option<T>, IpcError>
where
    R: Runtime,
    T: Send + 'static,
{
    open_after(app, label, None, run).await
}

/// [`open`] for a show body that began with [`begin_intent`]: refused (`Ok(None)`) when a hide of
/// the label landed since, however slow the steps in between were.
pub(crate) async fn open_for<R, T>(
    app: &AppHandle<R>,
    intent: Intent,
    run: impl Fn(&WebviewWindow<R>) -> Result<T, IpcError> + Send + Sync + 'static,
) -> Result<Option<T>, IpcError>
where
    R: Runtime,
    T: Send + 'static,
{
    open_after(app, intent.label, Some(intent), run).await
}

async fn open_after<R, T>(
    app: &AppHandle<R>,
    label: &'static str,
    intent: Option<Intent>,
    run: impl Fn(&WebviewWindow<R>) -> Result<T, IpcError> + Send + Sync + 'static,
) -> Result<Option<T>, IpcError>
where
    R: Runtime,
    T: Send + 'static,
{
    let shared = shared(app)?;
    let run = Arc::new(run);
    for _ in 0..OPEN_ATTEMPTS {
        rebuild_if_stale(app, &shared, label).await;
        let (done, mut outcome) = tauri::async_runtime::channel::<Result<T, IpcError>>(1);
        // The label's hide counter when this open was registered. The job re-checks it on the UI
        // thread, so a hide (or a failed sibling) that landed after `ready()` or the fallback took the
        // job, but before it ran, still cancels it.
        let registered_at = Arc::new(AtomicU64::new(0));
        let job: Job<R> = {
            let run = run.clone();
            let shared = shared.clone();
            let registered_at = registered_at.clone();
            Box::new(move |window| {
                let generation = registered_at.load(Ordering::Acquire);
                if !shared.lock().open_is_current(label, generation) {
                    return; // dropping `done` completes the open as cancelled
                }
                let result = catch_unwind(AssertUnwindSafe(|| run(window)))
                    .unwrap_or_else(|_| Err(IpcError::internal("window open panicked")));
                if result.is_err() {
                    // A failed open must not leave visible intent behind: toggles read it.
                    shared.update(|registry, now| registry.open_failed(label, generation, now));
                }
                let _ = done.try_send(result);
            })
        };
        let step = shared.update(|registry, now| {
            if intent.is_some_and(|intent| registry.generation(label) != intent.generation) {
                return None; // a hide landed after the show began: do not register intent
            }
            let step = registry.open(label, job, now);
            registered_at.store(registry.generation(label), Ordering::Release);
            Some(step)
        });
        let Some(step) = step else {
            return Ok(None);
        };
        match step {
            OpenStep::Create { instance } => create(app, &shared, label, instance).await?,
            OpenStep::Queued { superseded, .. } => drop(superseded),
            OpenStep::Deliver { payload, .. } => dispatch(app, label, payload),
            OpenStep::Destroying { .. } => {
                wait_for_teardown(&shared, label).await;
                continue;
            }
            OpenStep::Refused(Refusal::Exiting) => {
                return Err(IpcError::unavailable("JasonShell is exiting"))
            }
            OpenStep::Refused(Refusal::NotLazy) => {
                return Err(IpcError::internal(format!("{label} is not a lazy window")))
            }
        }
        // `None`: the pending job was dropped (superseded, cancelled by a hide, or its window died).
        // Polled directly: this is an async receive, not the blocking `recv` the thread guard bans.
        return std::future::poll_fn(|context| outcome.poll_recv(context))
            .await
            .transpose();
    }
    Err(IpcError::unavailable(format!(
        "{label} window is still closing"
    )))
}

/// [`open`] for worker threads (never the UI thread, never an async task's thread).
pub(crate) fn open_blocking<R, T>(
    app: &AppHandle<R>,
    label: &'static str,
    run: impl Fn(&WebviewWindow<R>) -> Result<T, IpcError> + Send + Sync + 'static,
) -> Result<Option<T>, IpcError>
where
    R: Runtime,
    T: Send + 'static,
{
    tauri::async_runtime::block_on(open(app, label, run))
}

/// Retires the window's visibility intent (cancelling an open that has not run yet) and
/// returns the window if it exists, for the caller to hide. Never creates a window.
pub(crate) fn hide<R: Runtime>(app: &AppHandle<R>, label: &str) -> Option<WebviewWindow<R>> {
    if let Ok(shared) = shared(app) {
        let step = shared.update(|registry, now| registry.hide(label, now));
        // The cancelled job (if any) is dropped here, outside the lock.
        drop(step);
    }
    app.get_webview_window(label)
}

/// [`hide`] plus the native hide of an existing window. An absent window is already hidden.
pub(crate) fn hide_window<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<()> {
    hide(app, label).map_or(Ok(()), |window| window.hide())
}

/// True while `label` is open or about to open (registry intent, not the OS window state).
pub(crate) fn is_open<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    shared(app).is_ok_and(|shared| shared.lock().query(label).visible)
}

/// `label` was dismissed (its visible intent is retired) even if its window is still on screen for an
/// exit motion. Admission checks that read the native visible and focused state must also ask this: a
/// dismissed panel may not act. False without a registry (a harness), where nothing is dismissed.
pub(crate) fn is_dismissed<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    shared(app).is_ok_and(|shared| !shared.lock().query(label).visible)
}

/// The renderer of `label` can answer a closing event: always for an eager window, and for a lazy window
/// once it reported `surface_ready`. Without a registry (a harness) there is nothing to wait for.
pub(crate) fn renderer_ready<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    match (shared(app), lazy_label(label)) {
        (Ok(shared), Some(label)) => shared.lock().query(label).ready,
        _ => true,
    }
}

/// `label` is a stateless flyout: it may be destroyed and rebuilt without losing anything.
pub(crate) fn can_rebuild(label: &str) -> bool {
    policy::is_stateless(label)
}

/// The live instance id of a lazy window, or 0 for an eager window (or one that does not exist). The
/// state feed records it per subscription so a late destroy of an old window cannot end the feed of a
/// recreated window with the same label.
pub(crate) fn instance_of<R: Runtime>(app: &AppHandle<R>, label: &str) -> InstanceId {
    shared(app)
        .ok()
        .and_then(|shared| shared.lock().query(label).instance)
        .unwrap_or(0)
}

// ------------------------------------------------------------------ show/hide ordering

/// Show commands of the surfaces whose open has no freshness protocol of its own (the gallery and
/// the preview order themselves with renderer-minted nonces and request ids), with their label.
const ORDERED_SHOWS: &[(&str, &str)] = &[
    ("show_audio_panel", "audio-panel"),
    ("show_calendar_panel", "calendar-panel"),
    ("show_command_panel", "command-panel"),
    ("show_island_panel", "island-panel"),
    ("show_network_card", "network-card"),
    ("show_notification_center", "notification-center"),
    ("show_process_manager", "process-manager"),
    ("show_quick_launch_panel", "quick-launch-panel"),
    ("show_settings_panel", "settings-panel"),
    ("show_speech_history_panel", "speech-history-panel"),
    ("show_stack_popup", "stack-popup"),
    ("toggle_stack_popup", "stack-popup"),
    ("show_terminal_panel", "terminal-panel"),
    ("show_tray_panel", "tray-panel"),
];

/// Wraps the app's invoke handler so each show command is counted synchronously, in IPC order,
/// before its (async) body is spawned. Tauri extracts an async command's arguments inside the
/// spawned task, so the body cannot learn where it stands among earlier hides on its own; the
/// hide commands are synchronous and run at arrival, which makes arrival order the one total order.
///
/// A show *arrival* adds a ticket for its label; every hide of the label clears the tickets; a
/// show body claims a ticket when it starts ([`begin_intent`]) and is cancelled when none is left,
/// which means a hide arrived after it. Bodies of the same label are interchangeable for this
/// purpose: which of several overtaken-then-reshown bodies runs does not change the final state,
/// and payload freshness between them is the surface's own protocol (generation, latest request).
///
/// Every body claims first, before authorization or anything that can fail, and `toggle_stack_popup`
/// consumes its ticket in every branch. The one way a ticket outlives its show is a command whose
/// arguments fail to deserialize (its body never runs): the leftover is bounded (at most 64 per
/// label) and the next hide of the label clears it. A leftover can only let a later overtaken show
/// open when no hide arrived in between, which is exactly the no-hide case.
pub(crate) fn ordered<R, F>(inner: F) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static
where
    R: Runtime,
    F: Fn(Invoke<R>) -> bool + Send + Sync + 'static,
{
    move |invoke: Invoke<R>| {
        if let Some((_, label)) = ORDERED_SHOWS
            .iter()
            .find(|(command, _)| *command == invoke.message.command())
        {
            let app = invoke.message.webview_ref().app_handle();
            if let Ok(shared) = shared(app) {
                shared.update(|registry, _| registry.note_show_arrival(label));
            }
            // A newer show supersedes a closing of the same panel, in the same arrival order.
            crate::surface_hide::cancel(app, label);
        }
        inner(invoke)
    }
}

/// The start of a show body: proof that no hide of `label` arrived after this show did, and the
/// hide counter to compare against after any slow step (`Intent::is_current`).
#[derive(Clone, Copy)]
pub(crate) struct Intent {
    label: &'static str,
    generation: u64,
}

/// Claims the show's arrival ticket. `None`: a hide overtook this show before its body began, so it
/// must not open anything.
pub(crate) fn begin_intent<R: Runtime>(app: &AppHandle<R>, label: &'static str) -> Option<Intent> {
    let shared = shared(app).ok()?;
    shared.update(|registry, _| {
        registry.claim_show(label).then(|| Intent {
            label,
            generation: registry.generation(label),
        })
    })
}

impl Intent {
    /// No hide of the label happened since [`begin_intent`].
    pub(crate) fn is_current<R: Runtime>(&self, app: &AppHandle<R>) -> bool {
        shared(app).is_ok_and(|shared| shared.lock().generation(self.label) == self.generation)
    }
}

/// `label` is open, about to open, or has a show command that has not started yet: everything a
/// relayout or lifecycle close must cancel, whether or not a window exists or is visible.
pub(crate) fn is_opening<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    shared(app).is_ok_and(|shared| {
        let registry = shared.lock();
        registry.query(label).visible || registry.has_unstarted_show(label)
    })
}

/// Graceful exit began: no window is created or opened any more, and the timer stops.
pub(crate) fn begin_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Ok(shared) = shared(app) {
        shared.update(|registry, _| registry.begin_exit());
    }
    // Pending exit motions commit now and nothing animates or re-applies an effect from here on.
    crate::surface_hide::begin_exit(app);
    crate::backdrop::begin_exit(app);
}

// ------------------------------------------------------------------ readiness

/// The renderer of `label`/`instance` mounted its surface and its listeners are live.
/// Releases the pending open exactly once.
pub(crate) fn on_ready<R: Runtime>(app: &AppHandle<R>, label: &str, instance: InstanceId) {
    let (Ok(shared), Some(label)) = (shared(app), lazy_label(label)) else {
        return;
    };
    if let ReadyStep::Ready { pending: Some(job) } =
        shared.update(|registry, now| registry.ready(label, instance, now))
    {
        dispatch(app, label, job);
    }
}

/// Renderer readiness handshake. The window is the webview that calls; its instance id comes
/// from the initialization script the registry injected when it created that window.
#[tauri::command]
#[specta::specta]
pub async fn surface_ready(
    window: tauri::WebviewWindow,
    instance_id: crate::ipc::wire::SafeU64,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "surface_ready")?;
    let app = window.app_handle().clone();
    let label = window.label().to_owned();
    // The registry lock is short, but taking it belongs on the blocking pool like any other lock.
    crate::ipc::blocking::run_blocking_value("surface_ready", move || {
        on_ready(&app, &label, instance_id.0);
    })
    .await
    .map_err(IpcError::from)
}

// ------------------------------------------------------------------ creation

/// Runs a job on the UI thread against the window of `label`; no window drops the job.
fn dispatch<R: Runtime>(app: &AppHandle<R>, label: &'static str, job: Job<R>) {
    let ui = app.clone();
    // A refused dispatch (event loop gone) drops the job, which cancels the open.
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = ui.get_webview_window(label) {
            job(&window);
        }
    });
}

/// Builds the window of an `OpenStep::Create` on the UI thread and completes its creation.
async fn create<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
    instance: InstanceId,
) -> Result<(), IpcError> {
    let ui = app.clone();
    let ui_shared = shared.clone();
    let started = Instant::now();
    let built = run_on_main(app, "create_lazy_window", move || {
        // Opaque windows start in the saved theme's surface color, not WebView2's white.
        let background = ui.try_state::<Background>().and_then(|source| (source.0)());
        // A window that may sit on a system backdrop is built transparent-capable; every other window
        // is built exactly as before.
        let effect = crate::backdrop::decision_for(&ui, label);
        let window = crate::shell_windows::build_lazy_window(
            &ui,
            label,
            instance,
            crate::shell_windows::LazyBuild {
                background,
                backdrop: crate::backdrop::panel_build(effect),
            },
        )
        .map_err(|error| format!("{label} could not be created: {error}"))?;
        if let Err(error) = (ui_shared.hooks.after_create)(&window) {
            let _ = window.destroy();
            return Err(format!("{label} could not be prepared: {error}"));
        }
        let watch = ui_shared.clone();
        let feed_app = ui.clone();
        window.on_window_event(move |event| {
            if matches!(event, WindowEvent::Destroyed) {
                // Its state-feed subscriptions go with it, and only this instance's.
                crate::state_feed::drop_window(&feed_app, label, instance);
                crate::backdrop::window_destroyed(&feed_app, label);
                watch.update(|registry, _| registry.destroyed(label, instance));
            }
        });
        // Before the first show: the effect is on (or the window is back to opaque) when it is revealed.
        crate::backdrop::window_created(&window, effect);
        let registered = ui_shared.update(|registry, now| {
            let registered = registry.created(label, instance, now);
            (registered, registry.is_exiting())
        });
        // Exit began while this creation was in flight: the window must not outlive it.
        if registered.1 || !registered.0 {
            let _ = window.destroy();
        }
        Ok(())
    })
    .await;
    tracing::debug!(
        label,
        build_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ok = built.is_ok(),
        "lazy window build"
    );
    if let Err(error) = built {
        // Never leave a slot stuck in `Creating`: the next open retries from scratch.
        drop(shared.update(|registry, _| registry.create_failed(label, instance)));
        return Err(error);
    }
    Ok(())
}

/// Creates `label`'s window if it is absent and waits (bounded) until its renderer reported ready,
/// without opening anything. For callers that hold a lock the creation must not stretch (the task
/// gallery's native lane): they prepare first, then `open` finds a ready window and delivers at once.
pub(crate) async fn prepare<R: Runtime>(
    app: &AppHandle<R>,
    label: &'static str,
) -> Result<(), IpcError> {
    let shared = shared(app)?;
    for _ in 0..OPEN_ATTEMPTS {
        match shared.update(|registry, now| registry.ensure(label, now)) {
            EnsureStep::Create { instance } => create(app, &shared, label, instance).await?,
            EnsureStep::InFlight { .. } | EnsureStep::Exists { .. } => {}
            EnsureStep::Destroying { .. } => {
                wait_for_teardown(&shared, label).await;
                continue;
            }
            EnsureStep::Refused(Refusal::Exiting) => {
                return Err(IpcError::unavailable("JasonShell is exiting"))
            }
            EnsureStep::Refused(Refusal::NotLazy) => {
                return Err(IpcError::internal(format!("{label} is not a lazy window")))
            }
        }
        let waiting = shared.clone();
        let wait = Duration::from_millis(policy::READY_FALLBACK_MS) + READY_GRACE;
        // Bounded: a renderer that never reports ready is not waited for beyond the fallback.
        let _ = crate::ipc::blocking::run_blocking_value("prepare_lazy_window", move || {
            let guard = waiting.lock();
            drop(
                waiting
                    .settled
                    .wait_timeout_while(guard, wait, |registry| !registry.query(label).ready),
            );
        })
        .await;
        return Ok(());
    }
    Err(IpcError::unavailable(format!(
        "{label} window is still closing"
    )))
}

/// Builds each of `labels` hidden, in order, without opening anything. A label that exists or is being
/// created is skipped without waiting; an error is logged and the next label still runs; after a window
/// this call built, it sleeps `stagger` (off the async threads) before the next. Never fails.
pub(crate) async fn prewarm<R: Runtime>(
    app: &AppHandle<R>,
    labels: &[&'static str],
    stagger: Duration,
) {
    let Ok(shared) = shared(app) else {
        return;
    };
    for (index, label) in labels.iter().copied().enumerate() {
        let skip = {
            let registry = shared.lock();
            if registry.is_exiting() {
                return;
            }
            registry.query(label).exists || registry.is_creating(label)
        };
        if skip {
            continue;
        }
        let started = Instant::now();
        match prepare(app, label).await {
            Ok(()) => tracing::debug!(
                label,
                prewarm_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "lazy window prewarmed"
            ),
            Err(error) => tracing::warn!(label, "lazy window prewarm failed: {error:?}"),
        }
        if !stagger.is_zero() && index + 1 < labels.len() {
            let _ = crate::ipc::blocking::run_blocking_value("prewarm_stagger", move || {
                std::thread::sleep(stagger);
            })
            .await;
        }
    }
}

/// Starts the idle prewarm of [`policy::PREWARM_LABELS`]. Creates nothing synchronously: the task waits
/// [`policy::PREWARM_DELAY_MS`] first.
pub(crate) fn schedule_prewarm<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = crate::ipc::blocking::run_blocking_value("prewarm_delay", || {
            std::thread::sleep(Duration::from_millis(policy::PREWARM_DELAY_MS));
        })
        .await;
        prewarm(
            &app,
            policy::PREWARM_LABELS,
            Duration::from_millis(policy::PREWARM_STAGGER_MS),
        )
        .await;
    });
}

/// Waits (off the async threads) until `label` is no longer being destroyed.
async fn wait_for_teardown<R: Runtime>(shared: &Arc<Shared<R>>, label: &'static str) {
    let shared = shared.clone();
    let _ = crate::ipc::blocking::run_blocking_value("wait_for_lazy_window_teardown", move || {
        let guard = shared.lock();
        drop(
            shared
                .settled
                .wait_timeout_while(guard, DESTROY_WAIT, |registry| {
                    registry.is_destroying(label)
                }),
        );
    })
    .await;
}

/// A stateless flyout that was built opaque and now wants a backdrop (preference or environment changed
/// since) is destroyed here, hidden and idle, so this very open recreates it transparent-capable. A window
/// that is still visible, has a pending open or is vetoed by its surface keeps its old build.
async fn rebuild_if_stale<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
) {
    if !crate::backdrop::is_stale(app, label) {
        return;
    }
    let query = shared.lock().query(label);
    let Some(instance) = query.instance.filter(|_| query.exists) else {
        return;
    };
    if !shared.update(|registry, _| registry.begin_rebuild(label, instance)) {
        return;
    }
    let ui = app.clone();
    let ui_shared = shared.clone();
    let destroyed = run_on_main(app, "rebuild_lazy_window", move || {
        let Some(window) = ui.get_webview_window(label) else {
            return Ok(false);
        };
        if window.is_visible().unwrap_or(true) || (ui_shared.hooks.teardown_blocked)(&ui, label) {
            ui_shared.update(|registry, now| registry.abort_teardown(label, instance, now));
            return Ok(false);
        }
        window
            .destroy()
            .map(|()| true)
            .map_err(|error| error.to_string())
    })
    .await;
    match destroyed {
        // The Destroyed event completes the teardown; creation waits for it.
        Ok(true) => wait_for_teardown(shared, label).await,
        Ok(false) => {}
        Err(_) => {
            shared.update(|registry, now| registry.abort_teardown(label, instance, now));
        }
    }
}

// ------------------------------------------------------------------ timer

/// Sleeps until the earliest fallback or idle deadline, does that work, repeats; returns
/// when graceful exit begins. With no deadline it waits for a wake-up indefinitely.
fn timer_loop<R: Runtime>(app: &AppHandle<R>, shared: &Arc<Shared<R>>) {
    loop {
        let (fallbacks, idle) = {
            let mut registry = shared.lock();
            loop {
                if registry.is_exiting() {
                    return;
                }
                let now = shared.now();
                let fallbacks = registry.fallback_due_open(now);
                let idle = registry.idle_due(now);
                if !fallbacks.is_empty() || !idle.is_empty() {
                    break (fallbacks, idle);
                }
                registry = match registry.next_deadline() {
                    None => shared
                        .timer
                        .wait(registry)
                        .unwrap_or_else(|poison| poison.into_inner()),
                    Some(deadline) => {
                        let wait = Duration::from_millis(deadline.saturating_sub(now));
                        shared
                            .timer
                            .wait_timeout(registry, wait)
                            .unwrap_or_else(|poison| poison.into_inner())
                            .0
                    }
                };
            }
        };
        // A renderer that never reported ready: reveal what was waiting for it anyway.
        for fallback in fallbacks {
            if let Some(job) = fallback.pending {
                dispatch(app, fallback.label, job);
            }
        }
        for (label, instance) in idle {
            teardown(app, shared, label, instance);
        }
    }
}

/// Destroys one idle window on the UI thread, after re-checking that nothing holds it.
fn teardown<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared<R>>,
    label: &'static str,
    instance: InstanceId,
) {
    let ui = app.clone();
    let shared = shared.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = ui.get_webview_window(label) else {
            shared.update(|registry, _| registry.destroyed(label, instance));
            return;
        };
        let busy =
            window.is_visible().unwrap_or(true) || (shared.hooks.teardown_blocked)(&ui, label);
        if busy {
            // Restart the idle clock only: the window is not idle after all, and this is not a hide
            // (it must not cancel an open that arrived meanwhile or clear show tickets).
            shared.update(|registry, now| registry.touch(label, now));
            return;
        }
        if shared.update(|registry, now| registry.begin_teardown(label, instance, now)) {
            // The Destroyed event (registered at creation) completes the teardown. A destroy that
            // cannot even be requested leaves the window alive, so the slot must not stay Destroying.
            if window.destroy().is_err() {
                shared.update(|registry, now| registry.abort_teardown(label, instance, now));
            }
        }
    });
}

// ------------------------------------------------------------------ the shell's concrete hooks

impl Hooks<Wry> {
    /// Per-window preparation and teardown vetoes of the real shell.
    pub(crate) fn shell() -> Self {
        Hooks {
            after_create: shell_after_create,
            teardown_blocked: shell_teardown_blocked,
        }
    }
}

/// Everything startup used to do to these windows once they existed.
fn shell_after_create(window: &WebviewWindow<Wry>) -> Result<(), String> {
    #[cfg(windows)]
    {
        use crate::shell_windows::{COMMAND_PANEL_LABEL, SETTINGS_PANEL_LABEL};
        // Authorization registry: bind this exact window instance (HWND property) so
        // instance-checked commands accept it, like windows built before the runtime.
        let app = window.app_handle();
        // The runtime is installed in setup, before any lazy window can be opened: its absence is a
        // failure, never a silently unauthorized window.
        let runtime = app
            .try_state::<Arc<crate::snipping::runtime::SnipRuntime>>()
            .ok_or("authorization registry is not installed")?;
        let entry = runtime
            .registry
            .reserve(window.label().to_owned(), None, None, false)
            .map_err(|_| "authorization registry refused the window".to_owned())?;
        if entry.bind(window.clone()).is_err() {
            // A reserved entry that never bound would block the label for every later creation.
            entry.invalidate();
            return Err("authorization registry could not bind the window".into());
        }
        match window.label() {
            SETTINGS_PANEL_LABEL => crate::settings_panel::install_capture_lifecycle(window),
            COMMAND_PANEL_LABEL => crate::quick_command_notification::panel_created(window),
            _ => {}
        }
    }
    #[cfg(not(windows))]
    let _ = window;
    Ok(())
}

/// Windows whose hidden state still owns something that dies with them.
fn shell_teardown_blocked(app: &AppHandle<Wry>, label: &str) -> bool {
    use crate::shell_windows::{QUICK_LAUNCH_PANEL_LABEL, TASK_GALLERY_LABEL, TASK_PREVIEW_LABEL};
    match label {
        TASK_PREVIEW_LABEL => crate::task_preview::has_live_thumbnail(app),
        TASK_GALLERY_LABEL => crate::task_gallery::is_open(),
        QUICK_LAUNCH_PANEL_LABEL => crate::quick_launch_panel::session_active(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};

    const AUDIO: &str = "audio-panel";

    fn mock_app() -> tauri::App<MockRuntime> {
        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("mock app");
        install(
            app.handle(),
            Hooks {
                after_create: |_| Ok(()),
                teardown_blocked: |_, _| false,
            },
        )
        .expect("install registry");
        app
    }

    /// Renderer side of the handshake: reports the instance the init script would hand it.
    fn report_ready(app: &tauri::AppHandle<MockRuntime>, label: &str) {
        // The window is in the app before the registry records its creation: wait for that.
        let instance = loop {
            let known = shared(app).expect("registry").lock().query(label).instance;
            if let Some(instance) = known {
                break instance;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        on_ready(app, label, instance);
    }

    #[test]
    fn no_lazy_window_exists_until_its_first_open() {
        let app = mock_app();
        for spec in crate::shell_windows::LAZY_SPECS.iter() {
            assert!(
                app.get_webview_window(spec.label).is_none(),
                "{}",
                spec.label
            );
        }
    }

    #[test]
    fn first_open_creates_hidden_and_runs_the_open_once_after_ready() {
        let app = mock_app();
        let handle = app.handle().clone();
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let opener = std::thread::spawn({
            let handle = handle.clone();
            move || {
                tauri::async_runtime::block_on(open(&handle, AUDIO, move |window| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Ok(window.label().to_owned())
                }))
            }
        });
        // The window appears and the open waits for the renderer (the mock runtime does not
        // model visibility, so "created hidden" is the builder's `.visible(false)`, not asserted here).
        while handle.get_webview_window(AUDIO).is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "held until the renderer is ready"
        );
        report_ready(&handle, AUDIO);
        assert_eq!(
            opener.join().expect("opener").expect("open"),
            Some(AUDIO.to_owned())
        );
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // A duplicate readiness report never replays the open.
        report_ready(&handle, AUDIO);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn hide_before_ready_cancels_the_pending_open_and_never_creates() {
        let app = mock_app();
        let handle = app.handle().clone();
        assert!(
            hide(&handle, AUDIO).is_none(),
            "hide never creates a window"
        );
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        let opener = std::thread::spawn({
            let handle = handle.clone();
            move || {
                tauri::async_runtime::block_on(open(&handle, AUDIO, move |_| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }))
            }
        });
        while handle.get_webview_window(AUDIO).is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            hide(&handle, AUDIO).is_some(),
            "hide finds the created window"
        );
        assert_eq!(opener.join().expect("opener").expect("open"), None);
        report_ready(&handle, AUDIO);
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "a cancelled open is never revealed"
        );
    }

    #[test]
    fn a_renderer_that_never_reports_ready_is_revealed_by_the_bounded_fallback() {
        let app = mock_app();
        let handle = app.handle().clone();
        let started = Instant::now();
        let shown = tauri::async_runtime::block_on(open(&handle, AUDIO, |_| Ok(7_u8)));
        assert_eq!(shown.expect("open"), Some(7));
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_millis(policy::READY_FALLBACK_MS - 100),
            "{waited:?}"
        );
        assert!(waited < Duration::from_secs(5), "{waited:?}");
    }

    #[test]
    fn open_after_exit_began_is_refused_and_creates_nothing() {
        let app = mock_app();
        let handle = app.handle().clone();
        begin_exit(&handle);
        let refused = tauri::async_runtime::block_on(open(&handle, AUDIO, |_| Ok(())));
        assert!(refused.is_err());
        assert!(handle.get_webview_window(AUDIO).is_none());
    }

    fn arrive(app: &tauri::AppHandle<MockRuntime>, label: &str) {
        shared(app)
            .expect("registry")
            .update(|registry, _| registry.note_show_arrival(label));
    }

    #[test]
    fn a_hide_that_arrives_after_a_show_overtakes_it() {
        let app = mock_app();
        let handle = app.handle().clone();
        arrive(&handle, AUDIO);
        hide(&handle, AUDIO);
        assert!(
            begin_intent(&handle, AUDIO).is_none(),
            "the show's body starts after the hide that arrived later"
        );
        // A show that arrives after the hide is not affected.
        arrive(&handle, AUDIO);
        assert!(begin_intent(&handle, AUDIO).is_some());
    }

    #[test]
    fn a_hide_during_a_slow_step_cancels_the_intent_and_nothing_is_created() {
        let app = mock_app();
        let handle = app.handle().clone();
        arrive(&handle, AUDIO);
        let intent = begin_intent(&handle, AUDIO).expect("show began");
        assert!(intent.is_current(&handle));
        hide(&handle, AUDIO);
        assert!(!intent.is_current(&handle));
        let opened = tauri::async_runtime::block_on(open_for(&handle, intent, |_| Ok(())));
        assert_eq!(opened.expect("open"), None);
        assert!(handle.get_webview_window(AUDIO).is_none());
    }

    #[test]
    fn a_failed_open_retires_its_visible_intent() {
        let app = mock_app();
        let handle = app.handle().clone();
        let opener = std::thread::spawn({
            let handle = handle.clone();
            move || {
                tauri::async_runtime::block_on(open(&handle, AUDIO, |_| {
                    Err::<(), _>(IpcError::internal("reveal failed"))
                }))
            }
        });
        while handle.get_webview_window(AUDIO).is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(is_open(&handle, AUDIO), "intent while the open is pending");
        report_ready(&handle, AUDIO);
        assert!(opener.join().expect("opener").is_err());
        assert!(
            !is_open(&handle, AUDIO),
            "a failed open must not leave visible intent"
        );
    }

    #[test]
    fn a_job_taken_by_ready_but_overtaken_by_a_hide_before_it_runs_is_cancelled() {
        let mut registry: Registry<()> = Registry::new(policy::Config::DEFAULT);
        let policy::OpenStep::Create { instance } = registry.open(AUDIO, (), 0) else {
            panic!("absent window is created");
        };
        let generation = registry.generation(AUDIO);
        assert!(registry.created(AUDIO, instance, 1));
        assert!(matches!(
            registry.ready(AUDIO, instance, 2),
            policy::ReadyStep::Ready { pending: Some(()) }
        ));
        assert!(registry.open_is_current(AUDIO, generation));
        registry.hide(AUDIO, 3);
        assert!(
            !registry.open_is_current(AUDIO, generation),
            "the UI-thread re-check refuses a job a hide overtook"
        );
    }

    #[test]
    fn fallback_only_releases_windows_with_an_open_waiting() {
        let mut registry: Registry<()> = Registry::new(policy::Config::DEFAULT);
        let policy::EnsureStep::Create { instance } = registry.ensure(AUDIO, 0) else {
            panic!("create");
        };
        assert!(registry.created(AUDIO, instance, 0));
        assert!(registry.fallback_due_open(10_000).is_empty());
        assert_eq!(registry.next_deadline(), Some(policy::IDLE_TEARDOWN_MS));
        // A later open waits from its own arrival, not from the long-past creation.
        assert!(matches!(
            registry.open(AUDIO, (), 10_000),
            policy::OpenStep::Queued { .. }
        ));
        assert!(registry
            .fallback_due_open(10_000 + policy::READY_FALLBACK_MS - 1)
            .is_empty());
        assert_eq!(
            registry
                .fallback_due_open(10_000 + policy::READY_FALLBACK_MS)
                .len(),
            1
        );
    }

    #[test]
    fn a_teardown_that_cannot_destroy_returns_to_ready_with_a_fresh_idle_clock() {
        let mut registry: Registry<()> = Registry::new(policy::Config {
            ready_fallback_ms: 100,
            idle_teardown_ms: 50,
        });
        let policy::EnsureStep::Create { instance } = registry.ensure(AUDIO, 0) else {
            panic!("create");
        };
        assert!(registry.created(AUDIO, instance, 0));
        assert!(matches!(
            registry.ready(AUDIO, instance, 1),
            policy::ReadyStep::Ready { pending: None }
        ));
        assert!(registry.begin_teardown(AUDIO, instance, 60));
        assert!(registry.is_destroying(AUDIO));
        assert!(
            !registry.abort_teardown(AUDIO, instance + 1, 61),
            "stale instance"
        );
        assert!(registry.abort_teardown(AUDIO, instance, 61));
        assert!(!registry.is_destroying(AUDIO));
        assert!(
            registry.idle_due(100).is_empty(),
            "the idle clock restarted at 61"
        );
        assert_eq!(registry.idle_due(111), vec![(AUDIO, instance)]);
    }

    /// Async show commands that are deliberately not ordered by arrival tickets, with the reason
    /// (synchronous commands run at arrival and need none).
    const UNORDERED_SHOWS: &[(&str, &str)] = &[
        ("show_task_gallery", "ordered by the session nonce"),
        ("show_task_window_preview", "ordered by the request id"),
        (
            "show_task_gallery_window_preview",
            "ordered by the request id",
        ),
        (
            "show_stack_item_properties",
            "OS property sheet, no lazy window",
        ),
    ];

    /// A new async `show_*`/`toggle_*` command must be classified: ticketed (ORDERED_SHOWS) or
    /// exempt with a reason. The inventory is the source, so the table cannot drift from it.
    #[test]
    fn ordered_shows_cover_every_show_command_of_the_inventory() {
        #[derive(serde::Deserialize)]
        struct Entry {
            name: String,
            thread: String,
        }
        let inventory: Vec<Entry> =
            serde_json::from_str(include_str!("../ipc/commands.json")).expect("commands.json");
        let candidates: BTreeSet<&str> = inventory
            .iter()
            .filter(|entry| {
                entry.thread == "async"
                    && (entry.name.starts_with("show_") || entry.name.starts_with("toggle_"))
            })
            .map(|entry| entry.name.as_str())
            .collect();
        let ordered: BTreeSet<&str> = ORDERED_SHOWS.iter().map(|(command, _)| *command).collect();
        let exempt: BTreeSet<&str> = UNORDERED_SHOWS
            .iter()
            .map(|(command, _)| *command)
            .collect();
        let classified: BTreeSet<&str> = ordered.union(&exempt).copied().collect();
        assert_eq!(
            candidates, classified,
            "classify every async show/toggle command"
        );
        assert!(ordered.is_disjoint(&exempt));
        for (_, label) in ORDERED_SHOWS {
            assert!(
                policy::LAZY_LABELS.contains(label),
                "{label} is a lazy window"
            );
        }
    }

    #[test]
    fn builder_specs_cover_exactly_the_registry_labels() {
        let specs: BTreeSet<&str> = crate::shell_windows::LAZY_SPECS
            .iter()
            .map(|spec| spec.label)
            .collect();
        let policy: BTreeSet<&str> = policy::LAZY_LABELS.iter().copied().collect();
        assert_eq!(specs, policy);
        assert_eq!(
            crate::shell_windows::LAZY_SPECS.len(),
            policy::LAZY_LABELS.len()
        );
    }
}
