//! In-app updater: Rust only, Settings only.
//!
//! `tauri-plugin-updater` is wired here and nowhere else: no renderer permission of the plugin is granted to any window
//! (`updater_acl` test), the five commands below are the whole surface, each verifies the registered Settings window
//! instance, and the plugin itself is only registered when `plugins.updater` of the effective config (generated from the
//! release overlay, never hard-coded) passes `UpdaterConfig::from_plugin_config`. Without a public key and HTTPS
//! endpoints the updater is `Disabled` with a truthful reason and the plugin is never created.
//!
//! The pure rules (no downgrade, size caps, single flight, tickets, explicit confirmation) are `updater_machine`; this
//! module owns the network and the staged package. Nothing installs on its own: `install_update` needs the exact version
//! the user confirmed, and the installer is started only from the final lane of the graceful exit (see
//! `graceful_exit::request_exit_for_update`), after the AppBar and taskbar restore and the cleanup lanes had their budget.
//!
//! Staged-package invariant: the verified installer is written to a private directory right after the download
//! (`updater_stage`) and exists only while the status is `ReadyToInstall` or `Installing`. Cancel, any error, a new check
//! and `STAGED_IDLE` of inactivity drop it and remove the directory; startup removes whatever a crash left. Downloads and
//! the update check refuse any redirect that is not plain https.

use crate::ipc::IpcError;
#[cfg(windows)]
use crate::updater_machine::{CancelOutcome, ExitGate, ExitGateError};
use crate::updater_machine::{
    CheckOutcome, CheckTicket, DisabledReason, DownloadOutcome, DownloadTicket, ErrorCode,
    Progress, Refusal, Settle, UpdateInfo, UpdaterConfig, UpdaterMachine, UpdaterStatus,
};
use crate::updater_stage::{self, PreviousAttempt, StagedInstaller};
use futures_util::future::{AbortHandle, Abortable};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_updater::{Update, UpdaterExt};

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// Total time for the whole package download (the plugin applies it as one request timeout).
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Progress events are throttled; every state change still emits at once.
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(250);
/// A downloaded update that was never installed or cancelled is dropped after this long.
const STAGED_IDLE: Duration = Duration::from_secs(30 * 60);
/// Redirect hops the check and the download may follow.
const MAX_REDIRECTS: usize = 5;
/// If starting the installer stalls (ShellExecute can block), the exit still completes after this long.
#[cfg(windows)]
const LAUNCH_GUARD: Duration = Duration::from_secs(5);

struct ActiveOperation {
    id: u64,
    abort: AbortHandle,
}

pub(crate) struct Inner {
    machine: UpdaterMachine,
    /// The plugin's handle for the offered update (kept from the check until it is installed or discarded).
    offered: Option<Update>,
    /// The staged, signature-verified installer; present only while `ReadyToInstall` / `Installing`.
    verified: Option<StagedInstaller>,
    /// Identifies the current staged installer so a late idle timer never drops a newer one.
    stage_serial: u64,
    active: Option<ActiveOperation>,
    operations: u64,
}

impl Inner {
    /// Anything that accepted the process exit (Settings, the tray, the installer, an install) stops new updater work.
    fn sync_exit(&mut self, app: &AppHandle) {
        if crate::graceful_exit::is_exit_accepted(app) {
            self.machine.note_exit_in_progress();
        }
    }

    fn next_operation(&mut self, abort: AbortHandle) -> u64 {
        self.operations += 1;
        self.active = Some(ActiveOperation {
            id: self.operations,
            abort,
        });
        self.operations
    }

    fn finish_operation(&mut self, id: u64) {
        if self.active.as_ref().is_some_and(|active| active.id == id) {
            self.active = None;
        }
    }

    fn status(&self) -> UpdaterStatus {
        self.machine.status().clone()
    }
}

#[derive(Default)]
struct TimerState {
    deadline: Option<(Instant, u64)>,
    started: bool,
}

/// One cancellable idle timer for the staged installer: a single lazily started thread waits on a condvar for the
/// current deadline; arming replaces it, disarming clears it. It never holds its lock while taking the updater lock.
#[derive(Default)]
struct IdleTimer {
    state: Mutex<TimerState>,
    wake: Condvar,
}

impl IdleTimer {
    fn state(&self) -> MutexGuard<'_, TimerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn arm(&self, app: &AppHandle, serial: u64) {
        let mut state = self.state();
        state.deadline = Some((Instant::now() + STAGED_IDLE, serial));
        if !state.started {
            let thread_app = app.clone();
            let spawned = std::thread::Builder::new()
                .name("jasonshell-updater-staged-expiry".into())
                .spawn(move || idle_timer_loop(&thread_app));
            state.started = spawned.is_ok();
            if !state.started {
                tracing::warn!("could not start the idle timer for the staged update");
            }
        }
        drop(state);
        self.wake.notify_all();
    }

    fn disarm(&self) {
        self.state().deadline = None;
        self.wake.notify_all();
    }

    /// Blocks until a deadline passes and returns its serial.
    fn wait_due(&self) -> u64 {
        let mut state = self.state();
        loop {
            match state.deadline {
                None => {
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner)
                }
                Some((at, serial)) => {
                    let now = Instant::now();
                    if now >= at {
                        state.deadline = None;
                        return serial;
                    }
                    state = self
                        .wake
                        .wait_timeout(state, at - now)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}

/// Managed state. One mutex, held only for short in-memory steps and never across an `await`.
pub(crate) struct UpdaterRuntime {
    inner: Mutex<Inner>,
    timer: IdleTimer,
}

impl UpdaterRuntime {
    pub(crate) fn new(machine: UpdaterMachine) -> Self {
        Self {
            inner: Mutex::new(Inner {
                machine,
                offered: None,
                verified: None,
                stage_serial: 0,
                active: None,
                operations: 0,
            }),
            timer: IdleTimer::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Every transition is applied atomically under the lock, so a poisoned guard still holds a consistent machine.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Reads the effective plugin config, registers the plugin only when it is complete and valid, and manages the state.
/// Never fails startup: an unusable config becomes a `Disabled` status.
pub(crate) fn install(app: &AppHandle) {
    let version = app.package_info().version.to_string();
    let config = UpdaterConfig::from_plugin_config(app.config().plugins.0.get("updater"));
    let mut machine = UpdaterMachine::new(&version, config);
    if matches!(machine.status(), UpdaterStatus::Idle { .. })
        && app
            .plugin(tauri_plugin_updater::Builder::new().build())
            .is_err()
    {
        tracing::warn!("the updater plugin rejected its configuration; updates are turned off");
        machine = UpdaterMachine::new(&version, Err(DisabledReason::InvalidEndpoint));
    }
    // Leftover staging directories are removed and the last install attempt (if any) is judged by the running version.
    if updater_stage::settle_previous_attempt(&version) == PreviousAttempt::Incomplete {
        machine.note_incomplete_previous_install();
    }
    app.manage(UpdaterRuntime::new(machine));
}

/// Tells the `updater` feed that the machine changed. Always called INSIDE the runtime lock, in the same critical
/// section that mutated the machine (O(1), never blocks), so the feed's version order is the commit order: a late
/// `readyToInstall` can never follow a cancel. A settle that lost the race (stale ticket) changes nothing and does
/// not notify.
fn notify_status(app: &AppHandle) {
    crate::state_feed::notify(app, crate::state_feed::StateTopic::Updater);
}

/// The `updater` feed payload, read at send time under the runtime lock. Every state carries the running version.
pub(crate) fn status_feed_snapshot(app: &AppHandle) -> Result<UpdaterStatus, String> {
    app.try_state::<UpdaterRuntime>()
        .map(|runtime| runtime.lock().status())
        .ok_or_else(|| "the updater is not installed".to_string())
}

fn refusal_error(refusal: Refusal) -> IpcError {
    match refusal {
        Refusal::Disabled(reason) => IpcError::unavailable(reason.message()),
        Refusal::Busy => IpcError::busy("Another update step is already running."),
        Refusal::ExitInProgress => IpcError::unavailable("JasonShell is exiting."),
        Refusal::NotAvailable => {
            IpcError::not_found("There is no update to download. Check for updates first.")
        }
        Refusal::VersionMismatch => {
            IpcError::stale("The available update changed. Check for updates again.")
        }
        Refusal::NotReady => {
            IpcError::invalid("The update has not been downloaded and verified yet.")
        }
        Refusal::ConfirmationMismatch => {
            IpcError::invalid("The confirmed version does not match the downloaded update.")
        }
        Refusal::ExitUnavailable => {
            IpcError::unavailable("JasonShell could not start its exit right now.")
        }
    }
}

/// Maps the plugin's error to a fixed code. Nothing from the error text is surfaced (it can carry URLs).
fn classify(error: &tauri_plugin_updater::Error) -> ErrorCode {
    use tauri_plugin_updater::Error;
    match error {
        Error::Reqwest(_)
        | Error::Network(_)
        | Error::ReleaseNotFound
        | Error::TargetNotFound(_)
        | Error::TargetsNotFound(_) => ErrorCode::Network,
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => {
            ErrorCode::VerificationFailed
        }
        _ => ErrorCode::Failed,
    }
}

#[cfg(not(windows))]
fn unsupported() -> IpcError {
    IpcError::unavailable("Updates are only supported on Windows.")
}

// --------------------------------------------------------------------- commands

#[tauri::command]
#[specta::specta]
pub(crate) async fn check_for_update(
    window: WebviewWindow,
    runtime: State<'_, UpdaterRuntime>,
) -> Result<UpdaterStatus, IpcError> {
    #[cfg(windows)]
    {
        let app = window.app_handle().clone();
        crate::windows_key_hook::authorize_settings_instance(&window, &app)
            .map_err(IpcError::unauthorized)?;
        run_check(&app, &runtime).await
    }
    #[cfg(not(windows))]
    {
        let _ = (window, runtime);
        Err(unsupported())
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn download_update(
    window: WebviewWindow,
    runtime: State<'_, UpdaterRuntime>,
    version: String,
) -> Result<UpdaterStatus, IpcError> {
    #[cfg(windows)]
    {
        let app = window.app_handle().clone();
        crate::windows_key_hook::authorize_settings_instance(&window, &app)
            .map_err(IpcError::unauthorized)?;
        run_download(&app, &runtime, &version).await
    }
    #[cfg(not(windows))]
    {
        let _ = (window, runtime, version);
        Err(unsupported())
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) fn cancel_update(
    window: WebviewWindow,
    runtime: State<'_, UpdaterRuntime>,
) -> Result<UpdaterStatus, IpcError> {
    #[cfg(windows)]
    {
        let app = window.app_handle();
        crate::windows_key_hook::authorize_settings_instance(&window, app)
            .map_err(IpcError::unauthorized)?;
        let status = {
            let mut inner = runtime.lock();
            match inner.machine.cancel() {
                CancelOutcome::Cancelled => {
                    if let Some(active) = inner.active.take() {
                        active.abort.abort();
                    }
                    // A discarded download is never installed later.
                    inner.verified = None;
                    runtime.timer.disarm();
                }
                CancelOutcome::NothingToCancel => {}
                CancelOutcome::TooLate => {
                    return Err(IpcError::busy("The update is already installing."))
                }
            }
            notify_status(app);
            inner.status()
        };
        Ok(status)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, runtime);
        Err(unsupported())
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) fn install_update(
    window: WebviewWindow,
    runtime: State<'_, UpdaterRuntime>,
    confirmed_version: String,
) -> Result<UpdaterStatus, IpcError> {
    #[cfg(windows)]
    {
        let app = window.app_handle();
        let caller = crate::windows_key_hook::authorize_settings_instance(&window, app)
            .map_err(IpcError::unauthorized)?;
        let status = {
            let mut inner = runtime.lock();
            inner.sync_exit(app);
            let mut gate = AppExitGate {
                app,
                window: &window,
                caller,
            };
            inner
                .machine
                .request_install(&confirmed_version, &mut gate)
                .map_err(refusal_error)?;
            notify_status(app);
            inner.status()
        };
        Ok(status)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, runtime, confirmed_version);
        Err(unsupported())
    }
}

// ------------------------------------------------------------------- check flow

async fn run_check(app: &AppHandle, runtime: &UpdaterRuntime) -> Result<UpdaterStatus, IpcError> {
    let (abort, registration) = AbortHandle::new_pair();
    let (ticket, operation) = {
        let mut inner = runtime.lock();
        inner.sync_exit(app);
        let ticket = inner.machine.begin_check().map_err(refusal_error)?;
        let operation = inner.next_operation(abort);
        notify_status(app);
        (ticket, operation)
    };

    let checked = Abortable::new(check_remote(app.clone()), registration).await;
    let status = {
        let mut inner = runtime.lock();
        inner.finish_operation(operation);
        // `Err(Aborted)`: cancelled. The machine already moved on and the ticket is stale.
        let (outcome, update) = checked.unwrap_or((CheckOutcome::Failed(ErrorCode::Failed), None));
        let before = inner.status();
        settle_check(&mut inner, ticket, outcome, update);
        runtime.timer.disarm();
        let status = inner.status();
        if status != before {
            notify_status(app);
        }
        status
    };
    Ok(status)
}

pub(crate) fn settle_check(
    inner: &mut Inner,
    ticket: CheckTicket,
    outcome: CheckOutcome,
    update: Option<Update>,
) {
    if inner.machine.finish_check(ticket, outcome) == Settle::Applied {
        inner.offered = match inner.machine.status() {
            UpdaterStatus::Available { .. } => update,
            _ => None,
        };
        inner.verified = None;
    }
}

/// The plugin validates the configured endpoints, but reqwest follows redirects on its own. Only plain https targets
/// (no credentials in the URL) are followed, at most `MAX_REDIRECTS` hops; the `Update` built from this updater carries
/// the same client configuration into the download.
fn secure_redirects(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    builder.redirect(reqwest::redirect::Policy::custom(|attempt| {
        let url = attempt.url();
        if attempt.previous().len() >= MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if url.scheme() == "https" && url.username().is_empty() && url.password().is_none() {
            attempt.follow()
        } else {
            attempt.error("redirect target is not a plain https address")
        }
    }))
}

async fn check_remote(app: AppHandle) -> (CheckOutcome, Option<Update>) {
    let updater = match app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .configure_client(secure_redirects)
        .build()
    {
        Ok(updater) => updater,
        Err(error) => return (CheckOutcome::Failed(classify(&error)), None),
    };
    match updater.check().await {
        Ok(None) => (CheckOutcome::NoUpdate, None),
        Ok(Some(update)) => {
            let info = UpdateInfo {
                version: update.version.clone(),
                notes: update.body.clone(),
                // The plugin does not expose a declared size; the stream's announced length is enforced instead.
                size_bytes: None,
                download_url: update.download_url.to_string(),
            };
            (CheckOutcome::Found(info), Some(update))
        }
        Err(error) => (CheckOutcome::Failed(classify(&error)), None),
    }
}

// ----------------------------------------------------------------- download flow

async fn run_download(
    app: &AppHandle,
    runtime: &UpdaterRuntime,
    version: &str,
) -> Result<UpdaterStatus, IpcError> {
    let (abort, registration) = AbortHandle::new_pair();
    let (ticket, operation, update) = {
        let mut inner = runtime.lock();
        inner.sync_exit(app);
        let ticket = inner
            .machine
            .begin_download(version)
            .map_err(refusal_error)?;
        let Some(mut update) = inner.offered.clone() else {
            // The machine offered an update the plugin handle no longer backs: fall back to a fresh check.
            let _ = inner.machine.cancel();
            notify_status(app);
            return Err(IpcError::stale(
                "The available update changed. Check for updates again.",
            ));
        };
        update.timeout = Some(DOWNLOAD_TIMEOUT);
        let operation = inner.next_operation(abort.clone());
        notify_status(app);
        (ticket, operation, update)
    };

    let downloaded = Abortable::new(
        download_remote(app.clone(), update, ticket, abort),
        registration,
    )
    .await;
    // The verified package goes to disk NOW (blocking work, off every lock), never during the exit.
    let settled = match downloaded {
        // Cancelled, or aborted by the size guard: the machine already holds the final state.
        Err(_) => None,
        Ok(Err(code)) => Some((DownloadOutcome::Failed(code), None)),
        Ok(Ok(bytes)) => {
            let length = bytes.len() as u64;
            let staged_version = version.to_string();
            let staged = tauri::async_runtime::spawn_blocking(move || {
                StagedInstaller::stage(&staged_version, &bytes)
            })
            .await;
            match staged {
                Ok(Ok(staged)) => Some((DownloadOutcome::Complete { bytes: length }, Some(staged))),
                _ => Some((DownloadOutcome::Failed(ErrorCode::Failed), None)),
            }
        }
    };
    let (status, expiry) = {
        let mut inner = runtime.lock();
        inner.finish_operation(operation);
        let before = inner.status();
        let expiry = settled
            .and_then(|(outcome, staged)| settle_download(&mut inner, ticket, outcome, staged));
        let status = inner.status();
        if status != before {
            notify_status(app);
        }
        (status, expiry)
    };
    if let Some(serial) = expiry {
        runtime.timer.arm(app, serial);
    }
    Ok(status)
}

/// Keeps the staged installer only when the download settled as `ReadyToInstall`; returns its serial then.
/// Anything else drops it here, which removes its directory.
pub(crate) fn settle_download(
    inner: &mut Inner,
    ticket: DownloadTicket,
    outcome: DownloadOutcome,
    staged: Option<StagedInstaller>,
) -> Option<u64> {
    let ready = inner.machine.finish_download(ticket, outcome) == Settle::Applied
        && matches!(inner.machine.status(), UpdaterStatus::ReadyToInstall { .. });
    if !ready {
        return None;
    }
    inner.verified = staged;
    inner.stage_serial += 1;
    inner.verified.is_some().then_some(inner.stage_serial)
}

/// Drops a staged installer nobody confirmed within `STAGED_IDLE` (the update goes back to `Available`).
fn idle_timer_loop(app: &AppHandle) {
    loop {
        let Some(runtime) = app.try_state::<UpdaterRuntime>() else {
            return;
        };
        let serial = runtime.timer.wait_due();
        let mut inner = runtime.lock();
        let still_ready = matches!(inner.machine.status(), UpdaterStatus::ReadyToInstall { .. });
        if inner.stage_serial != serial || !still_ready {
            continue;
        }
        let _ = inner.machine.cancel();
        inner.verified = None;
        notify_status(app);
    }
}

/// Streams the package through the plugin (which verifies the signature after the last byte). Every chunk is checked by
/// the machine; a cap or size violation aborts the stream at the next await.
async fn download_remote(
    app: AppHandle,
    update: Update,
    ticket: DownloadTicket,
    abort: AbortHandle,
) -> Result<Vec<u8>, ErrorCode> {
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    update
        .download(
            |chunk, announced| {
                downloaded = downloaded.saturating_add(chunk as u64);
                let Some(runtime) = app.try_state::<UpdaterRuntime>() else {
                    abort.abort();
                    return;
                };
                // The notify is inside the lock (commit order); progress ticks are throttled, a state change
                // (the size guard aborting the stream) is not.
                let progress = {
                    let mut inner = runtime.lock();
                    let progress = inner.machine.record_progress(ticket, downloaded, announced);
                    if progress == Progress::Abort || last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL
                    {
                        last_emit = Instant::now();
                        notify_status(&app);
                    }
                    progress
                };
                if progress == Progress::Abort {
                    abort.abort();
                }
            },
            || {},
        )
        .await
        .map_err(|error| classify(&error))
}

// ------------------------------------------------------------------- install

#[cfg(windows)]
struct AppExitGate<'a> {
    app: &'a AppHandle,
    window: &'a WebviewWindow,
    caller: crate::snipping::session::Caller,
}

#[cfg(windows)]
impl ExitGate for AppExitGate<'_> {
    fn begin_graceful_exit(&mut self) -> Result<(), ExitGateError> {
        use crate::graceful_exit::ExitRequest;
        let (app, window, caller) = (self.app, self.window, &self.caller);
        let revalidate = || {
            if &crate::windows_key_hook::authorize_settings_instance(window, app)? != caller {
                return Err("Unauthorized Settings instance".to_string());
            }
            Ok(())
        };
        match crate::graceful_exit::request_exit_for_update(app, revalidate) {
            Ok(ExitRequest::Accepted) => Ok(()),
            Ok(ExitRequest::AlreadyAccepted) => Err(ExitGateError::InProgress),
            Err(_) => Err(ExitGateError::Unavailable),
        }
    }
}

/// The final lane of the update exit (see `graceful_exit::request_exit_for_update`): re-hashes the staged installer,
/// records the attempt and starts it with `ShellExecuteExW`, checking the result. It returns in every case (the caller
/// then terminates the process like any other graceful exit); a failure is logged, the status is not updated because the
/// process is already ending, and the attempt marker lets the next start report an installer that never finished.
#[cfg(windows)]
pub(crate) fn install_staged_update(app: &AppHandle) {
    let Some(runtime) = app.try_state::<UpdaterRuntime>() else {
        return;
    };
    let staged = {
        let mut inner = runtime.lock();
        inner.offered = None;
        runtime.timer.disarm();
        inner.verified.take()
    };
    let Some(mut staged) = staged else {
        tracing::warn!(
            "the exit for an update found no staged installer; JasonShell exits without installing"
        );
        return;
    };
    update_final_lane(
        || match staged.launch() {
            Ok(()) => tracing::info!("the update installer was started"),
            Err(error) => tracing::error!(
                %error,
                "the update installer was not started; JasonShell exits without installing"
            ),
        },
        LAUNCH_GUARD,
        crate::graceful_exit::terminate_current_process,
    );
}

/// Runs `install` with a stall guard: if it has not returned after `guard`, `terminate` runs on its own thread (the exit
/// was accepted earlier, so the process must still end; ShellExecute can block on UAC or shell hooks). Returns when
/// `install` returns; the guard thread is then left to die with the process, or to terminate it a moment later.
pub(crate) fn update_final_lane(
    install: impl FnOnce(),
    guard: Duration,
    terminate: impl Fn() + Send + 'static,
) {
    let (done_sender, done_receiver) = std::sync::mpsc::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("jasonshell-exit-update-guard".into())
        .spawn(move || {
            // `Disconnected` means the install returned and the sender was dropped: nothing to guard any more.
            if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                done_receiver.recv_timeout(guard)
            {
                terminate();
            }
        });
    install();
    drop(done_sender);
    drop(spawned);
}

#[cfg(test)]
#[path = "updater_tests.rs"]
mod tests;
