//! Recovery from web view process failures.
//!
//! The embedded browser is out of our hands: a renderer can crash or hang and the whole browser process can die.
//! `policy` decides what to do (pure, clock supplied by the caller), `history` caps relaunch loops on disk, and this
//! file is the glue that owns the runtime event, the worker threads, the UI-thread hop and the exit.
//!
//! # Flow
//!
//! 1. The plugin's `on_webview_ready` gives every web view a fresh instance token and registers a failure handler
//!    with the runtime (Windows, real runtime only).
//! 2. The handler runs on the UI thread inside a COM call. It only reads the kind and calls
//!    [`Recoverer::on_process_failed`], which classifies under one short mutex and schedules a job. Nothing is
//!    reloaded, cancelled or exited inline.
//! 3. Jobs run on a worker thread after their delay. A reload re-checks that no exit began and that the window is
//!    still the instance that failed, hops to the UI thread, re-checks there and reloads. Whatever happens, the
//!    reload's single-flight slot is released. A snip window failure cancels the snip session. A dead browser process
//!    goes through the shared graceful exit, relaunching once when the history file allows it.
//!
//! The handler holds only a weak reference to the recoverer, so a registered handler never keeps the app alive.
//! Nothing here is callable from a renderer: no command, event, capability or permission.

mod history;
mod policy;

#[cfg(test)]
mod glue_tests;

use policy::{Action, FailureKind, Recovery};
use std::{
    any::Any,
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    plugin::{Builder, TauriPlugin},
    webview::PageLoadEvent,
    AppHandle, Manager, Runtime, Webview,
};

/// Lets sibling web views report the same dead browser before the exit job runs.
const BROWSER_EXIT_DEBOUNCE_MS: u64 = 250;
/// How long a reload job waits for the UI thread before it gives the single-flight slot back.
const UI_HOP_TIMEOUT: Duration = Duration::from_secs(5);
/// Above this many remembered labels, labels without a live web view are forgotten.
const MAX_REMEMBERED_INSTANCES: usize = 256;

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Everything the recoverer needs from the outside world; faked in tests.
pub(crate) trait Host: Send + Sync + 'static {
    /// Monotonic milliseconds for the policy clock.
    fn now_ms(&self) -> u64;
    /// Any exit (normal, update, installer, ours) has been accepted.
    fn exit_begun(&self) -> bool;
    /// Live instance token of the web view `label`; `None` when it is gone.
    fn instance(&self, label: &str) -> Option<u64>;
    /// Runs `job` after `delay_ms` on another thread. Never runs it before returning.
    fn run_later(&self, delay_ms: u64, job: Job);
    /// Reloads the web view `label` (production hops to the UI thread).
    fn reload(&self, label: &str);
    /// Cancels the snip session whose window `label` failed.
    fn cancel_snip(&self, label: &str);
    /// May the shell relaunch itself now? Performs (and durably records) the relaunch-history check, so it is asked
    /// at most once per process and only when no other exit has begun. Never called from the failure event.
    fn relaunch_permitted(&self) -> bool;
    /// Begins the graceful exit, relaunching when asked.
    fn request_exit(&self, relaunch: bool);
}

pub(crate) struct Recoverer {
    host: Arc<dyn Host>,
    policy: Mutex<Recovery>,
    this: Weak<Recoverer>,
}

/// Holds a reload's single-flight slot; releases it however the job ends (ran, abandoned, never started, panicked).
struct ReloadSlot {
    recoverer: Arc<Recoverer>,
    label: String,
}

impl Drop for ReloadSlot {
    fn drop(&mut self) {
        let now = self.recoverer.host.now_ms();
        self.recoverer.policy().on_reload_done(&self.label, now);
    }
}

impl Recoverer {
    pub(crate) fn new(host: Arc<dyn Host>, recovery: Recovery) -> Arc<Recoverer> {
        Arc::new_cyclic(|this| Recoverer {
            host,
            policy: Mutex::new(recovery),
            this: this.clone(),
        })
    }

    /// The policy lock is only ever held for one policy call and never across a [`Host`] call.
    fn policy(&self) -> MutexGuard<'_, Recovery> {
        self.policy.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Called from the runtime's failure event: classifies and schedules only.
    pub(crate) fn on_process_failed(&self, label: &str, instance: u64, raw_kind: i32) {
        if self.host.exit_begun() {
            return;
        }
        let kind = FailureKind::from_raw(raw_kind);
        let now = self.host.now_ms();
        let action = self.policy().on_failure(label, kind, now);
        log_action(label, kind, action);
        match action {
            Action::Ignore => {}
            Action::Reload { delay_ms } => self.schedule_reload(label, instance, delay_ms),
            Action::CancelSnip => self.schedule_cancel(label),
            Action::BrowserExit => self.schedule_browser_exit(),
        }
    }

    /// A navigation of `label` completed.
    pub(crate) fn on_loaded(&self, label: &str) {
        let now = self.host.now_ms();
        self.policy().on_loaded(label, now);
    }

    /// An exit began elsewhere (or by us): no further recovery.
    pub(crate) fn begin_exit(&self) {
        self.policy().begin_exit();
    }

    fn schedule_reload(&self, label: &str, instance: u64, delay_ms: u64) {
        let Some(recoverer) = self.this.upgrade() else {
            let now = self.host.now_ms();
            self.policy().on_reload_done(label, now);
            return;
        };
        let slot = ReloadSlot {
            recoverer,
            label: label.to_owned(),
        };
        self.host.run_later(
            delay_ms,
            Box::new(move || {
                let host = &slot.recoverer.host;
                if !host.exit_begun() && host.instance(&slot.label) == Some(instance) {
                    host.reload(&slot.label);
                }
                // `slot` drops here and frees the single-flight flag, also when the reload was abandoned.
            }),
        );
    }

    fn schedule_cancel(&self, label: &str) {
        let Some(recoverer) = self.this.upgrade() else {
            return;
        };
        let label = label.to_owned();
        self.host.run_later(
            0,
            Box::new(move || {
                if !recoverer.host.exit_begun() {
                    recoverer.host.cancel_snip(&label);
                }
            }),
        );
    }

    /// The browser process is gone. On the worker thread, after the debounce and with no lock held: stop if another
    /// exit already began (so no history slot is spent), ask whether a relaunch is allowed (file I/O), mark the
    /// policy exiting, check once more for an exit that began meanwhile, then request the exit.
    fn schedule_browser_exit(&self) {
        let Some(recoverer) = self.this.upgrade() else {
            return;
        };
        self.host.run_later(
            BROWSER_EXIT_DEBOUNCE_MS,
            Box::new(move || {
                if recoverer.host.exit_begun() {
                    return;
                }
                let relaunch = recoverer.host.relaunch_permitted();
                // Marked before the request so failures reported while the exit starts schedule nothing else.
                recoverer.begin_exit();
                if recoverer.host.exit_begun() {
                    return;
                }
                recoverer.host.request_exit(relaunch);
            }),
        );
    }
}

/// Label, kind and action only: never a URL, title or page data.
fn log_action(label: &str, kind: FailureKind, action: Action) {
    let notable = !matches!(action, Action::Ignore)
        || matches!(
            kind,
            FailureKind::BrowserExited | FailureKind::RendererExited
        );
    if notable {
        tracing::warn!(label, kind = ?kind, action = ?action, "web view process failure");
    } else {
        tracing::debug!(label, kind = ?kind, action = ?action, "web view process failure ignored");
    }
}

/// Runs `job` after `delay_ms` on a freshly spawned thread; never inline. If no thread can be started the job is
/// dropped unrun (a reload job still releases its slot).
pub(crate) fn spawn_later(delay_ms: u64, job: Job) {
    let spawned = thread::Builder::new()
        .name("jasonshell-webview-recovery".into())
        .spawn(move || {
            if delay_ms > 0 {
                thread::sleep(Duration::from_millis(delay_ms));
            }
            job();
        });
    if spawned.is_err() {
        tracing::warn!("web view recovery worker could not start");
    }
}

// ------------------------------------------------------------------ instances

/// Per-label instance tokens. A rebuilt window always gets a new token, so a stale job cannot touch it.
#[derive(Default)]
struct Instances {
    next: AtomicU64,
    by_label: Mutex<HashMap<String, u64>>,
}

impl Instances {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.by_label.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump<R: Runtime>(&self, app: &AppHandle<R>, label: &str) -> u64 {
        let token = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let crowded = {
            let mut map = self.lock();
            map.insert(label.to_owned(), token);
            map.len() > MAX_REMEMBERED_INSTANCES
        };
        if crowded {
            self.forget_dead(app);
        }
        token
    }

    /// Forgets labels with no live web view (never while holding the lock across the app lookup).
    fn forget_dead<R: Runtime>(&self, app: &AppHandle<R>) {
        let snapshot: Vec<(String, u64)> = self
            .lock()
            .iter()
            .map(|(label, token)| (label.clone(), *token))
            .collect();
        let dead: Vec<(String, u64)> = snapshot
            .into_iter()
            .filter(|(label, _)| app.get_webview_window(label).is_none())
            .collect();
        let mut map = self.lock();
        for (label, token) in dead {
            if map.get(&label) == Some(&token) {
                map.remove(&label);
            }
        }
    }
}

/// Instance token of the web view created last under `label`.
pub(crate) fn instance_of<R: Runtime>(app: &AppHandle<R>, label: &str) -> Option<u64> {
    app.try_state::<Instances>()?.lock().get(label).copied()
}

struct RecovererState(Arc<Recoverer>);

// ------------------------------------------------------------------ production host

struct AppHost<R: Runtime> {
    app: AppHandle<R>,
}

/// The real runtime's handle, when this host runs on it (the shell's exit and snip owners only know that one).
fn wry_handle<R: Runtime>(app: &AppHandle<R>) -> Option<&AppHandle> {
    (app as &dyn Any).downcast_ref::<AppHandle>()
}

fn exit_begun_for<R: Runtime>(app: &AppHandle<R>) -> bool {
    // A logoff or shutdown also kills the browser process: that is not a failure to recover from.
    #[cfg(windows)]
    if crate::shell_lifecycle::session_ending() {
        return true;
    }
    wry_handle(app).is_some_and(crate::graceful_exit::is_exit_accepted)
}

fn live_instance<R: Runtime>(app: &AppHandle<R>, label: &str) -> Option<u64> {
    app.get_webview_window(label)?;
    instance_of(app, label)
}

fn monotonic_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl<R: Runtime> Host for AppHost<R> {
    fn now_ms(&self) -> u64 {
        monotonic_ms()
    }

    fn exit_begun(&self) -> bool {
        exit_begun_for(&self.app)
    }

    fn instance(&self, label: &str) -> Option<u64> {
        live_instance(&self.app, label)
    }

    fn run_later(&self, delay_ms: u64, job: Job) {
        spawn_later(delay_ms, job);
    }

    fn reload(&self, label: &str) {
        let expected = live_instance(&self.app, label);
        let (done_tx, done_rx) = mpsc::channel();
        let app = self.app.clone();
        let target = label.to_owned();
        let hop = self.app.run_on_main_thread(move || {
            if !exit_begun_for(&app)
                && expected.is_some()
                && live_instance(&app, &target) == expected
            {
                if let Some(webview) = app.get_webview_window(&target) {
                    if webview.reload().is_err() {
                        tracing::warn!(label = %target, "web view reload failed");
                    }
                }
            }
            let _ = done_tx.send(());
        });
        match hop {
            // Waiting keeps the single-flight slot until the reload really ran (or the UI thread stalled).
            Ok(()) => {
                let _ = done_rx.recv_timeout(UI_HOP_TIMEOUT);
            }
            Err(_) => tracing::warn!(label, "web view reload could not reach the UI thread"),
        }
    }

    fn cancel_snip(&self, label: &str) {
        #[cfg(windows)]
        {
            let (Some(app), Some(generation)) = (wry_handle(&self.app), snip_generation(label))
            else {
                return;
            };
            if let Some(runtime) = app.try_state::<Arc<crate::snipping::runtime::SnipRuntime>>() {
                runtime.cancel_for_failed_window(generation);
            }
        }
        #[cfg(not(windows))]
        let _ = label;
    }

    fn relaunch_permitted(&self) -> bool {
        relaunch_permitted_now()
    }

    fn request_exit(&self, relaunch: bool) {
        #[cfg(windows)]
        {
            let Some(app) = wry_handle(&self.app) else {
                return;
            };
            match crate::graceful_exit::request_exit_for_webview_failure(app, relaunch) {
                Ok(crate::graceful_exit::ExitRequest::Accepted) => {
                    // Same admission as the Settings exit: no lazy window is rebuilt while leaving.
                    crate::lazy_windows::begin_exit(app);
                }
                Ok(crate::graceful_exit::ExitRequest::AlreadyAccepted) => {}
                Err(_) => tracing::warn!("web view failure exit was refused"),
            }
        }
        #[cfg(not(windows))]
        let _ = relaunch;
    }
}

/// Generation of exactly `snip-preview-<digits>` or `snip-overlay-<digits>-m<digits>` (the labels `snipping::native`
/// creates); any other shape is not a snip window.
#[cfg(windows)]
fn snip_generation(label: &str) -> Option<&str> {
    fn digits(text: &str) -> bool {
        !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
    }
    if let Some(generation) = label.strip_prefix("snip-preview-") {
        return digits(generation).then_some(generation);
    }
    let rest = label.strip_prefix("snip-overlay-")?;
    let (generation, monitor) = rest.split_once('-')?;
    let index = monitor.strip_prefix('m')?;
    (digits(generation) && digits(index)).then_some(generation)
}

/// Debug builds never relaunch (the dev server dies with the app). Release builds ask the history file, which
/// records the relaunch durably before it is allowed.
fn relaunch_permitted_now() -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    #[cfg(windows)]
    {
        let Some(dir) = crate::explorer::hidden_marker_dir() else {
            return false;
        };
        let Some(epoch_ms) = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        else {
            return false;
        };
        history::permit_and_record(&dir.join(history::FILE_NAME), epoch_ms)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ------------------------------------------------------------------ runtime registration

/// Registers the failure handler with the web view runtime. Runs on the UI thread.
#[cfg(windows)]
fn register_failure_handler(
    platform: tauri::webview::PlatformWebview,
    recoverer: Weak<Recoverer>,
    label: String,
    instance: u64,
) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND,
        ProcessFailedEventHandler,
    };
    // SAFETY: the controller and its web view belong to this UI thread's live window; the handler captures only
    // owned data and a weak reference, and the registration token is intentionally never removed (the handler dies
    // with the web view).
    unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else {
            tracing::warn!(label = %label, "web view failure handler could not be registered");
            return;
        };
        let mut token = 0i64;
        let registered = core.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let raw = args.and_then(|args| {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(i32::MIN);
                    args.ProcessFailedKind(&mut kind).ok().map(|()| kind.0)
                });
                if let (Some(raw), Some(recoverer)) = (raw, recoverer.upgrade()) {
                    recoverer.on_process_failed(&label, instance, raw);
                }
                Ok(())
            })),
            &mut token,
        );
        if registered.is_err() {
            tracing::warn!("web view failure handler registration failed");
        }
    }
}

fn webview_ready<R: Runtime>(webview: &Webview<R>) {
    let Some(instances) = webview.try_state::<Instances>() else {
        return;
    };
    let instance = instances.bump(webview.app_handle(), webview.label());
    #[cfg(windows)]
    {
        if let Some(state) = webview.try_state::<RecovererState>() {
            let recoverer = Arc::downgrade(&state.0);
            let label = webview.label().to_owned();
            let attached = webview.with_webview(move |platform| {
                register_failure_handler(platform, recoverer, label, instance);
            });
            if attached.is_err() {
                tracing::warn!(label = %webview.label(), "web view failure handler could not be queued");
            }
        }
    }
    #[cfg(not(windows))]
    let _ = instance;
}

/// The recovery plugin. Registers no command, event, capability or permission.
pub(crate) fn plugin<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("webview-recovery")
        .setup(|app, _api| {
            app.manage(Instances::default());
            let host = Arc::new(AppHost { app: app.clone() });
            app.manage(RecovererState(Recoverer::new(host, Recovery::new())));
            Ok(())
        })
        .on_webview_ready(|webview| webview_ready(&webview))
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), PageLoadEvent::Finished) {
                if let Some(state) = webview.try_state::<RecovererState>() {
                    state.0.on_loaded(webview.label());
                }
            }
        })
        .build()
}
